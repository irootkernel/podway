//! Owned real-CLI fixtures with bounded output and child cleanup.

use std::{
    fs::{self, File, TryLockError},
    io::{BufRead, BufReader, Read, Write},
    os::unix::{
        fs::MetadataExt,
        process::{CommandExt, ExitStatusExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use podway_protocol::OutputEnvelopeV4;
use serde_json::Value;

pub(super) fn podway_binary() -> PathBuf {
    let Some(path) = std::env::var_os("PODWAY_TEST_CLI_BINARY") else {
        return PathBuf::from(env!("CARGO_BIN_EXE_podway"));
    };
    let path = PathBuf::from(path);
    assert!(
        path.is_absolute(),
        "the packaged CLI must be an absolute path"
    );
    assert!(fs::symlink_metadata(&path).unwrap().is_file());
    assert_eq!(path.canonicalize().unwrap(), path);
    let fixture_root = PathBuf::from(
        std::env::var_os("PODWAY_TEST_FIXTURE_ROOT")
            .expect("packaged fixtures require an owned root"),
    );
    assert!(fixture_root.is_absolute());
    assert_eq!(fixture_root.canonicalize().unwrap(), fixture_root);
    assert_eq!(std::env::temp_dir().canonicalize().unwrap(), fixture_root);
    path
}

pub(super) fn assert_packaged_fixture(path: &Path) {
    if std::env::var_os("PODWAY_TEST_CLI_BINARY").is_some() {
        let _ = podway_binary();
        let root = PathBuf::from(std::env::var_os("PODWAY_TEST_FIXTURE_ROOT").unwrap());
        let path = path.canonicalize().unwrap();
        assert!(path.starts_with(&root) && path != root);
    }
}

pub(super) struct Fixture(pub(super) PathBuf);
type SnapshotEntry = (PathBuf, Option<Vec<u8>>, (u64, u64), Option<[i64; 4]>);
pub(super) type PodwaySnapshot = Vec<SnapshotEntry>;

pub(super) struct GuardedChild(pub(super) Option<Child>, Option<nix::unistd::Pid>);

impl GuardedChild {
    pub(super) fn new(child: Child) -> Self {
        Self(Some(child), None)
    }
}

impl Drop for GuardedChild {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            if let Some(group) = self.1 {
                let _ = nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL);
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Fixture {
    pub(super) fn new() -> Self {
        let root = std::env::temp_dir().join(format!("podway-direct-cli-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        assert_packaged_fixture(&root);
        assert!(
            Command::new("git")
                .args(["init", "--quiet"])
                .arg(&root)
                .status()
                .unwrap()
                .success()
        );
        Self(root)
    }

    pub(super) fn output(&self, arguments: &[&str]) -> Output {
        let mut argv = vec!["--json"];
        argv.extend_from_slice(arguments);
        self.raw_output(&argv)
    }

    pub(super) fn raw_output(&self, arguments: &[&str]) -> Output {
        assert_packaged_fixture(&self.0);
        let mut command = Command::new(podway_binary());
        // Advance past the render globals and the valued generation flag (both
        // spellings) so the first route word decides whether --worktree is
        // injected; otherwise local commands would trigger GUIDE-002 rejection.
        let mut skip_generation_value = false;
        let mut route = None;
        for argument in arguments.iter().copied() {
            if skip_generation_value {
                skip_generation_value = false;
                continue;
            }
            if argument == "--contract-generation" {
                skip_generation_value = true;
                continue;
            }
            if argument.starts_with("--contract-generation=") {
                continue;
            }
            if !matches!(argument, "--json" | "--quiet" | "--no-color") {
                route = Some(argument);
                break;
            }
        }
        if !matches!(
            route,
            Some("help" | "--help" | "-h" | "version" | "completions" | "procedure" | "preset")
        ) {
            command.arg("--worktree").arg(&self.0);
        }
        let child = command
            .args(arguments)
            .current_dir(&self.0)
            .env_remove("HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("AQUARIUM_CONTEXT")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        bounded_output(GuardedChild::new(child), arguments)
    }

    pub(super) fn run(&self, arguments: &[&str]) -> Value {
        let output = self.output(arguments);
        assert_eq!(output.status.code(), Some(0), "{arguments:?}: {output:?}");
        assert!(output.stderr.is_empty(), "{arguments:?}: {output:?}");
        serde_json::from_slice::<OutputEnvelopeV4>(&output.stdout)
            .unwrap()
            .into_value()
    }

    pub(super) fn podway_snapshot(&self) -> PodwaySnapshot {
        self.capture_podway_snapshot(false)
    }

    // Observer checks cover timestamps too. Existing callers also check
    // writer refusals, for which SQLite can touch transient metadata.
    pub(super) fn podway_snapshot_with_timestamps(&self) -> PodwaySnapshot {
        self.capture_podway_snapshot(true)
    }

    fn capture_podway_snapshot(&self, timestamps: bool) -> PodwaySnapshot {
        let root = self.0.join(".podway");
        let mut pending = vec![root.clone()];
        let mut entries = Vec::new();
        while let Some(path) = pending.pop() {
            let metadata = fs::symlink_metadata(&path).unwrap();
            let bytes = if metadata.is_file() {
                Some(fs::read(&path).unwrap())
            } else if metadata.file_type().is_symlink() {
                Some(
                    fs::read_link(&path)
                        .unwrap()
                        .into_os_string()
                        .into_encoded_bytes(),
                )
            } else {
                assert!(metadata.is_dir());
                pending.extend(
                    fs::read_dir(&path)
                        .unwrap()
                        .map(|entry| entry.unwrap().path()),
                );
                None
            };
            entries.push((
                path.strip_prefix(&root).unwrap().to_path_buf(),
                bytes,
                (metadata.dev(), metadata.ino()),
                timestamps.then(|| {
                    [
                        metadata.mtime(),
                        metadata.mtime_nsec(),
                        metadata.ctime(),
                        metadata.ctime_nsec(),
                    ]
                }),
            ));
        }
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        entries
    }

    pub(super) fn assert_podway_snapshot(&self, expected: &PodwaySnapshot) {
        let actual = self.capture_podway_snapshot(expected.iter().any(|entry| entry.3.is_some()));
        assert_eq!(
            actual.iter().map(|entry| &entry.0).collect::<Vec<_>>(),
            expected.iter().map(|entry| &entry.0).collect::<Vec<_>>()
        );
        for (actual, expected) in actual.iter().zip(expected) {
            assert!(
                actual.1 == expected.1,
                "bytes changed: {}",
                actual.0.display()
            );
            assert_eq!(
                actual.2,
                expected.2,
                "file identity changed: {}",
                actual.0.display()
            );
            assert_eq!(
                actual.3,
                expected.3,
                "file timestamps changed: {}",
                actual.0.display()
            );
        }
    }

    pub(super) fn output_with_stdin(&self, arguments: &[&str], input: &[u8]) -> Output {
        self.stdin_run(&podway_binary(), arguments, input, &[], true)
    }

    pub(super) fn human_output_with_stdin(&self, arguments: &[&str], input: &[u8]) -> Output {
        self.stdin_run(&podway_binary(), arguments, input, &[], false)
    }

    /// Stdin child run against an explicitly supplied binary with additional
    /// child environment. Used by the READS-004 counter helper to pass the
    /// private instrumentation token alongside the selected candidate binary.
    pub(super) fn output_with_stdin_explicit(
        &self,
        binary: &std::path::Path,
        arguments: &[&str],
        input: &[u8],
        envs: &[(String, String)],
    ) -> Output {
        self.stdin_run(binary, arguments, input, envs, true)
    }

    fn stdin_run(
        &self,
        binary: &std::path::Path,
        arguments: &[&str],
        input: &[u8],
        envs: &[(String, String)],
        json: bool,
    ) -> Output {
        assert_packaged_fixture(&self.0);
        let mut command = Command::new(binary);
        command.arg("--worktree").arg(&self.0);
        if json {
            command.arg("--json");
        }
        command
            .args(arguments)
            .current_dir(&self.0)
            .env_remove("HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("AQUARIUM_CONTEXT");
        for (key, value) in envs {
            command.env(key, value);
        }
        let child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut guard = GuardedChild::new(child);
        let mut stdin = guard.0.as_mut().unwrap().stdin.take().unwrap();
        let input = input.to_owned();
        let writer = thread::spawn(move || stdin.write_all(&input));
        let output = bounded_output(guard, arguments);
        // A local decoder may reject before consuming all input.
        let written = writer.join().unwrap();
        assert!(written.is_ok() || written.unwrap_err().kind() == std::io::ErrorKind::BrokenPipe);
        output
    }

    pub(super) fn continue_in_pty(&self) -> String {
        assert_packaged_fixture(&self.0);
        let child = Command::new("/usr/bin/script")
            .args(["-q", "/dev/null"])
            .arg(podway_binary())
            .arg("--worktree")
            .arg(&self.0)
            .args([
                "start",
                "--preset",
                "small-change-v3",
                "--task",
                "successor",
            ])
            .process_group(0)
            .current_dir(&self.0)
            .env_remove("HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("AQUARIUM_CONTEXT")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let group = nix::unistd::Pid::from_raw(i32::try_from(child.id()).unwrap());
        let mut guard = GuardedChild(Some(child), Some(group));
        guard
            .0
            .as_mut()
            .unwrap()
            .stdin
            .take()
            .unwrap()
            .write_all(b"\n")
            .unwrap();
        let output = bounded_output(guard, &["interactive start"]);
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    pub(super) fn continue_in_pty_after_prompt(&self, delay: Duration) -> String {
        let (output, _) = self.respond_in_pty_after_prompt(
            &[
                "start",
                "--preset",
                "small-change-v3",
                "--task",
                "successor",
            ],
            Some(b"Choose [1]: "),
            b"\n",
            delay,
        );
        assert!(output.status.success(), "{output:?}");
        let rendered = String::from_utf8(output.stdout).unwrap();
        assert_eq!(
            rendered.matches("podway-test-pty-exit:0").count(),
            1,
            "{rendered}"
        );
        rendered
    }

    pub(super) fn confirm_reset_in_pty_after_prompt(&self, delay: Duration) -> (Output, Duration) {
        self.respond_in_pty_after_prompt(
            &[
                "reset",
                "--all",
                "--force",
                "--idempotency-key",
                "confirmed-reset",
            ],
            Some(b"Continue? [y/N] "),
            b"y\n",
            delay,
        )
    }

    pub(super) fn confirm_removal_in_pty_after_prompt(
        &self,
        delay: Duration,
    ) -> (Output, Duration) {
        self.respond_in_pty_after_prompt(
            &[
                "workspace",
                "remove",
                "--force",
                "--idempotency-key",
                "remove",
            ],
            Some(b"Type that exact path to remove all .podway content: "),
            format!("{}\n", self.0.display()).as_bytes(),
            delay,
        )
    }

    pub(super) fn confirm_removal_in_pty(&self) -> Output {
        let response = format!("{}\n", self.0.display());
        self.removal_answer_in_pty(&response, false)
    }

    pub(super) fn removal_answer_in_pty(&self, response: &str, yes: bool) -> Output {
        let mut arguments = vec![
            "workspace",
            "remove",
            "--force",
            "--idempotency-key",
            "remove",
        ];
        if yes {
            arguments.push("--yes");
        }
        self.respond_in_pty_after_prompt(
            &arguments,
            Some(b"Type that exact path to remove all .podway content: "),
            response.as_bytes(),
            Duration::ZERO,
        )
        .0
    }

    pub(super) fn fenced_removal_in_pty(&self, uuid: &str) -> Output {
        self.respond_in_pty_after_prompt(
            &[
                "workspace",
                "remove",
                "--force",
                "--yes",
                "--if-workspace-uuid",
                uuid,
                "--idempotency-key",
                "remove",
            ],
            None,
            b"",
            Duration::ZERO,
        )
        .0
    }

    /// Runs one fenced plain start on a real TTY without waiting for any
    /// prompt, so an interview would surface as both a `Choose [` prompt and
    /// a stdin read that never happens.
    pub(super) fn fenced_start_in_pty(&self, session: &str, revision: &str, key: &str) -> Output {
        self.respond_in_pty_after_prompt(
            &[
                "start",
                "--preset",
                "small-change-v3",
                "--task",
                "successor",
                "--if-session-id",
                session,
                "--if-session-revision",
                revision,
                "--idempotency-key",
                key,
            ],
            None,
            b"",
            Duration::ZERO,
        )
        .0
    }

    pub(super) fn removal_recipe_in_pty(&self, arguments: &[&str]) -> Output {
        self.respond_in_pty_after_prompt(
            arguments,
            Some(b"Type that exact path to remove all .podway content: "),
            format!("{}\n", self.0.display()).as_bytes(),
            Duration::ZERO,
        )
        .0
    }

    fn respond_in_pty_after_prompt(
        &self,
        arguments: &[&str],
        prompt: Option<&'static [u8]>,
        response: &[u8],
        delay: Duration,
    ) -> (Output, Duration) {
        self.respond_in_pty_with_action(arguments, prompt, response, delay, &self.0, || {})
    }

    pub(super) fn human_removal_in_pty(
        &self,
        arguments: &[&str],
        response: &[u8],
        expect_prompt: bool,
        after_confirmation: impl FnOnce(),
    ) -> Output {
        self.respond_in_pty_with_action(
            arguments,
            expect_prompt
                .then_some(b"Type that exact path to remove all .podway content: ".as_slice()),
            response,
            Duration::ZERO,
            &self.0,
            after_confirmation,
        )
        .0
    }

    pub(super) fn removal_at_native_path_in_pty(&self, worktree: &Path) -> Output {
        self.respond_in_pty_with_action(
            &[
                "workspace",
                "remove",
                "--force",
                "--idempotency-key",
                "remove",
            ],
            None,
            b"",
            Duration::ZERO,
            worktree,
            || {},
        )
        .0
    }

    fn respond_in_pty_with_action(
        &self,
        arguments: &[&str],
        prompt: Option<&'static [u8]>,
        response: &[u8],
        delay: Duration,
        worktree: &Path,
        after_confirmation: impl FnOnce(),
    ) -> (Output, Duration) {
        assert_packaged_fixture(&self.0);
        let limit = Instant::now() + Duration::from_secs(20);
        // script's status alone is not proof of the candidate's exit status.
        // The fixed wrapper reports it after the exact CLI returns.
        let child = Command::new("/usr/bin/script")
            .args([
                "-q", "/dev/null", "/bin/sh", "-c",
                r#""$@"; podway_pty_exit=$?; printf '\npodway-test-pty-exit:%s\n' "$podway_pty_exit"; exit "$podway_pty_exit""#,
                "podway-pty-test",
            ])
            .arg(podway_binary())
            .arg("--worktree")
            .arg(worktree)
            .args(arguments)
            .process_group(0)
            .current_dir(&self.0)
            .env_remove("HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("AQUARIUM_CONTEXT")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let group = nix::unistd::Pid::from_raw(i32::try_from(child.id()).unwrap());
        let mut guard = GuardedChild(Some(child), Some(group));
        let mut stdin = guard.0.as_mut().unwrap().stdin.take().unwrap();
        let stdout = guard.0.as_mut().unwrap().stdout.take().unwrap();
        let stderr = guard.0.as_mut().unwrap().stderr.take().unwrap();
        let (send, receive) = mpsc::channel();
        let stdout = thread::spawn(move || {
            let mut stdout = stdout.take(1_048_578);
            let mut bytes = Vec::new();
            let mut chunk = [0; 256];
            let mut announced = false;
            loop {
                let count = stdout.read(&mut chunk).unwrap();
                if count == 0 {
                    break;
                }
                bytes.extend_from_slice(&chunk[..count]);
                if !announced
                    && prompt.is_some_and(|prompt| {
                        bytes.windows(prompt.len()).any(|window| window == prompt)
                    })
                {
                    send.send(()).unwrap();
                    announced = true;
                }
            }
            bytes
        });
        let stderr = thread::spawn(move || {
            let mut bytes = Vec::new();
            stderr.take(65_537).read_to_end(&mut bytes).unwrap();
            bytes
        });
        if prompt.is_some() {
            receive
                .recv_timeout(Duration::from_secs(10))
                .expect("the real CLI must reach its prompt");
            assert!(guard.0.as_mut().unwrap().try_wait().unwrap().is_none());
        }
        let prompted_at = Instant::now();
        thread::sleep(delay);
        assert!(prompted_at.elapsed() >= delay);
        let responded_at = Instant::now();
        if prompt.is_some() {
            stdin.write_all(response).unwrap();
        } else {
            drop(stdin);
        }
        after_confirmation();
        let status = loop {
            if let Some(status) = guard.0.as_mut().unwrap().try_wait().unwrap() {
                break status;
            }
            assert!(
                Instant::now() < limit,
                "the delayed CLI exceeded its liveness bound"
            );
            thread::sleep(Duration::from_millis(5));
        };
        let output = Output {
            status,
            stdout: stdout.join().unwrap(),
            stderr: stderr.join().unwrap(),
        };
        (output, responded_at.elapsed())
    }

    pub(super) fn pause_at_maintenance_boundary(
        &self,
        arguments: &[&str],
        stage: &str,
    ) -> GuardedChild {
        self.pause_maintenance_boundary(arguments, stage, true)
    }

    pub(super) fn pause_at_human_maintenance_boundary(
        &self,
        arguments: &[&str],
        stage: &str,
    ) -> GuardedChild {
        self.pause_maintenance_boundary(arguments, stage, false)
    }

    fn pause_maintenance_boundary(
        &self,
        arguments: &[&str],
        stage: &str,
        json: bool,
    ) -> GuardedChild {
        assert_packaged_fixture(&self.0);
        let mut command = Command::new(podway_binary());
        command.arg("--worktree").arg(&self.0);
        if json {
            command.arg("--json");
        }
        let child = command
            .args(arguments)
            .current_dir(&self.0)
            .env_remove("HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("AQUARIUM_CONTEXT")
            .env(
                "PODWAY_TEST_DIRECT_MAINTENANCE_TOKEN",
                "podway-direct-maintenance-test-v1",
            )
            .env("PODWAY_TEST_DIRECT_MAINTENANCE_PAUSE", stage)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut guard = GuardedChild::new(child);
        let stderr = guard.0.as_mut().unwrap().stderr.take().unwrap();
        let (send, receive) = mpsc::channel();
        let reader = thread::spawn(move || {
            let mut line = String::new();
            let result = BufReader::new(stderr.take(1024)).read_line(&mut line);
            let _ = send.send((result, line));
        });
        let (result, line) = receive
            .recv_timeout(Duration::from_secs(10))
            .expect("the real CLI must reach the selected durable boundary");
        result.unwrap();
        assert_eq!(line, format!("podway-test-maintenance-boundary:{stage}\n"));
        assert!(
            guard.0.as_mut().unwrap().try_wait().unwrap().is_none(),
            "the boundary witness must precede process termination"
        );
        reader.join().unwrap();
        guard
    }

    pub(super) fn kill_at_maintenance_boundary(&self, arguments: &[&str], stage: &str) {
        let mut guard = self.pause_at_maintenance_boundary(arguments, stage);
        guard.0.as_mut().unwrap().kill().unwrap();
        let output = guard.0.take().unwrap().wait_with_output().unwrap();
        assert_eq!(output.status.signal(), Some(9));
        assert!(
            output.stdout.is_empty(),
            "the interrupted mutation must not have delivered a success"
        );
    }
}

pub(super) fn hold_fixture_sqlite_writer(fixture: &Fixture) -> rusqlite::Connection {
    let writer =
        rusqlite::Connection::open(fixture.0.join(".podway/runtime/state.sqlite3")).unwrap();
    // Match the CLI's no-checkpoint-on-close policy. This connection exists
    // only to hold SQLite's write lock and must not retire the WAL or SHM.
    // While BEGIN is active, opening and closing Store files in this process
    // can release SQLite's process-owned POSIX locks, even on read-only opens.
    writer
        .set_db_config(
            rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,
            true,
        )
        .unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    writer
}

pub(super) fn assert_live(child: &mut GuardedChild) {
    assert!(
        child.0.as_mut().unwrap().try_wait().unwrap().is_none(),
        "the real CLI child exited before its boundary was observed"
    );
}

pub(super) fn wait_for_scoped_store_lease(fixture: &Fixture, children: &mut [&mut GuardedChild]) {
    // The raw SQLite writer holds no native maintenance lease. An exclusive
    // probe blocked by a child witnesses real Store admission while SQLite
    // still prevents every contender from beginning its writer transaction.
    let deadline = Instant::now() + Duration::from_secs(5);
    let lease = File::open(fixture.0.join(".podway/runtime/maintenance.lock")).unwrap();
    loop {
        for child in children.iter_mut() {
            assert_live(child);
        }
        match lease.try_lock() {
            Ok(()) => lease.unlock().unwrap(),
            Err(TryLockError::WouldBlock) => return,
            Err(error) => panic!("unable to inspect the owned Store lease: {error}"),
        }
        assert!(Instant::now() < deadline, "no contender reached the Store");
        thread::sleep(Duration::from_millis(5));
    }
}

pub(super) fn bounded_output(mut guard: GuardedChild, arguments: &[&str]) -> Output {
    let stdout = guard.0.as_mut().unwrap().stdout.take().unwrap();
    let stderr = guard.0.as_mut().unwrap().stderr.take().unwrap();
    let stdout = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.take(1_048_578).read_to_end(&mut bytes).unwrap();
        bytes
    });
    let stderr = thread::spawn(move || {
        let mut bytes = Vec::new();
        stderr.take(65_537).read_to_end(&mut bytes).unwrap();
        bytes
    });
    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        if let Some(status) = guard.0.as_mut().unwrap().try_wait().unwrap() {
            break status;
        }
        assert!(
            Instant::now() < deadline,
            "the real CLI exceeded its liveness bound: {arguments:?}"
        );
        thread::sleep(Duration::from_millis(5));
    };
    guard.0.take();
    Output {
        status,
        stdout: stdout.join().unwrap(),
        stderr: stderr.join().unwrap(),
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// READS-004 preflight-counter instrumentation constants: the private child
/// token and the emitted counter line prefix.
pub(super) const READS004_PREFLIGHT_TOKEN: &str = "podway-direct-preflight-test-v1";
pub(super) const READS004_COUNTER_LINE: &str = "podway-test-preflight-count:";

/// The counter pair a token-instrumented child reported, or `None` when the
/// child emitted no counter line (a genuinely uninstrumented candidate).
pub(super) fn reads004_preflight_counters(output: &Output) -> Option<(u64, u64)> {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let line = stderr
        .lines()
        .find(|line| line.starts_with(READS004_COUNTER_LINE))?;
    let counts: Vec<&str> = line[READS004_COUNTER_LINE.len()..].split(':').collect();
    assert_eq!(counts.len(), 2, "{line:?}");
    Some((counts[0].parse().unwrap(), counts[1].parse().unwrap()))
}

/// Whether this test executable is the instrumented debug harness with no
/// external candidate selected: the only configuration in which the
/// process-local READS-004 counter assertions are meaningful. An external
/// candidate may itself be a debug build, so selection alone proves nothing
/// about instrumentation; release-built harnesses compile the counters away.
pub(super) fn reads004_counter_harness() -> bool {
    std::env::var_os("PODWAY_TEST_CLI_BINARY").is_none() && cfg!(debug_assertions)
}

/// Runs a stdin child on the selected binary with the private READS-004
/// counter token. Behavior is identical to [`Fixture::output_with_stdin`];
/// the token only lets an instrumented debug child report its counters.
pub(super) fn output_with_stdin_counted(
    fixture: &Fixture,
    arguments: &[&str],
    input: &[u8],
) -> Output {
    fixture.output_with_stdin_explicit(
        &podway_binary(),
        arguments,
        input,
        &[(
            "PODWAY_TEST_PREFLIGHT_COUNT".to_owned(),
            READS004_PREFLIGHT_TOKEN.to_owned(),
        )],
    )
}

/// Asserts the expected counter pair only in the instrumented debug harness;
/// external-candidate and release-harness runs assert behavior alone.
pub(super) fn assert_read004_counters(output: &Output, expected: (u64, u64)) {
    if reads004_counter_harness() {
        assert_eq!(reads004_preflight_counters(output), Some(expected));
    }
}

pub(super) fn assert_admit003_hint_counters(output: &Output, expected: (u64, u64, u64)) {
    let line = String::from_utf8_lossy(&output.stderr)
        .lines()
        .find(|line| line.starts_with("podway-test-graph-hint-count:"))
        .map(str::to_owned);
    if reads004_counter_harness() {
        let line = line.expect("instrumented child omitted graph hint counters");
        let counts: Vec<u64> = line["podway-test-graph-hint-count:".len()..]
            .split(':')
            .map(|value| value.parse().unwrap())
            .collect();
        assert_eq!(counts, [expected.0, expected.1, expected.2], "{output:?}");
    } else if std::env::var_os("PODWAY_READS004_UNINSTRUMENTED_CANDIDATE").is_some() {
        assert!(line.is_none());
    }
}
