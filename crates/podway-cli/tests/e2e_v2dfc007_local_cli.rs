//! Retained offline authoring, help, and completion contracts through the real CLI.

use podway_protocol::{ErrorEnvelopeV2, OutputEnvelopeV4, decode_result_schema_contract_v2};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Output};

struct Fixture {
    root: PathBuf,
    cli: super::cli_fixture::Fixture,
}

impl Fixture {
    fn new() -> Self {
        let cli = super::cli_fixture::Fixture::new();
        Self {
            root: cli.0.clone(),
            cli,
        }
    }

    fn run(&self, arguments: &[String]) -> Output {
        let argv: Vec<_> = arguments.iter().map(String::as_str).collect();
        let output = self.cli.raw_output(&argv);
        assert!(
            !self.root.join(".podway").exists(),
            "offline commands must not initialize workspace state"
        );
        output
    }
}

fn one_json(output: &Output) -> Value {
    assert!(output.stdout.ends_with(b"\n"));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    match value["schema"].as_str().unwrap() {
        "podway.output/v4" => OutputEnvelopeV4::from_value(value).unwrap().into_value(),
        "podway.error/v2" => serde_json::from_value::<ErrorEnvelopeV2>(value)
            .unwrap()
            .into_value(),
        schema => panic!("unexpected direct contract generation: {schema}"),
    }
}

#[test]
fn successor_authoring_reports_warnings_and_honors_strict_policy() {
    let fixture = Fixture::new();
    for (file, source, base) in [
        (
            "base.yaml",
            include_str!("../../../assets/presets/small-change-v3.yaml"),
            true,
        ),
        (
            "group.yaml",
            include_str!("../../../assets/presets/small-change-default-v3.yaml"),
            false,
        ),
    ] {
        let source = source.replace(
            "purpose: Deliver a small reviewed change with fresh caller-asserted verification evidence.",
            "purpose: Todo",
        );
        let path = fixture.root.join(file);
        fs::write(&path, source).unwrap();
        let format =
            fixture.run(&["procedure", "format", file, "--write", "--json"].map(str::to_owned));
        assert!(format.status.success(), "{format:?}");
        let canonical = fs::read_to_string(&path).unwrap();

        let mut lint_result = None;
        for generation in ["1", "2"] {
            for command in ["lint", "check"] {
                let argv = [
                    "--contract-generation",
                    generation,
                    "procedure",
                    command,
                    file,
                    "--json",
                ];
                let normal = fixture.run(&argv.map(str::to_owned));
                assert!(normal.status.success(), "{normal:?}");
                let mut strict_argv = argv.map(str::to_owned).to_vec();
                strict_argv.push("--warnings-as-errors".to_owned());
                let strict = fixture.run(&strict_argv);
                assert_eq!(strict.status.code(), Some(1), "{strict:?}");
                let result = one_json(&normal)["result"].clone();
                assert_eq!(one_json(&strict)["result"], result);
                assert_eq!(result["valid"], true);
                let diagnostics = result["diagnostics"].as_array().unwrap();
                assert!(
                    diagnostics
                        .iter()
                        .all(|finding| finding["severity"] == "warning")
                );
                assert!(
                    diagnostics
                        .iter()
                        .any(|finding| finding["code"] == "WEAK_PURPOSE_GUIDANCE")
                );
                lint_result = Some(result);
            }
        }
        let preview = fixture.run(&["procedure", "preview", file, "--json"].map(str::to_owned));
        assert!(preview.status.success(), "{preview:?}");
        let preview = one_json(&preview);
        assert_eq!(preview["result"]["admissible"], true);
        assert_eq!(preview["result"]["checks"]["lint"], false);
        assert_eq!(preview["result"].get("start_argv").is_some(), base);
        let lint_result = lint_result.unwrap();
        assert_eq!(preview["result"]["digest"], lint_result["digest"]);
        assert_eq!(preview["result"]["diagnostics"], lint_result["diagnostics"]);

        fs::write(&path, format!("{canonical}\n")).unwrap();
        let drift = fixture.run(&["procedure", "check", file, "--json"].map(str::to_owned));
        assert_eq!(drift.status.code(), Some(1), "{drift:?}");
        let drift = one_json(&drift);
        assert_eq!(drift["result"]["valid"], false);
        let diagnostics = drift["result"]["diagnostics"].as_array().unwrap();
        assert_eq!(diagnostics[0]["severity"], "error");
        assert!(
            diagnostics
                .iter()
                .any(|finding| finding["code"] == "WEAK_PURPOSE_GUIDANCE")
        );
    }
}

#[test]
fn calls005_preset_explain_reports_admitted_goal_tracking_and_both_definition_pins() {
    let fixture = Fixture::new();
    for (name, enabled) in [
        ("analysis-v3", true),
        ("bug-fix-v3", true),
        ("small-change-v3", false),
        ("sw-dev-v3", true),
    ] {
        let shown = fixture.run(&["preset", "show", name, "--json"].map(str::to_owned));
        assert!(shown.status.success(), "{name}: {shown:?}");
        let shown = one_json(&shown);
        let procedure = &shown["result"]["procedure"];
        assert_eq!(
            procedure["goal_tracking"].as_bool().unwrap_or(false),
            enabled
        );
        for generation in ["1", "2"] {
            let explained = fixture.run(
                &[
                    "--contract-generation",
                    generation,
                    "preset",
                    "explain",
                    name,
                    "--json",
                ]
                .map(str::to_owned),
            );
            assert!(explained.status.success(), "{name}: {explained:?}");
            let explained = one_json(&explained);
            for field in ["preset", "base_digest", "group_digest"] {
                assert_eq!(explained["result"][field], shown["result"][field], "{name}");
            }
            assert_eq!(explained["result"]["goal_tracking"], enabled);
            for field in ["base_graph", "default_group_graph"] {
                let graph: Value =
                    serde_json::from_str(explained["result"][field].as_str().unwrap()).unwrap();
                assert!(graph.is_object(), "{name}: {graph}");
            }
        }
        let human = fixture.run(&["preset", "explain", name].map(str::to_owned));
        assert!(human.status.success(), "{name}: {human:?}");
        let text = String::from_utf8(human.stdout).unwrap();
        let expected = format!(
            "Goal tracking: {}",
            if enabled { "enabled" } else { "disabled" }
        );
        assert_eq!(
            text.lines().filter(|line| *line == expected).count(),
            1,
            "{name}: {text}"
        );
    }
}

