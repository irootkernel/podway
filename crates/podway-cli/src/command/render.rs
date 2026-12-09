//! Human and JSON output rendering.

use std::io::{self, Write};

use podway_protocol::{CommandNameV1, RequestIdV1};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::{
    LOCAL_CLIENT_EXIT, LOCAL_USAGE_EXIT, LocalEnvelopeClock, LocalFailure, RunResult,
    SystemLocalEnvelopeClock, local_generated_at, retirement,
};

pub(super) fn render_retirement(retired: retirement::RetiredSurface, json_output: bool) -> i32 {
    let guidance = match &retired.replacement {
        Some(replacement) => format!("This command is retired. Use {replacement} instead."),
        None => "This command or flag is retired. No replacement exists.".to_owned(),
    };
    if !json_output {
        return if writeln!(io::stderr().lock(), "error: COMMAND_RETIRED: {guidance}").is_ok() {
            LOCAL_USAGE_EXIT
        } else {
            LOCAL_CLIENT_EXIT
        };
    }
    let generated_at = match local_generated_at(&SystemLocalEnvelopeClock) {
        Ok(timestamp) => timestamp,
        Err(failure) => return render_clock_failure_to(failure, &mut io::stderr().lock()),
    };
    let value = json!({
        "schema": "podway.error/v2",
        "request_id": Uuid::new_v4().to_string(),
        "command": retired.command,
        "generated_at": generated_at.as_str(),
        "code": "COMMAND_RETIRED",
        "message": guidance,
        "retryable": false,
        "exit_code": LOCAL_USAGE_EXIT,
        "details": {
            "schema": "podway.command-retired-details/v1",
            "retired": retired.name,
            "replacement": retired.replacement,
            "guidance": guidance,
        },
    });
    let Ok(error) = podway_protocol::ErrorEnvelopeV2::from_value(value) else {
        return LOCAL_CLIENT_EXIT;
    };
    let mut stdout = io::stdout().lock();
    if serde_json::to_writer(&mut stdout, &error).is_err() || writeln!(stdout).is_err() {
        LOCAL_CLIENT_EXIT
    } else {
        LOCAL_USAGE_EXIT
    }
}

pub(super) fn render_result(result: &RunResult, json_output: bool, quiet: bool) -> i32 {
    render_result_with_clock(result, json_output, quiet, &SystemLocalEnvelopeClock)
}

fn render_result_with_clock(
    result: &RunResult,
    json_output: bool,
    quiet: bool,
    clock: &impl LocalEnvelopeClock,
) -> i32 {
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    render_result_with_clock_and_writers(
        result,
        json_output,
        quiet,
        clock,
        &mut stdout,
        &mut stderr,
    )
}

