//! DIRWS-006 isolated cross-project initiative qualification suite:
//! 1. Neutral-directory capability handshake (`version --json --identity` + `--read-schemas`),
//!    verifying the official DIRWS capability pin (`contract_manifest_digest`) and unchanged
//!    `read-profile-v1.json` invariants (36 active reads / 15 remote-eligible / `["none", "worktree"]`
//!    targets / 108 error actions).
//! 2. Isolated standalone non-Git directory initiative workspace (`init --workspace-kind directory
//!    --workspace <INITIATIVE_DIR>`) with `podway.workspace/v4` (`workspace_kind: directory`), no
//!    `.podway/.gitignore`, and caller-owned files outside `.podway/`.
//! 3. Materialized custom `podway.procedure/v3` (`<INITIATIVE_DIR>/.podway/procedures/initiative.yaml`)
//!    and `podway.execution-group/v1` (`<INITIATIVE_DIR>/.podway/procedures/initiative-group.yaml`),
//!    starting and beginning the parent initiative session (`<root-uuid>`) with goal tracking.
//! 4. Two isolated child Git repositories/worktrees (`git init`, commits, `podway init`), each
//!    starting a child session with `--context-ref aq:podway:session:<root-uuid>` (child->parent
//!    XREFS direction under ADR-0046) and verified via `context show --json`.
//! 5. Cross-cwd execution (`current_dir = child_git_worktree`) running `status`, `context show`,
//!    `goal define`, `observe`, `record --stdin` (child workspace/session UUIDs, external
//!    `reference`-form artifact, and structured `check_result`), `group activate --stdin`, `complete`,
//!    `goal assess-criteria --stdin`, `decide`, closeout `complete`, `disposition handed-off`,
//!    `archive`, `archive list` (v2 & paged v3), `archive show`, and archived `history item` readback
//!    against `--workspace <INITIATIVE_DIR>`, proving the entire child Git worktree roots (including
//!    `README.md`, `.git/`, and `.podway/`) and their Stores remain untouched.
//! 6. `reset --all` -> interactive PTY `workspace remove` -> idempotent `workspace remove` retry
//!    (`already_absent: true`, `podway_directory_removed: false`, `workspace_uuid: null`), with
//!    caller-owned files outside `.podway/` preserved and RAII cleanup guards throughout.

