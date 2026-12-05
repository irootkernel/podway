//! Qualify the declared read profile beside independent real CLI writers.

use std::{
    fs::{self, File},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use podway_protocol::{ErrorEnvelopeV2, OutputEnvelopeV4};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::cli_fixture::{
    Fixture, GuardedChild, PodwaySnapshot, assert_live, bounded_output, hold_fixture_sqlite_writer,
    podway_binary, wait_for_scoped_store_lease,
};

const POLL_INTERVAL: Duration = Duration::from_secs(2);
const STATUS: Read = Read(
    "session.status",
    "status --compact",
    "podway.scoped-compact-status-result/v1",
);
const OBSERVE: Read = Read("session.observe", "observe", "podway.observation-result/v8");
const GROUPS: Read = Read(
    "group.list",
    "group list",
    "podway.successor-group-list-result/v1",
);
const HISTORY: Read = Read(
    "history.attempts",
    "history attempts",
    "podway.successor-history-attempts-result/v1",
);
const ARCHIVE: Read = Read(
    "session.archive_list",
    "archive list --limit",
    "podway.session-archive-list-result/v3",
);
const CURSOR_MUTATION: &str = "podway.successor-cursor-mutation-result/v1";
const GROUP_BOUNDARY: &str = "podway.successor-group-boundary-result/v1";

#[derive(Clone, Copy)]
struct Read(&'static str, &'static str, &'static str);

fn launch(dir: &Path, worktree: bool, args: &[&str], input: Option<&Value>) -> GuardedChild {
    let mut command = Command::new(podway_binary());
    command
        .current_dir(dir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin");
    if worktree {
        command
            .args(["--contract-generation", "2", "--worktree"])
            .arg(dir)
            .arg("--json");
    }
    let stdin = input.map_or_else(Stdio::null, |input| {
        let path = dir.join(format!("process-input-{}", uuid::Uuid::new_v4()));
        fs::write(&path, input.to_string()).unwrap();
        let file = File::open(&path).unwrap();
        fs::remove_file(path).unwrap();
        Stdio::from(file)
    });
    GuardedChild::new(
        command
            .args(args)
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    )
}

fn capture(output: Output, exit: i32) -> Value {
    assert_eq!(output.status.code(), Some(exit), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    assert!(output.stdout.len() <= 1_048_576);
    serde_json::from_slice(&output.stdout).unwrap()
}

fn success(output: Output, schema: &str) -> Value {
    let value = OutputEnvelopeV4::from_value(capture(output, 0))
        .unwrap()
        .into_value();
    assert_eq!(value["result"]["schema"], schema, "{value}");
    value
}

fn handshake() -> Value {
    let neutral = std::env::temp_dir().join(format!("podway-panel-probe-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&neutral).unwrap();
    let neutral = Fixture(neutral);
    let probe = |flag, schema| {
        let args = ["version", "--json", flag];
        let value = success(
            bounded_output(launch(&neutral.0, false, &args, None), &args),
            schema,
        );
        assert_eq!(value["command"], "version");
        assert!(value.get("workspace").is_none());
        value["result"].clone()
    };
    let identity = probe("--identity", "podway.version-result/v2");
    let profile = probe("--read-schemas", "podway.read-profile-result/v1");
    let manifest: Value =
        serde_json::from_str(include_str!("../../../contracts/contract-manifest-v2.json")).unwrap();
    assert_eq!(identity["product"], manifest["product"]);
    assert_eq!(identity["version"], concat!("v", env!("CARGO_PKG_VERSION")));
    assert_eq!(
        identity["contract_manifest_schema"],
        manifest["schema_version"]
    );
    assert_eq!(identity["contract_manifest_digest"], manifest["digest"]);
    for field in [
        "product",
        "version",
        "contract_manifest_schema",
        "contract_manifest_digest",
    ] {
        assert_eq!(identity[field], profile[field], "{field}");
    }
    let rows = profile["read_schemas"].as_array().unwrap();
    for Read(route, command, schema) in [STATUS, OBSERVE, GROUPS, HISTORY, ARCHIVE] {
        let row = rows
            .iter()
            .find(|row| row["route"] == route && row["command"] == command)
            .unwrap();
        assert_eq!(row["target"], "worktree");
        assert!(
            row["variants"].as_array().unwrap().iter().any(|variant| {
                variant["schema"] == schema
                    && (variant["selector_value"].is_null() || variant["selector_value"] == 2)
            }),
            "{row}"
        );
    }
    profile
}

type Marker = (uuid::Uuid, u64);

fn marker(response: &Value) -> Marker {
    let workspace = &response["workspace"];
    (
        workspace["uuid"].as_str().unwrap().parse().unwrap(),
        workspace["latest_workspace_sequence"].as_u64().unwrap(),
    )
}

fn observer_output(fixture: &Fixture, args: &[&str]) -> Output {
    let args = [&["--timeout", "250ms"], args].concat();
    bounded_output(launch(&fixture.0, true, &args, None), &args)
}

fn read_success(output: Output, Read(route, _, schema): Read) -> Value {
    let value = success(output, schema);
    assert_eq!(value["command"], route);
    value
}

fn read(fixture: &Fixture, route: Read, args: &[&str]) -> Value {
    read_success(observer_output(fixture, args), route)
}

fn observer_error(
    output: Output,
    profile: &Value,
    route: Read,
    code: &str,
    exit: i32,
    class: &str,
) -> Value {
    let error: ErrorEnvelopeV2 = serde_json::from_value(capture(output, exit)).unwrap();
    let error = error.into_value();
    assert_eq!(error["command"], route.0);
    assert_eq!(error["code"], code, "{error}");
    assert_eq!(error["exit_code"], exit);
    let row = profile["errors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["code"] == code)
        .unwrap();
    assert_eq!(row["exit_code"], exit);
    assert_eq!(row["action_class"], class);
    assert_eq!(row["retryable"], class == "retry");
    error
}

fn poll(fixture: &Fixture, cached: &mut Option<Marker>) -> Result<Value, Output> {
    let output = observer_output(fixture, &["status", "--compact"]);
    if !output.status.success() {
        return Err(output);
    }
    let response = read_success(output, STATUS);
    *cached = Some(marker(&response));
    Ok(response)
}

fn wait_for_poll_interval(last_poll_start: Option<Instant>) {
    if let Some(previous) = last_poll_start {
        thread::sleep((previous + POLL_INTERVAL).saturating_duration_since(Instant::now()));
    }
}

fn scheduled_poll(
    last_poll_start: &mut Option<Instant>,
    fixture: &Fixture,
    cached: &mut Option<Marker>,
) -> Result<Value, Output> {
    wait_for_poll_interval(*last_poll_start);
    let started = Instant::now();
    assert!(
        last_poll_start.is_none_or(|previous| started.duration_since(previous) >= POLL_INTERVAL)
    );
    *last_poll_start = Some(started);
    poll(fixture, cached)
}

fn fault_probe(profile: &Value) {
    let fixture = Fixture::new();
    let mut writer = Writer {
        fixture: &fixture,
        committed: None,
        outcomes: Vec::new(),
    };
    writer.run("init", &["init"], "podway.workspace-init-result/v2");
    writer.run(
        "start",
        &[
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Fault probe",
        ],
        "podway.successor-session-start-result/v1",
    );
    let original = Some(marker(&writer.observe()));
    let mut cached = original;
    let (database, _) = paths(&fixture);
    {
        let lock = rusqlite::Connection::open(&database).unwrap();
        lock.set_db_config(
            rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,
            true,
        )
        .unwrap();
        // In WAL mode BEGIN EXCLUSIVE alone still admits readers.
        lock.execute_batch("PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE")
            .unwrap();
        let error = observer_error(
            poll(&fixture, &mut cached).unwrap_err(),
            profile,
            STATUS,
            "WORKSPACE_BUSY",
            4,
            "retry",
        );
        assert_eq!(error["details"]["boundary"], "sqlite_read_admission");
        assert_eq!(
            next_retry(error["code"].as_str().unwrap(), POLL_INTERVAL),
            Duration::from_secs(4)
        );
        assert_eq!(
            next_retry(error["code"].as_str().unwrap(), Duration::from_secs(16)),
            Duration::from_secs(30)
        );
        assert_eq!(cached, original);
    }
    {
        let lease = File::open(fixture.0.join(".podway/runtime/maintenance.lock")).unwrap();
        lease.try_lock().unwrap();
        let error = observer_error(
            poll(&fixture, &mut cached).unwrap_err(),
            profile,
            STATUS,
            "WORKSPACE_MAINTENANCE",
            4,
            "retry",
        );
        assert_eq!(error["details"]["boundary"], "maintenance_lock");
        for (previous, next) in [(2, 30), (45, 45), (90, 60)] {
            assert_eq!(
                next_retry(
                    error["code"].as_str().unwrap(),
                    Duration::from_secs(previous)
                ),
                Duration::from_secs(next)
            );
        }
        assert_eq!(cached, original);
    }
}

fn next_retry(code: &str, previous: Duration) -> Duration {
    match code {
        "WORKSPACE_BUSY" => (previous * 2).min(Duration::from_secs(30)),
        "WORKSPACE_MAINTENANCE" => previous.clamp(Duration::from_secs(30), Duration::from_secs(60)),
        _ => panic!("unexpected retry code {code}"),
    }
}

struct Writer<'a> {
    fixture: &'a Fixture,
    committed: Option<Marker>,
    outcomes: Vec<(&'static str, Value)>,
}

impl Writer<'_> {
    fn observe(&self) -> Value {
        let args = ["observe"];
        let output = bounded_output(launch(&self.fixture.0, true, &args, None), &args);
        read_success(output, OBSERVE)
    }

    fn accept(&mut self, key: &'static str, response: Value) -> Value {
        let observed = marker(&response);
        assert_eq!(
            observed,
            self.committed
                .map_or((observed.0, 1), |(id, seq)| (id, seq + 1))
        );
        self.committed = Some(observed);
        self.outcomes.push((key, response.clone()));
        response
    }

    // Read the retained responses together, with every writer child reaped.
    // This keeps the poll test from starting another CLI process per mutation.
    fn verify_outcomes(&mut self, database: &Path) {
        let connection = rusqlite::Connection::open_with_flags(
            database,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let mut lookup = connection
            .prepare("SELECT response_json FROM mutation_outcomes WHERE idempotency_key = ?1")
            .unwrap();
        for (key, expected) in self.outcomes.drain(..) {
            let response: String = lookup.query_row([key], |row| row.get(0)).unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&response).unwrap(),
                expected,
                "{key}"
            );
        }
    }

    fn run(&mut self, key: &'static str, args: &[&str], schema: &str) -> Value {
        let args = [args, &["--idempotency-key", key]].concat();
        let output = bounded_output(launch(&self.fixture.0, true, &args, None), &args);
        self.accept(key, success(output, schema))
    }

    fn set(&mut self, key: &'static str, item: &str, value: &str) {
        self.run(key, &["set", item, value], CURSOR_MUTATION);
    }
}

fn paths(fixture: &Fixture) -> (PathBuf, [PathBuf; 2]) {
    let runtime = fixture.0.join(".podway/runtime");
    (
        runtime.join("state.sqlite3"),
        [
            runtime.join("state.sqlite3-wal"),
            runtime.join("state.sqlite3-shm"),
        ],
    )
}

#[derive(Debug, PartialEq, Eq)]
struct RuntimeMetadata {
    paths: Vec<PathBuf>,
    database_size: u64,
    database_dev: u64,
    database_inode: u64,
    database_mtime: (i64, i64),
    database_ctime: (i64, i64),
}

fn runtime_metadata(fixture: &Fixture) -> RuntimeMetadata {
    // Opening and closing a SQLite file here could release this process's POSIX locks.
    let runtime = fixture.0.join(".podway/runtime");
    let database = fs::symlink_metadata(runtime.join("state.sqlite3")).unwrap();
    let mut pending = vec![runtime];
    let mut paths = Vec::new();
    while let Some(path) = pending.pop() {
        if fs::symlink_metadata(&path).unwrap().is_dir() {
            pending.extend(
                fs::read_dir(&path)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
        }
        paths.push(path);
    }
    paths.sort_unstable();
    RuntimeMetadata {
        paths,
        database_size: database.len(),
        database_dev: database.dev(),
        database_inode: database.ino(),
        database_mtime: (database.mtime(), database.mtime_nsec()),
        database_ctime: (database.ctime(), database.ctime_nsec()),
    }
}

fn assert_quiet(fixture: &Fixture, snapshot: &PodwaySnapshot, label: &str) {
    fixture.assert_podway_snapshot(snapshot);
    let mut hash = Sha256::new();
    for (path, bytes, (dev, inode), times) in snapshot {
        let path = path.as_os_str().as_encoded_bytes();
        hash.update(path.len().to_le_bytes());
        hash.update(path);
        hash.update(dev.to_le_bytes());
        hash.update(inode.to_le_bytes());
        for time in times.unwrap() {
            hash.update(time.to_le_bytes());
        }
        hash.update([u8::from(bytes.is_some())]);
        if let Some(bytes) = bytes {
            hash.update(bytes.len().to_le_bytes());
            hash.update(bytes);
        }
    }
    println!("PANEL-005 {label} snapshot sha256:{:x}", hash.finalize());
}

#[test]
fn panel005_observer_preserves_writer_outcomes_and_store_bytes() {
    let profile = handshake();
    let fixture = Fixture::new();
    let mut cached = None;
    let mut last_poll_start = None;
    observer_error(
        scheduled_poll(&mut last_poll_start, &fixture, &mut cached).unwrap_err(),
        &profile,
        STATUS,
        "WORKSPACE_NOT_INITIALIZED",
        5,
        "empty",
    );
    assert_eq!(cached, None);

    let mut writer = Writer {
        fixture: &fixture,
        committed: None,
        outcomes: Vec::new(),
    };
    writer.run("init", &["init"], "podway.workspace-init-result/v2");
    let started = writer.run(
        "start-a",
        &["start", "--preset", "small-change-v3", "--task", "Writer A"],
        "podway.successor-session-start-result/v1",
    );
    let session_a = started["session"]["id"].as_str().unwrap();
    writer.run("begin-a", &["begin"], CURSOR_MUTATION);
    // The base scope needs two retained attempts to issue a limit-one token.
    writer.run(
        "retry-a",
        &["retry", "--reason", "Retain a second base attempt."],
        CURSOR_MUTATION,
    );
    writer.set("scope", "scope-summary", "Qualify the isolated observer.");
    let ready = writer.observe();
    let activate = ready["result"]["mutation_templates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|template| template["command"] == "group.activate")
        .unwrap();
    let mut input: Value =
        serde_json::from_str(activate["stdin_template"].as_str().unwrap()).unwrap();
    input["context"]["idempotency_key"] = json!("activate");
    input["working_copy_basis"] = json!({
        "descriptor": "Owned fixture basis",
        "digest": format!("sha256:{:x}", Sha256::digest(b"panel005 fixture"))
    });
    let args = ["group", "activate", "--stdin"];
    let output = bounded_output(launch(&fixture.0, true, &args, Some(&input)), &args);
    let activated = writer.accept("activate", success(output, GROUP_BOUNDARY));
    let execution = &activated["result"]["execution_id"];
    let revision = activated["result"]["revision"].as_u64().unwrap();
    let pre_commit = writer.committed.unwrap();
    let workspace = pre_commit.0.to_string();
    // The post-activation cursor is needed to send the writer directly to Store admission.
    let state = writer.observe();
    let cursor = state["result"]["cursor"].to_string();
    let definition = state["result"]["base"]["digest"].as_str().unwrap();
    let history_args = [
        "history",
        "attempts",
        "--session",
        session_a,
        "--definition-digest",
        definition,
        "--limit",
        "1",
    ];
    assert_eq!(state["result"]["cursor"]["session_revision"], revision);
    let item_id = "implementation-summary";
    let set = [
        "set",
        item_id,
        "The observer and writer share an owned fixture.",
        "--if-workspace-uuid",
        &workspace,
        "--if-cursor",
        &cursor,
        "--if-item-revision",
        "0",
        "--timeout",
        "10s",
        "--idempotency-key",
        "held-set",
    ];
    wait_for_poll_interval(last_poll_start);
    let lock = hold_fixture_sqlite_writer(&fixture);
    let mut held = launch(&fixture.0, true, &set, None);
    wait_for_scoped_store_lease(&fixture, &mut [&mut held]);
    let metadata = runtime_metadata(&fixture);
    let status = scheduled_poll(&mut last_poll_start, &fixture, &mut cached).unwrap();
    let detail = read(&fixture, OBSERVE, &["observe"]);
    let groups = read(&fixture, GROUPS, &["group", "list", "--session", session_a]);
    let history = read(&fixture, HISTORY, &history_args);
    assert_eq!(runtime_metadata(&fixture), metadata, "held set");
    assert_eq!(cached, Some(pre_commit));
    assert_eq!(status["result"]["cursor"], state["result"]["cursor"]);
    for response in [&detail, &groups, &history] {
        assert_eq!(marker(response), pre_commit);
    }
    assert_eq!(detail["result"]["cursor"], state["result"]["cursor"]);
    for listing in [&groups, &history] {
        assert_eq!(listing["result"]["session"], session_a);
        assert_eq!(listing["result"]["session_revision"], revision);
        assert_eq!(listing["result"]["session_location"], "current");
    }
    assert_eq!(groups["result"]["rows"][0]["execution"], *execution);
    assert_eq!(history["result"]["rows"].as_array().unwrap().len(), 1);
    assert_eq!(history["result"]["truncated"], true);
    let history_token = history["result"]["next_page_token"].as_str().unwrap();
    assert_live(&mut held);
    lock.execute_batch("ROLLBACK").unwrap();
    let output = bounded_output(held, &set);
    drop(lock);
    let committed = writer.accept("held-set", success(output, CURSOR_MUTATION));
    assert_eq!(
        committed["result"]["cursor"]["session_revision"],
        revision + 1
    );
    assert_eq!(committed["result"]["changed"], true);

    let args = [&history_args[..], &["--page-token", history_token]].concat();
    observer_error(
        observer_output(&fixture, &args),
        &profile,
        HISTORY,
        "HISTORY_PAGE_TOKEN_STALE",
        4,
        "refresh",
    );
    let previous = cached.unwrap();
    let status = scheduled_poll(&mut last_poll_start, &fixture, &mut cached).unwrap();
    let refreshed = marker(&status);
    assert_eq!(cached, Some(refreshed));
    assert_eq!(refreshed.0, previous.0);
    assert!(refreshed.1 > previous.1);
    assert_eq!(refreshed, marker(&committed));
    let updated = read(&fixture, OBSERVE, &["observe"]);
    assert_eq!(marker(&updated), refreshed);
    assert_eq!(updated["result"]["cursor"], committed["result"]["cursor"]);
    let item = updated["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["item"] == item_id)
        .unwrap();
    assert_eq!(item["recorded"], true);
    assert_eq!(item["revision"], 1);
    assert_eq!(
        item["revision"],
        committed["result"]["items"][0]["revision"]
    );

    let restarted = read(&fixture, HISTORY, &history_args);
    assert_eq!(marker(&restarted), marker(&committed));
    assert_eq!(restarted["result"]["session_revision"], revision + 1);
    assert_eq!(restarted["result"]["rows"].as_array().unwrap().len(), 1);

    let (database, sidecars) = paths(&fixture);
    writer.run("complete-implement", &["complete"], CURSOR_MUTATION);
    writer.set(
        "verify-command",
        "verification-command",
        "fixture verification",
    );
    writer.set("verify-status", "verification-exit-status", "0");
    writer.run("complete-verify", &["complete"], CURSOR_MUTATION);
    writer.set("verdict", "assessment-verdict", "success");
    writer.set("stage", "assessment-stage", "not-scored");
    writer.set("score", "assessment-score", "0");
    writer.run("complete-assessment", &["complete"], CURSOR_MUTATION);
    writer.run(
        "decide",
        &[
            "decide",
            "--option",
            "ready",
            "--reason",
            "Fixture work is ready.",
        ],
        CURSOR_MUTATION,
    );
    writer.set(
        "return-summary",
        "implementation-summary",
        "Owned work is ready to return.",
    );
    writer.set(
        "return-command",
        "verification-command",
        "fixture verification",
    );
    writer.set("return-status", "verification-exit-status", "0");
    writer.run("return", &["group", "return"], GROUP_BOUNDARY);
    writer.set(
        "closeout",
        "closeout-note",
        "Completed the observer fixture.",
    );
    writer.run("complete-a", &["complete"], CURSOR_MUTATION);
    let disposition_a = writer.run(
        "dispose-a",
        &[
            "disposition",
            "handed-off",
            "--summary",
            "Recorded the fixture handoff.",
            "--reference",
            "fixture:writer-a",
        ],
        "podway.terminal-disposition-result/v2",
    );
    assert_eq!(disposition_a["result"]["disposition"]["kind"], "handed_off");
    let archive_a = writer.run(
        "archive-a",
        &["archive"],
        "podway.successor-session-archive-result/v1",
    );
    assert_eq!(archive_a["result"]["session_id"], session_a);
    assert_eq!(archive_a["result"]["lifecycle"], "completed");
    assert_eq!(archive_a["result"]["retained_group_count"], 1);

    let started = writer.run(
        "start-b",
        &["start", "--preset", "small-change-v3", "--task", "Writer B"],
        "podway.successor-session-start-result/v1",
    );
    let session_b = started["session"]["id"].as_str().unwrap();
    writer.run("begin-b", &["begin"], CURSOR_MUTATION);
    writer.run(
        "cancel-b",
        &["cancel", "--reason", "End the second fixture session."],
        CURSOR_MUTATION,
    );
    let disposition_b = writer.run(
        "dispose-b",
        &[
            "disposition",
            "not-required",
            "--reason",
            "The fixture has no external handoff.",
        ],
        "podway.terminal-disposition-result/v2",
    );
    assert_eq!(
        disposition_b["result"]["disposition"]["kind"],
        "not_required"
    );
    let archive_b = writer.run(
        "archive-b",
        &["archive"],
        "podway.successor-session-archive-result/v1",
    );
    assert_eq!(archive_b["result"]["session_id"], session_b);
    assert_eq!(archive_b["result"]["lifecycle"], "cancelled");
    let archived = writer.committed.unwrap();
    writer.verify_outcomes(&database);

    assert!(sidecars.iter().all(|path| path.is_file()));
    let snapshot = fixture.podway_snapshot_with_timestamps();
    observer_error(
        scheduled_poll(&mut last_poll_start, &fixture, &mut cached).unwrap_err(),
        &profile,
        STATUS,
        "SESSION_NOT_FOUND",
        1,
        "empty",
    );
    assert_eq!(cached, Some(refreshed));
    let first_page = read(&fixture, ARCHIVE, &["archive", "list", "--limit", "1"]);
    let token = first_page["result"]["next_page_token"].as_str().unwrap();
    let second_page = read(
        &fixture,
        ARCHIVE,
        &["archive", "list", "--page-token", token],
    );
    assert_eq!(first_page["result"]["total"], 2);
    assert_eq!(first_page["result"]["truncated"], true);
    assert_eq!(second_page["result"]["total"], 2);
    assert_eq!(second_page["result"]["truncated"], false);
    assert!(second_page["result"]["next_page_token"].is_null());
    for page in [&first_page, &second_page] {
        assert_eq!(marker(page), archived);
        assert_eq!(page["result"]["sessions"].as_array().unwrap().len(), 1);
    }
    let kept = &first_page["result"]["sessions"][0];
    let purged = &second_page["result"]["sessions"][0];
    let mut actual = [
        kept["session_id"].as_str().unwrap(),
        purged["session_id"].as_str().unwrap(),
    ];
    let mut expected = [session_a, session_b];
    actual.sort_unstable();
    expected.sort_unstable();
    assert_eq!(actual, expected);

    let groups = read(
        &fixture,
        GROUPS,
        &["group", "list", "--archived", "--session", session_a],
    );
    let history = read(
        &fixture,
        HISTORY,
        &[&history_args[..], &["--archived"]].concat(),
    );
    for listing in [&groups, &history] {
        assert_eq!(marker(listing), archived);
        assert_eq!(listing["result"]["session_location"], "archived");
        assert_eq!(
            listing["result"]["session_revision"],
            archive_a["result"]["session_revision"]
        );
    }
    assert_eq!(groups["result"]["rows"][0]["execution"], *execution);
    assert!(!history["result"]["rows"].as_array().unwrap().is_empty());
    assert_quiet(&fixture, &snapshot, "sidecars present");
    fault_probe(&profile);

    {
        let connection = rusqlite::Connection::open(&database).unwrap();
        let checkpoint: i64 = connection
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
            .unwrap();
        assert_eq!(checkpoint, 0);
    }
    let assert_no_sidecars = || {
        for path in &sidecars {
            assert_eq!(
                fs::symlink_metadata(path).unwrap_err().kind(),
                std::io::ErrorKind::NotFound
            );
        }
    };
    assert_no_sidecars();
    let snapshot = fixture.podway_snapshot_with_timestamps();
    observer_error(
        scheduled_poll(&mut last_poll_start, &fixture, &mut cached).unwrap_err(),
        &profile,
        STATUS,
        "SESSION_NOT_FOUND",
        1,
        "empty",
    );
    let before_purge = read(&fixture, ARCHIVE, &["archive", "list", "--limit", "1"]);
    assert_eq!(marker(&before_purge), archived);
    assert_eq!(before_purge["result"], first_page["result"]);
    assert_no_sidecars();
    assert_quiet(&fixture, &snapshot, "sidecars absent");

    let token = before_purge["result"]["next_page_token"].as_str().unwrap();
    let revision = purged["session_revision"].as_u64().unwrap().to_string();
    let purge = [
        "archive",
        "purge",
        "--yes",
        "--session-id",
        purged["session_id"].as_str().unwrap(),
        "--if-session-revision",
        &revision,
        "--if-workspace-uuid",
        &workspace,
        "--idempotency-key",
        "purge",
        "--timeout",
        "10s",
    ];
    let lock = hold_fixture_sqlite_writer(&fixture);
    let mut held = launch(&fixture.0, true, &purge, None);
    wait_for_scoped_store_lease(&fixture, &mut [&mut held]);
    let metadata = runtime_metadata(&fixture);
    let concurrent = read(&fixture, ARCHIVE, &["archive", "list", "--limit", "1"]);
    assert_eq!(runtime_metadata(&fixture), metadata, "held archive purge");
    assert_eq!(marker(&concurrent), archived);
    assert_eq!(concurrent["result"], before_purge["result"]);
    assert_live(&mut held);
    lock.execute_batch("ROLLBACK").unwrap();
    let output = bounded_output(held, &purge);
    drop(lock);
    let committed = writer.accept(
        "purge",
        success(output, "podway.successor-session-archive-purge-result/v1"),
    );
    assert_eq!(committed["result"]["purged"], true);
    assert_eq!(committed["result"]["session"], *purged);
    writer.verify_outcomes(&database);

    let continuation = read(
        &fixture,
        ARCHIVE,
        &["archive", "list", "--page-token", token],
    );
    assert_eq!(marker(&continuation), marker(&committed));
    assert_eq!(continuation["result"]["sessions"], json!([]));
    assert_eq!(continuation["result"]["total"], 1);
    assert_eq!(continuation["result"]["truncated"], false);
    assert!(continuation["result"]["next_page_token"].is_null());
    let survivors = read(&fixture, ARCHIVE, &["archive", "list", "--limit", "1"]);
    assert_eq!(survivors["result"]["sessions"], json!([kept]));
}