#[test]
fn calls004_help_explains_lifecycle_attribution_and_original_request_recovery() {
    let fixture = Fixture::new();
    for (topic, phrases) in [
        (
            "session.begin",
            vec![
                "retain the observed template fences",
                "optional",
                "requires --goal",
                "no attempt fence",
            ],
        ),
        (
            "session.terminal_disposition",
            vec![
                "retain the observed template fences",
                "actual external result",
                "reference identifies",
                "not-required",
                "does not execute or attest",
            ],
        ),
        (
            "session.start_replace",
            vec![
                "two variants",
                "same session.start_replace action",
                "digest flag remains optional",
                "--preset",
                "--procedure",
            ],
        ),
        (
            "session.start",
            vec!["--actor", "requires --on-existing preserve"],
        ),
        (
            "session.decide",
            vec!["--actor is optional", "correlation", "256"],
        ),
        ("session.rework", vec!["--actor is optional"]),
        ("goal.define", vec!["--actor is optional"]),
        (
            "goal.revise",
            vec![
                "--actor is optional",
                "--basis-description",
                "--basis-digest",
                "--feedback",
            ],
        ),
        (
            "goal.assess_criterion",
            vec![
                "--evidence and --item are optional and repeatable",
                "at most four",
                "recorded decision-local",
                "resolved",
                "not_applicable",
            ],
        ),
        (
            "outcome.lookup",
            vec![
                "original key and complete canonical request",
                "exact replay",
                "retention",
                "does not prove",
                "external effect",
            ],
        ),
    ] {
        let output = fixture.run(&["--json", "help", topic].map(str::to_owned));
        assert!(output.status.success(), "{topic}: {output:?}");
        let value = one_json(&output);
        assert_eq!(value["command"], "help");
        let text = value["result"]["text"].as_str().unwrap();
        for phrase in phrases {
            assert!(text.contains(phrase), "{topic}: missing {phrase}");
        }
    }
}

#[test]
fn hands001_invalid_syntax_identifies_the_route_or_trusted_label() {
    let fixture = Fixture::new();
    for (arguments, message) in [
        (
            vec!["--json", "archive", "show", "--session", "x"],
            "unknown argument for archive show; run podway help archive show",
        ),
        (
            vec!["--json", "status", "--timeout", "banana"],
            "invalid value for --timeout <DURATION>",
        ),
    ] {
        let output = fixture.run(
            &arguments
                .iter()
                .map(|arg| (*arg).to_owned())
                .collect::<Vec<_>>(),
        );
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert!(output.stderr.is_empty(), "{arguments:?}");
        let error = one_json(&output);
        assert_eq!(error["code"], "REQUEST_INVALID");
        assert_eq!(error["retryable"], false);
        assert_eq!(error["details"], json!({}));
        assert_eq!(error["message"], message);
    }
}

#[test]
fn hands001_hidden_completion_route_uses_the_generic_refusal() {
    let fixture = Fixture::new();
    let output = fixture.run(&["--json", "__complete", "--private-value"].map(str::to_owned));
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stderr.is_empty());
    let error = one_json(&output);
    assert_eq!(error["command"], "__complete");
    assert_eq!(error["code"], "REQUEST_INVALID");
    assert_eq!(error["exit_code"], 2);
    assert_eq!(error["retryable"], false);
    assert_eq!(error["details"], json!({}));
    assert_eq!(error["message"], "invalid command syntax");
}

#[test]
fn calls002_missing_required_diagnostics_use_trusted_labels_and_keep_error_contracts() {
    let fixture = Fixture::new();
    for (arguments, route, label) in [
        (
            vec!["start", "--preset", "small-change-v2"],
            "session.start",
            "--task <TITLE>",
        ),
        (vec!["preset", "show"], "preset.show", "<NAME>"),
        (vec!["decide"], "session.decide", "--option <ID>"),
        (vec!["procedure", "graph"], "procedure.graph", "<FILE>"),
        (vec!["start"], "session.start", "--preset <PRESET>"),
        (vec!["set", "--", "private-value"], "item.set", "<VALUE>"),
        (
            vec!["start", "--preset", "private-value"],
            "session.start",
            "--task <TITLE>",
        ),
    ] {
        let mut argv = arguments
            .iter()
            .map(|value| value.to_string())
            .collect::<Vec<_>>();
        argv.push("--json".to_owned());
        // JSON after the literal delimiter is a positional value, so select it before `--`.
        if arguments.contains(&"--") {
            argv.pop();
            argv.insert(0, "--json".to_owned());
        }
        let output = fixture.run(&argv);
        assert_eq!(output.status.code(), Some(2), "{argv:?}: {output:?}");
        assert!(output.stderr.is_empty(), "{argv:?}: {output:?}");
        let error = one_json(&output);
        assert_eq!(error["code"], "REQUEST_INVALID", "{argv:?}");
        assert_eq!(error["command"], route, "{argv:?}");
        assert_eq!(error["details"], json!({}), "{argv:?}");
        assert_eq!(error["exit_code"], 2, "{argv:?}");
        assert_eq!(error["retryable"], false, "{argv:?}");
        assert_eq!(
            error["message"],
            format!("missing required argument: {label}"),
            "{argv:?}"
        );
        assert!(!String::from_utf8_lossy(&output.stdout).contains("private-value"));
    }
    for (arguments, message) in [
        (
            vec!["status", "--private-value", "--json"],
            "unknown argument for status; run podway help status",
        ),
        (
            vec!["start", "--preset", "private-value", "--unknown", "--json"],
            "unknown argument for start; run podway help start",
        ),
        (
            vec!["--json", "--contract-generation"],
            "invalid value for --contract-generation <1|2>",
        ),
        (
            vec![
                "decide",
                "--option",
                "private-value",
                "--reason",
                "safe",
                "--if-goal-revision",
                "private-value",
                "--json",
            ],
            "invalid value for --if-goal-revision <N>",
        ),
        (
            vec!["start", "--unknown", "--account", "private-value", "--json"],
            "unknown argument for start; run podway help start",
        ),
        (vec!["--json", "--private-value"], "invalid command syntax"),
    ] {
        let output = fixture.run(
            &arguments
                .iter()
                .map(|value| value.to_string())
                .collect::<Vec<_>>(),
        );
        assert_eq!(output.status.code(), Some(2), "{arguments:?}: {output:?}");
        let error = one_json(&output);
        assert_eq!(error["message"], message, "{arguments:?}");
        assert!(output.stderr.is_empty());
        assert_eq!(error["code"], "REQUEST_INVALID");
        assert_eq!(error["details"], json!({}));
        assert_eq!(error["exit_code"], 2);
        assert_eq!(error["retryable"], false);
        assert!(!String::from_utf8_lossy(&output.stdout).contains("private-value"));
    }
    let output = fixture.run(
        &[
            "--idempotency-key",
            "--json",
            "start",
            "--preset",
            "private-value",
        ]
        .map(str::to_owned),
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("missing required argument: --task <TITLE>"));
    assert!(!error.contains("private-value"));
    let literal = fixture.run(&["set", "--", "--json"].map(str::to_owned));
    assert_eq!(literal.status.code(), Some(2));
    assert!(literal.stdout.is_empty());
    assert!(
        String::from_utf8(literal.stderr)
            .unwrap()
            .contains("missing required argument: <VALUE>")
    );
    let retired = fixture.run(&["daemon", "--json"].map(str::to_owned));
    assert_eq!(one_json(&retired)["code"], "COMMAND_RETIRED");
}