pub(super) fn render_result_with_clock_and_writers(
    result: &RunResult,
    json_output: bool,
    quiet: bool,
    clock: &impl LocalEnvelopeClock,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> i32 {
    match result {
        RunResult::Direct {
            response,
            procedure_check_path,
            removal_force_required,
            removal_workspace_kind,
        } => {
            let value = match &**response {
                podway_engine::direct_api::DirectResponseV1::Success(output) => output.as_value(),
                podway_engine::direct_api::DirectResponseV1::Failure(error) => error.as_value(),
            };
            if json_output {
                if serde_json::to_writer(&mut *stdout, value).is_err() || writeln!(stdout).is_err()
                {
                    return LOCAL_CLIENT_EXIT;
                }
            } else {
                let rendered = match &**response {
                    podway_engine::direct_api::DirectResponseV1::Success(output) if !quiet => {
                        render_human_output_direct(output, *removal_workspace_kind, stdout)
                    }
                    podway_engine::direct_api::DirectResponseV1::Failure(error) => {
                        render_human_error_direct(error, procedure_check_path.as_deref(), stderr)
                    }
                    _ => Ok(()),
                };
                if rendered.is_err() {
                    return LOCAL_CLIENT_EXIT;
                }
                if *removal_force_required
                    && writeln!(stderr, "hint: if separately authorized, make a new workspace remove --force request with normal confirmation; keep the original request unchanged").is_err()
                {
                    return LOCAL_CLIENT_EXIT;
                }
            }
            match &**response {
                podway_engine::direct_api::DirectResponseV1::Success(_) => 0,
                podway_engine::direct_api::DirectResponseV1::Failure(error) => {
                    error.as_value()["exit_code"]
                        .as_i64()
                        .unwrap_or(i64::from(LOCAL_CLIENT_EXIT)) as i32
                }
            }
        }
        RunResult::VersionSummary {
            name,
            version,
            text,
        } => {
            if json_output {
                let output = json!({ "name": name, "version": version });
                if serde_json::to_writer(&mut *stdout, &output).is_err()
                    || writeln!(stdout).is_err()
                {
                    return LOCAL_CLIENT_EXIT;
                }
            } else if !quiet && writeln!(stdout, "{text}").is_err() {
                return LOCAL_CLIENT_EXIT;
            }
            0
        }
        RunResult::Local {
            command,
            result,
            text,
        } => {
            if json_output {
                let generated_at = match local_generated_at(clock) {
                    Ok(timestamp) => timestamp,
                    Err(failure) => return render_clock_failure_to(failure, stderr),
                };
                let request_id = RequestIdV1::new(Uuid::new_v4().to_string())
                    .expect("UUID-v4 request identifiers satisfy the public protocol");
                let command = CommandNameV1::new(command.clone())
                    .expect("local command names satisfy the public protocol");
                let Ok(output) = podway_protocol::OutputEnvelopeV4::new(
                    podway_protocol::OutputEnvelopeInputV4 {
                        request_id,
                        command,
                        generated_at,
                        workspace: None,
                        session: None,
                        result: result.clone(),
                        warnings: Vec::new(),
                    },
                ) else {
                    return render_local_failure_with_clock_and_writers(
                        LocalFailure::response_invalid(
                            "local output exceeds the protocol bounds or is invalid",
                        ),
                        true,
                        clock,
                        stdout,
                        stderr,
                    );
                };
                let output = output.into_value();
                if serde_json::to_writer(&mut *stdout, &output).is_err()
                    || writeln!(stdout).is_err()
                {
                    return LOCAL_CLIENT_EXIT;
                }
            } else if !quiet && !text.is_empty() && writeln!(stdout, "{text}").is_err() {
                return LOCAL_CLIENT_EXIT;
            }
            0
        }
        RunResult::LocalV2 {
            command,
            result,
            text,
            exit_code,
        } => {
            if json_output {
                let generated_at = match local_generated_at(clock) {
                    Ok(timestamp) => timestamp,
                    Err(failure) => return render_clock_failure_to(failure, stderr),
                };
                let request_id = RequestIdV1::new(Uuid::new_v4().to_string())
                    .expect("UUID-v4 request identifiers satisfy the public protocol");
                let command = CommandNameV1::new(command.clone())
                    .expect("local command names satisfy the public protocol");
                let Ok(output) = podway_protocol::OutputEnvelopeV4::new(
                    podway_protocol::OutputEnvelopeInputV4 {
                        request_id,
                        command,
                        generated_at,
                        workspace: None,
                        session: None,
                        result: result.clone(),
                        warnings: Vec::new(),
                    },
                ) else {
                    return render_local_failure_with_clock_and_writers(
                        LocalFailure::response_invalid(
                            "local output exceeds the protocol bounds or is invalid",
                        ),
                        true,
                        clock,
                        stdout,
                        stderr,
                    );
                };
                if serde_json::to_writer(&mut *stdout, &output).is_err()
                    || writeln!(stdout).is_err()
                {
                    return LOCAL_CLIENT_EXIT;
                }
            // The text payload is the exact byte projection — a formatted document already ends in
            // its own newline — so it is written verbatim rather than through `writeln!`.
            } else if !quiet && !text.is_empty() && write!(stdout, "{text}").is_err() {
                return LOCAL_CLIENT_EXIT;
            }
            *exit_code
        }
    }
}

fn render_clock_failure_to(failure: LocalFailure, stderr: &mut dyn Write) -> i32 {
    if writeln!(stderr, "error: {}", failure.message).is_err() {
        LOCAL_CLIENT_EXIT
    } else {
        failure.exit_code
    }
}

pub(super) fn render_human_error_direct(
    error: &podway_protocol::ErrorEnvelopeV2,
    procedure_check_path: Option<&str>,
    stderr: &mut dyn Write,
) -> Result<(), LocalFailure> {
    let error = error.as_value();
    write_text_line(
        stderr,
        format_args!(
            "error: {}: {}",
            error["code"].as_str().unwrap_or_default(),
            error["message"].as_str().unwrap_or_default()
        ),
    )?;
    if error["code"] == "WORKSPACE_ID_CONFLICT" {
        if let Some(guidance) = error["details"].get("guidance").and_then(Value::as_str) {
            write_text_line(stderr, format_args!("hint: {guidance}"))?;
        } else {
            write_text_line(
                stderr,
                format_args!(
                    "hint: Use the original worktree, or retire other writers and explicitly confirm an unfenced reset --all with a new idempotency key to discard the copied or rebound runtime. Unfenced removal requires a human terminal and the exact worktree path."
                ),
            )?;
        }
    }
    if error["code"] == "WORKSPACE_SCHEMA_UNSUPPORTED"
        && let Some(guidance) = error["details"].get("guidance").and_then(Value::as_str)
    {
        write_text_line(stderr, format_args!("hint: {guidance}"))?;
    }
    if error["code"] == "WORKSPACE_CONTRACT_MISMATCH" {
        for line in workspace_contract_mismatch_hint_lines(&error["details"]) {
            write_text_line(stderr, format_args!("hint: {line}"))?;
        }
    }
    if error["code"] == "ROUTE_NOT_ALLOWED"
        && error["details"]["schema"] == "podway.scoped-group-replan-required-details/v1"
    {
        write_text_line(
            stderr,
            format_args!(
                "hint: Use podway group replan --stdin with the current scoped cursor, selected option and replan feedback."
            ),
        )?;
    }
    if error["code"] == "CRITERION_CITATION_INVALID" {
        for line in criterion_citation_hint_lines(&error["details"]) {
            write_text_line(stderr, format_args!("hint: {line}"))?;
        }
    }
    if let Some(reason) = error["details"]["recovery"]
        .get("reason")
        .and_then(Value::as_str)
    {
        if error["code"] == "WORKSPACE_STATE_UNREADABLE" {
            write_text_line(
                stderr,
                format_args!(
                    "hint: Preserve indeterminate state. Store-independent version --identity diagnoses the writer; it establishes neither a supported generation nor a trustworthy workspace UUID or deletion authority."
                ),
            )?;
            write_text_line(
                stderr,
                format_args!(
                    "hint: The following discard advice applies only after supported-generation admission, original request authority and stable filesystem witnesses. Confirmation or force does not replace these conditions."
                ),
            )?;
        }
        write_text_line(stderr, format_args!("reason: {reason}"))?;
    }
    if error["code"] == "LEGACY_RUNTIME_STATE_UNSUPPORTED" {
        for line in legacy_runtime_state_hint_lines(&error["details"]) {
            write_text_line(stderr, format_args!("hint: {line}"))?;
        }
    }
    if error["code"]
        .as_str()
        .unwrap_or_default()
        .starts_with("DELEGATION_")
        && let Some(reason) = error["details"].get("reason").and_then(Value::as_str)
    {
        write_text_line(stderr, format_args!("reason: {reason}"))?;
    }
    if error["code"].as_str().unwrap_or_default() != "PROCEDURE_V2_SCHEMA_INVALID" {
        return Ok(());
    }

    if let Some(codes) = error["details"]
        .get("diagnostic_codes")
        .and_then(Value::as_array)
    {
        let rendered = codes
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        if !rendered.is_empty() {
            write_text_line(stderr, format_args!("diagnostics: {rendered}"))?;
        }
    }
    if let Some(path) = procedure_check_path {
        let hint = render_preview_start_command(&[
            "podway".to_owned(),
            "procedure".to_owned(),
            "check".to_owned(),
            "--".to_owned(),
            path.to_owned(),
        ]);
        write_text_line(
            stderr,
            format_args!("hint: {hint} for field-level diagnostics and remediation guidance"),
        )?;
    }
    Ok(())
}

/// Human recovery hints for a stored writer contract this binary does not
/// support. The stored writer release line appears only when the details
/// carry the generation-2 `actual_product_version` field, so generation-1
/// stderr stays byte-identical.
fn workspace_contract_mismatch_hint_lines(details: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(stored) = details
        .get("actual_contract_manifest_digest")
        .and_then(Value::as_str)
    {
        lines.push(format!("stored writer manifest digest: {stored}"));
    }
    if let Some(current) = details
        .get("expected_contract_manifest_digest")
        .and_then(Value::as_str)
    {
        lines.push(format!("this binary manifest digest: {current}"));
    }
    match details.get("actual_product_version") {
        Some(Value::String(release)) => lines.push(format!("stored writer release: {release}")),
        Some(Value::Null) => lines.push("stored writer release: unknown".to_owned()),
        _ => {}
    }
    if !lines.is_empty() {
        lines.push(
            "continue with the writer whose version --identity reports the stored digest, or explicitly confirm an unfenced reset --all"
                .to_owned(),
        );
    }
    lines
}

fn legacy_runtime_state_hint_lines(details: &Value) -> Vec<String> {
    const WRITER_HINTS: [(std::ops::RangeInclusive<u64>, &str); 3] = [
        (
            16..=16,
            "to keep history, finish or abandon the session with its original writer: Podway v0.2.18 through v0.2.19",
        ),
        (
            15..=15,
            "to keep history, finish or abandon the session with its original writer: Podway v0.2.13 through v0.2.17",
        ),
        (
            1..=13,
            "to keep history, use the Podway v0.2.12-or-earlier release that created this Store",
        ),
    ];
    let generation = details["store_schema_version"].as_u64();
    let mut lines = Vec::new();
    if let Some(generation) = generation {
        lines.push(format!("stored Store generation: {generation}"));
    }
    let writer = generation
        .and_then(|generation| {
            WRITER_HINTS
                .iter()
                .find(|(range, _)| range.contains(&generation))
                .map(|&(_, hint)| hint)
        })
        .unwrap_or("to keep history, use the Podway release that created this Store");
    lines.push(writer.to_owned());
    if generation == Some(16) {
        lines.push(
            "with a verified v0.2.19 binary, --contract-generation 2 --json observe may name the writer release; otherwise use retained provenance"
                .to_owned(),
        );
    } else if generation == Some(15) {
        lines.push(
            "with a verified v0.2.15-v0.2.17 binary, --contract-generation 2 --json observe may name the writer release; otherwise use retained provenance"
                .to_owned(),
        );
    }
    lines.push(
        "reset --all destroys current and retained history and requires explicit authorization"
            .to_owned(),
    );
    lines
}

/// Human hint for a rejected goal-criterion citation. The citable-source
/// lines appear only when the details carry the generation-2 lists, so
/// generation-1 stderr stays the single admission-rule line.
fn criterion_citation_hint_lines(details: &Value) -> Vec<String> {
    let scoped = matches!(
        details["schema"].as_str(),
        Some(
            "podway.scoped-criterion-citation-invalid-details/v1"
                | "podway.scoped-criterion-citation-invalid-details/v2"
        )
    );
    let hint = if scoped {
        "cite only resolved guidance.evidence[] sources and recorded items of the current decision attempt, each once, at most four citations"
    } else {
        "cite only resolved guidance.evidence sources and recorded items of the decision attempt, each once, at most four citations"
    };
    let mut lines = vec![hint.to_owned()];
    if let Some(sources) = details.get("citable_evidence").and_then(Value::as_array) {
        let names = sources
            .iter()
            .filter_map(|source| {
                let selector = &source["selector"];
                match selector["kind"].as_str()? {
                    "local" => selector["node"].as_str(),
                    "plan" => Some("@plan"),
                    "execution_result" => Some("@execution-result"),
                    _ => None,
                }
            })
            .collect::<Vec<_>>();
        let names = if names.is_empty() {
            "(none)".to_owned()
        } else {
            names.join(", ")
        };
        lines.push(format!("citable evidence selectors: {names}"));
    }
    for (field, label) in [
        (
            "citable_evidence_source_nodes",
            "citable evidence source nodes",
        ),
        ("citable_item_ids", "citable item ids"),
    ] {
        if let Some(values) = details.get(field).and_then(Value::as_array) {
            let joined = if values.is_empty() {
                "(none)".to_owned()
            } else {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            lines.push(format!("{label}: {joined}"));
        }
    }
    lines
}

fn render_human_output_direct(
    output: &podway_protocol::OutputEnvelopeV4,
    removal_workspace_kind: Option<podway_core::WorkspaceKindV1>,
    stdout: &mut dyn Write,
) -> Result<(), LocalFailure> {
    let value = output.as_value();
    if let Some(workspace) = value.get("workspace") {
        write_text_line(
            stdout,
            format_args!(
                "workspace: {} {} sequence={}",
                workspace["uuid"].as_str().unwrap_or_default(),
                workspace["root"].as_str().unwrap_or_default(),
                workspace["latest_workspace_sequence"]
            ),
        )?;
    }
    if let Some(session) = value.get("session") {
        write_text_line(
            stdout,
            format_args!(
                "session: {} {} {} revision={}",
                session["id"].as_str().unwrap_or_default(),
                session["title"].as_str().unwrap_or_default(),
                session["lifecycle"].as_str().unwrap_or_default(),
                session["revision_after"]
            ),
        )?;
    }
    let result = &value["result"];
    if value["command"].as_str() == Some("integration.show") {
        write_text_line(
            stdout,
            format_args!(
                "Dolgorae integration permission: {} (source: {})",
                if result["enabled"] == true {
                    "enabled"
                } else {
                    "disabled"
                },
                result["source"].as_str().unwrap_or_default()
            ),
        )?;
        return write_text_line(
            stdout,
            format_args!(
                "Permission does not establish connection readiness, capability or execution. An external adapter must adopt this query before new assignments."
            ),
        );
    }
    if value["command"].as_str() == Some("session.context")
        && result["schema"].as_str() == Some("podway.session-context-result/v1")
    {
        write_text_line(
            stdout,
            format_args!(
                "session: {} ({})",
                result["session"].as_str().unwrap_or_default(),
                result["session_location"].as_str().unwrap_or_default(),
            ),
        )?;
        write_text_line(
            stdout,
            format_args!(
                "session_ref: {}",
                result["session_ref"].as_str().unwrap_or_default(),
            ),
        )?;
        let refs = result["context_refs"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        if refs.is_empty() {
            write_text_line(stdout, format_args!("context_refs: (none)"))?;
        } else {
            write_text_line(stdout, format_args!("context_refs:"))?;
            for entry in refs {
                if let Some(context_ref) = entry.as_str() {
                    write_text_line(stdout, format_args!("  - {context_ref}"))?;
                }
            }
        }
        return Ok(());
    }
    if value["command"].as_str() == Some("session.observe") {
        for guidance in [
            super::grammar::OBSERVATION_READ_GUIDANCE,
            super::grammar::RECORD_CHECK_GUIDANCE,
            super::grammar::REVISION_GUIDANCE,
        ] {
            write_text_line(stdout, format_args!("note: {guidance}"))?;
        }
    }
    if contains_check_result_projection_v1(result) {
        write_text_line(
            stdout,
            format_args!(
                "note: check_result is a caller-supplied, structurally bound external check result; Podway does not verify or attest it"
            ),
        )?;
    }
    for line in unsatisfied_check_result_lines_v1(result) {
        write_text_line(stdout, format_args!("{line}"))?;
    }
    if result["schema"].as_str() == Some("podway.workspace-removal-result/v2") {
        let root = result["worktree_root"]
            .as_str()
            .unwrap_or("the selected workspace");
        let already_absent = result["already_absent"] == true;
        let podway_directory_removed = result["podway_directory_removed"] == true;
        if already_absent && !podway_directory_removed {
            if removal_workspace_kind == Some(podway_core::WorkspaceKindV1::Directory) {
                write_text_line(
                    stdout,
                    format_args!(
                        "Podway workspace state is already absent from {root}; nothing was removed. The directory workspace files outside .podway were preserved."
                    ),
                )?;
            } else {
                write_text_line(
                    stdout,
                    format_args!(
                        "Podway workspace state is already absent from {root}; nothing was removed. The Git worktree was preserved."
                    ),
                )?;
            }
        } else if already_absent && podway_directory_removed {
            if removal_workspace_kind == Some(podway_core::WorkspaceKindV1::Directory) {
                write_text_line(
                    stdout,
                    format_args!(
                        "No Podway runtime state was present in {root}; the leftover .podway directory was removed. The directory workspace files outside .podway were preserved."
                    ),
                )?;
            } else {
                write_text_line(
                    stdout,
                    format_args!(
                        "No Podway runtime state was present in {root}; the leftover .podway directory was removed. The Git worktree was preserved."
                    ),
                )?;
            }
        } else if removal_workspace_kind == Some(podway_core::WorkspaceKindV1::Directory) {
            write_text_line(
                stdout,
                format_args!(
                    "Podway workspace state was removed from {root}. The directory workspace files outside .podway were preserved."
                ),
            )?;
        } else {
            write_text_line(
                stdout,
                format_args!(
                    "Podway workspace state was removed from {root}. The Git worktree was preserved; tracked .podway paths may now appear deleted."
                ),
            )?;
        }
    }
    // Both selectors use v7 here. Compact and verbose status have distinct
    // result schemas and keep the full dump.
    if matches!(
        value["command"].as_str(),
        Some("session.status" | "session.next")
    ) && result["schema"] == "podway.observation-result/v7"
    {
        render_human_observation_summary(result, stdout)?;
    } else if value["command"].as_str() == Some("workspace.show") {
        render_human_workspace_show_summary(result, stdout)?;
    } else {
        let rendered = serde_json::to_string_pretty(result)
            .map_err(|_| LocalFailure::response_invalid("cannot render Procedure v2 result"))?;
        write_text_line(stdout, format_args!("result: {rendered}"))?;
    }
    if result["schema"] == "podway.session-archive-list-result/v3"
        && let Some(token) = result["next_page_token"].as_str()
    {
        write_text_line(
            stdout,
            format_args!("hint: continue with podway archive list --page-token {token}"),
        )?;
    }
    for warning in value["warnings"].as_array().into_iter().flatten() {
        write_text_line(stdout, format_args!("warning: {warning}"))?;
    }
    Ok(())
}

fn render_human_workspace_show_summary(
    result: &Value,
    stdout: &mut dyn Write,
) -> Result<(), LocalFailure> {
    if let Some(kind) = nonempty_summary_text(&result["workspace_kind"]) {
        write_text_line(stdout, format_args!("workspace_kind: {kind}"))?;
    }
    if let Some(generation) = result["schema_generation"].as_u64() {
        write_text_line(stdout, format_args!("schema_generation: {generation}"))?;
    }
    if let Some(digest) = nonempty_summary_text(&result["contract_manifest_digest"]) {
        write_text_line(stdout, format_args!("contract_manifest_digest: {digest}"))?;
    }
    if let Some(stored_root) = nonempty_summary_text(&result["stored_root"]) {
        write_text_line(stdout, format_args!("stored_root: {stored_root}"))?;
    }
    if let Some(rebind) = result["root_rebind_required"].as_bool() {
        write_text_line(stdout, format_args!("root_rebind_required: {rebind}"))?;
    }
    if let Some(fingerprint) = nonempty_summary_text(&result["directory_root_fingerprint"]) {
        write_text_line(
            stdout,
            format_args!("directory_root_fingerprint: {fingerprint}"),
        )?;
    }
    if let Some(common) = nonempty_summary_text(&result["git_common_fingerprint"]) {
        write_text_line(stdout, format_args!("git_common_fingerprint: {common}"))?;
    }
    if let Some(worktree) = nonempty_summary_text(&result["git_worktree_fingerprint"]) {
        write_text_line(stdout, format_args!("git_worktree_fingerprint: {worktree}"))?;
    }
    Ok(())
}

fn nonempty_summary_text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

fn render_human_observation_summary(
    result: &Value,
    stdout: &mut dyn Write,
) -> Result<(), LocalFailure> {
    if let Some(lifecycle) = nonempty_summary_text(&result["lifecycle"]) {
        write_text_line(stdout, format_args!("lifecycle: {lifecycle}"))?;
    }
    let attempt = &result["cursor"]["attempt"];
    let scope = &attempt["scope"];
    if let (Some(kind), Some(node)) = (
        nonempty_summary_text(&scope["kind"]),
        nonempty_summary_text(&attempt["node"]),
    ) {
        let group = nonempty_summary_text(&scope["group_execution_id"])
            .map(|id| format!(" group {id}"))
            .unwrap_or_default();
        write_text_line(stdout, format_args!("attempt: {kind} {node}{group}"))?;
    }

    let guidance = &result["guidance"];
    if let Some(ready) = guidance["ready"].as_bool() {
        write_text_line(stdout, format_args!("ready: {ready}"))?;
    }
    let missing = guidance["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["required"] == true && item["satisfied"] == false)
        .filter_map(|item| nonempty_summary_text(&item["item"]))
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        write_text_line(
            stdout,
            format_args!("missing items: {}", missing.join(", ")),
        )?;
    }
    if let Some(blockers) = result["open_blockers"]
        .as_array()
        .filter(|ids| !ids.is_empty())
    {
        write_text_line(stdout, format_args!("open blockers: {}", blockers.len()))?;
    }
    let operations = guidance["available_operations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(nonempty_summary_text)
        .collect::<Vec<_>>();
    if !operations.is_empty() {
        write_text_line(
            stdout,
            format_args!("operations: {}", operations.join(", ")),
        )?;
    }
    let goal = &result["goal"];
    if let Some(revision) = goal["revision"].as_u64() {
        let outcome = nonempty_summary_text(&goal["outcome"]).unwrap_or("undetermined");
        write_text_line(
            stdout,
            format_args!("goal: {outcome} (revision {revision})"),
        )?;
    }
    write_text_line(
        stdout,
        format_args!(
            "hint: use --json for the complete result, or podway status --verbose for the full human dump"
        ),
    )
}

pub(super) fn contains_check_result_projection_v1(value: &Value) -> bool {
    match value {
        Value::Object(object) => {
            object.get("type").and_then(Value::as_str) == Some("check_result")
                || ([
                    "operation_id",
                    "operation_digest",
                    "input_basis",
                    "outcome",
                    "output_digest",
                ]
                .into_iter()
                .all(|field| object.contains_key(field)))
                || object.values().any(contains_check_result_projection_v1)
        }
        Value::Array(values) => values.iter().any(contains_check_result_projection_v1),
        _ => false,
    }
}

/// Human-readable lines naming why each stored check result in one result stays unsatisfied.
///
/// The machine `unsatisfied_reason` field stays authoritative; these lines only place the declared
/// and recorded identity side by side so a caller sees the exact mismatch without comparing
/// digests by eye.
pub(super) fn unsatisfied_check_result_lines_v1(value: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    collect_unsatisfied_check_result_lines_v1(value, &mut lines);
    lines
}

fn collect_unsatisfied_check_result_lines_v1(value: &Value, lines: &mut Vec<String>) {
    match value {
        Value::Object(object) => {
            if object.get("type").and_then(Value::as_str) == Some("check_result")
                && let Some(reason) = object.get("unsatisfied_reason").and_then(Value::as_str)
            {
                lines.push(unsatisfied_check_result_line_v1(object, reason));
            }
            object
                .values()
                .for_each(|nested| collect_unsatisfied_check_result_lines_v1(nested, lines));
        }
        Value::Array(values) => values
            .iter()
            .for_each(|nested| collect_unsatisfied_check_result_lines_v1(nested, lines)),
        _ => {}
    }
}

fn unsatisfied_check_result_line_v1(item: &Map<String, Value>, reason: &str) -> String {
    let item_id = item
        .get("item_id")
        .and_then(Value::as_str)
        .unwrap_or("<item>");
    let text = |source: &str, field: &str| -> String {
        item.get(source)
            .and_then(|value| value.get(field))
            .map(|value| match value {
                Value::String(text) => text.clone(),
                Value::Array(values) => values
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(","),
                other => other.to_string(),
            })
            .unwrap_or_else(|| "<unknown>".to_owned())
    };
    let detail = match reason {
        "operation_id_mismatch" => format!(
            "declared operation_id {}; recorded {}",
            text("constraints", "operation_id"),
            text("value", "operation_id")
        ),
        "operation_digest_mismatch" => format!(
            "declared operation_digest {}; recorded {}",
            text("constraints", "operation_digest"),
            text("value", "operation_digest")
        ),
        "outcome_not_accepted" => format!(
            "accepted outcomes {}; recorded {}",
            text("constraints", "accepted_outcomes"),
            text("value", "outcome")
        ),
        _ => "see the machine result".to_owned(),
    };
    format!("unsatisfied check_result {item_id}: {reason}; {detail}")
}

pub(super) fn render_local_failure(failure: LocalFailure, json_output: bool) -> i32 {
    render_local_failure_with_clock(failure, json_output, &SystemLocalEnvelopeClock)
}

fn render_local_failure_with_clock(
    failure: LocalFailure,
    json_output: bool,
    clock: &impl LocalEnvelopeClock,
) -> i32 {
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    render_local_failure_with_clock_and_writers(
        failure,
        json_output,
        clock,
        &mut stdout,
        &mut stderr,
    )
}

pub(super) fn render_local_failure_with_clock_and_writers(
    mut failure: LocalFailure,
    json_output: bool,
    clock: &impl LocalEnvelopeClock,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> i32 {
    if json_output {
        let generated_at = match local_generated_at(clock) {
            Ok(timestamp) => timestamp,
            Err(clock_failure) => return render_clock_failure_to(clock_failure, stderr),
        };
        let request_id = failure
            .request_id
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let output = json!({ "schema": "podway.error/v2", "request_id": request_id, "command": failure.command, "generated_at": generated_at.as_str(), "code": failure.code, "message": failure.message, "retryable": failure.retryable, "exit_code": failure.exit_code, "details": failure.details });
        let output = match podway_protocol::ErrorEnvelopeV2::from_value(output) {
            Ok(output) => output,
            Err(_) => {
                failure = LocalFailure::response_invalid(
                    "the local client could not construct a valid error response",
                );
                let fallback = json!({
                    "schema": "podway.error/v2",
                    "request_id": Uuid::new_v4().to_string(),
                    "command": "cli",
                    "generated_at": generated_at.as_str(),
                    "code": failure.code,
                    "message": failure.message,
                    "retryable": failure.retryable,
                    "exit_code": failure.exit_code,
                    "details": failure.details
                });
                match podway_protocol::ErrorEnvelopeV2::from_value(fallback) {
                    Ok(output) => output,
                    Err(_) => return render_clock_failure_to(failure, stderr),
                }
            }
        };
        if serde_json::to_writer(&mut *stdout, &output).is_err() || writeln!(stdout).is_err() {
            return LOCAL_CLIENT_EXIT;
        }
    } else if writeln!(stderr, "error: {}", failure.message).is_err() {
        return LOCAL_CLIENT_EXIT;
    }
    failure.exit_code
}

pub(super) fn render_write_failure() -> LocalFailure {
    LocalFailure::response_invalid("cannot write command output")
}

pub(super) fn write_text_line(
    writer: &mut dyn Write,
    text: std::fmt::Arguments<'_>,
) -> Result<(), LocalFailure> {
    writer.write_fmt(text).map_err(|_| render_write_failure())?;
    writer.write_all(b"\n").map_err(|_| render_write_failure())
}

/// The stable one-line-per-finding authoring report.
///
/// The format is `<source_path>:<line>:<column> <severity> <code> <message>`, mirroring the
/// position-first convention every editor's error parser already understands. The machine-readable
/// form — locations, hints, and graph identities included — is the JSON result.
pub(super) fn render_authoring_diagnostics(
    diagnostics: &[podway_core::AuthoringDiagnostic],
    truncated: bool,
    total: u32,
) -> String {
    let mut text = String::new();
    for diagnostic in diagnostics {
        text.push_str(&format!(
            "{}:{}:{} {} {} {}\n",
            diagnostic.source_path(),
            diagnostic.location().line(),
            diagnostic.location().column(),
            diagnostic.severity().as_str(),
            diagnostic.code().as_str(),
            diagnostic.message(),
        ));
    }
    if truncated {
        text.push_str(&format!(
            "diagnostics truncated: showing {} of {total}\n",
            diagnostics.len(),
        ));
    }
    text
}

/// Renders a structured preview suggestion as copyable POSIX shell source for human output.
pub(super) fn render_preview_start_command(argv: &[String]) -> String {
    argv.iter()
        .map(|argument| {
            if !argument.is_empty()
                && argument
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"@%_+=:,./-".contains(&byte))
            {
                argument.clone()
            } else {
                format!("'{}'", argument.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_observation_orders_missing_items_goal_and_warnings() {
        let workspace = "00000000-0000-4000-8000-000000000001";
        let session = "00000000-0000-4000-8000-000000000002";
        let execution = "00000000-0000-4000-8000-000000000003";
        let base_digest = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
        let group_digest =
            "sha256:2222222222222222222222222222222222222222222222222222222222222222";
        let items = [
            ("write-summary", true, false),
            ("optional-note", false, false),
            ("record-check", true, true),
            ("explain-change", true, false),
        ];
        let output = podway_protocol::OutputEnvelopeV4::from_value(json!({
            "schema":"podway.output/v4",
            "command":"session.status",
            "request_id":"00000000-0000-4000-8000-000000000004",
            "generated_at":"2026-11-23T00:00:00.000Z",
            "workspace":{"uuid":workspace,"root":"/fixture","latest_workspace_sequence":12},
            "session":{"id":session,"title":"Ordered observation","lifecycle":"running",
                "revision_before":10,"revision_after":10},
            "result":{
                "schema":"podway.observation-result/v7",
                "workspace":workspace,"workspace_sequence":12,"title":"Ordered observation",
                "base":{"id":"ordered-demo","version":"1","digest":base_digest,"goal_tracking":true},
                "cursor":{"session":session,"session_revision":10,"goal_revision":7,"selected_group":execution,
                    "attempt":{"session":session,"base_digest":base_digest,"node":"implementation",
                        "attempt":"00000000-0000-4000-8000-000000000005",
                        "scope":{"kind":"group","definition_digest":group_digest,"group_execution_id":execution}}},
                "lifecycle":"running",
                "lifecycle_guidance":{"activity":"current","current_terminal_disposition":false,"operations":[]},
                "decision_entry":null,"next_decision_entry":null,
                "selection":{"execution":execution,"definition_digest":group_digest,"outcome":"running","terminal_attempt":null},
                "counters":[{"scope":"group","node":"implementation","attempt_count":1,"decision_entry":null}],
                "guidance":{
                    "placement":{"id":"implementation","use":"implement","next":"verify"},
                    "definition":{"type":"action","title":"Implement","intent":"Record completed work.",
                        "items":items.map(|(item, required, _)| json!({
                            "id":item,"type":"text","prompt":"Record the item.","required":required,
                            "min_length":1,"max_length":500,"multiline":false,
                        }))},
                    "ready":false,
                    "items":items.map(|(item, required, satisfied)| json!({"item":item,"required":required,"satisfied":satisfied})),
                    "evidence":[],"available_operations":["session.unblock","item.set"],"manual_rework_targets":[],
                },
                "goal":{"statement":"Finish the work.","revision":7,"actor":null,"outcome":"not_achieved",
                    "criteria":[{"id":"verified","statement":"Verification succeeds.","status":null}]},
                "plan":null,
                "items":items.map(|(item, _, recorded)| json!({"item":item,"recorded":recorded,"revision":u64::from(recorded)})),
                "open_blockers":["00000000-0000-4000-8000-000000000006","00000000-0000-4000-8000-000000000007"],
                "delegation":null,"retained_group_count":1,"remaining_activations":63,"remaining_attempts":65532,
            },
            "warnings":[{"code":"PROJECTION_NOTICE","path":"result","message":"Fixture warning."}],
        }))
        .expect("the fixture must satisfy the closed Output v4 observation contract");

        let mut stdout = Vec::new();
        assert!(render_human_output_direct(&output, None, &mut stdout).is_ok());
        assert_eq!(
            String::from_utf8(stdout).unwrap(),
            concat!(
                "workspace: 00000000-0000-4000-8000-000000000001 /fixture sequence=12\n",
                "session: 00000000-0000-4000-8000-000000000002 Ordered observation running revision=10\n",
                "lifecycle: running\n",
                "attempt: group implementation group 00000000-0000-4000-8000-000000000003\n",
                "ready: false\n",
                "missing items: write-summary, explain-change\n",
                "open blockers: 2\n",
                "operations: session.unblock, item.set\n",
                "goal: not_achieved (revision 7)\n",
                "hint: use --json for the complete result, or podway status --verbose for the full human dump\n",
                "warning: {\"code\":\"PROJECTION_NOTICE\",\"message\":\"Fixture warning.\",\"path\":\"result\"}\n",
            )
        );
    }

    #[test]
    fn legacy_error_guidance_covers_known_and_unknown_generations() {
        let old_writer = "hint: to keep history, use the Podway v0.2.12-or-earlier release that created this Store";
        let store_15_writer = "hint: to keep history, finish or abandon the session with its original writer: Podway v0.2.13 through v0.2.17";
        let store_15_observe = "hint: with a verified v0.2.15-v0.2.17 binary, --contract-generation 2 --json observe may name the writer release; otherwise use retained provenance";
        let store_16_writer = "hint: to keep history, finish or abandon the session with its original writer: Podway v0.2.18 through v0.2.19";
        let store_16_observe = "hint: with a verified v0.2.19 binary, --contract-generation 2 --json observe may name the writer release; otherwise use retained provenance";
        let unknown_writer =
            "hint: to keep history, use the Podway release that created this Store";
        for (generation, writer, observe) in [
            (Some(1), old_writer, None),
            (Some(13), old_writer, None),
            (Some(14), unknown_writer, None),
            (Some(15), store_15_writer, Some(store_15_observe)),
            (Some(16), store_16_writer, Some(store_16_observe)),
            (Some(17), unknown_writer, None),
            (None, unknown_writer, None),
        ] {
            let error = podway_protocol::ErrorEnvelopeV2::from_value(json!({
                "schema":"podway.error/v2",
                "request_id":"48414e44-532d-4030-8032-000000000002",
                "command":"session.status",
                "generated_at":"2026-11-23T00:00:00.000Z",
                "code":"LEGACY_RUNTIME_STATE_UNSUPPORTED",
                "message":"Legacy Store refusal.",
                "retryable":false,
                "exit_code":5,
                "details":{
                    "schema":"podway.legacy-runtime-state-unsupported-details/v4",
                    "store_schema_version":generation,
                    "markers":[],
                    "recovery":{
                        "action":"reset_legacy_state",
                        "argv":["podway","--json","reset","--all","--yes","--idempotency-key","<new-idempotency-key>"],
                        "command":"workspace.reset_all",
                        "reason":"Explicit reset recipe.",
                        "requires_explicit_authorization":true,
                    },
                },
            }))
            .unwrap();
            let mut stderr = Vec::new();
            assert!(render_human_error_direct(&error, None, &mut stderr).is_ok());
            let mut expected = [
                "error: LEGACY_RUNTIME_STATE_UNSUPPORTED: Legacy Store refusal.",
                "reason: Explicit reset recipe.",
            ]
            .join("\n");
            if let Some(generation) = generation {
                expected.push_str(&format!("\nhint: stored Store generation: {generation}"));
            }
            expected.push_str(&format!("\n{writer}"));
            if let Some(observe) = observe {
                expected.push_str(&format!("\n{observe}"));
            }
            expected.push_str(
                "\nhint: reset --all destroys current and retained history and requires explicit authorization\n",
            );
            assert_eq!(
                String::from_utf8(stderr).unwrap(),
                expected,
                "{generation:?}"
            );
        }
    }

    #[test]
    fn newer_store_refusal_keeps_its_own_guidance() {
        let error = podway_protocol::ErrorEnvelopeV2::from_value(json!({
            "schema":"podway.error/v2",
            "request_id":"48414e44-532d-4030-8032-000000000002",
            "command":"session.status",
            "generated_at":"2026-11-23T00:00:00.000Z",
            "code":"WORKSPACE_SCHEMA_UNSUPPORTED",
            "message":"The Store generation is newer than this Podway supports.",
            "retryable":false,
            "exit_code":5,
            "details":{
                "schema":"podway.workspace-schema-unsupported-details/v4",
                "store_schema_version":19,
                "supported_store_schema_version":18,
                "guidance":"Use a Podway version that supports Store generation 19. This binary supports generation 18 and cannot open, reset or remove this newer Store.",
            },
        }))
        .unwrap();
        let mut stderr = Vec::new();
        assert!(render_human_error_direct(&error, None, &mut stderr).is_ok());
        assert_eq!(
            String::from_utf8(stderr).unwrap(),
            concat!(
                "error: WORKSPACE_SCHEMA_UNSUPPORTED: The Store generation is newer than this Podway supports.\n",
                "hint: Use a Podway version that supports Store generation 19. This binary supports generation 18 and cannot open, reset or remove this newer Store.\n",
            )
        );
    }

    #[test]
    fn dirws006_workspace_removal_human_text_scopes_tracked_deletion_warning() {
        for (already_absent, podway_directory_removed, kind, expected_line) in [
            (
                true,
                false,
                Some(podway_core::WorkspaceKindV1::Directory),
                "Podway workspace state is already absent from /tmp/ws; nothing was removed. The directory workspace files outside .podway were preserved.",
            ),
            (
                true,
                false,
                Some(podway_core::WorkspaceKindV1::GitWorktree),
                "Podway workspace state is already absent from /tmp/ws; nothing was removed. The Git worktree was preserved.",
            ),
            (
                true,
                true,
                Some(podway_core::WorkspaceKindV1::Directory),
                "No Podway runtime state was present in /tmp/ws; the leftover .podway directory was removed. The directory workspace files outside .podway were preserved.",
            ),
            (
                true,
                true,
                Some(podway_core::WorkspaceKindV1::GitWorktree),
                "No Podway runtime state was present in /tmp/ws; the leftover .podway directory was removed. The Git worktree was preserved.",
            ),
            (
                false,
                true,
                Some(podway_core::WorkspaceKindV1::Directory),
                "Podway workspace state was removed from /tmp/ws. The directory workspace files outside .podway were preserved.",
            ),
            (
                false,
                true,
                Some(podway_core::WorkspaceKindV1::GitWorktree),
                "Podway workspace state was removed from /tmp/ws. The Git worktree was preserved; tracked .podway paths may now appear deleted.",
            ),
        ] {
            let output = podway_protocol::OutputEnvelopeV4::from_value(json!({
                "schema": "podway.output/v4",
                "request_id": "48414e44-532d-4030-8032-000000000003",
                "command": "workspace.remove",
                "generated_at": "2026-12-09T00:00:00.000Z",
                "warnings": [],
                "result": {
                    "schema": "podway.workspace-removal-result/v2",
                    "worktree_root": "/tmp/ws",
                    "workspace_uuid": if already_absent { Value::Null } else { json!("11111111-1111-4111-8111-111111111111") },
                    "already_absent": already_absent,
                    "podway_directory_removed": podway_directory_removed,
                },
            }))
            .unwrap();
            let mut stdout = Vec::new();
            render_human_output_direct(&output, kind, &mut stdout).unwrap();
            let text = String::from_utf8(stdout).unwrap();
            assert!(
                text.lines().any(|line| line == expected_line),
                "case ({already_absent}, {podway_directory_removed}, {kind:?}) missing {expected_line:?} in:\n{text}"
            );
            if already_absent || kind == Some(podway_core::WorkspaceKindV1::Directory) {
                assert!(
                    !text.contains("tracked .podway paths may now appear deleted"),
                    "unexpected tracked-deletion warning in:\n{text}"
                );
            }
        }
    }
}