use std::{
    collections::BTreeSet,
    env, fs,
    io::Write as _,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

use podway_protocol::{OutputEnvelopeV4, validate_command_result_v2};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use super::cli_fixture::{
    Fixture, GuardedChild, assert_packaged_fixture, bounded_output, podway_binary,
};

const CONTRACT_MANIFEST_JSON: &str = include_str!("../../../contracts/contract-manifest-v2.json");

const CROSS_PROJECT_CHECK_OP_ID: &str = "cross-project-verification";
const CROSS_PROJECT_CHECK_OP_DIGEST: &str =
    "sha256:2222222222222222222222222222222222222222222222222222222222222222";

const INITIATIVE_PROCEDURE_YAML: &str = concat!(
    "schema: podway.procedure/v3\n",
    "id: dirws006-cross-project-initiative\n",
    "version: \"1\"\n",
    "name: Cross-Project Initiative v3\n",
    "purpose: Coordinate two independent child Git worktrees from a standalone directory workspace.\n",
    "goal_tracking: true\n",
    "node_definitions:\n",
    "  plan-initiative:\n",
    "    type: action\n",
    "    title: Plan the cross-project initiative\n",
    "    intent: Record participating child workspace UUIDs before activating execution.\n",
    "    items:\n",
    "      - id: child-workspaces\n",
    "        type: text\n",
    "        prompt: Record participating child Git workspace UUIDs.\n",
    "        required: true\n",
    "        min_length: 1\n",
    "        max_length: 4000\n",
    "        multiline: true\n",
    "  assess-initiative-goal:\n",
    "    type: decision\n",
    "    title: Assess the initiative goal\n",
    "    objective: Verify child session coordination, external reference artifact, and check result.\n",
    "    prompt: What is the outcome of the initiative goal?\n",
    "    items:\n",
    "      - id: assessment-note\n",
    "        type: text\n",
    "        prompt: Optional assessment note.\n",
    "        required: false\n",
    "        min_length: 0\n",
    "        max_length: 2000\n",
    "        multiline: true\n",
    "    options:\n",
    "      - id: achieved\n",
    "        label: Goal achieved\n",
    "      - id: not-achieved\n",
    "        label: Goal not achieved\n",
    "      - id: superseded\n",
    "        label: Goal superseded\n",
    "    reason:\n",
    "      required: true\n",
    "      prompt: Summarize the evidence supporting the goal outcome.\n",
    "    assessment:\n",
    "      target: session_goal\n",
    "      outcomes:\n",
    "        achieved: achieved\n",
    "        not-achieved: not_achieved\n",
    "        superseded: superseded\n",
    "  closeout-initiative:\n",
    "    type: action\n",
    "    title: Close out the initiative\n",
    "    intent: Record final initiative closeout notes.\n",
    "    items:\n",
    "      - id: closeout-note\n",
    "        type: text\n",
    "        prompt: Record final cross-project initiative closeout.\n",
    "        required: true\n",
    "        min_length: 1\n",
    "        max_length: 2000\n",
    "        multiline: true\n",
    "graph:\n",
    "  entry: plan\n",
    "  nodes:\n",
    "    - id: plan\n",
    "      use: plan-initiative\n",
    "      next: assess-goal\n",
    "    - id: assess-goal\n",
    "      use: assess-initiative-goal\n",
    "      evidence_from:\n",
    "        - scope: local\n",
    "          node: plan\n",
    "          required: true\n",
    "          items:\n",
    "            - child-workspaces\n",
    "        - scope: execution_result\n",
    "          required: true\n",
    "          items:\n",
    "            - child-sessions\n",
    "            - external-handoff\n",
    "            - verification-result\n",
    "      routes:\n",
    "        achieved:\n",
    "          to: closeout\n",
    "          effect: advance\n",
    "        not-achieved:\n",
    "          to: closeout\n",
    "          effect: advance\n",
    "        superseded:\n",
    "          to: closeout\n",
    "          effect: advance\n",
    "    - id: closeout\n",
    "      use: closeout-initiative\n",
    "      evidence_from:\n",
    "        - scope: local\n",
    "          node: assess-goal\n",
    "          required: true\n",
    "      terminal: true\n",
    "execution_group:\n",
    "  anchor: plan\n",
    "  success_return: assess-goal\n",
    "  plan_inputs:\n",
    "    - child-workspaces\n",
    "  result_items:\n",
    "    - id: child-sessions\n",
    "      type: text\n",
    "      prompt: Record child Git worktree session UUIDs.\n",
    "      required: true\n",
    "      min_length: 1\n",
    "      max_length: 4000\n",
    "      multiline: true\n",
    "    - id: external-handoff\n",
    "      type: artifact\n",
    "      prompt: Record external reference artifact summarizing cross-project deliverables.\n",
    "      required: true\n",
    "    - id: verification-result\n",
    "      type: check_result\n",
    "      prompt: Record the structured cross-project verification check_result.\n",
    "      required: true\n",
    "      operation_id: cross-project-verification\n",
    "      operation_digest: sha256:2222222222222222222222222222222222222222222222222222222222222222\n",
    "      accepted_outcomes:\n",
    "        - pass\n",
    "        - fail\n",
    "        - inconclusive\n",
    "  replan_decisions: []\n",
);

const INITIATIVE_GROUP_YAML: &str = concat!(
    "schema: podway.execution-group/v1\n",
    "id: dirws006-cross-project-group\n",
    "version: \"1\"\n",
    "name: Cross-Project Execution Group\n",
    "purpose: Collect child session UUIDs, external reference artifact, and verification check_result.\n",
    "node_definitions:\n",
    "  coordinate-children:\n",
    "    type: action\n",
    "    title: Coordinate child repositories\n",
    "    intent: Record child session IDs, external handoff reference artifact, and verification check_result.\n",
    "    items:\n",
    "      - id: child-sessions\n",
    "        type: text\n",
    "        prompt: Record child Git worktree session UUIDs.\n",
    "        required: true\n",
    "        min_length: 1\n",
    "        max_length: 4000\n",
    "        multiline: true\n",
    "      - id: external-handoff\n",
    "        type: artifact\n",
    "        prompt: Record external reference artifact summarizing cross-project deliverables.\n",
    "        required: true\n",
    "      - id: verification-result\n",
    "        type: check_result\n",
    "        prompt: Record the structured cross-project verification check_result.\n",
    "        required: true\n",
    "        operation_id: cross-project-verification\n",
    "        operation_digest: sha256:2222222222222222222222222222222222222222222222222222222222222222\n",
    "        accepted_outcomes:\n",
    "          - pass\n",
    "          - fail\n",
    "          - inconclusive\n",
    "graph:\n",
    "  entry: coordinate\n",
    "  nodes:\n",
    "    - id: coordinate\n",
    "      use: coordinate-children\n",
    "      evidence_from:\n",
    "        - scope: plan\n",
    "          required: true\n",
    "          items:\n",
    "            - child-workspaces\n",
    "      terminal: true\n",
    "plan_inputs:\n",
    "  - id: child-workspaces\n",
    "    type: text\n",
    "    prompt: Record participating child Git workspace UUIDs.\n",
    "    required: true\n",
    "    min_length: 1\n",
    "    max_length: 4000\n",
    "    multiline: true\n",
);

struct StandaloneDir(PathBuf);

impl StandaloneDir {
    fn new(prefix: &str) -> Self {
        let base = fs::canonicalize(env::temp_dir()).expect("canonical temp dir");
        let path = base.join(format!("podway-{prefix}-{}", Uuid::new_v4()));
        fs::create_dir_all(&path).expect("create standalone directory");
        assert_packaged_fixture(&path);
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

fn clear_git_env(command: &mut Command) {
    for (key, _) in env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            command.env_remove(&key);
        }
    }
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
}

fn run_git_isolated(dir: &Path, args: &[&str]) {
    let mut command = Command::new("git");
    clear_git_env(&mut command);
    command
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Podway Qualification")
        .env("GIT_AUTHOR_EMAIL", "qual@podway.invalid")
        .env("GIT_COMMITTER_NAME", "Podway Qualification")
        .env("GIT_COMMITTER_EMAIL", "qual@podway.invalid")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = command.spawn().expect("spawn git");
    let out = bounded_output(GuardedChild::new(child), args);
    assert!(
        out.status.success(),
        "isolated git {args:?} failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn new_committed_git_worktree(prefix: &str, readme_body: &str) -> Fixture {
    let base = fs::canonicalize(env::temp_dir()).expect("canonical temp dir");
    let root = base.join(format!("podway-{prefix}-{}", Uuid::new_v4()));
    fs::create_dir_all(&root).expect("create child git worktree");
    assert_packaged_fixture(&root);
    let fixture = Fixture(root);
    run_git_isolated(&fixture.0, &["init", "--quiet"]);
    fs::write(fixture.0.join("README.md"), readme_body).expect("write child README");
    run_git_isolated(&fixture.0, &["add", "README.md"]);
    run_git_isolated(&fixture.0, &["commit", "--quiet", "-m", "Initial commit"]);
    fixture
}

fn run_podway(cwd: &Path, args: &[&str], stdin_bytes: Option<&[u8]>) -> Output {
    assert_packaged_fixture(cwd);
    let mut command = Command::new(podway_binary());
    clear_git_env(&mut command);
    command
        .args(args)
        .current_dir(cwd)
        .env_remove("HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("AQUARIUM_CONTEXT")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin_bytes.is_some() {
        command.stdin(Stdio::piped());
    } else {
        command.stdin(Stdio::null());
    }
    let mut child = command.spawn().expect("spawn podway CLI");
    if let Some(bytes) = stdin_bytes
        && let Err(error) = child.stdin.take().expect("stdin pipe").write_all(bytes)
        && error.kind() != std::io::ErrorKind::BrokenPipe
    {
        panic!("write stdin: {error}");
    }
    bounded_output(GuardedChild::new(child), args)
}

fn podway_ok_json(cwd: &Path, args: &[&str], stdin_bytes: Option<&[u8]>) -> Value {
    let output = run_podway(cwd, args, stdin_bytes);
    assert_eq!(
        output.status.code(),
        Some(0),
        "expected exit 0 for {args:?} (cwd={}):\nstdout={}\nstderr={}",
        cwd.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(
        output.stderr.is_empty(),
        "unexpected stderr for {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).expect("JSON stdout");
    OutputEnvelopeV4::from_value(value.clone()).expect("valid Output v4 envelope");
    value
}

fn read_store_counters(db_path: &Path) -> (i64, i64) {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let seq: i64 = conn
        .query_row(
            "SELECT next_workspace_sequence FROM workspace_state WHERE singleton = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let journal: i64 = conn
        .query_row("SELECT COUNT(*) FROM operational_journal", [], |row| {
            row.get(0)
        })
        .unwrap();
    (seq, journal)
}

fn checkpoint_and_read_counters(db_path: &Path) -> (i64, i64) {
    let conn = Connection::open(db_path).unwrap();
    let seq: i64 = conn
        .query_row(
            "SELECT next_workspace_sequence FROM workspace_state WHERE singleton = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let journal: i64 = conn
        .query_row("SELECT COUNT(*) FROM operational_journal", [], |row| {
            row.get(0)
        })
        .unwrap();
    let checkpoint: (i64, i64, i64) = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap();
    assert_eq!(checkpoint, (0, 0, 0));
    (seq, journal)
}

fn stdin_template(observed: &Value, command: &str, key: &str) -> Value {
    let entry = observed["result"]["mutation_templates"]
        .as_array()
        .expect("generation-2 mutation_templates")
        .iter()
        .find(|entry| entry["command"] == command)
        .unwrap_or_else(|| panic!("missing template {command} in {observed}"));
    let mut template: Value =
        serde_json::from_str(entry["stdin_template"].as_str().unwrap()).unwrap();
    template["context"]["idempotency_key"] = json!(key);
    template
}

#[derive(Debug, Eq, PartialEq)]
enum TreeEntryKind {
    Directory,
    File(Vec<u8>),
    Symlink(PathBuf),
}

#[derive(Debug, Eq, PartialEq)]
struct TreeSnapshotEntry {
    rel_path: PathBuf,
    kind: TreeEntryKind,
    identity: (u64, u64),
    timestamps: [i64; 4],
}

fn capture_tree_snapshot(root: &Path) -> Vec<TreeSnapshotEntry> {
    let mut entries = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        let metadata = fs::symlink_metadata(&path).expect("stat tree entry");
        let file_type = metadata.file_type();
        let kind = if file_type.is_symlink() {
            TreeEntryKind::Symlink(fs::read_link(&path).expect("read symlink target"))
        } else if file_type.is_dir() {
            for child in fs::read_dir(&path).expect("read dir") {
                stack.push(child.expect("dir entry").path());
            }
            TreeEntryKind::Directory
        } else if file_type.is_file() {
            TreeEntryKind::File(fs::read(&path).expect("read file bytes"))
        } else {
            panic!(
                "unexpected special file in tree snapshot: {}",
                path.display()
            );
        };
        entries.push(TreeSnapshotEntry {
            rel_path: path.strip_prefix(root).unwrap().to_path_buf(),
            kind,
            identity: (metadata.dev(), metadata.ino()),
            timestamps: [
                metadata.mtime(),
                metadata.mtime_nsec(),
                metadata.ctime(),
                metadata.ctime_nsec(),
            ],
        });
    }
    entries.sort_by(|left, right| left.rel_path.cmp(&right.rel_path));
    entries
}

fn assert_tree_snapshot(root: &Path, expected: &[TreeSnapshotEntry]) {
    let actual = capture_tree_snapshot(root);
    assert_eq!(
        actual
            .iter()
            .map(|entry| &entry.rel_path)
            .collect::<Vec<_>>(),
        expected
            .iter()
            .map(|entry| &entry.rel_path)
            .collect::<Vec<_>>(),
        "directory entry set changed under {}",
        root.display()
    );
    for (actual, expected) in actual.iter().zip(expected) {
        assert_eq!(
            actual.kind,
            expected.kind,
            "content/type changed at {}",
            actual.rel_path.display()
        );
        assert_eq!(
            actual.identity,
            expected.identity,
            "inode/device changed at {}",
            actual.rel_path.display()
        );
        assert_eq!(
            actual.timestamps,
            expected.timestamps,
            "timestamps changed at {}",
            actual.rel_path.display()
        );
    }
}

fn run_in_pty(cwd: &Path, args: &[&str], input: &[u8]) -> Output {
    assert_packaged_fixture(cwd);
    let script = r#"import os, pty, select, subprocess, sys, time
cwd = sys.argv[1]
cmd = sys.argv[2:]
payload = sys.stdin.buffer.read()
master, slave = pty.openpty()
proc = subprocess.Popen(cmd, cwd=cwd, stdin=slave, stdout=slave, stderr=slave, close_fds=True)
os.close(slave)
buf = bytearray()
sent = False
timed_out = False
rc = -1
try:
    deadline = time.monotonic() + 5.0
    eof = False
    while time.monotonic() < deadline:
        r, _, _ = select.select([master], [], [], 0.05)
        if master in r:
            try:
                chunk = os.read(master, 4096)
            except OSError:
                chunk = b""
            if not chunk:
                eof = True
                break
            buf.extend(chunk)
            if not sent and b"Type that exact path to remove all .podway content: " in buf:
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
    if eof and proc.poll() is None:
        try:
            rc = proc.wait(timeout=2.0)
        except subprocess.TimeoutExpired:
            timed_out = True
            proc.kill()
            rc = proc.wait(timeout=2.0)
    elif proc.poll() is None:
        timed_out = True
        proc.kill()
        rc = proc.wait(timeout=2.0)
    else:
        rc = proc.wait(timeout=2.0)
finally:
    if proc.poll() is None:
        try:
            proc.kill()
            proc.wait(timeout=2.0)
        except Exception:
            pass
    try:
        os.close(master)
    except OSError:
        pass
sys.stdout.buffer.write(buf)
if timed_out:
    sys.stdout.buffer.write(b"\npodway-test-pty-timeout\n")
sys.stdout.buffer.write(f"\npodway-test-pty-exit:{rc}\n".encode())
"#;
    let mut command = Command::new("python3");
    clear_git_env(&mut command);
    command
        .arg("-c")
        .arg(script)
        .arg(cwd)
        .arg(podway_binary())
        .args(args)
        .env_remove("HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("AQUARIUM_CONTEXT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("spawn pty helper");
    child
        .stdin
        .take()
        .expect("pty stdin")
        .write_all(input)
        .expect("write pty input");
    bounded_output(GuardedChild::new(child), args)
}

#[test]
fn dirws006_isolated_cross_project_initiative_qualification() {
    // 1. Neutral-directory capability handshake (`AUT-DIRWS-005`) and unchanged read-profile check.
    let neutral = StandaloneDir::new("dirws006-neutral");
    let identity_env = podway_ok_json(neutral.path(), &["version", "--json", "--identity"], None);
    let profile_env = podway_ok_json(
        neutral.path(),
        &["version", "--json", "--read-schemas"],
        None,
    );
    let manifest: Value = serde_json::from_str(CONTRACT_MANIFEST_JSON).unwrap();
    assert_eq!(identity_env["result"]["schema"], "podway.version-result/v2");
    assert_eq!(
        identity_env["result"]["contract_manifest_digest"],
        manifest["digest"]
    );
    assert_eq!(
        profile_env["result"]["schema"],
        "podway.read-profile-result/v1"
    );
    assert_eq!(
        profile_env["result"]["contract_manifest_digest"],
        manifest["digest"]
    );
    let reads = profile_env["result"]["read_schemas"].as_array().unwrap();
    assert_eq!(reads.len(), 36, "read-profile must keep 36 active reads");
    assert_eq!(
        reads.iter().filter(|row| row["remote"] == true).count(),
        15,
        "read-profile must keep 15 remote-eligible reads"
    );
    let targets: BTreeSet<&str> = reads
        .iter()
        .map(|row| row["target"].as_str().unwrap())
        .collect();
    assert_eq!(
        targets,
        BTreeSet::from(["none", "worktree"]),
        "read-profile target enum must remain [\"none\", \"worktree\"]"
    );
    assert_eq!(
        profile_env["result"]["errors"].as_array().unwrap().len(),
        108,
        "read-profile must keep 108 error actions"
    );
    drop(neutral);

    // 2. Initialize isolated standalone non-Git directory initiative workspace.
    let initiative = StandaloneDir::new("dirws006-initiative");
    let notes_path = initiative.path().join("initiative-notes.md");
    let notes_body = "# DIRWS-006 Cross-Project Initiative\nCaller-owned files outside .podway.\n";
    fs::write(&notes_path, notes_body).unwrap();

    let init_parent = podway_ok_json(
        initiative.path(),
        &[
            "--json",
            "init",
            "--workspace-kind",
            "directory",
            "--workspace",
            initiative.str(),
            "--idempotency-key",
            "dirws006-init-parent",
        ],
        None,
    );
    assert_eq!(init_parent["command"], "workspace.init");
    let parent_ws_uuid = init_parent["workspace"]["uuid"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        !initiative.path().join(".podway/.gitignore").exists(),
        "directory init must not create .podway/.gitignore"
    );
    let config_text = fs::read_to_string(initiative.path().join(".podway/config.yaml")).unwrap();
    assert!(config_text.contains("schema: podway.workspace/v4"));
    assert!(config_text.contains("workspace_kind: directory"));

    let show_parent = podway_ok_json(
        initiative.path(),
        &[
            "--json",
            "--workspace",
            initiative.str(),
            "workspace",
            "show",
        ],
        None,
    );
    assert_eq!(show_parent["result"]["workspace_kind"], "directory");
    assert_eq!(show_parent["result"]["root_rebind_required"], false);
    assert!(show_parent["result"]["directory_root_fingerprint"].is_string());
    assert!(
        show_parent["result"]
            .get("git_common_fingerprint")
            .is_none()
    );
    assert!(
        show_parent["result"]
            .get("git_worktree_fingerprint")
            .is_none()
    );

    // 3. Materialize custom Procedure v3 + Execution Group v1 inside `<INITIATIVE_DIR>/.podway/procedures/`.
    let proc_rel = ".podway/procedures/initiative.yaml";
    let group_rel = ".podway/procedures/initiative-group.yaml";
    fs::write(initiative.path().join(proc_rel), INITIATIVE_PROCEDURE_YAML).unwrap();
    fs::write(initiative.path().join(group_rel), INITIATIVE_GROUP_YAML).unwrap();

    let proc_preview = podway_ok_json(
        initiative.path(),
        &["--json", "procedure", "preview", proc_rel],
        None,
    );
    let proc_digest = proc_preview["result"]["digest"]
        .as_str()
        .unwrap()
        .to_owned();
    let group_preview = podway_ok_json(
        initiative.path(),
        &["--json", "procedure", "preview", group_rel],
        None,
    );
    let group_digest = group_preview["result"]["digest"].clone();

    let start_parent = podway_ok_json(
        initiative.path(),
        &[
            "--json",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "start",
            "--procedure",
            proc_rel,
            "--expect-procedure-digest",
            &proc_digest,
            "--task",
            "Coordinate two child Git worktrees across projects",
            "--idempotency-key",
            "dirws006-start-parent",
        ],
        None,
    );
    let root_session_id = start_parent["session"]["id"].as_str().unwrap().to_owned();
    let parent_session_ref = format!("aq:podway:session:{root_session_id}");

    podway_ok_json(
        initiative.path(),
        &[
            "--json",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "--if-session-id",
            &root_session_id,
            "--if-session-revision",
            "0",
            "begin",
            "--idempotency-key",
            "dirws006-begin-parent",
        ],
        None,
    );

    // 4. Create two isolated child Git repositories/worktrees (`git init`, commits, `podway init`),
    //    start a child session in each with `--context-ref aq:podway:session:<root-uuid>` (child->parent
    //    XREFS direction under ADR-0046), and verify `context show --json` on both children.
    let child_a = new_committed_git_worktree("dirws006-child-a", "# Child Repository A\n");
    let child_b = new_committed_git_worktree("dirws006-child-b", "# Child Repository B\n");

    let child_a_init = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "init",
            "--idempotency-key",
            "dirws006-init-child-a",
        ],
        None,
    );
    let child_a_ws_uuid = child_a_init["workspace"]["uuid"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(child_a.0.join(".podway/.gitignore").is_file());

    let child_b_init = podway_ok_json(
        &child_b.0,
        &[
            "--json",
            "init",
            "--idempotency-key",
            "dirws006-init-child-b",
        ],
        None,
    );
    let child_b_ws_uuid = child_b_init["workspace"]["uuid"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(child_b.0.join(".podway/.gitignore").is_file());

    let child_a_start = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Child repo A deliverable",
            "--context-ref",
            &parent_session_ref,
            "--idempotency-key",
            "dirws006-start-child-a",
        ],
        None,
    );
    let child_a_session_id = child_a_start["session"]["id"].as_str().unwrap().to_owned();

    let child_b_start = podway_ok_json(
        &child_b.0,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Child repo B deliverable",
            "--context-ref",
            &parent_session_ref,
            "--idempotency-key",
            "dirws006-start-child-b",
        ],
        None,
    );
    let child_b_session_id = child_b_start["session"]["id"].as_str().unwrap().to_owned();

    for (label, child_dir, child_ws, child_sess) in [
        ("child_a", &child_a.0, &child_a_ws_uuid, &child_a_session_id),
        ("child_b", &child_b.0, &child_b_ws_uuid, &child_b_session_id),
    ] {
        let ctx = podway_ok_json(
            child_dir,
            &["--json", "--if-workspace-uuid", child_ws, "context", "show"],
            None,
        );
        validate_command_result_v2("session.context", &ctx["result"])
            .unwrap_or_else(|e| panic!("{label} invalid context result: {e}"));
        assert_eq!(ctx["result"]["session"], child_sess.as_str());
        assert_eq!(
            ctx["result"]["session_ref"],
            format!("aq:podway:session:{child_sess}")
        );
        assert_eq!(
            ctx["result"]["context_refs"],
            json!([parent_session_ref.as_str()]),
            "{label} must record parent initiative ref in child->parent XREFS direction"
        );
    }

    // Checkpoint both child Stores and snapshot the ENTIRE child Git worktree roots
    // (including `README.md`, `.git/`, and `.podway/`) + SQLite counters before running
    // cross-cwd commands targeting the parent initiative directory.
    let child_a_db = child_a.0.join(".podway/runtime/state.sqlite3");
    let child_b_db = child_b.0.join(".podway/runtime/state.sqlite3");
    let child_a_counters = checkpoint_and_read_counters(&child_a_db);
    let child_b_counters = checkpoint_and_read_counters(&child_b_db);
    let child_a_tree = capture_tree_snapshot(&child_a.0);
    let child_b_tree = capture_tree_snapshot(&child_b.0);
    for (label, tree) in [("child_a", &child_a_tree), ("child_b", &child_b_tree)] {
        for sentinel in [
            "README.md",
            ".git/HEAD",
            ".git/index",
            ".podway/config.yaml",
        ] {
            assert!(
                tree.iter()
                    .any(|entry| entry.rel_path == Path::new(sentinel)),
                "{label} full-worktree snapshot missing {sentinel}"
            );
        }
    }

    // 5. Cross-cwd execution from inside `child_a` and `child_b` targeting `--workspace <INITIATIVE_DIR>`.
    let parent_status = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "status",
        ],
        None,
    );
    assert_eq!(parent_status["workspace"]["uuid"], parent_ws_uuid);
    assert_eq!(
        parent_status["result"]["cursor"]["session"],
        root_session_id
    );
    assert_eq!(parent_status["result"]["cursor"]["attempt"]["node"], "plan");

    let parent_ctx = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "context",
            "show",
        ],
        None,
    );
    assert_eq!(parent_ctx["workspace"]["uuid"], parent_ws_uuid);
    assert_eq!(parent_ctx["result"]["session_ref"], parent_session_ref);
    assert_eq!(parent_ctx["result"]["context_refs"], json!([]));

    // Define the initiative goal cross-cwd from inside `child_a` targeting `--workspace <INITIATIVE_DIR>`.
    let defined_goal = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "goal",
            "define",
            "--goal",
            "Deliver coordinated updates across two isolated child Git worktrees.",
            "--actor",
            "initiative-coordinator",
            "--criterion",
            "children-linked=Both child Git sessions reference the parent initiative session.",
            "--criterion",
            "evidence-recorded=Child UUIDs, external reference artifact, and check_result are recorded.",
            "--idempotency-key",
            "dirws006-goal-define-parent",
        ],
        None,
    );
    assert_eq!(defined_goal["workspace"]["uuid"], parent_ws_uuid);
    assert_eq!(defined_goal["command"], "goal.define");

    // Record `child-workspaces` on entry `plan` node via `record --stdin` from inside `child_a`.
    let obs_plan = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "observe",
        ],
        None,
    );
    let plan_attempt_json =
        serde_json::to_string(&obs_plan["result"]["cursor"]["attempt"]).unwrap();
    let expected_child_workspaces = format!("child_a={child_a_ws_uuid}\nchild_b={child_b_ws_uuid}");
    let mut rec_plan = stdin_template(&obs_plan, "item.record_many", "dirws006-rec-plan");
    rec_plan["operations"] = json!([{
        "item_id": "child-workspaces",
        "expected_item_revision": 0,
        "record": {
            "type": "text",
            "value": expected_child_workspaces
        }
    }]);
    let rec_plan_res = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            initiative.str(),
            "record",
            "--stdin",
            "--with-observation",
        ],
        Some(serde_json::to_vec(&rec_plan).unwrap().as_slice()),
    );
    assert_eq!(rec_plan_res["workspace"]["uuid"], parent_ws_uuid);

    // Activate custom execution group from inside `child_a`.
    let obs_for_activate = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "observe",
        ],
        None,
    );
    let mut activate_req = stdin_template(
        &obs_for_activate,
        "group.activate",
        "dirws006-activate-group",
    );
    activate_req["source"] = json!({
        "kind": "document",
        "format": "yaml",
        "source": INITIATIVE_GROUP_YAML,
    });
    activate_req["expected_definition"] = group_digest;
    activate_req["working_copy_basis"] = json!({
        "descriptor": "Standalone directory initiative basis",
        "digest": format!("sha256:{:x}", Sha256::digest(notes_body.as_bytes())),
    });
    let activated = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            initiative.str(),
            "group",
            "activate",
            "--stdin",
        ],
        Some(serde_json::to_vec(&activate_req).unwrap().as_slice()),
    );
    assert_eq!(activated["command"], "group.activate");

    // From inside `child_b`, record child session UUIDs, an external `reference`-form artifact,
    // and a structured `check_result` via `record --stdin`, then `complete` to return to `assess-goal`.
    let obs_coord = podway_ok_json(
        &child_b.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "observe",
        ],
        None,
    );
    assert_eq!(
        obs_coord["result"]["cursor"]["attempt"]["node"],
        "coordinate"
    );
    let coord_attempt_json =
        serde_json::to_string(&obs_coord["result"]["cursor"]["attempt"]).unwrap();
    let expected_child_sessions =
        format!("child_a={child_a_session_id}\nchild_b={child_b_session_id}");
    let handoff_ref_uri = "ssh://remote-coordinator.invalid/var/initiatives/dirws-006/handoff.md";
    let handoff_digest = format!(
        "sha256:{:x}",
        Sha256::digest(format!("handoff:{child_a_session_id}:{child_b_session_id}").as_bytes())
    );
    let check_input_digest = format!(
        "sha256:{:x}",
        Sha256::digest(format!("{child_a_ws_uuid}:{child_b_ws_uuid}").as_bytes())
    );
    let check_output_digest = format!("sha256:{:x}", Sha256::digest(b"child_a=pass;child_b=pass"));
    let mut rec_coord = stdin_template(&obs_coord, "item.record_many", "dirws006-rec-coord");
    rec_coord["operations"] = json!([
        {
            "item_id": "child-sessions",
            "expected_item_revision": 0,
            "record": {
                "type": "text",
                "value": expected_child_sessions
            }
        },
        {
            "item_id": "external-handoff",
            "expected_item_revision": 0,
            "record": {
                "type": "artifact",
                "reference": handoff_ref_uri,
                "digest": handoff_digest,
                "size_bytes": 512,
                "media_type": "text/markdown"
            }
        },
        {
            "item_id": "verification-result",
            "expected_item_revision": 0,
            "record": {
                "type": "check_result",
                "operation_id": CROSS_PROJECT_CHECK_OP_ID,
                "operation_digest": CROSS_PROJECT_CHECK_OP_DIGEST,
                "input_basis": {
                    "descriptor": "Coordinated child repository workspaces",
                    "digest": check_input_digest
                },
                "executor": {
                    "name": "podway-dirws006-qualifier",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "outcome": "pass",
                "summary": "Both child Git worktree deliverables verified cleanly.",
                "output_digest": check_output_digest
            }
        }
    ]);
    let rec_coord_res = podway_ok_json(
        &child_b.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            initiative.str(),
            "record",
            "--stdin",
            "--with-observation",
        ],
        Some(serde_json::to_vec(&rec_coord).unwrap().as_slice()),
    );
    assert_eq!(
        rec_coord_res["result"]["observation"]["guidance"]["ready"],
        true
    );
    let coord_cursor_json =
        serde_json::to_string(&rec_coord_res["result"]["observation"]["cursor"]).unwrap();
    let completed_group = podway_ok_json(
        &child_b.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "--if-cursor",
            &coord_cursor_json,
            "complete",
            "--with-observation",
            "--idempotency-key",
            "dirws006-complete-coord",
        ],
        None,
    );
    assert_eq!(
        completed_group["result"]["observation"]["cursor"]["attempt"]["node"],
        "assess-goal"
    );

    // From inside `child_a`, observe `assess-goal`, assess both criteria via `goal assess-criteria --stdin`,
    // decide `achieved`, and complete closeout.
    let obs_assess = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "observe",
        ],
        None,
    );
    assert_eq!(
        obs_assess["result"]["goal"]["criteria"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let mut assess_req = stdin_template(
        &obs_assess,
        "goal.assess_criteria",
        "dirws006-assess-criteria",
    );
    assess_req["actor"] = json!("initiative-evaluator");
    assess_req["assessments"] = json!([
        {
            "criterion": "children-linked",
            "status": "satisfied",
            "reason": "Both child Git sessions recorded aq:podway:session:<root-uuid>.",
            "citations": [{"kind": "execution_result"}]
        },
        {
            "criterion": "evidence-recorded",
            "status": "satisfied",
            "reason": "Child UUIDs, external reference artifact, and check_result passed.",
            "citations": [{"kind": "execution_result"}]
        }
    ]);
    let assessed = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            initiative.str(),
            "goal",
            "assess-criteria",
            "--stdin",
            "--with-observation",
        ],
        Some(serde_json::to_vec(&assess_req).unwrap().as_slice()),
    );
    let assessed_criteria = assessed["result"]["observation"]["goal"]["criteria"]
        .as_array()
        .unwrap();
    assert_eq!(assessed_criteria.len(), 2);
    assert!(
        assessed_criteria
            .iter()
            .all(|criterion| criterion["status"] == "satisfied"),
        "expected both goal criteria satisfied on assess-goal attempt: {assessed_criteria:?}"
    );
    let assess_cursor_json =
        serde_json::to_string(&assessed["result"]["observation"]["cursor"]).unwrap();
    let decided = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "--if-cursor",
            &assess_cursor_json,
            "decide",
            "--option",
            "achieved",
            "--reason",
            "All cross-project criteria satisfied with child sessions, reference artifact, and check_result.",
            "--with-observation",
            "--idempotency-key",
            "dirws006-decide-achieved",
        ],
        None,
    );
    assert_eq!(
        decided["result"]["observation"]["cursor"]["attempt"]["node"],
        "closeout"
    );
    assert_eq!(
        decided["result"]["observation"]["goal"]["outcome"],
        "achieved"
    );

    let obs_closeout = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "observe",
        ],
        None,
    );
    let closeout_attempt_json =
        serde_json::to_string(&obs_closeout["result"]["cursor"]["attempt"]).unwrap();
    let expected_closeout_note = "Cross-project initiative completed across child_a and child_b.";
    let mut rec_closeout =
        stdin_template(&obs_closeout, "item.record_many", "dirws006-rec-closeout");
    rec_closeout["operations"] = json!([{
        "item_id": "closeout-note",
        "expected_item_revision": 0,
        "record": {
            "type": "text",
            "value": expected_closeout_note
        }
    }]);
    let rec_closeout_res = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            initiative.str(),
            "record",
            "--stdin",
            "--with-observation",
        ],
        Some(serde_json::to_vec(&rec_closeout).unwrap().as_slice()),
    );
    let closeout_cursor_json =
        serde_json::to_string(&rec_closeout_res["result"]["observation"]["cursor"]).unwrap();
    let completed = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--contract-generation",
            "2",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "--if-cursor",
            &closeout_cursor_json,
            "complete",
            "--with-observation",
            "--idempotency-key",
            "dirws006-complete-closeout",
        ],
        None,
    );
    assert_eq!(completed["result"]["observation"]["lifecycle"], "completed");
    let completed_rev = completed["session"]["revision_after"]
        .as_u64()
        .unwrap()
        .to_string();

    // 6. Dispose (`disposition handed-off`), archive, verify `archive list` & `archive show`,
    //    then `reset --all` -> interactive PTY `workspace remove` -> idempotent retry.
    let disposed = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "--if-session-id",
            &root_session_id,
            "--if-session-revision",
            &completed_rev,
            "disposition",
            "handed-off",
            "--summary",
            "Coordinated child_a and child_b deliverables handed off.",
            "--reference",
            handoff_ref_uri,
            "--idempotency-key",
            "dirws006-disposition-parent",
        ],
        None,
    );
    assert_eq!(disposed["command"], "session.terminal_disposition");
    let disposed_rev = disposed["session"]["revision_after"]
        .as_u64()
        .unwrap()
        .to_string();

    let archived = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "--if-session-id",
            &root_session_id,
            "--if-session-revision",
            &disposed_rev,
            "archive",
            "--idempotency-key",
            "dirws006-archive-parent",
        ],
        None,
    );
    assert_eq!(archived["command"], "session.archive");

    let archive_list_v2 = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "archive",
            "list",
        ],
        None,
    );
    assert_eq!(
        archive_list_v2["result"]["schema"],
        "podway.session-archive-list-result/v2"
    );
    assert_eq!(archive_list_v2["result"]["count"], 1);
    assert_eq!(
        archive_list_v2["result"]["sessions"][0]["session_id"],
        root_session_id
    );
    assert_eq!(
        archive_list_v2["result"]["sessions"][0]["lifecycle"],
        "completed"
    );

    let archive_list_v3 = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "archive",
            "list",
            "--limit",
            "5",
        ],
        None,
    );
    assert_eq!(
        archive_list_v3["result"]["schema"],
        "podway.session-archive-list-result/v3"
    );
    assert_eq!(
        archive_list_v3["result"]["sessions"][0]["session_id"],
        root_session_id
    );
    assert_eq!(
        archive_list_v3["result"]["sessions"][0]["lifecycle"],
        "completed"
    );

    let archive_show = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "archive",
            "show",
            "--session-id",
            &root_session_id,
        ],
        None,
    );
    assert_eq!(archive_show["command"], "session.archive_show");
    assert_eq!(
        archive_show["result"]["schema"],
        "podway.successor-session-archive-show-result/v1"
    );
    assert_eq!(
        archive_show["result"]["archive"]["session_id"],
        root_session_id
    );
    assert_eq!(archive_show["result"]["archive"]["lifecycle"], "completed");
    assert_eq!(
        archive_show["result"]["observation"]["goal"]["statement"],
        "Deliver coordinated updates across two isolated child Git worktrees."
    );
    assert_eq!(
        archive_show["result"]["observation"]["goal"]["outcome"],
        "achieved"
    );
    let archived_criteria = archive_show["result"]["observation"]["goal"]["criteria"]
        .as_array()
        .unwrap();
    assert_eq!(archived_criteria.len(), 2);
    assert_eq!(archived_criteria[0]["id"], "children-linked");
    assert_eq!(
        archived_criteria[0]["statement"],
        "Both child Git sessions reference the parent initiative session."
    );
    assert_eq!(archived_criteria[1]["id"], "evidence-recorded");
    assert_eq!(
        archived_criteria[1]["statement"],
        "Child UUIDs, external reference artifact, and check_result are recorded."
    );
    assert_eq!(archive_show["result"]["disposition"]["kind"], "handed_off");
    assert_eq!(
        archive_show["result"]["disposition"]["summary"],
        "Coordinated child_a and child_b deliverables handed off."
    );
    assert_eq!(
        archive_show["result"]["disposition"]["reference"],
        handoff_ref_uri
    );

    // Read back and assert exact stored item payloads (child workspace/session UUIDs, external
    // reference artifact, structured check_result, and closeout note) from the archived session.
    let read_archived_item = |attempt_json: &str, item_id: &str| -> Value {
        podway_ok_json(
            &child_a.0,
            &[
                "--json",
                "--workspace",
                initiative.str(),
                "--if-workspace-uuid",
                &parent_ws_uuid,
                "history",
                "item",
                "--session",
                &root_session_id,
                "--attempt",
                attempt_json,
                "--item",
                item_id,
                "--archived",
            ],
            None,
        )
    };

    let stored_workspaces = read_archived_item(&plan_attempt_json, "child-workspaces");
    assert_eq!(stored_workspaces["result"]["session_location"], "archived");
    assert_eq!(stored_workspaces["result"]["detail"]["recorded"], true);
    assert_eq!(
        stored_workspaces["result"]["data"],
        expected_child_workspaces
    );

    let stored_sessions = read_archived_item(&coord_attempt_json, "child-sessions");
    assert_eq!(stored_sessions["result"]["session_location"], "archived");
    assert_eq!(stored_sessions["result"]["detail"]["recorded"], true);
    assert_eq!(stored_sessions["result"]["data"], expected_child_sessions);

    let stored_artifact = read_archived_item(&coord_attempt_json, "external-handoff");
    assert_eq!(stored_artifact["result"]["detail"]["item_type"], "artifact");
    assert_eq!(
        stored_artifact["result"]["detail"]["artifact_availability"],
        "unverified"
    );
    assert_eq!(stored_artifact["result"]["data"]["kind"], "artifact");
    assert_eq!(
        stored_artifact["result"]["data"]["location_kind"],
        "external_reference"
    );
    assert_eq!(
        stored_artifact["result"]["data"]["location"],
        handoff_ref_uri
    );
    assert_eq!(stored_artifact["result"]["data"]["digest"], handoff_digest);
    assert_eq!(stored_artifact["result"]["data"]["size_bytes"], 512);
    assert_eq!(
        stored_artifact["result"]["data"]["media_type"],
        "text/markdown"
    );

    let stored_check = read_archived_item(&coord_attempt_json, "verification-result");
    assert_eq!(
        stored_check["result"]["detail"]["item_type"],
        "check_result"
    );
    assert_eq!(stored_check["result"]["data"]["kind"], "check_result");
    assert_eq!(
        stored_check["result"]["data"]["operation_id"],
        CROSS_PROJECT_CHECK_OP_ID
    );
    assert_eq!(
        stored_check["result"]["data"]["operation_digest"],
        CROSS_PROJECT_CHECK_OP_DIGEST
    );
    assert_eq!(stored_check["result"]["data"]["outcome"], "pass");
    assert_eq!(
        stored_check["result"]["data"]["summary"],
        "Both child Git worktree deliverables verified cleanly."
    );
    assert_eq!(
        stored_check["result"]["data"]["input_basis"],
        json!({
            "descriptor": "Coordinated child repository workspaces",
            "digest": check_input_digest
        })
    );
    assert_eq!(
        stored_check["result"]["data"]["executor"],
        json!({
            "name": "podway-dirws006-qualifier",
            "version": env!("CARGO_PKG_VERSION")
        })
    );
    assert_eq!(
        stored_check["result"]["data"]["output_digest"],
        check_output_digest
    );

    let stored_closeout = read_archived_item(&closeout_attempt_json, "closeout-note");
    assert_eq!(stored_closeout["result"]["data"], expected_closeout_note);

    let archived_ctx = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "context",
            "show",
            "--session",
            &root_session_id,
            "--archived",
        ],
        None,
    );
    assert_eq!(archived_ctx["result"]["session_location"], "archived");
    assert_eq!(archived_ctx["result"]["session_ref"], parent_session_ref);

    // `reset --all` preserves v4 config, writes no `.gitignore`, preserves caller-owned files,
    // and issues a fresh workspace UUID.
    let reset = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--workspace",
            initiative.str(),
            "--if-workspace-uuid",
            &parent_ws_uuid,
            "reset",
            "--all",
            "--yes",
            "--idempotency-key",
            "dirws006-reset-parent",
        ],
        None,
    );
    let reset_ws_uuid = reset["workspace"]["uuid"].as_str().unwrap().to_owned();
    assert_ne!(reset_ws_uuid, parent_ws_uuid);
    let reset_config = fs::read_to_string(initiative.path().join(".podway/config.yaml")).unwrap();
    assert!(
        reset_config.contains("schema: podway.workspace/v4"),
        "{reset_config}"
    );
    assert!(
        reset_config.contains("workspace_kind: directory"),
        "{reset_config}"
    );
    assert!(!initiative.path().join(".podway/.gitignore").exists());
    assert_eq!(fs::read_to_string(&notes_path).unwrap(), notes_body);

    // Interactive PTY `workspace remove` from inside `child_a` targeting `--workspace <INITIATIVE_DIR>`.
    let confirm_input = format!("{}\n", initiative.str());
    let pty_out = run_in_pty(
        &child_a.0,
        &["--workspace", initiative.str(), "workspace", "remove"],
        confirm_input.as_bytes(),
    );
    let pty_text = String::from_utf8_lossy(&pty_out.stdout);
    assert!(
        pty_text.contains("podway-test-pty-exit:0"),
        "interactive PTY remove failed:\n{pty_text}\nstderr: {}",
        String::from_utf8_lossy(&pty_out.stderr)
    );
    assert!(
        pty_text.contains("The directory workspace files outside .podway were preserved."),
        "expected directory preservation text in PTY output:\n{pty_text}"
    );
    assert!(
        !pty_text.contains("The Git worktree was preserved"),
        "directory removal must not render Git worktree text:\n{pty_text}"
    );
    assert!(
        !initiative.path().join(".podway").exists(),
        ".podway/ must be removed"
    );
    assert_eq!(
        fs::read_to_string(&notes_path).unwrap(),
        notes_body,
        "caller-owned files outside .podway/ must be preserved"
    );

    // Idempotent `workspace remove` retry on explicit `--workspace <INITIATIVE_DIR>` converges cleanly.
    let retry_remove = podway_ok_json(
        &child_a.0,
        &[
            "--json",
            "--workspace",
            initiative.str(),
            "workspace",
            "remove",
            "--force",
            "--yes",
            "--if-workspace-uuid",
            &reset_ws_uuid,
            "--idempotency-key",
            "dirws006-remove-retry",
        ],
        None,
    );
    assert_eq!(retry_remove["result"]["already_absent"], true);
    assert_eq!(retry_remove["result"]["podway_directory_removed"], false);
    assert!(retry_remove["result"]["workspace_uuid"].is_null());
    assert!(!initiative.path().join(".podway").exists());
    assert_eq!(fs::read_to_string(&notes_path).unwrap(), notes_body);

    // Verify both child Git worktree roots (including `README.md`, `.git/`, `.podway/`, and no
    // unexpected files) and their Stores remained completely untouched across all cross-cwd
    // parent initiative commands.
    assert_tree_snapshot(&child_a.0, &child_a_tree);
    assert_tree_snapshot(&child_b.0, &child_b_tree);
    assert_eq!(read_store_counters(&child_a_db), child_a_counters);
    assert_eq!(read_store_counters(&child_b_db), child_b_counters);
}