#[test]
fn calls002_help_usage_distinguishes_global_options_and_key_owners() {
    let fixture = Fixture::new();
    for topic in [
        "preset.show",
        "procedure.graph",
        "session.start",
        "workspace.show",
        "workspace.repair",
        "workspace.remove",
        "session.observe",
        "item.record_many",
        "delegation.accept",
        "goal.assess_criteria",
        "outcome.lookup",
    ] {
        let output = fixture.run(&["--json", "help", topic].map(str::to_owned));
        assert!(output.status.success(), "{topic}: {output:?}");
        let envelope = one_json(&output);
        assert_eq!(envelope["command"], "help");
        let text = envelope["result"]["text"].as_str().unwrap();
        if let Some(command) = topic.strip_prefix("workspace.") {
            let words = fixture.run(&["--json", "help", "workspace", command].map(str::to_owned));
            assert!(words.status.success(), "{topic}: {words:?}");
            let word_help = one_json(&words);
            assert_eq!(word_help["command"], "help");
            assert_eq!(word_help["result"]["topic"], format!("workspace {command}"));
            assert_eq!(word_help["result"]["text"], text, "{topic}");
        }
        let usage = text
            .lines()
            .find(|line| line.starts_with("  podway "))
            .unwrap();
        for flag in [
            "--json",
            "--quiet",
            "--no-color",
            "--contract-generation <1|2>",
        ] {
            assert_eq!(
                usage.matches(flag).count(),
                1,
                "{topic}: expected one {flag}: {usage}"
            );
        }
        if topic.starts_with("preset.") || topic.starts_with("procedure.") {
            for flag in [
                "--worktree",
                "--timeout",
                "--idempotency-key",
                "--if-workspace-uuid",
            ] {
                assert!(
                    !text.contains(flag),
                    "{topic}: non-applicable {flag}: {text}"
                );
            }
        } else {
            assert!(usage.contains("--worktree"), "{topic}: {usage}");
            assert!(usage.contains("--timeout"), "{topic}: {usage}");
        }
        if matches!(topic, "workspace.repair" | "workspace.remove") {
            assert!(
                usage.contains("--idempotency-key <KEY>"),
                "{topic}: missing caller-owned key: {usage}"
            );
            assert!(
                text.contains("Automation mutations require a caller-owned --idempotency-key"),
                "{topic}"
            );
            assert!(
                text.contains("Interactive mutations may omit it to generate a UUID-v4 key"),
                "{topic}"
            );
        }
        if topic == "workspace.show" {
            assert!(!usage.contains("--idempotency-key"));
            assert!(!text.contains("Automation mutations"));
            assert!(!text.contains("Interactive mutations"));
        }
        if topic == "session.start" {
            assert!(usage.contains("--idempotency-key"));
            assert!(text.contains("Automation mutations require a caller-owned --idempotency-key"));
            assert!(text.contains("dry-run"));
            assert!(text.contains("interactive"));
        }
        if matches!(
            topic,
            "item.record_many" | "delegation.accept" | "goal.assess_criteria"
        ) {
            assert!(!usage.contains("--idempotency-key"));
            assert!(text.contains("stdin owns the key and fences"));
        }
        if topic == "session.observe" {
            assert!(!usage.contains("--idempotency-key"));
        }
        if topic == "outcome.lookup" {
            assert!(usage.contains("--idempotency-key"));
            assert!(text.contains("Lookup requires its key even though it is read-only"));
        }
    }
    for command in ["show", "repair", "remove"] {
        let output =
            fixture.run(&["workspace", command, "--private-value", "--json"].map(str::to_owned));
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stderr.is_empty());
        let error = one_json(&output);
        assert_eq!(error["command"], format!("workspace.{command}"));
        assert_eq!(error["code"], "REQUEST_INVALID");
        assert_eq!(
            error["message"],
            format!(
                "unknown argument for workspace {command}; run podway help workspace {command}"
            )
        );
        assert_eq!(error["details"], json!({}));
        assert_eq!(error["exit_code"], 2);
        assert_eq!(error["retryable"], false);
    }
}

#[test]
fn v2dfc011_json_write_failure_returns_a_valid_internal_error() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let directory = fixture.root.join("read-only");
    fs::create_dir(&directory).unwrap();
    // Use valid but noncanonical YAML so formatting reaches the write boundary.
    let scaffold = fixture.run(&["procedure".into(), "scaffold".into()]);
    assert!(scaffold.status.success());
    let source = String::from_utf8(scaffold.stdout)
        .unwrap()
        .replace("version: \"1\"", "version: '1'");
    fs::write(directory.join("procedure.yaml"), source).unwrap();
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o555)).unwrap();
    let output = fixture.run(&[
        "procedure".into(),
        "format".into(),
        "read-only/procedure.yaml".into(),
        "--write".into(),
        "--json".into(),
    ]);
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(output.status.code(), Some(6), "{output:?}");
    let error = one_json(&output);
    assert_eq!(error["code"], "INTERNAL_ERROR");
    assert_eq!(
        error["details"]["schema"],
        "podway.internal-error-details/v2"
    );
    assert!(output.stderr.is_empty(), "{output:?}");
}

#[test]
fn v2dfc011_deleted_current_directory_returns_a_valid_internal_error() {
    use std::{
        ffi::CString,
        os::unix::{ffi::OsStrExt, process::CommandExt},
        process::{Command, Stdio},
    };

    let fixture = Fixture::new();
    let directory = fixture.root.join("deleted-cwd");
    fs::create_dir(&directory).unwrap();
    let path = CString::new(directory.as_os_str().as_bytes()).unwrap();
    let mut command = Command::new(super::cli_fixture::podway_binary());
    command
        .args(["--json", "status"])
        .current_dir(&directory)
        .env_remove("HOME")
        .env_remove("XDG_CONFIG_HOME")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Only the async-signal-safe syscall runs between fork and exec. The parent
    // keeps its working directory; the fixture owns this empty directory.
    unsafe {
        command.pre_exec(move || {
            if nix::libc::rmdir(path.as_ptr()) == 0 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        });
    }
    let output = super::cli_fixture::bounded_output(
        super::cli_fixture::GuardedChild::new(command.spawn().unwrap()),
        &["deleted cwd"],
    );
    assert_eq!(output.status.code(), Some(6), "{output:?}");
    assert_eq!(one_json(&output)["code"], "INTERNAL_ERROR");
    assert!(output.stderr.is_empty(), "{output:?}");
}

#[test]
fn v2dfc011_late_json_usage_errors() {
    let fixture = Fixture::new();
    for arguments in [
        vec!["unknown", "--json"],
        vec!["status", "--unknown", "--json"],
        vec!["status", "-x", "--json"],
    ] {
        let output = fixture.cli.raw_output(&arguments);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert_eq!(one_json(&output)["code"], "REQUEST_INVALID");
        assert!(output.stderr.is_empty(), "{output:?}");
    }
    for arguments in [
        vec!["unknown", "--", "--json"],
        vec!["status", "--unknown", "--", "--json"],
        vec!["status", "-x", "--", "--json"],
        vec!["status", "--unknown", "--idempotency-key", "--json"],
    ] {
        let output = fixture.cli.raw_output(&arguments);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        assert!(!output.stderr.is_empty(), "{output:?}");
    }
}

#[test]
fn v2dfc011_retired_family_help_and_catalog_identity() {
    let fixture = Fixture::new();
    for topic in [
        "daemon",
        "runtime",
        "runtime.reset",
        "workspace.mode",
        "job",
    ] {
        let output = fixture.cli.output(&["help", topic]);
        assert!(output.status.success(), "{topic}: {output:?}");
        assert!(
            one_json(&output)["result"]["text"]
                .as_str()
                .unwrap()
                .contains("retired")
        );
    }
    let table: Value = serde_json::from_str(include_str!(
        "../../../assets/specifications/retired-commands-v1.json"
    ))
    .unwrap();
    for arguments in [
        vec!["daemon", "mystery"],
        vec!["runtime", "reset", "mystery"],
        vec!["workspace", "mode", "mystery"],
    ] {
        let output = fixture.cli.output(&arguments);
        let error = one_json(&output);
        assert_eq!(error["code"], "COMMAND_RETIRED");
        assert!(
            table["commands"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["command"] == error["details"]["retired"])
        );
    }
}

