#![forbid(unsafe_code)]

use std::{
    fs,
    io::Write,
    os::unix::fs::symlink,
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};

use podway_protocol::{
    ERROR_SCHEMA_V2, ErrorEnvelopeV2, MAX_DIRECT_OUTPUT_BYTES_V1, OutputEnvelopeV4,
};
use serde_json::{Value, json};

static FIXTURE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn fixture_root(label: &str) -> std::path::PathBuf {
    let sequence = FIXTURE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let root =
        std::env::temp_dir().join(format!("podway-{label}-{}-{sequence}", std::process::id()));
    fs::create_dir(&root).expect("user-environment fixture must be created");
    root
}

#[test]
fn aut_t_path_invokes_cli_symlink_from_sanitized_arbitrary_directory() {
    let root = fixture_root("path-e2e");
    let bin = root.join("bin");
    let arbitrary = root.join("outside-worktree");
    fs::create_dir(&bin).expect("controlled bin directory must be created");
    fs::create_dir(&arbitrary).expect("arbitrary working directory must be created");
    symlink(env!("CARGO_BIN_EXE_podway"), bin.join("podway"))
        .expect("controlled PATH entry must be a CLI symlink");

    let output = Command::new("podway")
        .args(["--json", "version"])
        .current_dir(&arbitrary)
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .output()
        .expect("controlled PATH must resolve podway");
    assert!(
        output.status.success(),
        "PATH version probe failed: {output:?}"
    );
    assert!(output.stderr.is_empty());
    let envelope: Value =
        serde_json::from_slice(&output.stdout).expect("version output must be JSON");
    assert_eq!(
        envelope,
        serde_json::json!({
            "name": "podway",
            "version": format!("v{}", env!("CARGO_PKG_VERSION")),
        })
    );

    let output = Command::new("podway")
        .arg("version")
        .current_dir(&arbitrary)
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .output()
        .expect("controlled PATH must resolve podway");
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    assert_eq!(
        String::from_utf8(output.stdout).expect("version output must be UTF-8"),
        format!("podway v{}\n", env!("CARGO_PKG_VERSION"))
    );

    let output = Command::new("podway")
        .args(["version", "--json", "--identity"])
        .current_dir(&arbitrary)
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .output()
        .expect("controlled PATH must resolve podway");
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let envelope: Value =
        serde_json::from_slice(&output.stdout).expect("version identity must be JSON");
    assert_eq!(envelope["schema"], "podway.output/v4");
    assert_eq!(envelope["command"], "version");
    assert_eq!(envelope["result"]["schema"], "podway.version-result/v2");
    assert_eq!(
        envelope["result"]["contract_manifest_schema"],
        "podway.contract-manifest/v2"
    );
    assert!(envelope["result"].get("supported_ipc_ids").is_none());
    assert_eq!(envelope["result"].as_object().unwrap().len(), 8);
    podway_protocol::OutputEnvelopeV4::from_value(envelope.clone())
        .expect("version identity satisfies the complete direct output contract");
    assert_eq!(
        envelope["result"]["version"],
        format!("v{}", env!("CARGO_PKG_VERSION"))
    );

    fs::remove_dir_all(root).expect("user-environment fixture must be removed");
}

