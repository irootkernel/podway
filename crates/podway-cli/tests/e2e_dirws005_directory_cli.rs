//! DIRWS-005 real CLI end-to-end verification for standalone directory
//! workspaces: global `--workspace` normalization, `init --workspace-kind`,
//! pre-canonicalization symlink-leaf refusal and DF-063 missing-leaf guidance,
//! shared-resolver `workspace remove` and DIRWS-001 L-3, DF-062 human
//! `WORKSPACE_ID_CONFLICT` hint splitting, cross-cwd execution, help topics,
//! and shell completions.

use std::{
    env, fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

use podway_protocol::{ErrorEnvelopeV2, OutputEnvelopeV4};
use serde_json::{Value, json};
use uuid::Uuid;

use super::cli_fixture::Fixture;

struct StandaloneDir(PathBuf);

impl StandaloneDir {
    fn new(prefix: &str) -> Self {
        let base = fs::canonicalize(env::temp_dir()).expect("canonical temp dir");
        let path = base.join(format!("podway-{prefix}-{}", Uuid::new_v4()));
        fs::create_dir_all(&path).expect("create standalone directory");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn str(&self) -> &str {
        self.0.to_str().expect("UTF-8 standalone directory path")
    }
}

impl Drop for StandaloneDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn podway_raw(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_podway"))
        .current_dir(cwd)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("run podway CLI")
}

fn podway_raw_with_stdin(cwd: &Path, args: &[&str], stdin_bytes: &[u8]) -> Output {
    use std::io::Write as _;
    let mut child = Command::new(env!("CARGO_BIN_EXE_podway"))
        .current_dir(cwd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn podway CLI");
    if let Err(error) = child
        .stdin
        .take()
        .expect("stdin pipe")
        .write_all(stdin_bytes)
        && error.kind() != std::io::ErrorKind::BrokenPipe
    {
        panic!("write stdin: {error}");
    }
    child.wait_with_output().expect("wait for podway CLI")
}

fn podway_ok_json(cwd: &Path, args: &[&str]) -> Value {
    let output = podway_raw(cwd, args);
    assert_eq!(
        output.status.code(),
        Some(0),
        "expected exit 0 for {args:?}: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let envelope: OutputEnvelopeV4 =
        serde_json::from_slice(&output.stdout).expect("valid Output v4");
    envelope.into_value()
}

fn podway_err_json(cwd: &Path, args: &[&str], expected_exit: i32) -> Value {
    let output = podway_raw(cwd, args);
    assert_eq!(
        output.status.code(),
        Some(expected_exit),
        "expected exit {expected_exit} for {args:?}: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let envelope: ErrorEnvelopeV2 = serde_json::from_slice(&output.stdout).expect("valid Error v2");
    envelope.into_value()
}

struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct RestoreModeOnDrop {
    path: PathBuf,
    mode: u32,
}

impl Drop for RestoreModeOnDrop {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(self.mode));
    }
}

fn run_in_pty(cwd: &Path, args: &[&str], input: &[u8], wait_prompt: bool) -> Output {
    run_in_pty_with_on_prompt_git_init(cwd, args, input, wait_prompt, None)
}

fn run_in_pty_with_on_prompt_git_init(
    cwd: &Path,
    args: &[&str],
    input: &[u8],
    wait_prompt: bool,
    on_prompt_git_init: Option<(&Path, &str)>,
) -> Output {
    let script = r#"import os, pty, select, subprocess, sys, time
cwd = sys.argv[1]
wait_prompt = sys.argv[2] == "1"
git_init_dir = sys.argv[3]
git_init_key = sys.argv[4]
podway_bin = sys.argv[5]
cmd = sys.argv[5:]
payload = sys.stdin.buffer.read()
master, slave = pty.openpty()
proc = subprocess.Popen(cmd, cwd=cwd, stdin=slave, stdout=slave, stderr=slave, close_fds=True)
os.close(slave)
buf = bytearray()
sent = False
deadline = time.monotonic() + 15.0
while time.monotonic() < deadline:
    r, _, _ = select.select([master], [], [], 0.05)
    if master in r:
        try:
            chunk = os.read(master, 4096)
        except OSError:
            chunk = b""
        if not chunk:
            break
        buf.extend(chunk)
        if wait_prompt and not sent and b"Type that exact path to remove all .podway content: " in buf:
            if git_init_dir:
                subprocess.run(["git", "init", "--quiet", git_init_dir], check=True)
                subprocess.run(
                    [podway_bin, "--json", "--workspace", git_init_dir, "init", "--idempotency-key", git_init_key],
                    check=True,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                )
            os.write(master, payload)
            sent = True
    if proc.poll() is not None:
        while True:
            r, _, _ = select.select([master], [], [], 0.05)
            if master not in r:
                break
            try:
                chunk = os.read(master, 4096)
            except OSError:
                break
            if not chunk:
                break
            buf.extend(chunk)
        break
    if not wait_prompt and not sent:
        os.write(master, payload)
        sent = True
os.close(master)
rc = proc.wait(timeout=5)
sys.stdout.buffer.write(buf)
sys.stdout.buffer.write(f"\npodway-test-pty-exit:{rc}\n".encode())
"#;
    let (init_dir_arg, init_key_arg) = match on_prompt_git_init {
        Some((path, key)) => (path.to_str().expect("UTF-8 git init path"), key),
        None => ("", ""),
    };
    let mut command = Command::new("python3");
    command
        .arg("-c")
        .arg(script)
        .arg(cwd)
        .arg(if wait_prompt { "1" } else { "0" })
        .arg(init_dir_arg)
        .arg(init_key_arg)
        .arg(env!("CARGO_BIN_EXE_podway"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("spawn pty helper");
    {
        use std::io::Write as _;
        child
            .stdin
            .take()
            .expect("pty stdin")
            .write_all(input)
            .expect("write pty input");
    }
    child.wait_with_output().expect("wait for pty helper")
}

#[test]
fn dirws005_cli_flag_normalization_static_rejections_and_init_workspace_kind_rules() {
    let dir = StandaloneDir::new("dirws005-flags");
    let git_fixture = Fixture::new();

    // 1. Supplying both --workspace and --worktree fails closed with exit-2 REQUEST_INVALID
    //    before touching the filesystem on both workspace and static routes.
    for args in [
        vec![
            "--json",
            "--workspace",
            dir.str(),
            "--worktree",
            dir.str(),
            "status",
        ],
        vec![
            "--json",
            "--workspace",
            dir.str(),
            "--worktree",
            git_fixture.0.to_str().unwrap(),
            "init",
            "--workspace-kind",
            "directory",
            "--idempotency-key",
            "both-flags",
        ],
        vec![
            "--json",
            "--workspace",
            dir.str(),
            "--worktree",
            dir.str(),
            "help",
        ],
    ] {
        let err = podway_err_json(dir.path(), &args, 2);
        assert_eq!(err["code"], "REQUEST_INVALID", "{args:?}: {err}");
        assert!(
            err["message"]
                .as_str()
                .unwrap_or_default()
                .contains("--workspace and --worktree"),
            "{err}"
        );
    }
    assert!(!dir.path().join(".podway").exists());

    // 1b. Mutual exclusion runs before reading stdin or touching the filesystem (even with
    //     nonexistent paths and malformed stdin on `record --stdin`).
    let missing_a = format!("{}/does-not-exist-a", dir.str());
    let missing_b = format!("{}/does-not-exist-b", dir.str());
    let both_stdin_out = podway_raw_with_stdin(
        dir.path(),
        &[
            "--json",
            "--workspace",
            &missing_a,
            "--worktree",
            &missing_b,
            "record",
            "--stdin",
        ],
        b"{not valid json at all",
    );
    assert_eq!(both_stdin_out.status.code(), Some(2));
    let both_stdin_err: ErrorEnvelopeV2 =
        serde_json::from_slice(&both_stdin_out.stdout).expect("valid Error v2");
    assert_eq!(both_stdin_err.as_value()["code"], "REQUEST_INVALID");
    assert!(
        both_stdin_err.as_value()["message"]
            .as_str()
            .unwrap_or_default()
            .contains("--workspace and --worktree"),
        "{}",
        both_stdin_err.as_value()
    );

    // 2. Static families reject --workspace identically to --worktree with exit-2 REQUEST_INVALID.
    let proc_file = dir.path().join("sample.yaml");
    fs::write(&proc_file, "schema: podway.procedure/v3\n").unwrap();
    for args in [
        vec!["--json", "--workspace", dir.str(), "help"],
        vec!["--json", "--workspace", dir.str(), "version"],
        vec!["--json", "--workspace", dir.str(), "completions", "bash"],
        vec!["--json", "--workspace", dir.str(), "preset", "list"],
        vec![
            "--json",
            "--workspace",
            dir.str(),
            "procedure",
            "validate",
            proc_file.to_str().unwrap(),
        ],
    ] {
        let err = podway_err_json(dir.path(), &args, 2);
        assert_eq!(err["code"], "REQUEST_INVALID", "{args:?}: {err}");
        assert!(
            err["message"]
                .as_str()
                .unwrap_or_default()
                .contains("omit --workspace"),
            "{args:?}: {err}"
        );
    }

    // 3. Reject --workspace-kind on non-init routes and invalid values on init.
    for args in [
        vec!["--json", "status", "--workspace-kind", "directory"],
        vec![
            "--json",
            "workspace",
            "show",
            "--workspace-kind",
            "directory",
        ],
        vec!["--json", "doctor", "--workspace-kind", "git_worktree"],
        vec!["--json", "init", "--workspace-kind", "bogus"],
    ] {
        let err = podway_err_json(dir.path(), &args, 2);
        assert_eq!(err["code"], "REQUEST_INVALID", "{args:?}: {err}");
    }

    // 4. `init --workspace-kind directory` requires explicit `--workspace <PATH>` and rejects
    //    implicit cwd and `--worktree` before touching the filesystem (ADR-0047 Settlement D-01 explicit `--workspace` rule).
    for args in [
        vec![
            "--json",
            "init",
            "--workspace-kind",
            "directory",
            "--idempotency-key",
            "dir-implicit-cwd",
        ],
        vec![
            "--json",
            "init",
            "--workspace-kind",
            "directory",
            "--worktree",
            dir.str(),
            "--idempotency-key",
            "dir-with-worktree",
        ],
    ] {
        let err = podway_err_json(dir.path(), &args, 2);
        assert_eq!(err["code"], "REQUEST_INVALID", "{args:?}: {err}");
        assert!(
            err["message"].as_str().unwrap_or_default().contains(
                "init --workspace-kind directory requires an explicit --workspace <PATH>"
            ),
            "{err}"
        );
    }
    assert!(!dir.path().join(".podway").exists());

    // 5. Plain `init` and `init --workspace-kind git_worktree` preserve Git behavior:
    //    non-Git directory refuses with NOT_A_GIT_WORKTREE (exit 5), while Git worktree works via --workspace.
    for args in [
        vec!["--json", "init", "--idempotency-key", "plain-nongit"],
        vec![
            "--json",
            "init",
            "--workspace-kind",
            "git_worktree",
            "--workspace",
            dir.str(),
            "--idempotency-key",
            "explicit-git-nongit",
        ],
    ] {
        let err = podway_err_json(dir.path(), &args, 5);
        assert_eq!(err["code"], "NOT_A_GIT_WORKTREE", "{args:?}: {err}");
    }
    assert!(!dir.path().join(".podway").exists());

    let git_init = podway_ok_json(
        dir.path(),
        &[
            "--json",
            "--workspace",
            git_fixture.0.to_str().unwrap(),
            "init",
            "--workspace-kind",
            "git_worktree",
            "--idempotency-key",
            "git-via-workspace",
        ],
    );
    assert_eq!(git_init["command"], "workspace.init");
    assert!(git_fixture.0.join(".podway/.gitignore").is_file());
}

#[test]
fn dirws005_cli_full_directory_lifecycle_repair_reset_remove_and_retry() {
    let dir = StandaloneDir::new("dirws005-lifecycle");
    let neutral_git = Fixture::new();
    let user_file = dir.path().join("notes.txt");
    fs::write(&user_file, "caller-owned initiative notes\n").unwrap();

    // 1. Initialize standalone directory workspace from an unrelated Git worktree cwd (cross-cwd).
    let init = podway_ok_json(
        &neutral_git.0,
        &[
            "--json",
            "init",
            "--workspace-kind",
            "directory",
            "--workspace",
            dir.str(),
            "--idempotency-key",
            "init-dir-1",
        ],
    );
    let workspace_uuid = init["workspace"]["uuid"].as_str().unwrap().to_owned();
    assert!(!neutral_git.0.join(".podway").exists());
    assert!(dir.path().join(".podway/config.yaml").is_file());
    assert!(dir.path().join(".podway/procedures").is_dir());
    assert!(!dir.path().join(".podway/.gitignore").exists());
    let config_text = fs::read_to_string(dir.path().join(".podway/config.yaml")).unwrap();
    assert!(config_text.contains("podway.workspace/v4"), "{config_text}");
    assert!(
        config_text.contains("workspace_kind: directory"),
        "{config_text}"
    );

    // 2. `workspace show` JSON and human mode report `workspace_kind: directory` + `directory_root_fingerprint`.
    let show_json = podway_ok_json(
        &neutral_git.0,
        &["--json", "--workspace", dir.str(), "workspace", "show"],
    );
    assert_eq!(show_json["result"]["workspace_kind"], "directory");
    assert_eq!(show_json["result"]["root_rebind_required"], false);
    assert!(show_json["result"]["directory_root_fingerprint"].is_string());
    assert!(show_json["result"].get("git_common_fingerprint").is_none());
    assert!(
        show_json["result"]
            .get("git_worktree_fingerprint")
            .is_none()
    );

    let show_human = podway_raw(
        &neutral_git.0,
        &["--workspace", dir.str(), "workspace", "show"],
    );
    assert_eq!(show_human.status.code(), Some(0));
    let show_stdout = String::from_utf8(show_human.stdout).unwrap();
    assert!(
        show_stdout.contains("workspace_kind: directory"),
        "{show_stdout}"
    );
    assert!(
        show_stdout.contains("directory_root_fingerprint: sha256:"),
        "{show_stdout}"
    );
    assert!(
        !show_stdout.contains("git_common_fingerprint"),
        "{show_stdout}"
    );

    // Compatibility alias `--worktree` works for ordinary reads on an initialized directory workspace.
    let show_via_worktree = podway_ok_json(
        &neutral_git.0,
        &["--json", "--worktree", dir.str(), "workspace", "show"],
    );
    assert_eq!(show_via_worktree["workspace"]["uuid"], workspace_uuid);

    // 3. `init --workspace-kind directory --repair` reconstructs deleted default v4 config.
    fs::remove_file(dir.path().join(".podway/config.yaml")).unwrap();
    let repair = podway_ok_json(
        &neutral_git.0,
        &[
            "--json",
            "init",
            "--workspace-kind",
            "directory",
            "--workspace",
            dir.str(),
            "--repair",
            "--idempotency-key",
            "repair-dir-1",
        ],
    );
    assert_eq!(repair["workspace"]["uuid"], workspace_uuid);
    assert!(dir.path().join(".podway/config.yaml").is_file());
    assert!(!dir.path().join(".podway/.gitignore").exists());

    // 4. Full cross-cwd session lifecycle: start -> begin -> observe -> record --stdin -> complete -> disposition -> archive.
    let start = podway_ok_json(
        &neutral_git.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            dir.str(),
            "--if-workspace-uuid",
            &workspace_uuid,
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Coordinate cross-repo initiative",
            "--idempotency-key",
            "start-dir-1",
        ],
    );
    let session_id = start["session"]["id"].as_str().unwrap().to_owned();

    let begin = podway_ok_json(
        &neutral_git.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            dir.str(),
            "--if-workspace-uuid",
            &workspace_uuid,
            "--if-session-id",
            &session_id,
            "--if-session-revision",
            "0",
            "begin",
            "--with-observation",
            "--idempotency-key",
            "begin-dir-1",
        ],
    );
    let obs = &begin["result"]["observation"];
    let cursor = &obs["cursor"];
    let mut stdin_cursor = cursor.clone();
    stdin_cursor.as_object_mut().unwrap().remove("session");

    // Dynamic completion (`__complete items`) works with `--workspace <DIR>`.
    let complete_out = podway_raw(
        &neutral_git.0,
        &["--workspace", dir.str(), "__complete", "items"],
    );
    assert_eq!(complete_out.status.code(), Some(0));
    let candidates = String::from_utf8(complete_out.stdout).unwrap();
    assert!(candidates.contains("scope-summary"), "{candidates}");

    // Record required item at entry node via `record --stdin` using `--workspace <DIR>`.
    let record_payload = json!({
        "schema": "podway.scoped-item-record-many-input/v1",
        "context": {
            "workspace_uuid": workspace_uuid,
            "idempotency_key": "record-dir-1",
            "cursor": stdin_cursor,
        },
        "operations": [
            {
                "item_id": "scope-summary",
                "expected_item_revision": 0,
                "record": {"type": "text", "value": "Bounded initiative setup."}
            }
        ]
    });
    let record_out = podway_raw_with_stdin(
        &neutral_git.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            dir.str(),
            "record",
            "--stdin",
        ],
        serde_json::to_vec(&record_payload).unwrap().as_slice(),
    );
    assert_eq!(
        record_out.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&record_out.stdout),
        String::from_utf8_lossy(&record_out.stderr)
    );

    // 4b. Wrong `--if-workspace-uuid` on a standalone directory workspace fails with
    //     WORKSPACE_UUID_MISMATCH (exit 4).
    let wrong_uuid_err = podway_err_json(
        &neutral_git.0,
        &[
            "--json",
            "--workspace",
            dir.str(),
            "--if-workspace-uuid",
            "00000000-0000-4000-8000-000000000099",
            "observe",
        ],
        4,
    );
    assert_eq!(wrong_uuid_err["code"], "WORKSPACE_UUID_MISMATCH");

    // Cancel -> disposition -> archive so we exercise archival end-to-end.
    let obs_after = podway_ok_json(
        &neutral_git.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            dir.str(),
            "observe",
        ],
    );
    let cursor_json = serde_json::to_string(&obs_after["result"]["cursor"]).unwrap();
    let cancel = podway_ok_json(
        &neutral_git.0,
        &[
            "--json",
            "--workspace",
            dir.str(),
            "--if-workspace-uuid",
            &workspace_uuid,
            "--if-cursor",
            &cursor_json,
            "cancel",
            "--reason",
            "Initiative closed for archival test.",
            "--idempotency-key",
            "cancel-dir-1",
        ],
    );
    let cancel_rev = cancel["session"]["revision_after"]
        .as_u64()
        .unwrap()
        .to_string();
    let disp = podway_ok_json(
        &neutral_git.0,
        &[
            "--json",
            "--workspace",
            dir.str(),
            "--if-workspace-uuid",
            &workspace_uuid,
            "--if-session-id",
            &session_id,
            "--if-session-revision",
            &cancel_rev,
            "disposition",
            "not-required",
            "--reason",
            "Test archive cycle.",
            "--idempotency-key",
            "disp-dir-1",
        ],
    );
    let disp_rev = disp["session"]["revision_after"]
        .as_u64()
        .unwrap()
        .to_string();
    let archived = podway_ok_json(
        &neutral_git.0,
        &[
            "--json",
            "--workspace",
            dir.str(),
            "--if-workspace-uuid",
            &workspace_uuid,
            "--if-session-id",
            &session_id,
            "--if-session-revision",
            &disp_rev,
            "archive",
            "--idempotency-key",
            "archive-dir-1",
        ],
    );
    assert_eq!(archived["command"], "session.archive");

    // 5. `reset --all` preserves v4 config, writes no `.gitignore`, and creates a fresh UUID.
    let reset = podway_ok_json(
        &neutral_git.0,
        &[
            "--json",
            "--workspace",
            dir.str(),
            "--if-workspace-uuid",
            &workspace_uuid,
            "reset",
            "--all",
            "--yes",
            "--idempotency-key",
            "reset-dir-1",
        ],
    );
    let new_uuid = reset["workspace"]["uuid"].as_str().unwrap().to_owned();
    assert_ne!(new_uuid, workspace_uuid);
    assert!(!dir.path().join(".podway/.gitignore").exists());
    assert_eq!(
        fs::read_to_string(&user_file).unwrap(),
        "caller-owned initiative notes\n"
    );

    // 6. `workspace remove` deletes `.podway/` only, preserves outside files, and renders kind-aware text.
    let remove_human = podway_raw(
        &neutral_git.0,
        &[
            "--workspace",
            dir.str(),
            "workspace",
            "remove",
            "--force",
            "--yes",
            "--if-workspace-uuid",
            &new_uuid,
            "--idempotency-key",
            "rm-dir-1",
        ],
    );
    assert_eq!(
        remove_human.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&remove_human.stdout),
        String::from_utf8_lossy(&remove_human.stderr)
    );
    let remove_stdout = String::from_utf8(remove_human.stdout).unwrap();
    assert!(
        remove_stdout.contains("The directory workspace files outside .podway were preserved."),
        "{remove_stdout}"
    );
    assert!(
        !remove_stdout.contains("The Git worktree was preserved"),
        "{remove_stdout}"
    );
    assert!(!dir.path().join(".podway").exists());
    assert_eq!(
        fs::read_to_string(&user_file).unwrap(),
        "caller-owned initiative notes\n"
    );

    // 7. Retrying `workspace remove` with explicit `--workspace` on absent `.podway/` converges
    //    with `already_absent: true` and writes nothing.
    let retry_remove = podway_ok_json(
        &neutral_git.0,
        &[
            "--json",
            "--workspace",
            dir.str(),
            "workspace",
            "remove",
            "--force",
            "--yes",
            "--if-workspace-uuid",
            &new_uuid,
            "--idempotency-key",
            "rm-dir-1",
        ],
    );
    assert_eq!(retry_remove["result"]["already_absent"], true);
    assert_eq!(retry_remove["result"]["podway_directory_removed"], false);
    assert!(retry_remove["result"]["workspace_uuid"].is_null());
    assert!(!dir.path().join(".podway").exists());

    // 8. DIRWS-001 L-3: implicit non-Git cwd `workspace remove` fails with NOT_A_GIT_WORKTREE (exit 5),
    //    both non-interactive and in an interactive PTY (never prompting).
    let implicit_err = podway_err_json(
        dir.path(),
        &[
            "--json",
            "workspace",
            "remove",
            "--force",
            "--yes",
            "--if-workspace-uuid",
            &new_uuid,
            "--idempotency-key",
            "rm-implicit-non-git",
        ],
        5,
    );
    assert_eq!(implicit_err["code"], "NOT_A_GIT_WORKTREE");

    let implicit_pty = run_in_pty(
        dir.path(),
        &[
            "workspace",
            "remove",
            "--idempotency-key",
            "rm-implicit-pty",
        ],
        b"",
        false,
    );
    let implicit_pty_text = String::from_utf8(implicit_pty.stdout).unwrap();
    assert!(
        implicit_pty_text.contains("podway-test-pty-exit:5"),
        "{implicit_pty_text}"
    );
    assert!(
        implicit_pty_text.contains("NOT_A_GIT_WORKTREE"),
        "{implicit_pty_text}"
    );
    assert!(
        !implicit_pty_text.contains("Type that exact path"),
        "{implicit_pty_text}"
    );

    // 9. Interactive PTY `workspace remove` on a re-initialized standalone directory workspace
    //    requires exact canonical directory root confirmation and renders directory preservation text.
    let _ = podway_ok_json(
        &neutral_git.0,
        &[
            "--json",
            "init",
            "--workspace-kind",
            "directory",
            "--workspace",
            dir.str(),
            "--idempotency-key",
            "init-dir-pty",
        ],
    );
    let answer = format!("{}\n", dir.str());
    let pty_remove = run_in_pty(
        &neutral_git.0,
        &[
            "--workspace",
            dir.str(),
            "workspace",
            "remove",
            "--idempotency-key",
            "rm-dir-pty",
        ],
        answer.as_bytes(),
        true,
    );
    let pty_text = String::from_utf8(pty_remove.stdout).unwrap();
    assert!(pty_text.contains("podway-test-pty-exit:0"), "{pty_text}");
    assert!(
        pty_text.contains(&format!("Resolved directory workspace root: {}", dir.str())),
        "{pty_text}"
    );
    assert!(
        pty_text.contains("The directory workspace files outside .podway were preserved."),
        "{pty_text}"
    );
    assert!(!dir.path().join(".podway").exists());
    assert!(user_file.is_file());
    // Unrelated Git worktree cwd remained completely untouched throughout.
    assert!(!neutral_git.0.join(".podway").exists());

    // 9b. Retried interactive PTY `workspace remove` when `.podway/` is already absent renders
    //     accurate already-absent human text (`nothing was removed`, not `was removed`).
    let pty_absent = run_in_pty(
        &neutral_git.0,
        &[
            "--workspace",
            dir.str(),
            "workspace",
            "remove",
            "--idempotency-key",
            "rm-dir-pty-absent",
        ],
        answer.as_bytes(),
        true,
    );
    let pty_absent_text = String::from_utf8(pty_absent.stdout).unwrap();
    assert!(
        pty_absent_text.contains("podway-test-pty-exit:0"),
        "{pty_absent_text}"
    );
    assert!(
        pty_absent_text.contains(&format!(
            "Podway workspace state is already absent from {}; nothing was removed.",
            dir.str()
        )),
        "{pty_absent_text}"
    );
    assert!(
        pty_absent_text.contains("The directory workspace files outside .podway were preserved."),
        "{pty_absent_text}"
    );
    assert!(
        !pty_absent_text.contains("was removed from"),
        "{pty_absent_text}"
    );
    assert!(!dir.path().join(".podway").exists());

    // 9c. Interactive PTY `workspace remove` on a leftover empty `.podway` directory
    //     (`already_absent: true, podway_directory_removed: true`) reports removal of the
    //     leftover `.podway` directory rather than `"nothing was removed"` (R2-L1).
    fs::create_dir(dir.path().join(".podway")).unwrap();
    let pty_leftover = run_in_pty(
        &neutral_git.0,
        &[
            "--workspace",
            dir.str(),
            "workspace",
            "remove",
            "--idempotency-key",
            "rm-dir-pty-leftover",
        ],
        answer.as_bytes(),
        true,
    );
    let pty_leftover_text = String::from_utf8(pty_leftover.stdout).unwrap();
    assert!(
        pty_leftover_text.contains("podway-test-pty-exit:0"),
        "{pty_leftover_text}"
    );
    assert!(
        pty_leftover_text.contains(&format!(
            "No Podway runtime state was present in {}; the leftover .podway directory was removed.",
            dir.str()
        )),
        "{pty_leftover_text}"
    );
    assert!(
        pty_leftover_text.contains("The directory workspace files outside .podway were preserved."),
        "{pty_leftover_text}"
    );
    assert!(
        !pty_leftover_text.contains("nothing was removed"),
        "{pty_leftover_text}"
    );
    assert!(!dir.path().join(".podway").exists());

    // 10. Interactive PTY `workspace remove` from a Git worktree subdirectory resolves the
    //     canonical Git root via the shared resolver and prints Git preservation text.
    let git_sub_fixture = Fixture::new();
    git_sub_fixture.run(&["init", "--idempotency-key", "init-git-sub"]);
    let subdir = git_sub_fixture.0.join("nested/sub");
    fs::create_dir_all(&subdir).unwrap();
    let git_root_answer = format!("{}\n", git_sub_fixture.0.display());
    let git_pty = run_in_pty(
        &subdir,
        &["workspace", "remove", "--idempotency-key", "rm-git-sub"],
        git_root_answer.as_bytes(),
        true,
    );
    let git_pty_text = String::from_utf8(git_pty.stdout).unwrap();
    assert!(
        git_pty_text.contains("podway-test-pty-exit:0"),
        "{git_pty_text}"
    );
    assert!(
        git_pty_text.contains(&format!(
            "Resolved worktree root: {}",
            git_sub_fixture.0.display()
        )),
        "{git_pty_text}"
    );
    assert!(
        git_pty_text.contains("The Git worktree was preserved"),
        "{git_pty_text}"
    );
    assert!(!git_sub_fixture.0.join(".podway").exists());
    assert!(git_sub_fixture.0.join(".git").is_dir());
}