#[test]
fn v2dfc003_reserved_output_preserves_large_admitted_procedure_show() {
    let fixture = Fixture::new();
    let definitions = (0..128)
        .map(|index| {
            (
                format!("d{index:04}"),
                json!({
                    "type": "action",
                    "title": "Work",
                    "description": "a".repeat(1_000),
                    "intent": "Record a value.",
                    "items": [{"id": "value", "type": "text", "prompt": "Value?", "required": false}],
                }),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    let source = json!({
        "schema": "podway.procedure/v3",
        "id": "large-projection",
        "version": "1",
        "name": "Large projection",
        "purpose": "Preserve the admitted canonical projection.",
        "node_definitions": definitions,
        "graph": {
            "entry": "work",
            "nodes": [
                {"id": "work", "use": "d0000", "next": "finish"},
                {"id": "finish", "use": "d0001", "terminal": true},
            ],
        },
        "execution_group": {"anchor":"work","success_return":"finish","plan_inputs":[],"result_items":[],"replan_decisions":[]}
    });
    let path = fixture.root.join("large-projection.json");
    fs::write(&path, serde_json::to_vec(&source).unwrap()).unwrap();
    let output = fixture.run(&[
        "--json".to_owned(),
        "procedure".to_owned(),
        "show".to_owned(),
        path.display().to_string(),
    ]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let envelope = one_json(&output);
    assert_eq!(envelope["schema"], "podway.output/v4");
    assert_eq!(envelope["command"], "procedure.show");
    let canonical = envelope["result"]["canonical_json"].as_str().unwrap();
    assert!(canonical.len() > 65_536);
    podway_core::verify_canonical_json_v1(canonical.as_bytes()).unwrap();
    assert!(output.stdout.len() < podway_protocol::MAX_DIRECT_OUTPUT_BYTES_V1);
    assert!(podway_protocol::validate_daemon_free_document_v1(
        "podway.output/v4",
        &envelope
    ));
}

#[test]
fn v2grd006_procedure_preview_preserves_typed_guards_in_schema_valid_json() {
    let fixture = Fixture::new();
    let source = include_str!("../../../assets/presets/small-change-default-v3.yaml");
    fs::write(fixture.root.join("typed-guards.yaml"), source).unwrap();
    let preview = fixture
        .cli
        .run(&["procedure", "preview", "typed-guards.yaml"]);
    let shown = fixture
        .cli
        .run(&["procedure", "show", "typed-guards.yaml", "--canonical"]);
    let graph = fixture.cli.run(&[
        "procedure",
        "graph",
        "typed-guards.yaml",
        "--format",
        "json",
    ]);
    for envelope in [&preview, &shown, &graph] {
        assert_eq!(
            envelope["result"]["schema"],
            "podway.successor-authoring-result/v1"
        );
        assert!(decode_result_schema_contract_v2(&envelope["result"]).is_some());
        assert_eq!(envelope["result"]["digest"], preview["result"]["digest"]);
    }
    assert_eq!(preview["result"]["graph"], graph["result"]["projection"]);
    let document: Value =
        serde_json::from_str(shown["result"]["canonical_json"].as_str().unwrap()).unwrap();
    let definitions = document["node_definitions"].as_object().unwrap();
    let replan = definitions
        .values()
        .filter_map(|value| value["options"].as_array())
        .flatten()
        .find(|option| option["id"] == "replan")
        .unwrap();
    assert_eq!(
        replan["guards"][2],
        json!({
            "evidence":{"scope":"local","node":"assess-review","item":"assessment-score"},
            "at_least":80
        })
    );
    let score = definitions
        .values()
        .filter_map(|value| value["items"].as_array())
        .flatten()
        .find(|item| item["id"] == "assessment-score")
        .unwrap();
    assert_eq!(score["type"], "integer");
    assert!(preview["result"].get("start_argv").is_none());
}

#[test]
fn v2sdg006_delegated_group_preview_and_graph_keep_exact_scope_and_declared_order() {
    let fixture = Fixture::new();
    let work = json!({"type":"action","title":"Work","intent":"Review the result."});
    let delegation = json!({
        "binding_ref":"local-specialist","role_ref":"reviewer","max_rounds":3,
        "role_snapshot_digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "after_accept":"retain"
    });
    let source = json!({
        "schema":"podway.execution-group/v1","id":"delegated-preview","version":"1",
        "name":"Delegated preview","purpose":"Exercise the opted-in group placements.",
        "node_definitions":{"work":work},
        "graph":{"entry":"z-first","nodes":[
            {"id":"z-first","use":"work","next":"a-second","delegation":delegation},
            {"id":"a-second","use":"work","terminal":true,"delegation":delegation}
        ]},
        "plan_inputs":[]
    });
    fs::write(fixture.root.join("delegated.json"), source.to_string()).unwrap();
    let preview = fixture.cli.run(&["procedure", "preview", "delegated.json"]);
    let graph = fixture
        .cli
        .run(&["procedure", "graph", "delegated.json", "--format", "json"]);
    let mermaid = fixture.cli.run(&[
        "procedure",
        "graph",
        "delegated.json",
        "--format",
        "mermaid",
    ]);
    assert_eq!(preview["result"]["graph"], graph["result"]["projection"]);
    assert_eq!(mermaid["result"]["digest"], graph["result"]["digest"]);
    let rendered = mermaid["result"]["projection"].as_str().unwrap();
    assert!(rendered.contains("flowchart"));
    assert!(rendered.contains("z-first") && rendered.contains("a-second"));
    let shown = fixture
        .cli
        .run(&["procedure", "show", "delegated.json", "--canonical"]);
    let admitted: Value =
        serde_json::from_str(shown["result"]["canonical_json"].as_str().unwrap()).unwrap();
    let nodes = admitted["graph"]["nodes"].as_array().unwrap();
    assert_eq!(nodes[0]["id"], "z-first");
    assert_eq!(nodes[1]["id"], "a-second");
    for node in nodes {
        assert_eq!(node["delegation"], delegation);
    }

    let mut invalid = source.clone();
    invalid["graph"]["nodes"][1]["use"] = json!("unknown-definition");
    fs::write(fixture.root.join("invalid.json"), invalid.to_string()).unwrap();
    let error = fixture
        .cli
        .output(&["procedure", "preview", "invalid.json"]);
    assert_eq!(error.status.code(), Some(1));
    let rejected = one_json(&error);
    assert_eq!(
        rejected["result"]["schema"],
        "podway.successor-authoring-result/v1"
    );
    assert_eq!(
        rejected["result"]["diagnostics"].as_array().unwrap().len(),
        1
    );
    assert!(rejected["result"].get("digest").is_none());
    assert!(!fixture.root.join(".podway").exists());
}

#[test]
fn v2_grammar_rejects_invalid_shapes_before_workspace_execution() {
    let invalid = [
        vec!["goal", "define", "--goal", "Missing criteria."],
        vec!["goal", "define", "--criterion", "tested=Tests pass."],
        vec![
            "goal",
            "define",
            "--goal",
            "Bad criterion.",
            "--criterion",
            "missing-equals",
        ],
        vec![
            "goal",
            "define",
            "--goal",
            "Duplicate criteria.",
            "--criterion",
            "tested=First.",
            "--criterion",
            "tested=Second.",
        ],
        vec![
            "goal",
            "assess-criterion",
            "tested",
            "--status",
            "unknown",
            "--reason",
            "no",
        ],
        vec![
            "goal",
            "assess-criterion",
            "tested",
            "--status",
            "not_applicable",
            "--reason",
            "superseded",
            "--evidence",
            "test",
        ],
        vec![
            "goal",
            "assess-criterion",
            "tested",
            "--status",
            "satisfied",
            "--reason",
            "too many citations",
            "--evidence",
            "one",
            "--evidence",
            "two",
            "--evidence",
            "three",
            "--item",
            "four",
            "--item",
            "five",
        ],
        vec!["status", "--history-before", "3"],
        vec!["status", "--verbose", "--history-before", "0"],
        vec![
            "status",
            "--verbose",
            "--history-before",
            "18446744073709551616",
        ],
        vec![
            "status",
            "--verbose",
            "--history-before",
            "3",
            "--wait-for-idle",
            "--compact",
        ],
        vec!["goal", "unknown"],
    ];
    for command in invalid {
        let fixture = Fixture::new();
        let arguments = command.into_iter().map(str::to_owned).collect::<Vec<_>>();
        let output = fixture.run(&arguments);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}: {output:?}");
    }
}

#[test]
fn help_and_every_completion_target_publish_the_scoped_routes_and_flags() {
    let fixture = Fixture::new();
    let overview = fixture.run(&["--json".to_owned(), "help".to_owned()]);
    assert!(overview.status.success(), "{overview:?}");
    assert!(
        one_json(&overview)["result"]["text"]
            .as_str()
            .unwrap()
            .contains("outcome lookup")
    );
    assert!(
        one_json(&overview)["result"]["text"]
            .as_str()
            .unwrap()
            .contains("analysis-v3")
    );
    assert!(
        one_json(&overview)["result"]["text"]
            .as_str()
            .unwrap()
            .contains("small-change-v3")
    );
    for topic in [
        "session.status",
        "session.observe",
        "session.context",
        "session.begin",
        "session.terminal_disposition",
        "session.reset",
        "session.decide",
        "session.rework",
        "delegation.package",
        "delegation.accept",
        "delegation.receipt",
        "goal.define",
        "goal.revise",
        "goal.assess_criterion",
        "goal.assess_criteria",
        "outcome.lookup",
    ] {
        let fixture = Fixture::new();
        let output = fixture.run(&["--json".to_owned(), "help".to_owned(), topic.to_owned()]);
        assert!(output.status.success(), "{topic}: {output:?}");
        assert!(
            one_json(&output)["result"]["text"]
                .as_str()
                .unwrap()
                .contains("Usage:")
        );
    }
    let accept_help = fixture.run(&[
        "--json".to_owned(),
        "help".to_owned(),
        "delegation.accept".to_owned(),
    ]);
    let guidance = one_json(&accept_help)["result"]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(guidance.contains("accept --stdin [--json]"));
    assert!(guidance.contains("Record final action evidence and settle the worker"));
    assert!(guidance.contains("outcome lookup with the same key"));
    for (topic, usage) in [
        ("delegation.package", "delegation package [--json]"),
        (
            "delegation.receipt",
            "delegation receipt --session <uuid> --attempt <uuid> [--json] [--if-workspace-uuid <uuid>]",
        ),
    ] {
        let output = fixture.run(&["--json".to_owned(), "help".to_owned(), topic.to_owned()]);
        assert!(output.status.success(), "{topic}: {output:?}");
        assert!(
            one_json(&output)["result"]["text"]
                .as_str()
                .unwrap()
                .contains(usage),
            "{topic} help omits {usage}"
        );
    }
    let fixture = Fixture::new();
    let replacement = fixture.run(&[
        "--json".to_owned(),
        "help".to_owned(),
        "session.start_replace".to_owned(),
    ]);
    assert!(replacement.status.success(), "{replacement:?}");
    let replacement_help = one_json(&replacement)["result"]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(replacement_help.contains("session.start_replace"));
    assert!(replacement_help.contains("--on-existing preserve|delete"));
    assert!(!replacement_help.contains("--goal"));
    for shell in ["bash", "zsh", "fish"] {
        let fixture = Fixture::new();
        let output = fixture.run(&["completions".to_owned(), shell.to_owned()]);
        assert!(output.status.success(), "{shell}: {output:?}");
        let script = String::from_utf8(output.stdout).expect("completion must be UTF-8");
        for token in [
            "archive",
            "session-id",
            "history-before",
            "observe",
            "begin",
            "disposition",
            "on-existing",
            "supersede-reason",
            "progress-summary",
            "decide",
            "rework",
            "goal",
            "assess-criterion",
            "assess-criteria",
            "if-goal-revision",
            "if-cursor",
            "group activate",
            "history attempts",
            "context show",
            "definition-digest",
            "analysis-v3",
            "small-change-v3",
            "evidence",
            "delegation package",
            "delegation accept",
            "delegation receipt",
            "page-token",
            "outcome lookup",
        ] {
            assert!(script.contains(token), "{shell} completion omits {token}");
        }
        for flag in ["session", "attempt", "stdin"] {
            let rendered = if shell == "fish" {
                format!("-l {flag}")
            } else {
                format!("--{flag}")
            };
            assert!(
                script.contains(&rendered),
                "{shell} completion omits {rendered}"
            );
        }
        for removed in [
            "procedure convert",
            "docs-only",
            "values='sw-dev'",
            "values='bug-fix'",
        ] {
            assert!(
                !script.contains(removed),
                "{shell} completion retains removed v1 surface {removed}"
            );
        }
        assert!(
            !script
                .split(|character: char| {
                    !(character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
                })
                .any(|token| token == "analysis"),
            "{shell} completion retains the removed standalone analysis route"
        );
    }
}

#[test]
fn top_level_help_flags_alias_the_canonical_help_command_only() {
    let canonical = Fixture::new().run(&["help".to_owned()]);
    assert!(canonical.status.success(), "{canonical:?}");

    for alias in ["-h", "--help"] {
        let output = Fixture::new().run(&[alias.to_owned()]);
        assert!(output.status.success(), "{alias}: {output:?}");
        assert_eq!(output.stdout, canonical.stdout, "{alias}");
        assert!(output.stderr.is_empty(), "{alias}: {output:?}");
    }
    let no_color = Fixture::new().run(&["--no-color".to_owned(), "--help".to_owned()]);
    assert!(no_color.status.success(), "{no_color:?}");
    assert_eq!(no_color.stdout, canonical.stdout);
    let quiet = Fixture::new().run(&["--quiet".to_owned(), "-h".to_owned()]);
    assert!(quiet.status.success(), "{quiet:?}");
    assert!(quiet.stdout.is_empty(), "{quiet:?}");
    assert!(quiet.stderr.is_empty(), "{quiet:?}");

    for arguments in [
        vec!["--json".to_owned(), "-h".to_owned()],
        vec!["--help".to_owned(), "--json".to_owned()],
    ] {
        let output = Fixture::new().run(&arguments);
        assert!(output.status.success(), "{arguments:?}: {output:?}");
        let envelope = one_json(&output);
        assert_eq!(envelope["command"], "help");
        assert_eq!(envelope["result"]["topic"], Value::Null);
        assert!(
            envelope["result"]["text"]
                .as_str()
                .unwrap()
                .contains("podway --help")
        );
    }

    for arguments in [
        vec!["status".to_owned(), "--help".to_owned()],
        vec!["--help".to_owned(), "status".to_owned()],
    ] {
        let output = Fixture::new().run(&arguments);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}: {output:?}");
    }
}

#[test]
fn guide003_help_topics_resolve_command_words_and_groups() {
    let executable: &[(&[&str], &str)] = &[
        (&["help"], "help"),
        (&["version"], "version"),
        (&["completions"], "completions"),
        (&["procedure", "validate"], "procedure.validate"),
        (&["procedure", "show"], "procedure.show"),
        (&["procedure", "format"], "procedure.format"),
        (&["procedure", "vet"], "procedure.vet"),
        (&["procedure", "graph"], "procedure.graph"),
        (&["procedure", "preview"], "procedure.preview"),
        (&["procedure", "lint"], "procedure.lint"),
        (&["procedure", "check"], "procedure.check"),
        (&["procedure", "scaffold"], "procedure.scaffold"),
        (&["preset", "list"], "preset.list"),
        (&["preset", "show"], "preset.show"),
        (&["preset", "explain"], "preset.explain"),
        (&["init"], "workspace.init"),
        (&["doctor"], "workspace.doctor"),
        (&["workspace", "show"], "workspace.show"),
        (&["workspace", "repair"], "workspace.repair"),
        (&["workspace", "remove"], "workspace.remove"),
        (&["start"], "session.start"),
        (&["begin"], "session.begin"),
        (&["status"], "session.status"),
        (&["next"], "session.next"),
        (&["observe"], "session.observe"),
        (&["evidence", "read"], "evidence.read"),
        (&["delegation", "package"], "delegation.package"),
        (&["delegation", "accept"], "delegation.accept"),
        (&["delegation", "receipt"], "delegation.receipt"),
        (&["complete"], "session.complete"),
        (&["decide"], "session.decide"),
        (&["rework"], "session.rework"),
        (&["goal", "define"], "goal.define"),
        (&["goal", "revise"], "goal.revise"),
        (&["goal", "assess-criterion"], "goal.assess_criterion"),
        (&["goal", "assess-criteria"], "goal.assess_criteria"),
        (&["skip"], "session.skip"),
        (&["retry"], "session.retry"),
        (&["block"], "session.block"),
        (&["unblock"], "session.unblock"),
        (&["cancel"], "session.cancel"),
        (
            &["disposition", "handed-off"],
            "session.terminal_disposition",
        ),
        (
            &["disposition", "not-required"],
            "session.terminal_disposition",
        ),
        (&["archive"], "session.archive"),
        (&["archive", "list"], "session.archive_list"),
        (&["archive", "show"], "session.archive_show"),
        (&["archive", "purge"], "session.archive_purge"),
        (&["reset"], "session.reset"),
        (&["check"], "item.check"),
        (&["uncheck"], "item.uncheck"),
        (&["set"], "item.set"),
        (&["add"], "item.add"),
        (&["remove"], "item.remove"),
        (&["attach"], "item.attach"),
        (&["clear"], "item.clear"),
        (&["record"], "item.record_many"),
        (&["outcome", "lookup"], "outcome.lookup"),
    ];
    let fixture = Fixture::new();
    for (words, _route) in executable {
        let mut arguments = vec!["--json".to_owned(), "help".to_owned()];
        arguments.extend(words.iter().map(|word| word.to_string()));
        let output = fixture.run(&arguments);
        assert_eq!(output.status.code(), Some(0), "{arguments:?}: {output:?}");
        let envelope = one_json(&output);
        assert_eq!(envelope["command"], "help", "{words:?}");
        assert_eq!(envelope["result"]["topic"], words.join(" "), "{words:?}");
        let help = envelope["result"]["text"].as_str().unwrap();
        assert!(help.contains("Usage:"), "{words:?}");
        if *words == ["procedure", "vet"] {
            assert!(help.contains("Procedure v3"));
            assert!(help.contains("Execution Group v1"));
        }
    }

    let group_children: &[(&str, &[(&str, &str)])] = &[
        (
            "goal",
            &[
                ("goal define", "goal.define"),
                ("goal revise", "goal.revise"),
                ("goal assess-criterion", "goal.assess_criterion"),
                ("goal assess-criteria", "goal.assess_criteria"),
            ],
        ),
        (
            "disposition",
            &[
                ("disposition handed-off", "session.terminal_disposition"),
                ("disposition not-required", "session.terminal_disposition"),
            ],
        ),
        ("outcome", &[("outcome lookup", "outcome.lookup")]),
    ];
    for (group, children) in group_children {
        let output = fixture.run(&["--json".to_owned(), "help".to_owned(), group.to_string()]);
        assert_eq!(output.status.code(), Some(0), "{group}: {output:?}");
        let envelope = one_json(&output);
        assert_eq!(envelope["result"]["topic"], *group, "{group}");
        let text = envelope["result"]["text"].as_str().unwrap();
        assert!(
            text.starts_with(&format!("{group} command group:")),
            "{group}"
        );
        for (words, route) in *children {
            assert!(text.contains(&format!("{words} -> {route}")), "{group}");
        }
    }

    let replacement = fixture.run(&[
        "--json".to_owned(),
        "help".to_owned(),
        "session.start_replace".to_owned(),
    ]);
    assert_eq!(replacement.status.code(), Some(0), "{replacement:?}");
    let replacement = one_json(&replacement);
    assert_eq!(replacement["result"]["topic"], "session.start_replace");
    assert!(
        replacement["result"]["text"]
            .as_str()
            .unwrap()
            .contains("--on-existing preserve|delete")
    );
    let reset_all = fixture.run(&[
        "--json".to_owned(),
        "help".to_owned(),
        "workspace.reset_all".to_owned(),
    ]);
    assert_eq!(reset_all.status.code(), Some(0), "{reset_all:?}");
    assert!(
        one_json(&reset_all)["result"]["text"]
            .as_str()
            .unwrap()
            .contains("Usage:")
    );

    let overview = fixture.run(&["--json".to_owned(), "help".to_owned()]);
    let overview_text = one_json(&overview)["result"]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(overview_text.contains("  archive -> session.archive"));
    assert!(overview_text.contains("  archive list -> session.archive_list"));
    assert!(overview_text.contains("  start --on-existing -> session.start_replace"));
    assert!(overview_text.contains("  reset --all -> workspace.reset_all"));
    assert_eq!(one_json(&overview)["result"]["topic"], Value::Null);

    let explicit = fixture.run(&[
        "--json".to_owned(),
        "help".to_owned(),
        "overview".to_owned(),
    ]);
    assert_eq!(explicit.status.code(), Some(0), "{explicit:?}");
    assert_eq!(one_json(&explicit)["result"]["topic"], "overview");

    let unknown = fixture.run(&["--json".to_owned(), "help".to_owned(), "bogus".to_owned()]);
    assert_eq!(unknown.status.code(), Some(2), "{unknown:?}");
    let error = one_json(&unknown);
    assert_eq!(error["code"], "REQUEST_INVALID");
    assert_eq!(error["command"], "help");
    assert!(error["message"].as_str().unwrap().contains("podway help"));
    assert!(unknown.stderr.is_empty(), "{unknown:?}");
}

#[test]
fn bound005_format_write_preserves_permissions_and_canonical_noop() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let fixture = Fixture::new();
    let scaffold = fixture.run(&["procedure".into(), "scaffold".into()]);
    assert!(scaffold.status.success());
    let source = String::from_utf8(scaffold.stdout)
        .unwrap()
        .replace("version: \"1\"", "version: '1'");
    let file = fixture.root.join("procedure.yaml");
    fs::write(&file, source).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o664)).unwrap();
    let args = ["procedure", "format", "procedure.yaml", "--write", "--json"].map(str::to_owned);
    let first = fixture.run(&args);
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    assert_eq!(one_json(&first)["result"]["changed"], true);
    let bytes = fs::read(&file).unwrap();
    let before = fs::metadata(&file).unwrap();
    assert_eq!(before.mode() & 0o7777, 0o664);
    let second = fixture.run(&args);
    assert_eq!(second.status.code(), Some(0), "{second:?}");
    assert_eq!(one_json(&second)["result"]["changed"], false);
    let after = fs::metadata(&file).unwrap();
    assert_eq!(
        (after.ino(), after.mtime(), after.mtime_nsec(), after.mode()),
        (
            before.ino(),
            before.mtime(),
            before.mtime_nsec(),
            before.mode()
        )
    );
    assert_eq!(fs::read(&file).unwrap(), bytes);
    assert!(fs::read_dir(&fixture.root).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".podway-tmp")
    }));
}