#[test]
fn panel003_serves_read_profile() {
    let root = fixture_root("panel003-read-profile");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_podway"))
            .args(args)
            .current_dir(&root)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .output()
            .unwrap()
    };
    let success = |args: &[&str]| {
        let output = run(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        assert!(output.stderr.is_empty(), "{args:?}: {output:?}");
        assert!(output.stdout.len() <= MAX_DIRECT_OUTPUT_BYTES_V1);
        let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(output.stdout, format!("{envelope}\n").as_bytes());
        assert_eq!(envelope["command"], "version");
        assert!(envelope.get("workspace").is_none());
        assert!(envelope.get("session").is_none());
        OutputEnvelopeV4::from_value(envelope).unwrap().into_value()["result"].clone()
    };
    let invalid_request = |args: &[&str]| {
        let output = run(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        let error: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(error["schema"], ERROR_SCHEMA_V2);
        assert_eq!(error["code"], "REQUEST_INVALID");
        assert_eq!(error["exit_code"], 2);
        ErrorEnvelopeV2::from_value(error.clone()).unwrap();
        error
    };

    let version = format!("v{}", env!("CARGO_PKG_VERSION"));
    let summary = run(&["version", "--json"]);
    assert!(summary.status.success());
    assert!(summary.stderr.is_empty());
    assert_eq!(
        summary.stdout,
        format!("{{\"name\":\"podway\",\"version\":\"{version}\"}}\n").as_bytes()
    );
    let identity = success(&["version", "--json", "--identity"]);
    assert_eq!(identity["schema"], "podway.version-result/v2");
    assert_eq!(
        identity,
        serde_json::to_value(podway_protocol::build_identity_v1()).unwrap()
    );
    assert_eq!(identity["version"], version);
    let manifest: Value =
        serde_json::from_str(include_str!("../../../contracts/contract-manifest-v2.json")).unwrap();
    assert_eq!(identity["contract_manifest_digest"], manifest["digest"]);

    let profile = success(&["version", "--json", "--read-schemas"]);
    assert_eq!(profile["schema"], "podway.read-profile-result/v1");
    for field in [
        "product",
        "version",
        "contract_manifest_schema",
        "contract_manifest_digest",
    ] {
        assert_eq!(profile[field], identity[field], "{field}");
    }
    for generation in ["1", "2"] {
        assert_eq!(
            success(&[
                "--contract-generation",
                generation,
                "version",
                "--json",
                "--read-schemas"
            ]),
            profile
        );
    }

    let declaration: Value = serde_json::from_str(include_str!(
        "../../../assets/specifications/read-profile-v1.json"
    ))
    .unwrap();
    let generations: Value = serde_json::from_str(include_str!(
        "../../../assets/specifications/contract-generations.json"
    ))
    .unwrap();
    let errors: Value = serde_json::from_str(include_str!(
        "../../../assets/specifications/error-codes.json"
    ))
    .unwrap();
    assert_eq!(
        profile["default_contract_generation"],
        generations["default"]
    );
    let reads = profile["read_schemas"].as_array().unwrap();
    assert_eq!(reads.len(), 36);
    assert_eq!(reads.iter().filter(|row| row["remote"] == true).count(), 15);
    assert!(reads.iter().any(|row| {
        row["route"] == "session.context"
            && row["command"] == "context show"
            && row["remote"] == true
    }));
    assert_eq!(profile["read_schemas"], declaration["read_schemas"]);
    assert!(reads.windows(2).all(|rows| {
        let first = (rows[0]["route"].as_str(), rows[0]["command"].as_str());
        let second = (rows[1]["route"].as_str(), rows[1]["command"].as_str());
        first < second
    }));
    let native_errors = errors["errors"].as_array().unwrap();
    let mut expected_errors = native_errors
        .iter()
        .map(|row| {
            let code = row["code"].as_str().unwrap();
            let action = declaration["error_actions"][code].as_str().unwrap();
            (
                code,
                json!({"code": code, "exit_code": row["exit_code"],
                "action_class": action, "retryable": action == "retry"}),
            )
        })
        .collect::<Vec<_>>();
    expected_errors.sort_unstable_by_key(|(code, _)| *code);
    assert_eq!(expected_errors.len(), 108);
    let errors = profile["errors"].as_array().unwrap();
    assert!(errors.iter().eq(expected_errors.iter().map(|(_, row)| row)));
    assert_eq!(
        errors
            .iter()
            .filter(|row| row["retryable"] == true)
            .map(|row| row["code"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["WORKSPACE_BUSY", "WORKSPACE_MAINTENANCE"]
    );
    let stale = "HISTORY_PAGE_TOKEN_STALE";
    let native = native_errors
        .iter()
        .find(|row| row["code"] == stale)
        .unwrap();
    assert_eq!(native["exit_code"], 4);
    assert_eq!(native["retryable"], true);
    let published = errors.iter().find(|row| row["code"] == stale).unwrap();
    assert_eq!(
        *published,
        json!({"code": stale, "exit_code": 4, "action_class": "refresh", "retryable": false})
    );

    for (args, hint) in [
        (
            &["version", "--read-schemas"][..],
            "--read-schemas requires --json",
        ),
        (
            &["version", "--identity", "--read-schemas"][..],
            "invalid command syntax",
        ),
    ] {
        let refused = run(args);
        assert_eq!(refused.status.code(), Some(2), "{refused:?}");
        assert!(refused.stdout.is_empty());
        let stderr = String::from_utf8(refused.stderr).unwrap();
        assert!(stderr.contains(hint), "{stderr}");
    }
    invalid_request(&["version", "--json", "--identity", "--read-schemas"]);
    for option in [
        "--worktree=/no-worktree",
        "--timeout=1ms",
        "--idempotency-key=panel003",
        "--if-workspace-uuid=00000000-0000-4000-8000-000000000001",
        "--if-session-id=00000000-0000-4000-8000-000000000001",
        "--if-session-revision=1",
        "--if-attempt=00000000-0000-4000-8000-000000000001",
        "--if-item-revision=1",
        "--if-goal-revision=1",
        "--if-cursor=panel003",
        "--yes",
        "--with-observation",
    ] {
        let error = invalid_request(&["version", "--json", "--read-schemas", option]);
        let flag = option.split('=').next().unwrap();
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .contains(&format!("omit {flag}")),
            "{error}"
        );
    }

    let help = run(&["help", "version"]);
    assert!(help.status.success());
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("--read-schemas requires --json and conflicts with --identity")
    );
    for (shell, setup, probe) in [
        (
            "bash",
            "",
            "COMP_WORDS=(podway version --json --read-); COMP_CWORD=3; COMP_LINE='podway version --json --read-'; COMP_POINT=${#COMP_LINE}; _podway; printf '%s\\n' \"${COMPREPLY[@]}\"",
        ),
        (
            "zsh",
            "compdef() { :; }",
            "compadd() { shift; print -rl -- \"$@\"; }; words=(podway version --json --read-); CURRENT=4; _podway",
        ),
        ("fish", "", "complete -C 'podway version --json --read-'"),
    ] {
        let generated = run(&["completions", shell]);
        assert!(generated.status.success(), "{shell}: {generated:?}");
        let script = String::from_utf8(generated.stdout).unwrap();
        let completed = Command::new(shell)
            .args(["-c", &format!("{setup}\n{script}\n{probe}")])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(completed.status.success(), "{shell}: {completed:?}");
        assert!(
            String::from_utf8(completed.stdout)
                .unwrap()
                .lines()
                .any(|line| line.split('\t').next() == Some("--read-schemas")),
            "{shell}"
        );
    }
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    fs::remove_dir(root).unwrap();
}

#[test]
fn generated_shell_grammars_execute_with_nested_route_context() {
    for shell in ["bash", "zsh", "fish"] {
        let available = Command::new(shell)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        assert!(
            available,
            "{shell} is a required completion-test prerequisite"
        );

        let generated = Command::new(env!("CARGO_BIN_EXE_podway"))
            .args(["completions", shell])
            .output()
            .expect("real CLI must generate a completion script");
        assert!(
            generated.status.success(),
            "{shell} completion generation failed"
        );
        assert!(generated.stderr.is_empty());

        let mut parser = Command::new(shell)
            .arg("-n")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("real shell must start");
        parser
            .stdin
            .take()
            .expect("shell stdin must be piped")
            .write_all(&generated.stdout)
            .expect("completion script must reach the shell");
        let parsed = parser
            .wait_with_output()
            .expect("shell result must be readable");
        assert!(
            parsed.status.success(),
            "{shell} rejected its generated completion script: {}",
            String::from_utf8_lossy(&parsed.stderr)
        );
    }
}

#[test]
fn calls001_help_completion_executes_contextually_without_workspace_queries() {
    let root = fixture_root("help-completion");
    let bin = root.join("bin");
    fs::create_dir(&bin).unwrap();
    let sentinel = bin.join("podway");
    let query_marker = root.join("workspace-query");
    fs::write(
        &sentinel,
        "#!/bin/sh\nprintf query >> \"$PODWAY_COMPLETION_QUERY_MARKER\"\nprintf '%s\\n' calls-preserved-item\nexit 1\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&sentinel, fs::Permissions::from_mode(0o755)).unwrap();
    for (topic, selector) in [("reset", "--all"), ("start", "--on-existing")] {
        let help = Command::new(env!("CARGO_BIN_EXE_podway"))
            .args(["help", "--", topic, selector])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(help.status.success(), "{topic} {selector}: {help:?}");
        assert!(help.stderr.is_empty());
    }
    for shell in ["bash", "zsh", "fish"] {
        let generated = Command::new(env!("CARGO_BIN_EXE_podway"))
            .args(["completions", shell])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(generated.status.success());
        let script = String::from_utf8(generated.stdout).unwrap();
        for (words, required, excluded) in [
            (
                "help ",
                vec!["overview", "workflow", "goal", "session.observe", "daemon"],
                vec!["__complete"],
            ),
            ("help go", vec!["goal"], vec!["__complete"]),
            (
                "help goal ",
                vec!["assess-criterion", "define", "revise"],
                vec!["__complete"],
            ),
            (
                "help session.ob",
                vec!["session.observe"],
                vec!["__complete"],
            ),
            (
                "--contract-generation 2 help --quiet goal ",
                vec!["assess-criterion"],
                vec!["__complete"],
            ),
            (
                "help --contract-generation=2 goal ",
                vec!["assess-criterion"],
                vec!["__complete"],
            ),
            (
                "--contract-generation goal help ",
                vec!["overview", "goal"],
                vec!["__complete"],
            ),
            (
                "--contract-generation = check help ",
                vec!["overview", "goal"],
                vec!["__complete"],
            ),
            (
                "help --contract-generation go",
                vec![],
                vec!["goal", "overview"],
            ),
            (
                "help --contract-generation ",
                vec![],
                vec!["goal", "overview"],
            ),
            ("help goal --contract-generation re", vec![], vec!["revise"]),
            (
                "help --contract-generation=go",
                vec![],
                vec!["goal", "overview"],
            ),
            (
                "help --contract-generation 2 ",
                vec!["goal", "overview"],
                vec!["__complete"],
            ),
            (
                "help goal --contract-generation 2 ",
                vec!["revise"],
                vec!["__complete"],
            ),
            (
                "help --contract-generation = go",
                vec![],
                vec!["goal", "overview"],
            ),
            (
                "help --contract-generation = 2 goal ",
                vec!["assess-criterion"],
                vec!["__complete"],
            ),
            (
                "help --contract-generation 2 -- goal ",
                vec!["assess-criterion"],
                vec!["__complete"],
            ),
            (
                "help -- --contract-generation=2 ",
                vec![],
                vec!["goal", "overview"],
            ),
            ("help -- reset --", vec!["--all"], vec!["--mode"]),
            ("help -- start --", vec!["--on-existing"], vec!["--mode"]),
            ("help workspace ", vec!["mode", "show"], vec!["__complete"]),
            ("help runtime ", vec!["reset"], vec!["__complete"]),
            (
                "",
                vec!["help", "goal", "outcome"],
                vec!["daemon", "runtime", "job", "__complete"],
            ),
            ("workspace ", vec!["show", "repair", "remove"], vec!["mode"]),
            ("outcome ", vec!["lookup"], vec!["job"]),
        ] {
            // Bash can split an attached equals-form at its '=' word break.
            if words.contains(" = ") && shell != "bash" {
                continue;
            }
            let mut tokens = format!("podway {words}")
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>();
            if words.is_empty() || words.ends_with(' ') {
                tokens.push(String::new());
            }
            let quoted = tokens
                .iter()
                .map(|word| format!("'{word}'"))
                .collect::<Vec<_>>()
                .join(" ");
            // The spaced '=' tokens model Bash word breaks in attached raw syntax.
            let line = format!("podway {}", words.replace(" = ", "="));
            let harness = match shell {
                "bash" => format!(
                    "{script}\nCOMP_WORDS=({quoted}); COMP_CWORD={}; COMP_LINE='{line}'; COMP_POINT={}; _podway; printf '%s\\n' \"${{COMPREPLY[@]}}\"",
                    tokens.len() - 1,
                    line.len()
                ),
                // compadd requires an interactive completion context. Capture the generated
                // function's actual candidates; bash/fish also exercise prefix filtering.
                "zsh" => format!(
                    "compdef() {{ :; }}\n{script}\ncompadd() {{ shift; print -rl -- \"$@\"; }}\nwords=({quoted}); CURRENT={}; _podway",
                    tokens.len()
                ),
                "fish" => format!("{script}\ncomplete -C 'podway {words}'"),
                _ => unreachable!(),
            };
            let child = Command::new(shell)
                .args(["-c", &harness])
                .current_dir(&root)
                .env("PODWAY_COMPLETION_QUERY_MARKER", &query_marker)
                .env(
                    "PATH",
                    format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
                )
                .output()
                .unwrap();
            assert!(
                !query_marker.exists(),
                "{shell} {words}: queried workspace state"
            );
            assert!(
                child.status.success(),
                "{shell} {words}: {}",
                String::from_utf8_lossy(&child.stderr)
            );
            assert!(
                child.stderr.is_empty(),
                "{shell} {words}: {}",
                String::from_utf8_lossy(&child.stderr)
            );
            let output = String::from_utf8(child.stdout).unwrap();
            let candidates = output
                .lines()
                .map(|line| line.split('\t').next().unwrap())
                .collect::<Vec<_>>();
            for candidate in required {
                assert!(
                    candidates.contains(&candidate),
                    "{shell} {words}: missing {candidate}: {candidates:?}"
                );
            }
            for candidate in excluded {
                assert!(
                    !candidates.contains(&candidate),
                    "{shell} {words}: unexpected {candidate}: {candidates:?}"
                );
            }
        }
        if shell == "bash" {
            // Identical split words can describe an attached value or a literal '='.
            // Keep the raw command line, cursor and quoted words faithful to each case.
            let split = ["podway", "--idempotency-key", "=", "check", "help", ""];
            for (line, tokens, required, queries, nounset) in [
                (
                    "podway --idempotency-key=check help ",
                    split.to_vec(),
                    "overview",
                    false,
                ),
                (
                    "podway --idempotency-key = check help ",
                    split.to_vec(),
                    "calls-preserved-item",
                    true,
                ),
                (
                    "podway --idempotency-key =check help ",
                    split.to_vec(),
                    "overview",
                    false,
                ),
                (
                    "podway --idempotency-key=check workspace ",
                    vec!["podway", "--idempotency-key", "=", "check", "workspace", ""],
                    "calls-preserved-item",
                    true,
                ),
                (
                    "podway help --idempotency-key = goal ",
                    vec!["podway", "help", "--idempotency-key", "=", "goal", ""],
                    "revise",
                    false,
                ),
                (
                    "podway help --idempotency-key= goal ",
                    vec!["podway", "help", "--idempotency-key", "=", "goal", ""],
                    "revise",
                    false,
                ),
                (
                    "podway --idempotency-key = --contract-generation=check help ",
                    vec![
                        "podway",
                        "--idempotency-key",
                        "=",
                        "--contract-generation",
                        "=",
                        "check",
                        "help",
                        "",
                    ],
                    "overview",
                    false,
                ),
                (
                    "  true; podway --worktree '한 글' --contract-generation=check help ",
                    vec![
                        "podway",
                        "--worktree",
                        "'한 글'",
                        "--contract-generation",
                        "=",
                        "check",
                        "help",
                        "",
                    ],
                    "overview",
                    false,
                ),
                (
                    "echo podway --contract-generation = check; podway --contract-generation=check help ",
                    vec!["podway", "--contract-generation", "=", "check", "help", ""],
                    "overview",
                    false,
                ),
                (
                    "echo podway --idempotency-key=check; podway --worktree '한 글' --idempotency-key = check help ",
                    vec![
                        "podway",
                        "--worktree",
                        "'한 글'",
                        "--idempotency-key",
                        "=",
                        "check",
                        "help",
                        "",
                    ],
                    "calls-preserved-item",
                    true,
                ),
                (
                    "podway --worktree '한 글' --contract-generation=check help <CURSOR>--contract-generation = check",
                    vec![
                        "podway",
                        "--worktree",
                        "'한 글'",
                        "--contract-generation",
                        "=",
                        "check",
                        "help",
                        "",
                    ],
                    "overview",
                    false,
                ),
                (
                    "podway --idempotency-key = check help =checkhelp",
                    vec![
                        "podway",
                        "--idempotency-key",
                        "=",
                        "check",
                        "help",
                        "=checkhelp",
                    ],
                    "",
                    true,
                ),
                (
                    "podway --idempotency-key = check help =check<CURSOR>help",
                    vec![
                        "podway",
                        "--idempotency-key",
                        "=",
                        "check",
                        "help",
                        "=checkhelp",
                    ],
                    "",
                    true,
                ),
            ]
            .into_iter()
            .map(|(line, tokens, required, queries)| (line, tokens, required, queries, false))
            .chain([
                (
                    "podway workspace ",
                    vec!["podway", "workspace", ""],
                    "show",
                    false,
                    true,
                ),
                (
                    "podway help --contract-generation 2 goal ",
                    vec!["podway", "help", "--contract-generation", "2", "goal", ""],
                    "revise",
                    false,
                    true,
                ),
                (
                    "podway --contract-generation=check help ",
                    vec!["podway", "--contract-generation", "=", "check", "help", ""],
                    "overview",
                    false,
                    true,
                ),
            ])
            {
                let point = line.find("<CURSOR>").unwrap_or(line.len());
                let line = line.replace("<CURSOR>", "");
                let quote = |word: &str| format!("'{}'", word.replace('\'', "'\\''"));
                let quoted = tokens
                    .iter()
                    .map(|word| quote(word))
                    .collect::<Vec<_>>()
                    .join(" ");
                let harness = format!(
                    "{script}\nCOMP_WORDS=({quoted}); COMP_CWORD={}; COMP_LINE={}; COMP_POINT={point}; _podway; printf '%s\\n' \"${{COMPREPLY[@]}}\"",
                    tokens.len() - 1,
                    quote(&line),
                );
                let child = Command::new("bash")
                    .args([if nounset { "-uc" } else { "-c" }, &harness])
                    .current_dir(&root)
                    .env("PODWAY_COMPLETION_QUERY_MARKER", &query_marker)
                    .env(
                        "PATH",
                        format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
                    )
                    .output()
                    .unwrap();
                assert_eq!(
                    query_marker.exists(),
                    queries,
                    "bash {line}: query boundary"
                );
                if queries {
                    assert_eq!(fs::read_to_string(&query_marker).unwrap(), "query");
                    fs::remove_file(&query_marker).unwrap();
                }
                assert!(child.status.success(), "bash {line}: {child:?}");
                assert!(child.stderr.is_empty(), "bash {line}: {child:?}");
                let output = String::from_utf8(child.stdout).unwrap();
                if !required.is_empty() {
                    assert!(
                        output.lines().any(|word| word == required),
                        "bash {line}: missing {required}: {output}"
                    );
                }
            }
        }
    }
    assert!(!root.join(".podway").exists());
    fs::remove_dir_all(root).unwrap();
}