#[test]
fn dirws005_cli_symlink_leaf_refusal_and_df063_missing_paths_under_os_ancestor_symlink() {
    let real_dir = StandaloneDir::new("dirws005-sym-real");
    let link_parent = StandaloneDir::new("dirws005-sym-parent");
    let link = link_parent.path().join("dir-link");
    symlink(real_dir.path(), &link).unwrap();

    let link_plain = link.to_str().unwrap().to_owned();
    let link_slash = format!("{link_plain}/");
    let link_dot = format!("{link_plain}/.");

    // 1. Symlink leaf (`link`, `link/`, `link/.`) fails closed on `init --workspace-kind directory`.
    for raw in [&link_plain, &link_slash, &link_dot] {
        let err = podway_err_json(
            link_parent.path(),
            &[
                "--json",
                "init",
                "--workspace-kind",
                "directory",
                "--workspace",
                raw,
                "--idempotency-key",
                "init-symlink-leaf",
            ],
            5,
        );
        assert_eq!(err["code"], "WORKSPACE_PATH_UNSAFE", "{raw}: {err}");
        assert!(
            err["message"]
                .as_str()
                .unwrap_or_default()
                .contains("cannot use filesystem root / or a symlink target path"),
            "{raw}: {err}"
        );
    }
    assert!(!real_dir.path().join(".podway").exists());

    // Initialize the real directory, then verify symlink leaf (`link`, `link/`, `link/.`) is
    // refused on resolution, start, stdin mutation, reset --all, and workspace remove routes.
    let init_real = podway_ok_json(
        link_parent.path(),
        &[
            "--json",
            "init",
            "--workspace-kind",
            "directory",
            "--workspace",
            real_dir.str(),
            "--idempotency-key",
            "init-real-dir",
        ],
    );
    let real_uuid = init_real["workspace"]["uuid"]
        .as_str()
        .expect("real directory workspace uuid")
        .to_owned();
    let sample_record_stdin = serde_json::to_vec(&json!({
        "schema": "podway.scoped-item-record-many-input/v1",
        "context": {
            "workspace_uuid": real_uuid,
            "idempotency_key": "sym-record-stdin",
            "cursor": {
                "attempt": {
                    "session": "00000000-0000-4000-8000-000000000002",
                    "scope": {"kind": "base"},
                    "base_digest": "sha256:1111111111111111111111111111111111111111111111111111111111111111",
                    "node": "plan",
                    "attempt": "00000000-0000-4000-8000-000000000003"
                },
                "session_revision": 1,
                "goal_revision": null,
                "selected_group": null
            }
        },
        "operations": [
            {
                "item_id": "scope-summary",
                "expected_item_revision": 0,
                "record": {"type": "text", "value": "should never be recorded"}
            }
        ]
    }))
    .unwrap();
    for raw in [&link_plain, &link_slash, &link_dot] {
        for subcmd in [
            vec!["--json", "--workspace", raw.as_str(), "workspace", "show"],
            vec!["--json", "--workspace", raw.as_str(), "status"],
            vec![
                "--json",
                "--workspace",
                raw.as_str(),
                "integration",
                "show",
                "dolgorae",
            ],
            vec![
                "--json",
                "--workspace",
                raw.as_str(),
                "start",
                "--preset",
                "small-change-v3",
                "--task",
                "symlink start",
                "--idempotency-key",
                "sym-start",
            ],
            vec![
                "--json",
                "--workspace",
                raw.as_str(),
                "reset",
                "--all",
                "--yes",
                "--idempotency-key",
                "sym-reset",
            ],
            vec![
                "--json",
                "--workspace",
                raw.as_str(),
                "workspace",
                "remove",
                "--force",
                "--yes",
                "--if-workspace-uuid",
                real_uuid.as_str(),
                "--idempotency-key",
                "sym-rm",
            ],
        ] {
            let err = podway_err_json(link_parent.path(), &subcmd, 5);
            assert_eq!(err["code"], "WORKSPACE_PATH_UNSAFE", "{subcmd:?}: {err}");
            assert!(
                err["message"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("cannot use filesystem root / or a symlink target path"),
                "{subcmd:?}: {err}"
            );
        }
        let stdin_out = podway_raw_with_stdin(
            link_parent.path(),
            &["--json", "--workspace", raw.as_str(), "record", "--stdin"],
            &sample_record_stdin,
        );
        assert_eq!(stdin_out.status.code(), Some(5), "{raw}");
        let stdin_err: ErrorEnvelopeV2 =
            serde_json::from_slice(&stdin_out.stdout).expect("valid Error v2");
        assert_eq!(stdin_err.as_value()["code"], "WORKSPACE_PATH_UNSAFE");
        assert!(
            stdin_err.as_value()["message"]
                .as_str()
                .unwrap_or_default()
                .contains("cannot use filesystem root / or a symlink target path"),
            "{}",
            stdin_err.as_value()
        );
    }

    // 1b. Symlink loop (D-01 root/symlink target rule) and non-directory path component `file/x` (D-01 non-directory target rule) both fail
    //     closed with exit-5 WORKSPACE_PATH_UNSAFE (not exit-2 REQUEST_INVALID).
    let loop_a = link_parent.path().join("loop-a");
    let loop_b = link_parent.path().join("loop-b");
    symlink(&loop_b, &loop_a).unwrap();
    symlink(&loop_a, &loop_b).unwrap();
    for args in [
        vec![
            "--json",
            "--workspace",
            loop_a.to_str().unwrap(),
            "workspace",
            "show",
        ],
        vec![
            "--json",
            "init",
            "--workspace-kind",
            "directory",
            "--workspace",
            loop_a.to_str().unwrap(),
            "--idempotency-key",
            "init-loop",
        ],
    ] {
        let err = podway_err_json(link_parent.path(), &args, 5);
        assert_eq!(err["code"], "WORKSPACE_PATH_UNSAFE", "{args:?}: {err}");
        assert!(
            err["message"]
                .as_str()
                .unwrap_or_default()
                .contains("cannot use filesystem root / or a symlink target path"),
            "{args:?}: {err}"
        );
    }

    let regular_file = link_parent.path().join("not-a-dir");
    fs::write(&regular_file, "plain file\n").unwrap();
    let under_file = regular_file.join("child");
    for args in [
        vec![
            "--json",
            "--workspace",
            under_file.to_str().unwrap(),
            "workspace",
            "show",
        ],
        vec![
            "--json",
            "init",
            "--workspace-kind",
            "directory",
            "--workspace",
            under_file.to_str().unwrap(),
            "--idempotency-key",
            "init-under-file",
        ],
    ] {
        let err = podway_err_json(link_parent.path(), &args, 5);
        assert_eq!(err["code"], "WORKSPACE_PATH_UNSAFE", "{args:?}: {err}");
        assert!(
            err["message"]
                .as_str()
                .unwrap_or_default()
                .contains("Target directory does not exist or is not a directory"),
            "{args:?}: {err}"
        );
    }

    // Filesystem root `/` is also refused with D-01 root/symlink target guidance.
    let root_err = podway_err_json(
        link_parent.path(),
        &[
            "--json",
            "init",
            "--workspace-kind",
            "directory",
            "--workspace",
            "/",
            "--idempotency-key",
            "init-fs-root",
        ],
        5,
    );
    assert_eq!(root_err["code"], "WORKSPACE_PATH_UNSAFE");
    assert!(
        root_err["message"]
            .as_str()
            .unwrap_or_default()
            .contains("cannot use filesystem root / or a symlink target path"),
        "{root_err}"
    );

    // 1c. `init --workspace-kind directory --workspace <link>` rejects a symlink leaf BEFORE
    //     canonicalize even when resolving the symlink target would fail with EACCES (R2-L4).
    let locked_parent = StandaloneDir::new("dirws005-eacces-parent");
    let locked_target = locked_parent.path().join("target");
    fs::create_dir(&locked_target).unwrap();
    let eacces_link = link_parent.path().join("eacces-link");
    symlink(&locked_target, &eacces_link).unwrap();
    fs::set_permissions(locked_parent.path(), fs::Permissions::from_mode(0o000)).unwrap();
    let _restore_locked_parent = RestoreModeOnDrop {
        path: locked_parent.path().to_path_buf(),
        mode: 0o700,
    };
    let eacces_plain = eacces_link.to_str().unwrap().to_owned();
    let eacces_slash = format!("{eacces_plain}/");
    let eacces_dot = format!("{eacces_plain}/.");
    for raw in [&eacces_plain, &eacces_slash, &eacces_dot] {
        let err = podway_err_json(
            link_parent.path(),
            &[
                "--json",
                "init",
                "--workspace-kind",
                "directory",
                "--workspace",
                raw,
                "--idempotency-key",
                "init-eacces-symlink",
            ],
            5,
        );
        assert_eq!(err["code"], "WORKSPACE_PATH_UNSAFE", "{raw}: {err}");
        assert!(
            err["message"]
                .as_str()
                .unwrap_or_default()
                .contains("cannot use filesystem root / or a symlink target path"),
            "{raw}: {err}"
        );
    }

    // 2. Existing Git worktree symlink-alias behavior remains intact for ordinary commands,
    //    while `init --workspace-kind directory` still refuses a symlink pointing to a Git worktree.
    let git_fixture = Fixture::new();
    git_fixture.run(&["init", "--idempotency-key", "git-init"]);
    let git_link = link_parent.path().join("git-link");
    symlink(&git_fixture.0, &git_link).unwrap();
    let git_show = podway_ok_json(
        link_parent.path(),
        &[
            "--json",
            "--worktree",
            git_link.to_str().unwrap(),
            "workspace",
            "show",
        ],
    );
    assert_eq!(git_show["result"]["workspace_kind"], "git_worktree");

    let git_link_dir_init = podway_err_json(
        link_parent.path(),
        &[
            "--json",
            "init",
            "--workspace-kind",
            "directory",
            "--workspace",
            git_link.to_str().unwrap(),
            "--idempotency-key",
            "init-dir-on-git-link",
        ],
        5,
    );
    assert_eq!(git_link_dir_init["code"], "WORKSPACE_PATH_UNSAFE");

    // 2b. Damaged/unreadable `.git` accessed through a symlink alias preserves D-01 damaged/unreadable `.git`
    //     `WORKSPACE_STATE_UNREADABLE` (matching the direct path) instead of misclassifying
    //     as `WORKSPACE_PATH_UNSAFE`.
    let damaged_git = Fixture::new();
    let damaged_git_meta = damaged_git.0.join(".git");
    fs::set_permissions(&damaged_git_meta, fs::Permissions::from_mode(0o000)).unwrap();
    let _restore_damaged = RestoreModeOnDrop {
        path: damaged_git_meta,
        mode: 0o700,
    };
    let damaged_link = link_parent.path().join("damaged-git-link");
    symlink(&damaged_git.0, &damaged_link).unwrap();
    for target_path in [
        damaged_git.0.to_str().unwrap(),
        damaged_link.to_str().unwrap(),
    ] {
        let err = podway_err_json(
            link_parent.path(),
            &["--json", "--workspace", target_path, "workspace", "show"],
            5,
        );
        assert_eq!(
            err["code"], "WORKSPACE_STATE_UNREADABLE",
            "{target_path}: {err}"
        );
    }

    // 3. OS ancestor symlink canonicalization (`/tmp -> /private/tmp` on macOS) works for real
    //    directories, AND DF-063 missing leaf paths under `/tmp` emit missing-path guidance
    //    rather than symlink-target guidance!
    let tmp_base = PathBuf::from("/tmp");
    if tmp_base.exists() {
        let real_under_tmp = tmp_base.join(format!("podway-dirws005-tmp-{}", Uuid::new_v4()));
        fs::create_dir(&real_under_tmp).unwrap();
        let _cleanup_tmp = RemoveOnDrop(real_under_tmp.clone());
        let tmp_init = podway_ok_json(
            link_parent.path(),
            &[
                "--json",
                "init",
                "--workspace-kind",
                "directory",
                "--workspace",
                real_under_tmp.to_str().unwrap(),
                "--idempotency-key",
                "init-under-tmp",
            ],
        );
        assert_eq!(tmp_init["command"], "workspace.init");

        let missing_under_tmp = format!("/tmp/podway-dirws005-df063-typo-{}", Uuid::new_v4());
        let missing_init = podway_err_json(
            link_parent.path(),
            &[
                "--json",
                "init",
                "--workspace-kind",
                "directory",
                "--workspace",
                &missing_under_tmp,
                "--idempotency-key",
                "init-missing-under-tmp",
            ],
            5,
        );
        assert_eq!(missing_init["code"], "WORKSPACE_PATH_UNSAFE");
        let msg = missing_init["message"].as_str().unwrap_or_default();
        assert!(
            msg.contains("Target directory does not exist or is not a directory"),
            "{missing_init}"
        );
        assert!(!msg.contains("symlink target path"), "{missing_init}");

        for flag in ["--workspace", "--worktree"] {
            let missing_show = podway_err_json(
                link_parent.path(),
                &["--json", flag, &missing_under_tmp, "workspace", "show"],
                5,
            );
            assert_eq!(missing_show["code"], "WORKSPACE_STATE_UNREADABLE");
            let show_msg = missing_show["message"].as_str().unwrap_or_default();
            assert!(
                show_msg.contains("Target directory path does not exist or could not be accessed"),
                "{flag}: {missing_show}"
            );
            assert!(
                !show_msg.contains("symlink target path"),
                "{flag}: {missing_show}"
            );
        }
    }
}

#[test]
fn dirws005_cli_procedure_preview_refuses_non_directory_selectors_like_other_routes() {
    // The unfenced Procedure-file preview reads beneath its selector, so a regular-file or
    // missing selector must refuse exactly as the selector-resolving `status` route does.
    let parent = StandaloneDir::new("dirws005-preview-selector");
    let regular_file = parent.path().join("selector-file");
    fs::write(&regular_file, "plain file\n").unwrap();
    let missing = parent.path().join("selector-missing");
    let digest = format!("sha256:{}", "0".repeat(64));
    for (selector, code, details_schema) in [
        (&regular_file, "WORKSPACE_PATH_UNSAFE", None),
        (
            &missing,
            "WORKSPACE_STATE_UNREADABLE",
            Some("podway.workspace-recovery-details/v2"),
        ),
    ] {
        let selector_text = selector.to_str().unwrap();
        let absolute_procedure = selector.join("p.yaml");
        let absolute_procedure = absolute_procedure.to_str().unwrap();
        for flag in ["--workspace", "--worktree"] {
            let expected =
                podway_err_json(parent.path(), &["--json", flag, selector_text, "status"], 5);
            assert_eq!(expected["code"], code, "{flag}: {expected}");
            assert_eq!(
                expected["details"].get("schema").and_then(Value::as_str),
                details_schema,
                "{flag}: {expected}"
            );
            for procedure in [
                &["--procedure", "p.yaml"][..],
                &[
                    "--procedure",
                    "p.yaml",
                    "--expect-procedure-digest",
                    &digest,
                ][..],
                &[
                    "--procedure",
                    absolute_procedure,
                    "--expect-procedure-digest",
                    &digest,
                ][..],
            ] {
                let args = [
                    &["--json", flag, selector_text, "start"][..],
                    procedure,
                    &["--task", "Preview selector refusal", "--dry-run"][..],
                ]
                .concat();
                let refused = podway_err_json(parent.path(), &args, 5);
                assert_eq!(refused["command"], "session.start", "{args:?}: {refused}");
                for field in ["code", "message", "retryable", "exit_code", "details"] {
                    assert_eq!(
                        refused[field], expected[field],
                        "{args:?}: {field}: {refused}"
                    );
                }
            }
        }
    }
    assert_eq!(fs::read_to_string(&regular_file).unwrap(), "plain file\n");
    assert!(!missing.exists());
    assert!(!parent.path().join(".podway").exists());
}

#[test]
fn dirws005_cli_df062_human_workspace_id_conflict_hints_and_help_completions() {
    // 1. Same-root `.git` inside an existing standalone directory workspace: human mode MUST NOT
    //    advise `confirm an unfenced reset --all`, and must advise removing `.git` instead.
    let same_root = StandaloneDir::new("dirws005-df062-sameroot");
    let _ = podway_ok_json(
        same_root.path(),
        &[
            "--json",
            "init",
            "--workspace-kind",
            "directory",
            "--workspace",
            same_root.str(),
            "--idempotency-key",
            "init-same-root",
        ],
    );
    assert!(
        Command::new("git")
            .args(["init", "--quiet"])
            .arg(same_root.path())
            .status()
            .unwrap()
            .success()
    );
    let same_root_out = podway_raw(
        same_root.path(),
        &["--workspace", same_root.str(), "workspace", "show"],
    );
    assert_eq!(same_root_out.status.code(), Some(5));
    let same_root_stderr = String::from_utf8(same_root_out.stderr).unwrap();
    let same_root_hints: Vec<&str> = same_root_stderr
        .lines()
        .filter(|line| line.starts_with("hint: "))
        .collect();
    assert!(
        same_root_stderr.contains("WORKSPACE_ID_CONFLICT"),
        "{same_root_stderr}"
    );
    assert!(
        same_root_hints
            .iter()
            .any(|hint| hint.contains("Do not run reset --all")),
        "{same_root_stderr}"
    );
    assert!(
        !same_root_stderr.contains("confirm an unfenced reset --all"),
        "DF-062 regression: same-root kind conflict must not advise unfenced reset --all: {same_root_stderr}"
    );

    // 2. Ancestor `.git` above an existing standalone directory workspace: human mode advises
    //    removing the unintended ancestor `.git` and never advises `reset --all`.
    let ancestor_parent = StandaloneDir::new("dirws005-df062-ancestor");
    let nested_dir = ancestor_parent.path().join("initiative");
    fs::create_dir(&nested_dir).unwrap();
    let _ = podway_ok_json(
        ancestor_parent.path(),
        &[
            "--json",
            "init",
            "--workspace-kind",
            "directory",
            "--workspace",
            nested_dir.to_str().unwrap(),
            "--idempotency-key",
            "init-nested-dir",
        ],
    );
    assert!(
        Command::new("git")
            .args(["init", "--quiet"])
            .arg(ancestor_parent.path())
            .status()
            .unwrap()
            .success()
    );
    let ancestor_out = podway_raw(
        ancestor_parent.path(),
        &[
            "--workspace",
            nested_dir.to_str().unwrap(),
            "workspace",
            "show",
        ],
    );
    assert_eq!(ancestor_out.status.code(), Some(5));
    let ancestor_stderr = String::from_utf8(ancestor_out.stderr).unwrap();
    let ancestor_hints: Vec<&str> = ancestor_stderr
        .lines()
        .filter(|line| line.starts_with("hint: "))
        .collect();
    assert!(
        ancestor_stderr.contains("WORKSPACE_ID_CONFLICT"),
        "{ancestor_stderr}"
    );
    assert!(
        ancestor_hints
            .iter()
            .any(|hint| hint.contains("remove the unintended ancestor .git")),
        "{ancestor_stderr}"
    );
    assert!(
        !ancestor_stderr.contains("confirm an unfenced reset --all"),
        "DF-062 regression: ancestor kind conflict must not advise unfenced reset --all: {ancestor_stderr}"
    );

    // 3. Moved standalone directory workspace (`BindingMismatch`): human mode emits directory
    //    binding-mismatch guidance (move back or unfenced reset/remove, no move-rebind).
    let move_src = StandaloneDir::new("dirws005-df062-movesrc");
    let move_dst = StandaloneDir::new("dirws005-df062-movedst");
    let _ = podway_ok_json(
        move_src.path(),
        &[
            "--json",
            "init",
            "--workspace-kind",
            "directory",
            "--workspace",
            move_src.str(),
            "--idempotency-key",
            "init-move-src",
        ],
    );
    fs::rename(
        move_src.path().join(".podway"),
        move_dst.path().join(".podway"),
    )
    .unwrap();
    let moved_out = podway_raw(
        move_dst.path(),
        &["--workspace", move_dst.str(), "workspace", "show"],
    );
    assert_eq!(moved_out.status.code(), Some(5));
    let moved_stderr = String::from_utf8(moved_out.stderr).unwrap();
    let moved_hints: Vec<&str> = moved_stderr
        .lines()
        .filter(|line| line.starts_with("hint: "))
        .collect();
    assert!(
        moved_stderr.contains("WORKSPACE_ID_CONFLICT"),
        "{moved_stderr}"
    );
    assert!(
        moved_hints
            .iter()
            .any(|hint| hint.contains("Move-rebind is not supported for directory workspaces")),
        "DF-062 regression: moved directory hint line must carry directory guidance: {moved_stderr}"
    );
    assert!(
        !moved_hints
            .iter()
            .any(|hint| hint.contains("Use the original worktree")),
        "DF-062 regression: moved directory hint line must not fall back to Git worktree hint: {moved_stderr}"
    );

    // 3b. Non-Git root with `v4(directory)` config + `git_worktree` Store (`KindConflict`):
    //     human mode emits kind-conflict guidance and never advises `confirm an unfenced reset --all`.
    let kind_mismatch_git = Fixture::new();
    kind_mismatch_git.run(&["init", "--idempotency-key", "init-git-for-kind-conflict"]);
    fs::remove_dir_all(kind_mismatch_git.0.join(".git")).unwrap();
    fs::write(
        kind_mismatch_git.0.join(".podway/config.yaml"),
        "schema: podway.workspace/v4\nworkspace_kind: directory\nprocedure_paths:\n  - .podway/procedures\nui:\n  show_stage_in_prompt: false\n",
    )
    .unwrap();
    let kind_conflict_out = podway_raw(
        &kind_mismatch_git.0,
        &[
            "--workspace",
            kind_mismatch_git.0.to_str().unwrap(),
            "workspace",
            "show",
        ],
    );
    assert_eq!(kind_conflict_out.status.code(), Some(5));
    let kind_conflict_stderr = String::from_utf8(kind_conflict_out.stderr).unwrap();
    let kind_conflict_hints: Vec<&str> = kind_conflict_stderr
        .lines()
        .filter(|line| line.starts_with("hint: "))
        .collect();
    assert!(
        kind_conflict_stderr.contains("WORKSPACE_ID_CONFLICT"),
        "{kind_conflict_stderr}"
    );
    assert!(
        kind_conflict_hints
            .iter()
            .any(|hint| hint.contains("git_worktree Store")),
        "{kind_conflict_stderr}"
    );
    assert!(
        !kind_conflict_stderr.contains("confirm an unfenced reset --all"),
        "{kind_conflict_stderr}"
    );

    // 3c. Copied Git worktree (`BindingMismatch`): human mode retains existing Git hint.
    let git_src = Fixture::new();
    let git_dst = Fixture::new();
    git_src.run(&["init", "--idempotency-key", "init-git-src"]);
    fs::rename(git_src.0.join(".podway"), git_dst.0.join(".podway")).unwrap();
    let copied_git_out = podway_raw(
        &git_dst.0,
        &[
            "--worktree",
            git_dst.0.to_str().unwrap(),
            "workspace",
            "show",
        ],
    );
    assert_eq!(copied_git_out.status.code(), Some(5));
    let copied_git_stderr = String::from_utf8(copied_git_out.stderr).unwrap();
    assert!(
        copied_git_stderr.contains("WORKSPACE_ID_CONFLICT"),
        "{copied_git_stderr}"
    );
    assert!(
        copied_git_stderr.contains("Use the original worktree")
            && copied_git_stderr.contains("confirm an unfenced reset --all"),
        "{copied_git_stderr}"
    );

    // 4. Help topics & shell completions expose `--workspace`, `--workspace-kind`, and cross-cwd guidance.
    let help_init = podway_ok_json(move_dst.path(), &["--json", "help", "init"]);
    let init_text = help_init["result"]["text"].as_str().unwrap();
    assert!(init_text.contains("--workspace-kind"), "{init_text}");
    assert!(init_text.contains("--workspace <PATH>"), "{init_text}");

    let help_automation = podway_ok_json(move_dst.path(), &["--json", "help", "automation"]);
    let auto_text = help_automation["result"]["text"].as_str().unwrap();
    assert!(
        auto_text.contains("--workspace <path>")
            && auto_text.contains("accept workspace-UUID fences")
            && auto_text.contains("workspace repair"),
        "{auto_text}"
    );

    let repair_uuid_err = podway_err_json(
        move_dst.path(),
        &[
            "--json",
            "--workspace",
            move_dst.str(),
            "--if-workspace-uuid",
            "00000000-0000-4000-8000-000000000001",
            "workspace",
            "repair",
        ],
        2,
    );
    assert_eq!(repair_uuid_err["code"], "REQUEST_INVALID");

    let help_integration = podway_ok_json(move_dst.path(), &["--json", "help", "integration.show"]);
    let integration_text = help_integration["result"]["text"].as_str().unwrap();
    assert!(
        integration_text.contains("even without .podway/config.yaml")
            && integration_text.contains("podway.workspace/v4"),
        "{integration_text}"
    );

    for shell in ["bash", "zsh", "fish"] {
        let comp = podway_ok_json(move_dst.path(), &["--json", "completions", shell]);
        let script = comp["result"]["script"].as_str().unwrap();
        assert!(script.contains("workspace-kind"), "{shell}");
        assert!(script.contains("git_worktree directory"), "{shell}");
        assert!(script.contains("workspace"), "{shell}");
    }
}

#[test]
fn dirws005_cli_interactive_remove_refuses_target_change_after_confirmation() {
    // Case A: Running interactive `workspace remove` from `G/sub` displays `G` in the
    // prompt. If `G/sub` becomes its own initialized Git repo+workspace while the prompt is
    // waiting, confirming `G` MUST fail closed with WORKSPACE_ID_CONFLICT (exit 5) without
    // deleting either `G/.podway` or `G/sub/.podway`.
    let git_parent = Fixture::new();
    git_parent.run(&["init", "--idempotency-key", "init-m1-parent"]);
    let sub = git_parent.0.join("sub");
    fs::create_dir(&sub).unwrap();
    let answer_a = format!("{}\n", git_parent.0.display());
    let pty_a = run_in_pty_with_on_prompt_git_init(
        &sub,
        &["workspace", "remove", "--idempotency-key", "rm-m1-case-a"],
        answer_a.as_bytes(),
        true,
        Some((&sub, "init-m1-sub")),
    );
    let text_a = String::from_utf8(pty_a.stdout).unwrap();
    assert!(
        text_a.contains(&format!(
            "Resolved worktree root: {}",
            git_parent.0.display()
        )),
        "{text_a}"
    );
    assert!(text_a.contains("podway-test-pty-exit:5"), "{text_a}");
    assert!(text_a.contains("WORKSPACE_ID_CONFLICT"), "{text_a}");
    assert!(
        text_a.contains("changed after interactive removal confirmation"),
        "{text_a}"
    );
    assert!(
        !text_a.contains("confirm an unfenced reset --all"),
        "{text_a}"
    );
    assert!(
        git_parent.0.join(".podway").is_dir(),
        "parent .podway must remain intact"
    );
    assert!(
        sub.join(".podway").is_dir(),
        "nested .podway must NOT be deleted after confirming parent G"
    );

    // Case B: Running interactive `workspace remove --workspace A/d` on a non-Git directory
    // with no `.podway` displays `A/d` in the prompt. If parent `A` becomes an initialized
    // Git workspace while the prompt is waiting, confirming `A/d` MUST fail closed with
    // WORKSPACE_ID_CONFLICT (exit 5) without deleting `A/.podway`.
    let neutral_cwd = StandaloneDir::new("dirws005-m1-neutral");
    let parent_a = StandaloneDir::new("dirws005-m1-parent-a");
    let child_d = parent_a.path().join("d");
    fs::create_dir(&child_d).unwrap();
    let answer_b = format!("{}\n", child_d.display());
    let pty_b = run_in_pty_with_on_prompt_git_init(
        neutral_cwd.path(),
        &[
            "--workspace",
            child_d.to_str().unwrap(),
            "workspace",
            "remove",
            "--idempotency-key",
            "rm-m1-case-b",
        ],
        answer_b.as_bytes(),
        true,
        Some((parent_a.path(), "init-m1-parent-a")),
    );
    let text_b = String::from_utf8(pty_b.stdout).unwrap();
    assert!(
        text_b.contains(&format!(
            "Resolved directory workspace root: {}",
            child_d.display()
        )),
        "{text_b}"
    );
    assert!(text_b.contains("podway-test-pty-exit:5"), "{text_b}");
    assert!(text_b.contains("WORKSPACE_ID_CONFLICT"), "{text_b}");
    assert!(
        text_b.contains("changed after interactive removal confirmation"),
        "{text_b}"
    );
    assert!(
        !text_b.contains("confirm an unfenced reset --all"),
        "{text_b}"
    );
    assert!(
        parent_a.path().join(".podway").is_dir(),
        "ancestor Git workspace .podway must NOT be deleted after confirming A/d"
    );
}