#[test]
fn bound005_format_refuses_symlinks_without_changing_the_victim() {
    let fixture = Fixture::new();
    let scaffold = fixture.run(&["procedure".into(), "scaffold".into()]);
    assert!(scaffold.status.success());
    let victim = fixture.root.join("victim.yaml");
    fs::write(&victim, &scaffold.stdout).unwrap();
    let link = fixture.root.join("linked.yaml");
    std::os::unix::fs::symlink("victim.yaml", &link).unwrap();
    let output = fixture.run(&[
        "procedure".into(),
        "format".into(),
        "linked.yaml".into(),
        "--write".into(),
        "--json".into(),
    ]);
    assert_eq!(output.status.code(), Some(5), "{output:?}");
    assert_eq!(one_json(&output)["code"], "PATH_OUTSIDE_WORKTREE");
    assert!(output.stderr.is_empty());
    assert_eq!(fs::read(&victim).unwrap(), scaffold.stdout);
    assert_eq!(fs::read_link(&link).unwrap(), PathBuf::from("victim.yaml"));
    assert!(fs::read_dir(&fixture.root).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".podway-tmp")
    }));
}

#[test]
fn guide002_local_commands_reject_every_worktree_request_option() {
    struct Family {
        argv: &'static [&'static str],
        route: &'static str,
        subject: &'static str,
    }
    let families = [
        Family {
            argv: &["help"],
            route: "help",
            subject: "help runs locally and opens no workspace",
        },
        Family {
            argv: &["version"],
            route: "version",
            subject: "version runs locally and opens no workspace",
        },
        Family {
            argv: &["completions", "bash"],
            route: "completions",
            subject: "completions runs locally and opens no workspace",
        },
        Family {
            argv: &["preset", "list"],
            route: "preset.list",
            subject: "preset commands run locally and open no workspace",
        },
        Family {
            argv: &["procedure", "scaffold"],
            route: "procedure.scaffold",
            subject: "procedure commands run locally and open no workspace",
        },
    ];
    // The ten worktree request options in the fixed reporting order; the
    // --worktree value is the fixture root.
    let options: [(&str, Option<&str>); 10] = [
        ("--worktree", None),
        ("--timeout", Some("5s")),
        ("--idempotency-key", Some("guide002-key")),
        (
            "--if-workspace-uuid",
            Some("1f0e0d0c-0b0a-4908-8706-050403020100"),
        ),
        (
            "--if-session-id",
            Some("1f0e0d0c-0b0a-4908-8706-050403020100"),
        ),
        ("--if-session-revision", Some("12")),
        ("--if-attempt", Some("1f0e0d0c-0b0a-4908-8706-050403020100")),
        ("--if-item-revision", Some("3")),
        ("--if-goal-revision", Some("4")),
        ("--yes", None),
    ];

    fn assert_rejected(
        failures: &mut Vec<String>,
        fixture: &Fixture,
        arguments: &[String],
        expected_command: &str,
        expected_message: &str,
    ) {
        let output = fixture.run(arguments);
        let label = format!("{arguments:?}: ");
        if output.status.code() != Some(2) {
            failures.push(format!(
                "{label}exit was {:?}, stdout {:?}, stderr {:?}",
                output.status.code(),
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            ));
            return;
        }
        let error = one_json(&output);
        for (field, actual, expected) in [
            ("code", error["code"].as_str(), Some("REQUEST_INVALID")),
            ("command", error["command"].as_str(), Some(expected_command)),
            ("message", error["message"].as_str(), Some(expected_message)),
        ] {
            if actual != expected {
                failures.push(format!(
                    "{label}{field} was {actual:?}, expected {expected:?}"
                ));
            }
        }
        if error["retryable"] != json!(false) {
            failures.push(format!("{label}retryable was {}", error["retryable"]));
        }
        if error["exit_code"] != json!(2) {
            failures.push(format!("{label}exit_code was {}", error["exit_code"]));
        }
    }

    let mut failures = Vec::new();
    for family in &families {
        let fixture = Fixture::new();
        for (option, value) in options.iter().copied() {
            let mut arguments = vec!["--json".to_owned()];
            arguments.extend(family.argv.iter().map(|word| (*word).to_owned()));
            arguments.push(option.to_owned());
            if option == "--worktree" {
                arguments.push(fixture.root.display().to_string());
            } else if let Some(value) = value {
                arguments.push(value.to_owned());
            }
            let expected_message = format!("{}; omit {}", family.subject, option);
            assert_rejected(
                &mut failures,
                &fixture,
                &arguments,
                family.route,
                &expected_message,
            );
        }
    }

    // A scrambled supply order still reports the fixed order.
    let fixture = Fixture::new();
    let mut arguments = vec![
        "--json".to_owned(),
        "version".to_owned(),
        "--yes".to_owned(),
        "--if-goal-revision".to_owned(),
        "4".to_owned(),
        "--worktree".to_owned(),
    ];
    arguments.push(fixture.root.display().to_string());
    assert_rejected(
        &mut failures,
        &fixture,
        &arguments,
        "version",
        "version runs locally and opens no workspace; omit --worktree, --if-goal-revision, --yes",
    );

    // Every option at once reports the complete fixed order.
    let fixture = Fixture::new();
    let root = fixture.root.display().to_string();
    let arguments = vec![
        "--json".to_owned(),
        "version".to_owned(),
        "--yes".to_owned(),
        "--if-item-revision".to_owned(),
        "3".to_owned(),
        "--timeout".to_owned(),
        "5s".to_owned(),
        "--if-goal-revision".to_owned(),
        "4".to_owned(),
        "--if-attempt".to_owned(),
        "1f0e0d0c-0b0a-4908-8706-050403020100".to_owned(),
        "--worktree".to_owned(),
        root,
        "--if-session-revision".to_owned(),
        "12".to_owned(),
        "--idempotency-key".to_owned(),
        "guide002-key".to_owned(),
        "--if-workspace-uuid".to_owned(),
        "1f0e0d0c-0b0a-4908-8706-050403020100".to_owned(),
        "--if-session-id".to_owned(),
        "1f0e0d0c-0b0a-4908-8706-050403020100".to_owned(),
    ];
    assert_rejected(
        &mut failures,
        &fixture,
        &arguments,
        "version",
        "version runs locally and opens no workspace; omit --worktree, --timeout, --idempotency-key, --if-workspace-uuid, --if-session-id, --if-session-revision, --if-attempt, --if-item-revision, --if-goal-revision, --yes",
    );

    // The rejection precedes every other local failure, including the
    // "version --identity requires --json" check.
    let fixture = Fixture::new();
    let mut arguments = vec![
        "--json".to_owned(),
        "version".to_owned(),
        "--identity".to_owned(),
        "--worktree".to_owned(),
    ];
    arguments.push(fixture.root.display().to_string());
    assert_rejected(
        &mut failures,
        &fixture,
        &arguments,
        "version",
        "version runs locally and opens no workspace; omit --worktree",
    );
    let fixture = Fixture::new();
    let mut arguments = vec![
        "version".to_owned(),
        "--identity".to_owned(),
        "--worktree".to_owned(),
    ];
    arguments.push(fixture.root.display().to_string());
    let output = fixture.run(&arguments);
    let stderr = "error: version runs locally and opens no workspace; omit --worktree\n";
    if output.status.code() != Some(2)
        || !output.stdout.is_empty()
        || output.stderr != stderr.as_bytes()
    {
        failures.push(format!(
            "human precedence cell: exit {:?}, stdout {:?}, stderr {:?}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        ));
    }

    assert!(
        failures.is_empty(),
        "GUIDE-002 local-option rejection mismatches:\n{}",
        failures.join("\n")
    );
}

#[test]
fn bound005_fresh_preset_preview_remains_offline() {
    let fixture = Fixture::new();
    let output = fixture.run(
        &[
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Offline preview",
            "--dry-run",
            "--json",
        ]
        .map(str::to_owned),
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let value = one_json(&output);
    assert_eq!(value["result"]["dry_run"], true);
    assert_eq!(value["result"]["session_state"], "prepared");
    assert!(output.stderr.is_empty());
    assert!(!fixture.root.join(".podway").exists());
}

#[test]
fn cntrt002_format_write_emission_overflow_preserves_original_bytes() {
    let fixture = Fixture::new();
    let definitions = (0..podway_core::MAX_NODE_DEFINITIONS_PER_PROCEDURE_V2)
        .map(|index| (format!("d{index:04}"), json!({
            "type": "action", "title": "Work", "intent": "Record a value.",
            "description": "a".repeat(700),
            "items": [{"id": "value", "type": "text", "prompt": "Value?", "required": false}]
        })))
        .collect::<serde_json::Map<_, _>>();
    let source = json!({
        "schema": "podway.procedure/v3", "id": "emission-overflow", "version": "1",
        "name": "Emission overflow", "purpose": "Preserve source after emitted overflow.",
        "node_definitions": definitions,
        "graph": {"entry":"work","nodes":[{"id":"work","use":"d0000","next":"finish"},{"id":"finish","use":"d0001","terminal":true}]},
        "execution_group":{"anchor":"work","success_return":"finish","plan_inputs":[],"result_items":[],"replan_decisions":[]}
    })
    .to_string();
    let admitted = podway_config::execution_groups::parse_successor_document(
        source.as_bytes(),
        podway_config::ProcedureDocumentFormat::Json,
    )
    .and_then(podway_config::execution_groups::validate_successor_definition)
    .unwrap();
    assert!(admitted.canonical_json().as_str().len() <= podway_core::MAX_PROCEDURE_DOCUMENT_BYTES);
    let file = fixture.root.join("overflow.json");
    fs::write(&file, source.as_bytes()).unwrap();
    let output = fixture
        .run(&["procedure", "format", "overflow.json", "--write", "--json"].map(str::to_owned));
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let envelope = one_json(&output);
    assert_eq!(
        envelope["result"]["schema"],
        "podway.successor-authoring-result/v1"
    );
    assert_eq!(
        envelope["result"]["diagnostics"][0]["code"],
        "SOURCE_PROJECTION_BUDGET_EXCEEDED"
    );
    assert_eq!(envelope["result"]["diagnostics"][0]["severity"], "error");
    assert!(
        envelope["result"]["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("canonical source projection exceeds its budget")
    );
    assert!(envelope["result"].get("document").is_none());
    assert_eq!(fs::read(&file).unwrap(), source.as_bytes());
    assert!(fs::read_dir(&fixture.root).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".podway-tmp")
    }));
}

#[test]
fn start_dry_run_procedure_digest_mismatch_returns_schema_valid_recovery_error() {
    let fixture = Fixture::new();
    let source = include_str!("../../../assets/presets/small-change-v3.yaml");
    fs::write(fixture.root.join("procedure.yaml"), source).unwrap();
    let preview = fixture.cli.run(&["procedure", "preview", "procedure.yaml"]);
    let actual_digest = preview["result"]["digest"].as_str().unwrap().to_owned();
    let wrong_digest = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
    assert_ne!(actual_digest, wrong_digest);

    for generation in ["1", "2"] {
        let output = fixture.run(
            &[
                "--json",
                "--contract-generation",
                generation,
                "start",
                "--procedure",
                "procedure.yaml",
                "--expect-procedure-digest",
                wrong_digest,
                "--task",
                "Digest mismatch dry run",
                "--dry-run",
            ]
            .map(str::to_owned),
        );
        assert_eq!(
            output.status.code(),
            Some(4),
            "generation {generation}: {output:?}"
        );
        assert!(
            output.stderr.is_empty(),
            "generation {generation}: {output:?}"
        );
        let error = one_json(&output);
        assert_eq!(
            error["schema"], "podway.error/v2",
            "generation {generation}"
        );
        assert_eq!(error["command"], "session.start", "generation {generation}");
        assert_eq!(
            error["code"], "PROCEDURE_DIGEST_MISMATCH",
            "generation {generation}"
        );
        assert_eq!(error["exit_code"], 4, "generation {generation}");
        assert_eq!(error["retryable"], false, "generation {generation}");
        assert_eq!(
            error["details"],
            json!({
                "schema": "podway.procedure-digest-mismatch-details/v3",
                "expected_procedure_digest": wrong_digest,
                "actual_procedure_digest": actual_digest,
                "recovery": {
                    "action": "refresh_state",
                    "command": "session.observe",
                    "argv": ["podway", "--json", "observe"],
                    "reason": "Read the current committed state before retrying.",
                    "requires_explicit_authorization": false,
                },
            }),
            "generation {generation}"
        );
    }
}
