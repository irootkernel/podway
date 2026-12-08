#!/usr/bin/env python3
"""Verify canonical assets, crate boundaries, and command-route controls."""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import shutil
import sqlite3
import tempfile
import tomllib
from typing import Any, Callable

import repository_assets
import contract_manifest


ROOT = Path(__file__).resolve().parent.parent
ADJACENCY_PATH = Path("contracts/cargo-adjacency.json")
ROUTES_PATH = Path("contracts/command-routes.json")
COMMAND_CATALOG_PATH = Path("assets/specifications/command-catalog.yaml")
READ_PROFILE_PATH = Path("assets/specifications/read-profile-v1.json")
CURRENT_ANSWERS_PATH = Path("tests/fixtures/v2/protocol/current-contracts.json")
ADJACENCY_VERSION = "podway.cargo-adjacency/v1"
ROUTES_VERSION = "podway.command-routes/v2"
MAKEFILE_PATH = Path("Makefile")
REQUIRED_MAKE_TARGETS = (
    "test",
    "test-prepare",
    "release-prepare",
    "dist-preflight",
    "patch-release-preflight",
    "release-version-check",
    "lint-all",
    "test-rust",
    "test-unit",
    "test-int",
    "test-fuzzing",
    "test-e2e",
    "contract-verifier-test",
    "preset-create",
    "preset-import",
    "preset-tool-test",
    "dist",
    "dist-patch",
    "contract-manifest",
)
REQUIRED_TEST_SEQUENCE = (
    "$(MAKE) test-prepare",
    "$(MAKE) test-rust",
    "$(MAKE) contract-verifier-test",
    "$(MAKE) test-e2e",
    "$(MAKE) preset-tool-test PRESET_VALIDATOR_READY=1",
)
REQUIRED_PREPARE_COMMANDS = (
    '"$(PYTHON)" tools/verify_docs.py',
    '"$(PYTHON)" tools/verify_docs.py self-test',
    "cargo fmt --all -- --check",
    "cargo clippy --workspace --lib --bins --locked -- -D warnings",
    "cargo deny check",
    '"$(PYTHON)" tools/verify_test_layout.py --check',
    '"$(PYTHON)" tools/verify_quality_contracts.py',
    '"$(PYTHON)" tools/verify_patch_release.py self-test',
    '"$(PYTHON)" tools/create_dolgorae_handoff.py self-test',
    '"$(PYTHON)" tools/verify_contracts.py --check',
    '"$(PYTHON)" tools/verify_preset_tooling.py --podway',
    '"$(PYTHON)" tools/contract_manifest.py --check',
    "--features release-contract-verifier",
    "CARGO_INCREMENTAL=0",
    "TEST_THREADS ?= 4",
    "--test-threads=$(TEST_THREADS)",
)
REQUIRED_RELEASE_PREPARE_COMMANDS = (
    "$(MAKE) lint-all",
    "cargo clippy --workspace --all-targets --locked -- -D warnings",
    '"$(PYTHON)" tools/release_evidence.py self-test',
    '"$(PYTHON)" tools/release_archive.py self-test',
    '"$(PYTHON)" tools/qualify_distribution.py self-test',
    '"$(PYTHON)" tools/verify_release_bundle.py self-test',
)
REQUIRED_RELEASE_COMMANDS = (
    "$(MAKE) dist-preflight",
    "$(MAKE) test",
    "$(MAKE) release-prepare",
    "$(MAKE) test-fuzzing",
    "cargo build --release --locked",
    "tools/release_archive.py package",
    "tools/qualify_distribution.py qualify",
    "tools/create_dolgorae_handoff.py create",
    "tools/verify_release_bundle.py verify",
)
REQUIRED_PATCH_RELEASE_COMMANDS = (
    "$(MAKE) patch-release-preflight",
    "$(MAKE) test-prepare",
    "$(MAKE) test-unit",
    "$(MAKE) test-int",
    "cargo build --release --locked",
    "$(MAKE) release-version-check",
    "tools/release_archive.py package",
    "--gate patch",
    "--patch-base-commit",
    "--prior-make-test-passed",
    "tools/create_dolgorae_handoff.py create",
    "tools/verify_release_bundle.py verify",
)
FORBIDDEN_PATCH_RELEASE_COMMANDS = (
    "$(MAKE) test",
    "$(MAKE) release-prepare",
    "$(MAKE) test-fuzzing",
    "$(MAKE) test-e2e",
    "tools/qualify_distribution.py qualify",
)
CRATE_ORDER = (
    "podway-core",
    "podway-protocol",
    "podway-config",
    "podway-store",
    "podway-git",
    "podway-presets",
    "podway-engine",
    "podway-cli",
)
EXPECTED_ADJACENCY = {
    "podway-core": set(),
    "podway-protocol": {"podway-core"},
    "podway-config": {"podway-core"},
    "podway-store": {"podway-core"},
    "podway-git": {"podway-core"},
    "podway-presets": {"podway-core", "podway-config"},
    "podway-engine": {
        "podway-core",
        "podway-protocol",
        "podway-config",
        "podway-store",
        "podway-git",
        "podway-presets",
    },
    "podway-cli": {
        "podway-core",
        "podway-protocol",
        "podway-config",
        "podway-presets",
        "podway-engine",
    },
}
LOCAL_COMMANDS = {
    "help",
    "version",
    "completions",
    "procedure.validate",
    "procedure.show",
    "procedure.format",
    "procedure.vet",
    "procedure.lint",
    "procedure.check",
    "procedure.graph",
    "procedure.preview",
    "procedure.scaffold",
    "preset.list",
    "preset.show",
    "preset.explain",
}
PROHIBITED_CAPABILITIES = {"command_runner", "git_mutation", "network"}
DEPENDENCY_TABLES = {"dependencies", "dev-dependencies", "build-dependencies"}
RETIRED_COMMANDS = frozenset(
    {
        "daemon *",
        "daemon.install",
        "daemon.logs",
        "daemon.restart",
        "daemon.runtime_reset",
        "daemon.start",
        "daemon.status",
        "daemon.stop",
        "daemon.terminate",
        "daemon.uninstall",
        "daemon.wait-ready",
        "job.cancel",
        "job *",
        "job.list",
        "job.lookup",
        "job.status",
        "job.wait",
        "runtime.reset.apply",
        "runtime reset *",
        "runtime.reset.plan",
        "workspace.mode.apply",
        "workspace mode *",
        "workspace.mode.plan",
    }
)
APPROVED_COMMANDS = frozenset(
    {
        "completions",
        "delegation.accept",
        "delegation.package",
        "delegation.receipt",
        "evidence.read",
        "goal.assess_criteria",
        "goal.assess_criterion",
        "goal.define",
        "goal.revise",
        "group.activate",
        "group.list",
        "group.prior_work",
        "group.replan",
        "group.return",
        "group.show",
        "help",
        "history.attempts",
        "history.blockers",
        "history.dag",
        "history.goal_revisions",
        "history.item",
        "item.add",
        "item.attach",
        "item.check",
        "item.clear",
        "item.record_many",
        "item.remove",
        "item.set",
        "item.uncheck",
        "integration.show",
        "outcome.lookup",
        "preset.explain",
        "preset.list",
        "preset.show",
        "procedure.check",
        "procedure.format",
        "procedure.graph",
        "procedure.lint",
        "procedure.preview",
        "procedure.scaffold",
        "procedure.show",
        "procedure.validate",
        "procedure.vet",
        "session.archive",
        "session.archive_list",
        "session.archive_purge",
        "session.archive_show",
        "session.begin",
        "session.block",
        "session.cancel",
        "session.complete",
        "session.context",
        "session.decide",
        "session.next",
        "session.observe",
        "session.reset",
        "session.retry",
        "session.rework",
        "session.skip",
        "session.start",
        "session.start_replace",
        "session.status",
        "session.terminal_disposition",
        "session.unblock",
        "version",
        "workspace.doctor",
        "workspace.init",
        "workspace.remove",
        "workspace.repair",
        "workspace.reset_all",
        "workspace.show",
    }
)
PROCEDURE_INDEPENDENT_RUNTIME_ERROR_CODES = (
    'ARTIFACT_CHANGED',
    'ARTIFACT_MEDIA_TYPE_NOT_ALLOWED',
    'ARTIFACT_NOT_FOUND',
    'ARTIFACT_UNREADABLE',
    'ATTEMPT_NOT_CURRENT',
    'ATTEMPT_NOT_FOUND',
    'BARE_GIT_REPOSITORY',
    'BLOCKERS_PRESENT',
    'BLOCKER_LIMIT_REACHED',
    'BLOCKER_NOT_CURRENT',
    'BLOCKER_NOT_FOUND',
    'CONFIRMATION_REQUIRED',
    'IDEMPOTENCY_KEY_REUSED',
    'INTERNAL_ERROR',
    'ITEM_ALREADY_SET',
    'ITEM_CONSTRAINT_FAILED',
    'ITEM_NOT_FOUND',
    'ITEM_REVISION_CONFLICT',
    'ITEM_TYPE_MISMATCH',
    'LIST_VALUE_DUPLICATE',
    'LIST_VALUE_NOT_FOUND',
    'MIGRATION_FAILED',
    'MUTATION_OUTCOME_UNKNOWN',
    'NOT_A_GIT_WORKTREE',
    'PATH_OUTSIDE_WORKTREE',
    'PRESET_NOT_FOUND',
    'PROCEDURE_DIGEST_MISMATCH',
    'PROCEDURE_INVALID',
    'PROCEDURE_NOT_FOUND',
    'PROCEDURE_SCHEMA_UNSUPPORTED',
    'REQUEST_INVALID',
    'REQUEST_TOO_LARGE',
    'REQUIRED_ITEMS_MISSING',
    'SESSION_ALREADY_EXISTS',
    'SESSION_ARCHIVE_LIMIT_REACHED',
    'SESSION_ARCHIVE_NOT_ELIGIBLE',
    'SESSION_ARCHIVE_NOT_FOUND',
    'SESSION_CANCELLED',
    'SESSION_ID_MISMATCH',
    'SESSION_NOT_FOUND',
    'SESSION_NOT_RUNNING',
    'SESSION_NOT_TERMINAL',
    'SESSION_RESET_NOT_ELIGIBLE',
    'SESSION_REVISION_CONFLICT',
    'SESSION_START_DECISION_REQUIRED',
    'SESSION_START_STATE_CONFLICT',
    'STAGE_NOT_SKIPPABLE',
    'USER_CONFIG_INVALID',
    'WORKSPACE_ALREADY_INITIALIZED',
    'WORKSPACE_CONFIG_INVALID',
    'WORKSPACE_ID_CONFLICT',
    'WORKSPACE_INIT_CONFLICT',
    'WORKSPACE_MAINTENANCE',
    'WORKSPACE_NOT_INITIALIZED',
    'WORKSPACE_PATH_UNSAFE',
    'WORKSPACE_SCHEMA_UNSUPPORTED',
    'WORKSPACE_STATE_UNREADABLE',
    'WORKSPACE_UUID_MISMATCH',
    'WORKTREE_GONE',
)
V2_RUNTIME_ERROR_CODES = {
    'ATTEMPT_CONTENT_LIMIT_EXCEEDED',
    'CRITERION_CITATION_INVALID',
    'CRITERION_MODE_MIXED',
    'CRITERION_NOT_FOUND',
    'CRITERION_RESULT_MISSING',
    'DECISION_REASON_MISSING',
    'DIGEST_CONFIRMATION_REQUIRED',
    'EVIDENCE_NOT_AVAILABLE',
    'EVIDENCE_PAGE_TOKEN_EXHAUSTED',
    'EVIDENCE_PAGE_TOKEN_STALE',
    'EVIDENCE_REFERENCE_STALE',
    'EVIDENCE_REFERENCE_UNRESOLVED',
    'FRESH_GOAL_ASSESSMENT_MISSING',
    'GOAL_ASSESSMENT_OUTCOME_NOT_ALLOWED',
    'GOAL_REVISION_STALE',
    'GOAL_REVISION_TARGET_NOT_ALLOWED',
    'GOAL_REVISION_TARGET_NOT_REVISION_SAFE',
    'GOAL_TRACKING_NOT_ENABLED',
    'GRAPH_NODE_NOT_FOUND',
    'GRAPH_NODE_TYPE_MISMATCH',
    'MANUAL_REWORK_TARGET_NOT_ALLOWED',
    'MANUAL_REWORK_TARGET_NOT_ON_TRACE',
    'NODE_DEFINITION_NOT_FOUND',
    'OPTION_GUARD_UNSATISFIED',
    'OPTION_NOT_ALLOWED',
    'PROCEDURE_V2_SCHEMA_INVALID',
    'REACTIVATION_FLAG_REQUIRED',
    'ROUTE_NOT_ALLOWED',
    'SESSION_GOAL_ALREADY_DEFINED',
    'SESSION_GOAL_MISSING',
}
V2_AUTHORING_DIAGNOSTIC_CODES = {
    "AUTHORING_SCHEMA_INVALID", "SOURCE_CONSTRUCT_UNSUPPORTED", "FORMAT_NOT_CANONICAL",
    "SOURCE_PROJECTION_BUDGET_EXCEEDED", "GRAPH_PROJECTION_BUDGET_EXCEEDED",
    "ENTRY_NODE_INVALID", "GRAPH_DEFINITION_UNKNOWN", "ROUTE_TARGET_NOT_FOUND",
    "UNREACHABLE_GRAPH_NODE", "NO_TERMINAL_PATH", "ACTION_DISPOSITION_INVALID",
    "DECISION_OPTION_ROUTE_MISSING", "DECISION_ROUTE_OPTION_UNDEFINED",
    "GOAL_ASSESSMENT_OPTION_UNMAPPED", "GOAL_ASSESSMENT_OUTCOME_UNKNOWN",
    "GOAL_ASSESSMENT_OUTCOME_UNREACHABLE",
    "GOAL_ASSESSMENT_REQUIRES_GOAL_TRACKING",
    "GOAL_ASSESSMENT_NOT_DOMINATING_TERMINAL", "EVIDENCE_SOURCE_UNKNOWN",
    "EVIDENCE_SOURCE_SELF_REFERENCE", "EVIDENCE_SOURCE_DOES_NOT_DOMINATE_CONSUMER",
    "SKIPPABLE_EVIDENCE_SOURCE", "EVIDENCE_SELECTOR_UNKNOWN_ITEM",
    "READBACK_BUDGET_EXCEEDED", "NEXT_STATIC_BUDGET_EXCEEDED",
    "DECISION_RECORD_BUDGET_EXCEEDED", "EVIDENCE_PREVIEW_BUDGET_EXCEEDED",
    "PAGE_TOKEN_BUDGET_EXCEEDED", "NEXT_FRAME_BUDGET_EXCEEDED",
    "OBSERVATION_STATIC_MEMBERS_BUDGET_EXCEEDED",
    "ATTEMPT_CONTENT_BUDGET_EXCEEDED",
    "DECISION_SKIP_NOT_ALLOWED", "GRAPH_CYCLE_INVALID", "REWORK_TARGET_NOT_DOMINATING",
    "MANUAL_REWORK_TARGET_UNKNOWN", "AMBIGUOUS_GRAPH_REFERENCE", "UNUSED_NODE_DEFINITION",
    "SINGLE_OPTION_DECISION", "INDISTINGUISHABLE_OPTION_LABELS", "IDENTICAL_EFFECTIVE_ROUTES",
    "OPTION_LABELS_NOT_DISTINCT", "OPTION_CRITERIA_WEAK",
    "WEAK_PURPOSE_GUIDANCE", "WEAK_INTENT_GUIDANCE", "WEAK_OBJECTIVE_GUIDANCE",
    "WEAK_PROMPT_GUIDANCE", "WEAK_CRITERIA_GUIDANCE", "WEAK_REASON_GUIDANCE",
    "EVIDENCE_GUIDANCE_MISSING", "OPTIONAL_EVIDENCE_UNRESOLVABLE",
    "GOAL_CLARIFICATION_PATH_MISSING", "GOAL_ASSESSMENT_TOO_EARLY",
    "MANUAL_REWORK_TARGETS_BROAD",
    "DUPLICATED_NODE_DEFINITION", "GRAPH_NODE_ID_CONFUSING", "REWORK_TOPOLOGY_CONFUSING",
    "NO_REACTIVATION_PATH", "GOAL_REVISION_TARGET_UNSAFE",
    "MULTIPLE_GOAL_ASSESSMENT_SOURCES",
}
CONTRACT_GENERATIONS_PATH = Path("assets/specifications/contract-generations.json")
CONTRACT_GENERATIONS_VERSION = "podway.contract-generations/v1"
CONTRACT_GENERATION_STATUSES = frozenset({"reserved", "supported", "deprecated", "retired"})
GENERATION_RESULT_VARIABLE_POINTS = ("session.observe",)
GENERATION_DETAILS_VARIABLE_POINTS = (
    "CRITERION_CITATION_INVALID",
    "WORKSPACE_CONTRACT_MISMATCH",
)
GENERATION_VARIABLE_POINTS = (
    *GENERATION_RESULT_VARIABLE_POINTS,
    *GENERATION_DETAILS_VARIABLE_POINTS,
)
HISTORICAL_GENERATION_DETAILS = {
    "CRITERION_CITATION_INVALID": [
        {
            "$ref": "urn:podway:schema:v2-runtime-error-details:v2",
            "properties": {"kind": {"const": "CRITERION_CITATION_INVALID"}},
        },
        {"$ref": "urn:podway:schema:criterion-citation-invalid-details:v1"},
    ],
    "LEGACY_RUNTIME_STATE_UNSUPPORTED": [
        {"$ref": "urn:podway:schema:legacy-runtime-state-unsupported-details:v2"},
        {"$ref": "urn:podway:schema:legacy-runtime-state-unsupported-details:v1"},
    ],
    "WORKSPACE_SCHEMA_UNSUPPORTED": [
        {"$ref": "urn:podway:schema:workspace-schema-unsupported-details:v2"},
        {"$ref": "urn:podway:schema:workspace-schema-unsupported-details:v1"},
    ],
}


class VerificationError(Exception):
    """A Phase 0A contract invariant was violated."""

    def __init__(self, message: str, code: str = "contract_verification_failed") -> None:
        super().__init__(message)
        self.code = code


def fail(message: str, code: str = "contract_verification_failed") -> None:
    raise VerificationError(message, code)


FORBIDDEN_PROCEDURE_V1_PATHS = (
    Path("assets/schemas/procedure-v1.schema.json"),
    Path("assets/presets/analysis.yaml"),
    Path("assets/presets/bug-fix.yaml"),
    Path("assets/presets/docs-only.yaml"),
    Path("assets/presets/sw-dev.yaml"),
    Path("crates/podway-config/src/validation.rs"),
    Path("crates/podway-core/src/derive.rs"),
    Path("crates/podway-core/src/transition.rs"),
)
FORBIDDEN_PROCEDURE_V1_SYMBOLS = (
    "StageId",
    "StageProgressState",
    "SessionState",
    "active_stage_id",
    "UnknownReturnTarget",
    "ProcedureFormatV1",
    "ProcedureParseLimitsV1",
    "MAX_PROCEDURE_DOCUMENT_BYTES_V1",
    "MAX_PROCEDURE_DOCUMENT_DEPTH_V1",
    "MAX_PROCEDURE_DOCUMENT_NODES_V1",
    "procedure_format_v1",
)
PROCEDURE_V1_LITERAL = "podway.procedure/" + "v1"
PROCEDURE_V1_LITERAL_ALLOWLIST = {
    Path("docs/architecture-decision-records/0019-procedure-v2-only-product.md"),
    Path("tests/fixtures/storage/daemon-era-v2dfc/generation-1-to-13-ddl.json"),
}
V2_ONLY_TEXT_SUFFIXES = {".csv", ".json", ".md", ".py", ".rs", ".sql", ".toml", ".yaml", ".yml"}
V2_ONLY_SCAN_ROOTS = ("assets", "contracts", "crates", "docs", "fuzz", "quality", "release", "tests", "tools")
V2_ONLY_EXCLUDED_DIRECTORIES = {"target", ".gaori", "artifacts", "dist"}
V2_ONLY_ADR = Path("docs/architecture-decision-records/0019-procedure-v2-only-product.md")
V2_ONLY_ADR_MARKERS = (
    "- Status: Accepted",
    "Procedure v2 is the only supported authoring and runtime model.",
)


def validate_v2_only_surface(root: Path) -> int:
    for relative in FORBIDDEN_PROCEDURE_V1_PATHS:
        if (root / relative).exists():
            fail(f"Procedure v1 path must not exist: {relative}")

    symbol_pattern = re.compile(
        r"\b(?:" + "|".join(re.escape(symbol) for symbol in FORBIDDEN_PROCEDURE_V1_SYMBOLS) + r")\b"
    )
    checked = 0
    for directory_name in ("crates", "fuzz"):
        directory = root / directory_name
        if not directory.exists():
            continue
        for path in directory.rglob("*.rs"):
            if V2_ONLY_EXCLUDED_DIRECTORIES.intersection(path.relative_to(root).parts):
                continue
            match = symbol_pattern.search(path.read_text(encoding="utf-8"))
            if match is not None:
                fail(
                    f"Procedure v1 symbol `{match.group(0)}` must not exist in "
                    f"{path.relative_to(root)}"
                )
            checked += 1

    for directory_name in V2_ONLY_SCAN_ROOTS:
        directory = root / directory_name
        if not directory.exists():
            continue
        for path in directory.rglob("*"):
            relative = path.relative_to(root)
            if V2_ONLY_EXCLUDED_DIRECTORIES.intersection(relative.parts):
                continue
            if not path.is_file() or path.suffix not in V2_ONLY_TEXT_SUFFIXES:
                continue
            if PROCEDURE_V1_LITERAL not in path.read_text(encoding="utf-8"):
                continue
            if relative not in PROCEDURE_V1_LITERAL_ALLOWLIST:
                fail(f"Procedure v1 schema literal is not allowlisted in {relative}")

    decision = root / V2_ONLY_ADR
    if not decision.exists():
        fail(f"Procedure v2-only decision is missing: {V2_ONLY_ADR}")
    decision_text = decision.read_text(encoding="utf-8")
    if any(marker not in decision_text for marker in V2_ONLY_ADR_MARKERS):
        fail("ADR-0019 must remain accepted and preserve the Procedure v2-only decision")
    return checked


def reject_duplicate_keys(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    """Reject duplicate object keys, which JSON parsers otherwise resolve silently.

    A duplicated key in a closed contract asset drops the earlier occurrence without any
    parse error, so a constraint block can disappear from a schema while the file still
    validates as JSON.
    """
    seen: set[str] = set()
    for key, _ in pairs:
        if key in seen:
            fail(f"duplicate JSON object key: {key}")
        seen.add(key)
    return dict(pairs)


def read_json(root: Path, relative: Path, label: str) -> dict[str, Any]:
    path = repository_assets.checked_path(root, relative, label)
    if not path.is_file():
        fail(f"{label} is missing: {relative.as_posix()}")
    try:
        with path.open(encoding="utf-8") as handle:
            value = json.load(handle, object_pairs_hook=reject_duplicate_keys)
    except (OSError, json.JSONDecodeError) as error:
        fail(f"cannot parse {label}: {error}")
    if not isinstance(value, dict):
        fail(f"{label} must be a JSON object")
    return value


def catalog_route_availability(root: Path) -> dict[str, str]:
    path = repository_assets.checked_path(root, COMMAND_CATALOG_PATH, "command catalog")
    if not path.is_file():
        fail("command catalog is missing")
    text = path.read_text(encoding="utf-8")
    if not re.search(r"^schema: podway\.command-catalog/v2$", text, flags=re.MULTILINE):
        fail("command catalog does not declare podway.command-catalog/v2")
    names = re.findall(r"^- name: ([a-z][a-z0-9._-]*)$", text, flags=re.MULTILINE)
    entries = re.findall(
        r"^- name: ([a-z][a-z0-9._-]*)\n  availability: ([a-z_]+)$",
        text,
        flags=re.MULTILINE,
    )
    if not names:
        fail("command catalog contains no commands")
    if len(names) != len(set(names)):
        fail("command catalog command names must be unique")
    if len(entries) != len(names):
        fail("every command catalog entry must declare availability immediately after its name")
    availability = dict(entries)
    if set(availability.values()) - {"executable", "reserved_contract"}:
        fail("command catalog availability must be executable or reserved_contract")
    return availability


def catalog_commands(root: Path) -> set[str]:
    return set(catalog_route_availability(root))


def expected_route_availability(command: str) -> str:
    """All retained daemon-free routes are executable; retired routes are absent."""
    if command not in APPROVED_COMMANDS:
        fail(f"command is outside the daemon-free route inventory: {command}")
    return "executable"


def validate_catalog_inventory(root: Path) -> int:
    availability = catalog_route_availability(root)
    commands = set(availability)
    if commands != APPROVED_COMMANDS:
        fail("command catalog must contain the daemon-free executable route set")
    expected_availability = {command: expected_route_availability(command) for command in commands}
    if availability != expected_availability:
        fail("command catalog availability must match the daemon-free route set exactly")

    runtime = read_json(root, Path("assets/specifications/error-codes.json"), "error catalog")
    if set(runtime) != {"schema", "exit_codes", "errors"}:
        fail("error catalog has unexpected or missing top-level fields")
    entries = runtime.get("errors")
    delegation_errors = {
        "DELEGATION_NOT_APPLICABLE",
        "DELEGATION_RECEIPT_REQUIRED",
        "DELEGATION_RECEIPT_STALE",
        "DELEGATION_BINDING_MISMATCH",
        "DELEGATION_ALREADY_ACCEPTED",
    }
    if not isinstance(entries, list):
        fail("runtime error catalog must contain the exact canonical direct errors")
    runtime_codes = [entry.get("code") for entry in entries if isinstance(entry, dict)]
    if len(runtime_codes) != len(entries) or len(set(runtime_codes)) != len(runtime_codes):
        fail("runtime error catalog codes must be unique strings")
    scoped_rejections = {
        "GROUP_SELECTION_STALE", "GROUP_DEFINITION_MISMATCH",
        "GROUP_ACTIVATION_NOT_ALLOWED", "GROUP_RETURN_NOT_ALLOWED", "GROUP_PLAN_STALE",
        "GROUP_EXECUTION_NOT_FOUND", "HISTORY_PAGE_TOKEN_STALE",
        "OUTCOME_LOOKUP_BUDGET_EXCEEDED", "RESPONSE_BUDGET_EXCEEDED",
        "SESSION_TERMINAL_DISPOSITION_ALREADY_RECORDED",
    }
    expected_codes = set(PROCEDURE_INDEPENDENT_RUNTIME_ERROR_CODES) | V2_RUNTIME_ERROR_CODES | delegation_errors | scoped_rejections | {
        "WORKSPACE_BUSY", "LEGACY_RUNTIME_STATE_UNSUPPORTED",
        "WORKSPACE_CONTRACT_MISMATCH", "COMMAND_RETIRED",
    }
    if set(runtime_codes) != expected_codes:
        fail("runtime error catalog omits a required v2-only code")
    expected_exit_codes = {"0": "success", "1": "domain", "2": "usage", "4": "conflict", "5": "workspace", "6": "internal"}
    if runtime["exit_codes"] != expected_exit_codes:
        fail("error catalog must retire daemon exit class 3")
    error_schema = read_json(root, Path("assets/schemas/error-v2.schema.json"), "direct error schema")
    if set(error_schema["properties"]["code"]["enum"]) != expected_codes:
        fail("direct error schema disagrees with the exact canonical inventory")
    code_rules = [rule for rule in error_schema["allOf"]
                  if "const" in rule.get("if", {}).get("properties", {}).get("code", {})]
    rules = {rule["if"]["properties"]["code"]["const"]: rule["then"]["properties"]
             for rule in code_rules}
    if set(rules) != expected_codes or len(code_rules) != len(expected_codes):
        fail("each direct error must have one closed metadata rule")
    successor_details = generation_successor_details(root)
    for entry in entries:
        if not isinstance(entry.get("summary"), str) or not entry["summary"]:
            fail("runtime error entries require a summary")
        rule = rules[entry["code"]]
        if (entry.get("exit_code"), entry.get("retryable")) != (rule["exit_code"]["const"], rule["retryable"]["const"]):
            fail("direct error catalog metadata disagrees with its schema")
        if entry["code"] in scoped_rejections:
            if rule["details"] != {"type": "object", "additionalProperties": False} or "details_schema" in entry:
                fail("scoped execution rejection must have closed empty details")
            continue
        branches = rule["details"].get("oneOf")
        historical = HISTORICAL_GENERATION_DETAILS.get(entry["code"], [])
        if branches is None:
            reference = rule["details"].get("$ref", "")
        elif (
            isinstance(branches, list)
            and len(branches) == 2 + len(historical)
            and branches[2:] == historical
            and all(isinstance(branch, dict) for branch in branches)
        ):
            first, second = branches[:2]
            reference = first.get("$ref", "")
            if (
                set(first) - {"$ref", "properties"}
                or first.get("properties", {}) not in ({}, {"kind": {"const": entry["code"]}})
            ):
                fail("direct error catalog details disagree with their closed schema")
            successor = re.fullmatch(r"urn:podway:schema:(.+):v([1-9][0-9]*)", second.get("$ref", ""))
            if (
                set(second) != {"$ref"}
                or successor is None
                or f"podway.{successor[1]}/v{successor[2]}"
                not in successor_details[entry["code"]]
            ):
                fail("direct error catalog details disagree with their declared successor")
        else:
            reference = ""
        if "#" not in reference:
            match = re.fullmatch(r"urn:podway:schema:(.+):v([1-9][0-9]*)", reference)
            if match is None or entry.get("details_schema") != f"podway.{match[1]}/v{match[2]}":
                fail("direct error catalog details disagree with their closed schema")
        elif reference != "urn:podway:schema:v2-result-components:v4#/$defs/genericObject" or "details_schema" in entry:
            fail("generic direct error details must not declare a closed detail family")

    authoring = read_json(
        root, Path("assets/specifications/authoring-diagnostics.json"),
        "authoring diagnostic catalog",
    )
    if set(authoring) != {"schema", "diagnostics"} or authoring.get("schema") != "podway.authoring-diagnostic-catalog/v1":
        fail("authoring diagnostic catalog has an invalid shape or identity")
    diagnostics = authoring.get("diagnostics")
    if not isinstance(diagnostics, list) or len(diagnostics) != len(V2_AUTHORING_DIAGNOSTIC_CODES):
        fail("authoring diagnostic catalog must be the exhaustive v2 inventory")
    diagnostic_codes = [entry.get("code") for entry in diagnostics if isinstance(entry, dict)]
    if set(diagnostic_codes) != V2_AUTHORING_DIAGNOSTIC_CODES or len(diagnostic_codes) != len(set(diagnostic_codes)):
        fail("authoring diagnostic catalog has missing, duplicate, or unapproved codes")
    if set(runtime_codes) & set(diagnostic_codes):
        fail("runtime errors and authoring diagnostics must use disjoint code namespaces")
    for entry in diagnostics:
        if set(entry) != {"code", "severity", "summary"}:
            fail("authoring diagnostic entry has unexpected or missing fields")
        if entry["severity"] not in {"error", "warning"} or not isinstance(entry["summary"], str) or not entry["summary"]:
            fail("authoring diagnostic entry has an invalid severity or summary")
    return len(entries) + len(diagnostics)


def load_contract_generations(root: Path) -> dict[str, Any]:
    declaration = read_json(root, CONTRACT_GENERATIONS_PATH, "contract generations declaration")
    if set(declaration) != {"schema", "default", "generations"}:
        fail("contract generations declaration has unexpected or missing top-level fields")
    if declaration["schema"] != CONTRACT_GENERATIONS_VERSION:
        fail("contract generations declaration identity is invalid")
    default = declaration["default"]
    generations = declaration["generations"]
    if (
        not isinstance(default, int)
        or isinstance(default, bool)
        or not isinstance(generations, list)
        or not generations
    ):
        fail("contract generations declaration default or generations are invalid")
    seen: set[int] = set()
    for index, generation in enumerate(generations, start=1):
        if not isinstance(generation, dict) or set(generation) != {"generation", "status", "selections"}:
            fail("contract generations entry has unexpected or missing fields")
        number = generation["generation"]
        if (
            not isinstance(number, int)
            or isinstance(number, bool)
            or number != index
            or number in seen
        ):
            fail("contract generations must be unique consecutive integers starting at one")
        seen.add(number)
        if generation["status"] not in CONTRACT_GENERATION_STATUSES:
            fail("contract generations status is outside the closed status set")
        selections = generation["selections"]
        if not isinstance(selections, dict) or set(selections) != set(GENERATION_VARIABLE_POINTS):
            fail("contract generations selections must declare exactly the variable points")
        for variable, family in selections.items():
            if not isinstance(family, str) or re.fullmatch(r"podway\.[a-z0-9-]+/v[1-9][0-9]*", family) is None:
                fail(f"contract generations selection is not a closed family: {variable}")
    if default not in seen:
        fail("contract generations default must name a declared generation")
    if generations[default - 1]["status"] not in {"supported", "deprecated"}:
        fail("contract generations default must be supported or deprecated")
    return declaration


def generation_successor_details(root: Path) -> dict[str, set[str]]:
    declaration = load_contract_generations(root)
    default = declaration["default"]
    successors = {code: set() for code in GENERATION_DETAILS_VARIABLE_POINTS}
    for generation in declaration["generations"]:
        if generation["generation"] == default:
            continue
        for code in GENERATION_DETAILS_VARIABLE_POINTS:
            successors[code].add(generation["selections"][code])
    successors.update({
        "LEGACY_RUNTIME_STATE_UNSUPPORTED": {
            "podway.legacy-runtime-state-unsupported-details/v3",
        },
        "EVIDENCE_NOT_AVAILABLE": {"podway.scoped-evidence-unavailable-details/v1"},
        "OPTION_GUARD_UNSATISFIED": {"podway.scoped-option-guard-unsatisfied-details/v1"},
        "OPTION_NOT_ALLOWED": {"podway.scoped-option-not-allowed-details/v1"},
        "ROUTE_NOT_ALLOWED": {"podway.scoped-group-replan-required-details/v1"},
        "WORKSPACE_MAINTENANCE": {
            "podway.workspace-maintenance-details/v2",
        },
        "WORKSPACE_SCHEMA_UNSUPPORTED": {
            "podway.workspace-schema-unsupported-details/v3",
        },
    })
    return successors


def family_urn(family: str) -> str:
    name, _, version = family.rpartition("/v")
    return f"urn:podway:schema:{name.removeprefix('podway.')}:v{version}"


def command_catalog_blocks(root: Path) -> dict[str, str]:
    path = repository_assets.checked_path(root, COMMAND_CATALOG_PATH, "command catalog")
    text = path.read_text(encoding="utf-8")
    return dict(re.findall(r"^- name: ([a-z][a-z0-9._-]*)\n((?:  [^\n]+(?:\n|$))*)", text, re.MULTILINE))


def catalog_list(block: str, field: str) -> list[str]:
    match = re.search(rf"^  {field}:\n((?:  - [^\n]+(?:\n|$))+)", block, re.MULTILINE)
    return [line[4:] for line in match[1].splitlines()] if match else []


def catalog_result_schemas(root: Path, command: str) -> list[str]:
    schemas = catalog_list(command_catalog_blocks(root).get(command, ""), "result_schemas")
    if not schemas:
        fail(f"command catalog entry declares no result schemas: {command}")
    return schemas


def validate_read_profile(root: Path) -> int:
    declaration = read_json(root, READ_PROFILE_PATH, "read profile")
    if set(declaration) != {"schema", "read_schemas", "reserved_read_schemas", "legacy_local_reads", "error_actions"} \
            or declaration["schema"] != "podway.read-profile-declaration/v1":
        fail("read profile declaration has unexpected fields or schema")

    # Catalog argv is representative. These families need a flag to select their result.
    flagged_reads = {
        ("session.status", "podway.scoped-compact-status-result/v1"): "--compact",
        ("session.status", "podway.scoped-verbose-status-result/v1"): "--verbose",
        ("version", "podway.version-result/v2"): "--identity",
        ("version", "podway.read-profile-result/v1"): "--read-schemas",
        ("session.archive_list", "podway.session-archive-list-result/v3"): "--limit",
    }
    panel_branches = {
        ("version", "podway.read-profile-result/v1"): "versionReadProfile",
        ("session.archive_list", "podway.session-archive-list-result/v3"): "sessionArchiveListPaged",
    }
    remote_reads = {
        ("group.list", "group list"),
        ("group.prior_work", "group prior-work"),
        ("group.show", "group show"),
        ("history.attempts", "history attempts"),
        ("history.blockers", "history blockers"),
        ("history.dag", "history dag"),
        ("history.goal_revisions", "history goal-revisions"),
        ("session.archive_list", "archive list"),
        ("session.archive_list", "archive list --limit"),
        ("session.archive_show", "archive show"),
        ("session.context", "context show"),
        ("session.observe", "observe"),
        ("session.status", "status"),
        ("session.status", "status --compact"),
        ("session.status", "status --verbose"),
    }
    expected: dict[str, dict[tuple[str, str], Any]] = {
        "read_schemas": {}, "reserved_read_schemas": {}, "legacy_local_reads": {},
    }
    generations = load_contract_generations(root)
    availability = catalog_route_availability(root)
    for route, block in command_catalog_blocks(root).items():
        operation = re.search(r"^  operation: ([a-z_]+)$", block, re.MULTILINE)
        if operation is None or operation[1] not in {"static", "query"}:
            continue
        cli = " ".join(catalog_list(block, "cli"))
        workspace = re.search(r"^  workspace_required: (true|false)$", block, re.MULTILINE)
        if not cli or workspace is None:
            fail(f"read catalog entry is missing CLI or worktree selection: {route}")
        worktree = workspace[1] == "true"
        base = {
            "command": cli, "route": route, "target": "worktree" if worktree else "none",
            "local_effects": ["lock"] if worktree and route != "integration.show" else [],
        }
        catalog_families = set(catalog_list(block, "result_schemas"))
        if not catalog_families and operation[1] == "query":
            expected["legacy_local_reads"][route, cli] = base
        # PANEL families on an existing route are reserved until the catalog serves them.
        registered_families = {family for name, family in panel_branches if name == route}
        for family in sorted(catalog_families | registered_families):
            flag = flagged_reads.get((route, family))
            command = f"{cli} {flag}" if flag else cli
            pair = (route, command)
            section = "reserved_read_schemas"
            if availability[route] == "executable" and family in catalog_families:
                section = "read_schemas"
            row = expected[section].setdefault(pair, {
                **base, "command": command, "remote": pair in remote_reads,
                "selector": "contract_generation", "variants": [],
            })
            values = [generation["generation"] for generation in generations["generations"]
                      if generation["selections"].get(route) == family]
            row["variants"].extend({"schema": family, "selector_value": value} for value in values or [None])

    pairs = set()
    actual_remote = set()
    for section, expected_rows in expected.items():
        rows = declaration[section]
        if not isinstance(rows, list):
            fail(f"read profile {section} must be an array")
        ordered_pairs = []
        for row in rows:
            if not isinstance(row, dict) or any(not isinstance(row.get(key), str) for key in ("route", "command")):
                fail(f"read profile {section} row must name a route and command")
            pair = (row["route"], row["command"])
            if pair in pairs:
                fail(f"duplicate read profile route and command: {pair}")
            pairs.add(pair)
            ordered_pairs.append(pair)
            comparison = row
            if section != "legacy_local_reads":
                if not isinstance(row.get("remote"), bool):
                    fail(f"read profile remote must be boolean: {pair}")
                if row["remote"]:
                    actual_remote.add(pair)
                variants = row.get("variants")
                if not isinstance(variants, list) or not variants:
                    fail(f"read profile variants must be a nonempty array: {pair}")
                values = []
                for variant in variants:
                    if not isinstance(variant, dict) or set(variant) != {"schema", "selector_value"} \
                            or not isinstance(variant["schema"], str):
                        fail(f"read profile variant must declare a schema and selector_value: {pair}")
                    value = variant["selector_value"]
                    if value is not None and not (isinstance(value, int) and not isinstance(value, bool) and value in (1, 2)):
                        fail(f"invalid read profile selector_value: {pair}")
                    values.append(value)
                if values != [None] and (len(values) != 2 or set(values) != {1, 2}):
                    fail(f"read profile variants must share a family or bind each generation once: {pair}")
                comparison = {**row, "variants": sorted(variants, key=lambda variant: variant["selector_value"] or 0)}
            if comparison != expected_rows.get(pair):
                fail(f"read profile {section} disagrees with the catalog or observer policy: {pair}")
        if ordered_pairs != sorted(expected_rows):
            fail(f"read profile {section} must cover its catalogued reads in route and command order")
    if actual_remote != remote_reads:
        fail("read profile must declare exactly the remote observer allowlist")

    output = read_json(root, Path("assets/schemas/output-v4.schema.json"), "read profile envelope")
    for (route, family), name in panel_branches.items():
        worktree = route == "session.archive_list"
        expected_branch = {
            "properties": {"command": {"const": route}, "result": {"$ref": family_urn(family)}},
            "not": {"anyOf": [{"required": ["session"]}]},
        }
        if worktree:
            expected_branch["required"] = ["workspace"]
        else:
            expected_branch["not"]["anyOf"].insert(0, {"required": ["workspace"]})
        if output["oneOf"].count({"$ref": f"#/$defs/{name}"}) != 1 or output["$defs"].get(name) != expected_branch:
            fail(f"read profile Output v4 branch drift: {name}")

    catalog = read_json(root, Path("assets/specifications/error-codes.json"), "error catalog")
    codes = [entry["code"] for entry in catalog["errors"]]
    actions = declaration["error_actions"]
    if not isinstance(actions, dict) or list(actions) != sorted(set(codes)) or len(codes) != len(set(codes)):
        fail("read profile error actions must cover each catalogued code once in code order")
    profile_schema = read_json(root, Path("assets/schemas/read-profile-result-v1.schema.json"), "read profile result")
    error_properties = profile_schema["$defs"]["error"]["properties"]
    if {code for code, action in actions.items() if action == "retry"} != {"WORKSPACE_BUSY", "WORKSPACE_MAINTENANCE"}:
        fail("only WORKSPACE_BUSY and WORKSPACE_MAINTENANCE may retry the same request")
    published = {}
    for entry in catalog["errors"]:
        code, exit_code = entry["code"], entry["exit_code"]
        action = actions[code]
        if action not in error_properties["action_class"]["enum"] or not (
            isinstance(exit_code, int) and not isinstance(exit_code, bool)
            and exit_code in error_properties["exit_code"]["enum"]
        ):
            fail(f"read profile error action or exit code is invalid: {code}")
        published[code] = {"code": code, "exit_code": exit_code, "action_class": action, "retryable": action == "retry"}

    answers = read_json(root, CURRENT_ANSWERS_PATH, "direct known answers")
    profile = answers["fixtures"]["podway.read-profile-result/v1"]
    for row in profile["errors"]:
        exit_code = row.get("exit_code")
        if not isinstance(exit_code, int) or isinstance(exit_code, bool) or not isinstance(row.get("retryable"), bool) \
                or row != published.get(row.get("code")):
            fail(f"read profile published error disagrees with the error policy: {row}")
    return len(pairs) + len(published)


SESSION_CONTEXT_REF_PATTERN = (
    r"^aq:[a-z][a-z0-9]{0,31}:[a-z][a-z0-9-]{0,31}:[A-Za-z0-9][A-Za-z0-9._-]{0,186}$"
)
SESSION_CONTEXT_UUID_PATTERN = (
    r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
)
SESSION_CONTEXT_SESSION_REF_PATTERN = (
    r"^aq:podway:session:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
)


def validate_session_context_contract(root: Path) -> int:
    schema_path = Path("assets/schemas/session-context-result-v1.schema.json")
    schema = read_json(root, schema_path, "session context result schema")
    expected_schema = {
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "urn:podway:schema:session-context-result:v1",
        "title": "Podway Session Context Result v1",
        "type": "object",
        "additionalProperties": False,
        "required": [
            "schema",
            "workspace",
            "session",
            "session_location",
            "session_ref",
            "context_refs",
        ],
        "properties": {
            "schema": {"const": "podway.session-context-result/v1"},
            "workspace": {"type": "string", "pattern": SESSION_CONTEXT_UUID_PATTERN},
            "session": {"type": "string", "pattern": SESSION_CONTEXT_UUID_PATTERN},
            "session_location": {"enum": ["current", "archived"]},
            "session_ref": {"type": "string", "pattern": SESSION_CONTEXT_SESSION_REF_PATTERN},
            "context_refs": {
                "type": "array",
                "maxItems": 16,
                "uniqueItems": True,
                "items": {
                    "type": "string",
                    "minLength": 8,
                    "maxLength": 256,
                    "pattern": SESSION_CONTEXT_REF_PATTERN,
                },
            },
        },
    }
    if schema != expected_schema:
        fail("session-context-result-v1.schema.json disagrees with ADR-0046 ref grammar or bounds")

    output = read_json(root, Path("assets/schemas/output-v4.schema.json"), "session context envelope")
    expected_branch = {
        "required": ["workspace"],
        "properties": {
            "command": {"const": "session.context"},
            "result": {"$ref": "urn:podway:schema:session-context-result:v1"},
        },
        "not": {"anyOf": [{"required": ["session"]}]},
    }
    if output["oneOf"].count({"$ref": "#/$defs/sessionContext"}) != 1 \
            or output["$defs"].get("sessionContext") != expected_branch:
        fail("sessionContext Output v4 branch drift")

    answers = read_json(root, CURRENT_ANSWERS_PATH, "direct known answers")
    fixture = answers["fixtures"].get("podway.session-context-result/v1")
    if not isinstance(fixture, dict):
        fail("current-contracts.json omits podway.session-context-result/v1 fixture")
    session = fixture.get("session")
    session_ref = fixture.get("session_ref")
    if not isinstance(session, str) or session_ref != f"aq:podway:session:{session}":
        fail("session context known answer session_ref disagrees with session UUID")
    refs = fixture.get("context_refs")
    if not isinstance(refs, list) or len(refs) > 16 or not all(isinstance(ref, str) for ref in refs) or len(refs) != len(set(refs)):
        fail("session context known answer context_refs violates count or uniqueness bounds")
    ref_re = re.compile(SESSION_CONTEXT_REF_PATTERN)
    for ref in refs:
        if not isinstance(ref, str) or len(ref.encode("utf-8")) > 256 or not ref_re.fullmatch(ref):
            fail(f"session context known answer contains invalid ref: {ref!r}")

    catalog_blocks = command_catalog_blocks(root)
    context_block = catalog_blocks.get("session.context")
    if context_block is None:
        fail("command-catalog.yaml must enroll served session.context")
    if catalog_list(context_block, "cli") != ["context", "show"] \
            or catalog_list(context_block, "result_schemas") != ["podway.session-context-result/v1"]:
        fail("command-catalog.yaml session.context entry disagrees with ADR-0046")

    routes_doc = read_json(root, ROUTES_PATH, "command routes")
    context_route = next(
        (entry for entry in routes_doc.get("routes", []) if entry.get("command") == "session.context"),
        None,
    )
    if context_route != {
        "command": "session.context",
        "availability": "executable",
        "owner": "podway-engine",
        "path": ["podway-cli", "podway-engine"],
        "execution": "direct",
        "capabilities": [],
    }:
        fail("command-routes.json must enroll session.context as an executable direct route")

    profile = read_json(root, READ_PROFILE_PATH, "read profile")
    expected_profile_row = {
        "command": "context show",
        "route": "session.context",
        "target": "worktree",
        "remote": True,
        "local_effects": ["lock"],
        "selector": "contract_generation",
        "variants": [{"schema": "podway.session-context-result/v1", "selector_value": None}],
    }
    matching_rows = [row for row in profile["read_schemas"] if row.get("route") == "session.context"]
    if matching_rows != [expected_profile_row]:
        fail("read-profile-v1.json must enroll session.context (context show) as remote-eligible with session-context-result/v1")
    return len(refs) + 4


def validate_dirws_contracts(root: Path) -> int:
    workspace_v4 = read_json(root, Path("assets/schemas/workspace-v4.schema.json"), "workspace v4 schema")
    if (
        workspace_v4.get("$id") != "urn:podway:schema:workspace:v4"
        or workspace_v4.get("additionalProperties") is not False
        or set(workspace_v4.get("required", [])) != {"schema", "workspace_kind"}
        or workspace_v4["properties"].get("schema") != {"const": "podway.workspace/v4"}
        or workspace_v4["properties"].get("workspace_kind") != {"enum": ["git_worktree", "directory"]}
        or "default_preset" in workspace_v4["properties"]
        or "job_queue" in workspace_v4["properties"]
    ):
        fail("workspace-v4.schema.json disagrees with ADR-0047 closed schema rules")

    for filename, expected_id, expected_schema in (
        (
            "workspace-reset-marker-v2.schema.json",
            "urn:podway:schema:workspace-reset-marker:v2",
            "podway.workspace-reset-marker/v2",
        ),
        (
            "workspace-removal-marker-v3.schema.json",
            "urn:podway:schema:workspace-removal-marker:v3",
            "podway.workspace-removal-marker/v3",
        ),
        (
            "workspace-maintenance-intent-marker-v2.schema.json",
            "urn:podway:schema:workspace-maintenance-intent-marker:v2",
            "podway.workspace-maintenance-intent-marker/v2",
        ),
    ):
        marker = read_json(root, Path("assets/schemas") / filename, filename)
        branches = marker.get("properties", {}).get("root_identity", {}).get("oneOf")
        if (
            marker.get("$id") != expected_id
            or marker.get("additionalProperties") is not False
            or marker.get("properties", {}).get("schema") != {"const": expected_schema}
            or not isinstance(branches, list)
            or len(branches) != 2
            or branches[0].get("additionalProperties") is not False
            or branches[1].get("additionalProperties") is not False
            or branches[0].get("properties", {}).get("workspace_kind") != {"const": "git_worktree"}
            or branches[1].get("properties", {}).get("workspace_kind") != {"const": "directory"}
            or set(branches[0].get("required", []))
            != {"workspace_kind", "root_path_bytes_base64url", "common_dir_identity", "worktree_admin_identity"}
            or set(branches[1].get("required", []))
            != {"workspace_kind", "root_path_bytes_base64url", "directory_root_identity"}
        ):
            fail(f"{filename} disagrees with ADR-0047 discriminated root_identity contract")

    recipe_v3 = read_json(root, Path("assets/schemas/recovery-recipe-v3.schema.json"), "recovery recipe v3")
    if recipe_v3.get("additionalProperties") is not False:
        fail("recovery-recipe-v3.schema.json must close additionalProperties")
    init_branch = next(
        (
            branch
            for branch in recipe_v3.get("oneOf", [])
            if branch.get("properties", {}).get("command") == {"const": "workspace.init"}
            and branch.get("properties", {}).get("action") == {"const": "resume_maintenance"}
        ),
        None,
    )
    init_argvs = init_branch["properties"]["argv"].get("oneOf", []) if isinstance(init_branch, dict) else []
    expected_init_prefixes = [
        ["podway", "--json", "init", "--idempotency-key"],
        ["podway", "--json", "init", "--repair", "--idempotency-key"],
        ["podway", "--json", "init", "--workspace-kind", "directory", "--idempotency-key"],
        ["podway", "--json", "init", "--workspace-kind", "directory", "--repair", "--idempotency-key"],
    ]
    key_item_schema = {"type": "string", "minLength": 1, "maxLength": 256}
    if len(init_argvs) != len(expected_init_prefixes):
        fail("recovery-recipe-v3.schema.json must admit 5/6/7/8-item workspace.init resume_maintenance argvs")
    for item, prefix in zip(init_argvs, expected_init_prefixes, strict=True):
        expected_len = len(prefix) + 1
        expected_prefix_items = [{"const": token} for token in prefix] + [key_item_schema]
        if (
            item.get("minItems") != expected_len
            or item.get("maxItems") != expected_len
            or item.get("items") is not False
            or item.get("prefixItems") != expected_prefix_items
        ):
            fail("recovery-recipe-v3.schema.json workspace.init resume_maintenance argv prefix drift")

    maint_v2 = read_json(
        root,
        Path("assets/schemas/workspace-maintenance-details-v2.schema.json"),
        "workspace maintenance details v2",
    )
    if (
        maint_v2.get("additionalProperties") is not False
        or maint_v2.get("properties", {}).get("schema") != {"const": "podway.workspace-maintenance-details/v2"}
        or maint_v2.get("properties", {}).get("recovery") != {"$ref": "urn:podway:schema:recovery-recipe:v3"}
    ):
        fail("workspace-maintenance-details-v2.schema.json must close additionalProperties and reference recovery-recipe:v3")

    error_schema = read_json(root, Path("assets/schemas/error-v2.schema.json"), "direct error schema")
    maint_rule = next(
        (
            rule["then"]["properties"]["details"]
            for rule in error_schema.get("allOf", [])
            if rule.get("if", {}).get("properties", {}).get("code") == {"const": "WORKSPACE_MAINTENANCE"}
        ),
        None,
    )
    if maint_rule != {
        "oneOf": [
            {"$ref": "urn:podway:schema:workspace-maintenance-details:v1"},
            {"$ref": "urn:podway:schema:workspace-maintenance-details:v2"},
        ]
    }:
        fail("error-v2.schema.json WORKSPACE_MAINTENANCE must admit v1 and v2 via oneOf")

    legacy_v4 = read_json(
        root,
        Path("assets/schemas/legacy-runtime-state-unsupported-details-v4.schema.json"),
        "legacy runtime state details v4",
    )
    if (
        legacy_v4.get("additionalProperties") is not False
        or legacy_v4.get("properties", {}).get("schema")
        != {"const": "podway.legacy-runtime-state-unsupported-details/v4"}
        or legacy_v4.get("properties", {}).get("store_schema_version", {}).get("maximum") != 17
    ):
        fail("legacy-runtime-state-unsupported-details-v4.schema.json must close additionalProperties and cap store_schema_version at 17")

    newer_v4 = read_json(
        root,
        Path("assets/schemas/workspace-schema-unsupported-details-v4.schema.json"),
        "workspace schema unsupported details v4",
    )
    if (
        newer_v4.get("additionalProperties") is not False
        or newer_v4.get("properties", {}).get("schema")
        != {"const": "podway.workspace-schema-unsupported-details/v4"}
        or newer_v4.get("properties", {}).get("supported_store_schema_version") != {"const": 18}
        or newer_v4.get("properties", {}).get("store_schema_version", {}).get("minimum") != 19
    ):
        fail("workspace-schema-unsupported-details-v4.schema.json must close additionalProperties and bind supported 18 and newer >= 19")

    return 8


def validate_contract_generations(root: Path) -> int:
    declaration = load_contract_generations(root)
    generations = declaration["generations"]
    default = declaration["default"]
    observation_families = [
        generation["selections"]["session.observe"] for generation in generations
    ]

    output = read_json(root, Path("assets/schemas/output-v4.schema.json"), "direct output schema")
    observation = output["$defs"]["successorObservation"]["properties"]
    branches = observation["result"].get("oneOf")
    if (
        observation["command"] != {"const": "session.observe"}
        or not isinstance(branches, list)
        or len(branches) != len(generations)
        or any(set(branch) != {"$ref"} for branch in branches)
        or [branch["$ref"] for branch in branches] != [family_urn(family) for family in observation_families]
    ):
        fail("Output v4 session.observe selection disagrees with the contract generations declaration")
    if output["$defs"]["successorObservationSummary"]["properties"] != {
        "command": {"enum": ["session.next", "session.status"]},
        "result": {"$ref": family_urn(observation_families[0])},
    }:
        fail("Output v4 next and standard status must retain the generation-invariant observation")

    error_schema = read_json(root, Path("assets/schemas/error-v2.schema.json"), "direct error schema")
    code_rules = [
        rule for rule in error_schema["allOf"]
        if "const" in rule.get("if", {}).get("properties", {}).get("code", {})
    ]
    rules = {
        rule["if"]["properties"]["code"]["const"]: rule["then"]["properties"] for rule in code_rules
    }
    runtime = read_json(root, Path("assets/specifications/error-codes.json"), "error catalog")
    entries = {entry["code"]: entry for entry in runtime["errors"] if isinstance(entry, dict)}
    for code in GENERATION_DETAILS_VARIABLE_POINTS:
        expected = [generation["selections"][code] for generation in generations]
        details = rules.get(code, {}).get("details", {})
        branches = details.get("oneOf")
        historical = HISTORICAL_GENERATION_DETAILS.get(code, [])
        if (
            not isinstance(branches, list)
            or len(branches) != len(generations) + len(historical)
            or branches[len(generations):] != historical
        ):
            fail("Error v2 details selection disagrees with the contract generations declaration")
        for index, branch in enumerate(branches[:len(generations)]):
            reference = branch.get("$ref", "")
            match = re.fullmatch(r"urn:podway:schema:(.+):v([1-9][0-9]*)", reference)
            extra_keys = set(branch) - {"$ref"} if index else set(branch) - {"$ref", "properties"}
            if (
                extra_keys
                or match is None
                or f"podway.{match[1]}/v{match[2]}" != expected[index]
            ):
                fail("Error v2 details selection disagrees with the contract generations declaration")
        if branches[0].get("properties", {}) not in ({}, {"kind": {"const": code}}):
            fail("Error v2 default details selection must be the closed family rule")
        if entries.get(code, {}).get("details_schema") != expected[default - 1]:
            fail("error catalog details_schema disagrees with the default generation selection")

    if catalog_result_schemas(root, "session.observe") != observation_families:
        fail("command catalog session.observe result schemas disagree with the contract generations declaration")
    return len(generations)


def validate_contract_identifiers(root: Path) -> int:
    adjacency = read_json(root, ADJACENCY_PATH, "Cargo adjacency contract")
    routes = read_json(root, ROUTES_PATH, "command route contract")
    expected_contract_versions = {
        "Cargo adjacency contract": (adjacency, ADJACENCY_VERSION),
        "command route contract": (routes, ROUTES_VERSION),
    }
    for label, (contract, expected_version) in expected_contract_versions.items():
        if contract.get("contract_version") != expected_version:
            fail(f"{label} does not declare {expected_version}")

    schema_files = sorted(
        path
        for path in repository_assets.regular_files(root, "assets/schemas", required=True)
        if path.endswith(".schema.json")
    )
    if not schema_files:
        fail("no versioned JSON schemas were found")
    for relative_name in schema_files:
        path = repository_assets.checked_path(root, Path(relative_name), "schema")
        try:
            schema = json.loads(
                path.read_text(encoding="utf-8"), object_pairs_hook=reject_duplicate_keys
            )
        except (OSError, json.JSONDecodeError) as error:
            fail(f"cannot parse schema {relative_name}: {error}")
        match = re.fullmatch(r"(.+)-v([1-9][0-9]*)\.schema\.json", Path(relative_name).name)
        if match is None:
            fail(f"schema filename is not versioned: {relative_name}")
        basename, version = match.groups()
        expected_id = f"urn:podway:schema:{basename}:v{version}"
        if schema.get("$schema") != "https://json-schema.org/draft/2020-12/schema":
            fail(f"schema draft identifier drift: {relative_name}")
        if schema.get("$id") != expected_id:
            fail(f"schema identifier drift: {relative_name}")

    error_catalog = read_json(root, Path("assets/specifications/error-codes.json"), "error catalog")
    if error_catalog.get("schema") != "podway.error-catalog/v1":
        fail("error catalog does not declare podway.error-catalog/v1")
    validate_catalog_inventory(root)
    catalog_commands(root)
    preset_files = sorted(
        path
        for path in repository_assets.regular_files(root, "assets/presets", required=True)
        if path.endswith(".yaml")
    )
    if not preset_files:
        fail("no preset files were found")
    for relative_name in preset_files:
        path = repository_assets.checked_path(root, Path(relative_name), "preset")
        text = path.read_text(encoding="utf-8")
        if path.name.endswith("-default-v3.yaml"):
            expected_schema = r"podway\.execution-group/v1"
        elif path.name.endswith("-v3.yaml"):
            expected_schema = r"podway\.procedure/v3"
        else:
            expected_schema = r"podway\.procedure/v[12]"
        if not re.search(rf"^schema: {expected_schema}$", text, flags=re.MULTILINE):
            fail(f"preset filename and declared schema disagree: {relative_name}")
    return len(schema_files) + len(preset_files) + 5


def load_adjacency_contract(root: Path) -> list[dict[str, Any]]:
    contract = read_json(root, ADJACENCY_PATH, "Cargo adjacency contract")
    if set(contract) != {"contract_version", "owner", "crates"}:
        fail("Cargo adjacency contract has unexpected or missing top-level fields")
    if contract["contract_version"] != ADJACENCY_VERSION or contract["owner"] != "architecture":
        fail("Cargo adjacency contract has an invalid v1 identity or owner")
    crates = contract["crates"]
    if not isinstance(crates, list) or len(crates) != len(CRATE_ORDER):
        fail("Cargo adjacency contract must define all ten crates exactly once")

    seen: set[str] = set()
    known = set(CRATE_ORDER)
    for entry in crates:
        if not isinstance(entry, dict) or set(entry) != {
            "name",
            "path",
            "approved_dependencies",
            "forbidden_dependencies",
        }:
            fail("Cargo adjacency crate entry has unexpected or missing fields")
        name = entry["name"]
        path = entry["path"]
        approved = entry["approved_dependencies"]
        forbidden = entry["forbidden_dependencies"]
        if not isinstance(name, str) or name in seen or name not in known:
            fail("Cargo adjacency crate names must be unique approved crate names")
        if path != f"crates/{name}":
            fail(f"Cargo adjacency path drift for {name}")
        if not isinstance(approved, list) or not isinstance(forbidden, list):
            fail(f"Cargo adjacency dependencies must be lists for {name}")
        if not all(isinstance(value, str) for value in approved + forbidden):
            fail(f"Cargo adjacency dependency names must be strings for {name}")
        approved_set = set(approved)
        forbidden_set = set(forbidden)
        if len(approved_set) != len(approved) or len(forbidden_set) != len(forbidden):
            fail(f"Cargo adjacency dependencies must not contain duplicates for {name}")
        if approved_set != EXPECTED_ADJACENCY[name]:
            fail(f"Cargo approved edges drift for {name}")
        if forbidden_set != known - {name} - approved_set:
            fail(f"Cargo forbidden edges drift for {name}")
        seen.add(name)
    if seen != known:
        fail("Cargo adjacency contract does not define exactly the approved crates")
    return crates


def read_toml(path: Path, label: str) -> dict[str, Any]:
    if not path.is_file():
        fail(f"{label} is missing: {path.as_posix()}")
    try:
        with path.open("rb") as handle:
            value = tomllib.load(handle)
    except (OSError, tomllib.TOMLDecodeError) as error:
        fail(f"cannot parse {label}: {error}")
    if not isinstance(value, dict):
        fail(f"{label} must be a TOML table")
    return value


def internal_dependencies(table: dict[str, Any], known: set[str]) -> set[str]:
    discovered: set[str] = set()

    def visit(value: Any) -> None:
        if not isinstance(value, dict):
            return
        for key, child in value.items():
            if key in DEPENDENCY_TABLES:
                if not isinstance(child, dict):
                    fail(f"Cargo dependency table {key} is not a table")
                for dependency_name, specification in child.items():
                    if dependency_name in known:
                        discovered.add(dependency_name)
                    if isinstance(specification, dict):
                        package = specification.get("package")
                        if isinstance(package, str) and package in known:
                            discovered.add(package)
            else:
                visit(child)

    visit(table)
    return discovered


def validate_adjacency(root: Path) -> int:
    crates = load_adjacency_contract(root)
    known = set(CRATE_ORDER)
    root_manifest = read_toml(repository_assets.checked_path(root, Path("Cargo.toml"), "workspace manifest"), "workspace manifest")
    workspace = root_manifest.get("workspace")
    if not isinstance(workspace, dict) or not isinstance(workspace.get("members"), list):
        fail("workspace manifest must declare a members list")
    members = workspace["members"]
    expected_members = {entry["path"] for entry in crates}
    if not all(isinstance(member, str) for member in members) or set(members) != expected_members or len(members) != len(expected_members):
        fail("workspace members drift from the exact ten-crate adjacency contract")

    for crate in crates:
        name = crate["name"]
        manifest_path = repository_assets.checked_path(root, Path(crate["path"]) / "Cargo.toml", f"manifest for {name}")
        manifest = read_toml(manifest_path, f"manifest for {name}")
        package = manifest.get("package")
        if not isinstance(package, dict) or package.get("name") != name:
            fail(f"Cargo package name drift for {name}")
        actual = internal_dependencies(manifest, known)
        expected = EXPECTED_ADJACENCY[name]
        if actual != expected:
            fail(f"Cargo dependency adjacency drift for {name}; expected={sorted(expected)}, actual={sorted(actual)}")
    return len(crates)


def validate_routes(root: Path) -> int:
    contract = read_json(root, ROUTES_PATH, "command route contract")
    if set(contract) != {"contract_version", "owner", "prohibited_capabilities", "routes"}:
        fail("command route contract has unexpected or missing top-level fields")
    if contract["contract_version"] != ROUTES_VERSION or contract["owner"] != "architecture":
        fail("command route contract has an invalid v2 identity or owner")
    prohibited = contract["prohibited_capabilities"]
    if not isinstance(prohibited, list) or set(prohibited) != PROHIBITED_CAPABILITIES or len(prohibited) != len(PROHIBITED_CAPABILITIES):
        fail("command route contract must prohibit command_runner, git_mutation, and network")
    routes = contract["routes"]
    if not isinstance(routes, list) or len(routes) != len(APPROVED_COMMANDS):
        fail("command route contract routes must be a list")

    expected_commands = catalog_commands(root) | {"completions"}
    commands: set[str] = set()
    task_commands = expected_commands - LOCAL_COMMANDS
    for route in routes:
        if not isinstance(route, dict) or set(route) != {
            "command", "availability", "owner", "path", "execution", "capabilities",
        }:
            fail("command route has unexpected or missing fields")
        command = route["command"]
        availability = route["availability"]
        owner = route["owner"]
        path = route["path"]
        execution = route["execution"]
        capabilities = route["capabilities"]
        if not isinstance(command, str) or command in commands or command not in expected_commands:
            fail("command routes must cover each approved command exactly once")
        if not isinstance(path, list) or not all(isinstance(item, str) for item in path):
            fail(f"route path is invalid for {command}")
        if not isinstance(capabilities, list) or not all(isinstance(item, str) for item in capabilities):
            fail(f"route capabilities are invalid for {command}")
        if capabilities or set(capabilities) & PROHIBITED_CAPABILITIES:
            fail(f"route capabilities violate the no-runner/no-Git-mutation/no-network policy: {command}")
        expected_availability = expected_route_availability(command)
        if availability != expected_availability:
            fail(f"route availability is invalid for {command}")
        if command in LOCAL_COMMANDS:
            expected_owner, expected_path, expected_execution = "podway-cli", ["podway-cli"], "local"
        elif command in task_commands:
            expected_owner, expected_path, expected_execution = (
                "podway-engine", ["podway-cli", "podway-engine"], "direct"
            )
        else:
            fail(f"route has no approved ownership class: {command}")
        if owner != expected_owner or path != expected_path or execution != expected_execution:
            fail(f"route ownership or path bypass for {command}")
        commands.add(command)
    if commands != expected_commands:
        fail(f"command routes do not exactly cover catalog commands; missing={sorted(expected_commands - commands)}")
    return len(commands)
def validate_direct_contracts(root: Path) -> int:
    store_source = (root / "crates/podway-store/src/direct_store.rs").read_text(encoding="utf-8")
    generation_match = re.search(r"pub const DIRECT_SCHEMA_GENERATION_V1: u32 = ([0-9]+);", store_source)
    if generation_match is None:
        fail("current Store generation is missing or ambiguous")
    generation = int(generation_match[1])
    unsupported = read_json(root, Path("assets/schemas/workspace-schema-unsupported-details-v4.schema.json"), "newer generation contract")
    if unsupported["properties"]["supported_store_schema_version"] != {"const": generation} \
            or unsupported["properties"]["store_schema_version"]["minimum"] != generation + 1:
        fail("newer generation contract disagrees with the current Store generation")
    older = read_json(root, Path("assets/schemas/legacy-runtime-state-unsupported-details-v4.schema.json"), "older generation contract")
    if older["properties"]["store_schema_version"]["maximum"] != generation - 1:
        fail("older generation contract disagrees with the current Store generation")
    retired = read_json(root, Path("assets/specifications/retired-commands-v1.json"), "retired command table")
    expected = {
        "schema": "podway.retired-command-table/v1",
        "availability": "executable",
        "commands": [{"command": command, "replacement": "outcome.lookup" if command == "job.lookup" else None}
                     for command in sorted(RETIRED_COMMANDS)],
        "flags": [{"flag": flag, "replacement": None} for flag in
                  ["--mode", "--dev", "--socket", "--detach", "--wait-for-idle", "--after-job"]],
    }
    if retired != expected:
        fail("retired command table must match the exact active cutover guidance surface")
    answers = read_json(root, CURRENT_ANSWERS_PATH, "direct known answers")
    unsupported_answer = answers["fixtures"]["podway.workspace-schema-unsupported-details/v4"]
    if unsupported_answer["supported_store_schema_version"] != generation \
            or unsupported_answer["store_schema_version"] <= generation:
        fail("newer generation known answer disagrees with the current Store generation")
    replacements = {entry["command"]: entry["replacement"] for entry in retired["commands"]}
    replacements.update({entry["flag"]: entry["replacement"] for entry in retired["flags"]})
    examples = list(answers["fixtures"].values()) + [case["value"] for case in answers["cases"]]
    for example in examples:
        details = example.get("details", example)
        if isinstance(details, dict) and details.get("schema") == "podway.command-retired-details/v1":
            if details["retired"] not in replacements or details["replacement"] != replacements[details["retired"]]:
                fail("retired-command known answer disagrees with its canonical replacement")
    ddl_path = repository_assets.checked_path(root, Path(f"assets/specifications/sqlite-v{generation}.sql"), "Current Store baseline")
    ddl = ddl_path.read_text(encoding="utf-8")
    if re.search(r"\b(?:ALTER|DROP)\s+TABLE\b", ddl, flags=re.IGNORECASE):
        fail("Current Store must be a complete baseline, not a legacy migration")
    try:
        with sqlite3.connect(":memory:") as connection:
            connection.executescript(ddl)
            tables = {row[0] for row in connection.execute("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")}
            expected_tables = {
                "workspace_state", "operational_journal", "writer_contract", "mutation_outcomes",
                "successor_definitions", "successor_sessions", "successor_session_metadata",
                "successor_session_context_refs", "successor_terminal_dispositions",
                "successor_activations", "successor_attempts", "successor_goal_revisions",
                "successor_delegation_receipts",
            }
            if tables != expected_tables or connection.execute("PRAGMA user_version").fetchone() != (generation,):
                fail("Current Store baseline has an unexpected table inventory or generation")
            for table in sorted(tables):
                parents = {row[2] for row in connection.execute(f'PRAGMA foreign_key_list("{table}")')}
                missing = parents - tables
                if missing:
                    fail(f"Current Store {table} references missing foreign-key parents: {sorted(missing)}")
            if connection.execute("PRAGMA foreign_key_check").fetchall():
                fail("Current Store baseline has invalid foreign keys")
            columns = {row[1] for row in connection.execute("PRAGMA table_info(workspace_state)")}
            if "runtime_mode" in columns:
                fail("Current Store must not persist daemon runtime modes")
            if not {"workspace_kind", "git_common_fingerprint", "git_worktree_fingerprint", "directory_root_fingerprint"} <= columns:
                fail("Current Store workspace_state must declare discriminated workspace_kind and root fingerprint columns")
            digest = "sha256:" + "a" * 64
            ws_sql = (
                "INSERT INTO workspace_state "
                "(singleton, workspace_uuid, workspace_kind, git_common_fingerprint, "
                "git_worktree_fingerprint, directory_root_fingerprint, last_validated_root, "
                "next_workspace_sequence, created_at_ms, updated_at_ms) "
                "VALUES (1, ?, ?, ?, ?, ?, 'podway.unix-path/v1:2f746d70', 0, 0, 0)"
            )
            for label, kind, common, admin, dir_root in [
                ("git_with_dir_fp", "git_worktree", digest, digest, digest),
                ("git_missing_common", "git_worktree", None, digest, None),
                ("git_missing_admin", "git_worktree", digest, None, None),
                ("dir_with_git_fps", "directory", digest, digest, digest),
                ("dir_missing_root_fp", "directory", None, None, None),
                ("unknown_kind", "other", None, None, digest),
            ]:
                try:
                    connection.execute(ws_sql, ("00000000-0000-4000-8000-000000000001", kind, common, admin, dir_root))
                except sqlite3.IntegrityError:
                    continue
                fail(f"Current Store accepted an invalid workspace_state identity row: {label}")
            columns = {row[1] for row in connection.execute("PRAGMA table_info(operational_journal)")}
            if "job_id" in columns:
                fail("Current Store must not persist daemon job metadata")
            sql = "INSERT INTO mutation_outcomes VALUES (?, ?, ?, ?, ?, ?, ?, ?)"
            connection.execute(sql, ("success", digest, "workspace.init", 1, "workspace", None,
                                     '{"schema":"podway.output/v4"}', 0))
            for key, sequence, scope, session, response in [
                ("failure", 2, "workspace", None, '{"schema":"podway.error/v2"}'),
                ("missing-schema", 2, "workspace", None, '{}'),
                ("missing-session", 2, "session", None, '{"schema":"podway.output/v4"}'),
                ("duplicate-sequence", 1, "workspace", None, '{"schema":"podway.output/v4"}'),
                ("negative-sequence", -1, "workspace", None, '{"schema":"podway.output/v4"}'),
            ]:
                try:
                    connection.execute(sql, (key, digest, "workspace.init", sequence, scope, session, response, 0))
                except sqlite3.IntegrityError:
                    continue
                fail(f"Current Store accepted an invalid success outcome: {key}")
            try:
                connection.execute("INSERT INTO writer_contract VALUES (1, 'foreign', 'generation', 0)")
            except sqlite3.IntegrityError:
                pass
            else:
                fail("Current Store accepted a malformed writer contract digest")
    except sqlite3.Error as error:
        fail(f"Current Store baseline cannot instantiate: {error}")
    return len(expected_tables)


def validate_makefile_contract(root: Path) -> int:
    path = repository_assets.checked_path(root, MAKEFILE_PATH, "Makefile")
    if not path.is_file():
        fail("Makefile is missing", "makefile_contract_drift")
    try:
        text = path.read_text(encoding="utf-8")
    except OSError as error:
        fail(f"cannot read Makefile: {error}", "makefile_contract_drift")

    missing_targets = [
        target for target in REQUIRED_MAKE_TARGETS
        if re.search(rf"^{re.escape(target)}\s*:", text, flags=re.MULTILINE) is None
    ]
    if missing_targets:
        fail(f"Makefile omits required targets: {missing_targets}", "makefile_contract_drift")
    test_recipe = re.search(r"^test\s*:\s*\n((?:\t.*\n)+)", text, flags=re.MULTILINE)
    if test_recipe is None:
        fail("Makefile test target has no recipe", "makefile_contract_drift")
    commands = tuple(line.strip() for line in test_recipe.group(1).splitlines())
    if commands != REQUIRED_TEST_SEQUENCE:
        fail(
            "Makefile test target does not run the complete development gate sequentially",
            "makefile_contract_drift",
        )
    missing_commands = [command for command in REQUIRED_PREPARE_COMMANDS if command not in text]
    if missing_commands:
        fail(f"Makefile omits required prepare commands: {missing_commands}", "makefile_contract_drift")
    release_prepare_recipe = re.search(
        r"^release-prepare\s*:\s*\n((?:\t.*\n)+)", text, flags=re.MULTILINE
    )
    if release_prepare_recipe is None:
        fail("Makefile release-prepare target has no recipe", "makefile_contract_drift")
    release_prepare_text = release_prepare_recipe.group(1)
    if not release_prepare_text.lstrip().startswith(REQUIRED_RELEASE_PREPARE_COMMANDS[0]):
        fail(
            "Makefile release-prepare must run lint-all first",
            "makefile_contract_drift",
        )
    lint_all_recipe = re.search(r"^lint-all\s*:\s*\n((?:\t.*\n)+)", text, flags=re.MULTILINE)
    if lint_all_recipe is None or REQUIRED_RELEASE_PREPARE_COMMANDS[1] not in lint_all_recipe.group(1):
        fail("Makefile lint-all target omits all-target Clippy", "makefile_contract_drift")
    missing_release_sentinels = [
        command
        for command in REQUIRED_RELEASE_PREPARE_COMMANDS[2:]
        if command not in release_prepare_text
    ]
    if missing_release_sentinels:
        fail(
            f"Makefile release-prepare omits release sentinels: {missing_release_sentinels}",
            "makefile_contract_drift",
        )
    for target, command in (
        ("preset-create", "tools/manage_presets.py create"),
        ("preset-import", "tools/manage_presets.py import"),
        ("test-fuzzing", '"$(PYTHON)" tools/run_fuzzing.py'),
    ):
        recipe = re.search(rf"^{target}\s*:[^\n]*\n((?:\t.*\n)+)", text, flags=re.MULTILINE)
        if recipe is None or command not in recipe.group(1):
            fail(f"Makefile {target} target omits {command}", "makefile_contract_drift")
    dist_recipe = re.search(r"^dist\s*:\s*\n((?:\t.*\n)+)", text, flags=re.MULTILINE)
    if dist_recipe is None:
        fail("Makefile dist target has no recipe", "makefile_contract_drift")
    recipe_text = dist_recipe.group(1)
    positions = [recipe_text.find(command) for command in REQUIRED_RELEASE_COMMANDS]
    if any(position < 0 for position in positions) or positions != sorted(positions):
        fail(
            "Makefile dist target does not run the complete release gate in order",
            "makefile_contract_drift",
        )
    patch_recipe = re.search(r"^dist-patch\s*:\s*\n((?:\t.*\n)+)", text, flags=re.MULTILINE)
    if patch_recipe is None:
        fail("Makefile dist-patch target has no recipe", "makefile_contract_drift")
    patch_text = patch_recipe.group(1)
    patch_positions = [patch_text.find(command) for command in REQUIRED_PATCH_RELEASE_COMMANDS]
    if any(position < 0 for position in patch_positions) or patch_positions != sorted(
        patch_positions
    ):
        fail(
            "Makefile dist-patch target does not run the reduced release gate in order",
            "makefile_contract_drift",
        )
    patch_lines = [line.strip() for line in patch_text.splitlines()]
    forbidden_patch = [
        command
        for command in FORBIDDEN_PATCH_RELEASE_COMMANDS
        if any(line == command or line.startswith(f"{command} ") for line in patch_lines)
    ]
    if forbidden_patch:
        fail(
            f"Makefile dist-patch target contains full-gate commands: {forbidden_patch}",
            "makefile_contract_drift",
        )
    return (
        len(REQUIRED_MAKE_TARGETS)
        + len(REQUIRED_PREPARE_COMMANDS)
        + len(REQUIRED_RELEASE_PREPARE_COMMANDS)
        + len(REQUIRED_PATCH_RELEASE_COMMANDS)
    )




def validate_release_contract_verifier(root: Path) -> int:
    archive = (root / "tools/release_archive.py").read_text(encoding="utf-8")
    qualification = (root / "tools/qualify_distribution.py").read_text(encoding="utf-8")
    required_archive = (
        "def verify_release_contract(",
        '"--features",\n            "release-contract-verifier"',
        '"--contract-root"',
        "contract_receipt = verify_release_contract(ROOT, podway, source_commit)",
    )
    required_qualification = (
        "release_archive.verify_release_contract(",
        'extracted / "share/podway"',
    )
    if any(token not in archive for token in required_archive) or any(
        token not in qualification for token in required_qualification
    ):
        fail(
            "release tooling does not route source and packaged identity through the Rust verifier",
            "release_contract_verifier_drift",
        )
    forbidden = (
        "def verify_binary_contract_identity(",
        "def json_identity(",
        '.get("result", document)',
    )
    if any(token in archive or token in qualification for token in forbidden):
        fail(
            "release tooling reintroduced a partial Python identity validator",
            "release_contract_verifier_drift",
        )
    return len(required_archive) + len(required_qualification) + len(forbidden)


def copy_contracts(source_root: Path, destination_root: Path) -> None:
    shutil.copytree(source_root / "contracts", destination_root / "contracts")


def build_adjacency_fixture(source_root: Path, destination_root: Path) -> None:
    copy_contracts(source_root, destination_root)
    crates = load_adjacency_contract(destination_root)
    members = ", ".join(json.dumps(crate["path"]) for crate in crates)
    (destination_root / "Cargo.toml").write_text(f"[workspace]\nmembers = [{members}]\n", encoding="utf-8")
    for crate in crates:
        manifest = destination_root / crate["path"] / "Cargo.toml"
        manifest.parent.mkdir(parents=True, exist_ok=True)
        lines = ["[package]", f'name = "{crate["name"]}"', 'version = "0.1.0"']
        dependencies = crate["approved_dependencies"]
        if dependencies:
            lines.append("")
            lines.append("[dependencies]")
            for dependency in dependencies:
                lines.append(f'{dependency} = {{ path = "../{dependency}" }}')
        manifest.write_text("\n".join(lines) + "\n", encoding="utf-8")


def require_known_failure(
    label: str, operation: Callable[[], object], *, expected_message: str | None = None
) -> None:
    try:
        operation()
    except (VerificationError, repository_assets.AssetError) as error:
        if expected_message is not None and str(error) != expected_message:
            fail(f"known-fail sentinel {label} expected {expected_message!r}, got {str(error)!r}")
        return
    fail(f"known-fail sentinel did not fail: {label}")


def run_sentinels(root: Path) -> list[str]:
    completed: list[str] = []
    with tempfile.TemporaryDirectory(prefix="podway-phase-0a-") as temporary_name:
        temporary = Path(temporary_name)
        adjacency_fixture = temporary / "forbidden-edge"
        adjacency_fixture.mkdir()
        build_adjacency_fixture(root, adjacency_fixture)
        core_manifest = adjacency_fixture / "crates/podway-core/Cargo.toml"
        with core_manifest.open("a", encoding="utf-8") as handle:
            handle.write("\n[dependencies]\npodway-config = { path = \"../podway-config\" }\n")
        require_known_failure("forbidden Cargo edge", lambda: validate_adjacency(adjacency_fixture))
        completed.append("forbidden_edge")

        route_fixture = temporary / "route-bypass"
        route_fixture.mkdir()
        shutil.copytree(root / "assets", route_fixture / "assets")
        copy_contracts(root, route_fixture)
        route_path = route_fixture / ROUTES_PATH
        route_contract = json.loads(route_path.read_text(encoding="utf-8"))
        for route in route_contract["routes"]:
            if route["command"] == "session.status":
                route["path"] = ["podway-cli", "podway-daemon"]
                break
        else:
            fail("route bypass sentinel cannot find session.status")
        route_path.write_text(json.dumps(route_contract, sort_keys=True) + "\n", encoding="utf-8")
        require_known_failure("route bypass", lambda: validate_routes(route_fixture))
        completed.append("route_bypass")

        route_availability_fixture = temporary / "route-availability"
        route_availability_fixture.mkdir()
        shutil.copytree(root / "assets", route_availability_fixture / "assets")
        copy_contracts(root, route_availability_fixture)
        route_path = route_availability_fixture / ROUTES_PATH
        route_contract = json.loads(route_path.read_text(encoding="utf-8"))
        for route in (route_contract["routes"][0], route_contract["routes"][-1]):
            original = route["availability"]
            route["availability"] = (
                "reserved_contract" if original == "executable" else "executable"
            )
            route_path.write_text(json.dumps(route_contract, sort_keys=True) + "\n", encoding="utf-8")
            require_known_failure(
                "route availability mismatch", lambda: validate_routes(route_availability_fixture)
            )
            route["availability"] = original
        completed.append("route_availability_mismatch")

        direct_fixture = temporary / "direct-route"
        direct_fixture.mkdir()
        shutil.copytree(root / "assets", direct_fixture / "assets")
        copy_contracts(root, direct_fixture)
        direct_contract = read_json(direct_fixture, ROUTES_PATH, "command routes")
        direct_route = next(route for route in direct_contract["routes"] if route["command"] == "outcome.lookup")
        for field, value in (("availability", "reserved_contract"), ("execution", "daemon")):
            original = direct_route[field]
            direct_route[field] = value
            (direct_fixture / ROUTES_PATH).write_text(json.dumps(direct_contract) + "\n", encoding="utf-8")
            require_known_failure("direct route drift", lambda: validate_routes(direct_fixture))
            direct_route[field] = original
        completed.append("direct_route_drift")

        reservation_fixture = temporary / "direct-contracts"
        reservation_fixture.mkdir()
        shutil.copytree(root / "assets", reservation_fixture / "assets")
        copy_contracts(root, reservation_fixture)
        store_source = Path("crates/podway-store/src/direct_store.rs")
        (reservation_fixture / store_source).parent.mkdir(parents=True)
        shutil.copy2(root / store_source, reservation_fixture / store_source)
        examples = reservation_fixture / "tests/fixtures/v2/protocol"
        examples.mkdir(parents=True)
        known_answers = root / "tests/fixtures/v2/protocol/current-contracts.json"
        answer_path = examples / known_answers.name
        shutil.copy2(known_answers, answer_path)
        validate_direct_contracts(reservation_fixture)
        unsupported_path = reservation_fixture / "assets/schemas/workspace-schema-unsupported-details-v4.schema.json"
        unsupported = json.loads(unsupported_path.read_text(encoding="utf-8"))
        for field in ["supported_store_schema_version", "store_schema_version"]:
            original = dict(unsupported["properties"][field])
            bound = "const" if field == "supported_store_schema_version" else "minimum"
            unsupported["properties"][field][bound] += 1
            unsupported_path.write_text(json.dumps(unsupported) + "\n", encoding="utf-8")
            require_known_failure("current Store versus newer-generation contract drift", lambda: validate_direct_contracts(reservation_fixture))
            unsupported["properties"][field] = original
        unsupported_path.write_text(json.dumps(unsupported) + "\n", encoding="utf-8")
        older_path = reservation_fixture / "assets/schemas/legacy-runtime-state-unsupported-details-v4.schema.json"
        older = json.loads(older_path.read_text(encoding="utf-8"))
        older["properties"]["store_schema_version"]["maximum"] -= 1
        older_path.write_text(json.dumps(older) + "\n", encoding="utf-8")
        require_known_failure("current Store versus older-generation contract drift", lambda: validate_direct_contracts(reservation_fixture))
        shutil.copy2(root / "assets/schemas/legacy-runtime-state-unsupported-details-v4.schema.json", older_path)
        completed.append("direct_generation_contract_drift")
        answer = json.loads(answer_path.read_text(encoding="utf-8"))
        answer["fixtures"]["podway.command-retired-details/v1"]["replacement"] = None
        answer_path.write_text(json.dumps(answer) + "\n", encoding="utf-8")
        require_known_failure("retired known-answer replacement drift", lambda: validate_direct_contracts(reservation_fixture))
        shutil.copy2(known_answers, answer_path)
        retired_path = reservation_fixture / "assets/specifications/retired-commands-v1.json"
        retired = json.loads(retired_path.read_text(encoding="utf-8"))
        retired["flags"].pop()
        retired_path.write_text(json.dumps(retired) + "\n", encoding="utf-8")
        require_known_failure("missing retired flag", lambda: validate_direct_contracts(reservation_fixture))
        shutil.copy2(root / "assets/specifications/retired-commands-v1.json", retired_path)
        ddl_path = reservation_fixture / "assets/specifications/sqlite-v18.sql"
        ddl_path.write_text(ddl_path.read_text(encoding="utf-8") + "\nCREATE TABLE jobs (job_id TEXT);\n", encoding="utf-8")
        require_known_failure("daemon table in direct baseline", lambda: validate_direct_contracts(reservation_fixture))
        shutil.copy2(root / "assets/specifications/sqlite-v18.sql", ddl_path)
        ddl = ddl_path.read_text(encoding="utf-8")
        ddl_path.write_text(ddl.replace('REFERENCES successor_sessions', 'REFERENCES successor_sessions_missing', 1), encoding="utf-8")
        require_known_failure("missing direct session foreign-key parent", lambda: validate_direct_contracts(reservation_fixture))
        completed.append("direct_contract_drift")

        route_growth_fixture = temporary / "route-growth"
        route_growth_fixture.mkdir()
        shutil.copytree(root / "assets", route_growth_fixture / "assets")
        copy_contracts(root, route_growth_fixture)
        catalog_path = route_growth_fixture / "assets/specifications/command-catalog.yaml"
        catalog_path.write_text(
            catalog_path.read_text(encoding="utf-8")
            + "- name: procedure.future\n  cli:\n  - procedure\n  - future\n",
            encoding="utf-8",
        )
        require_known_failure("silent route growth", lambda: validate_catalog_inventory(route_growth_fixture))
        completed.append("silent_route_growth")

        catalog_availability_fixture = temporary / "catalog-availability"
        catalog_availability_fixture.mkdir()
        shutil.copytree(root / "assets", catalog_availability_fixture / "assets")
        copy_contracts(root, catalog_availability_fixture)
        catalog_path = catalog_availability_fixture / "assets/specifications/command-catalog.yaml"
        catalog_text = catalog_path.read_text(encoding="utf-8")
        catalog_path.write_text(
            catalog_text.replace(
                "- name: goal.assess_criterion\n  availability: executable",
                "- name: goal.assess_criterion\n  availability: reserved_contract",
                1,
            ),
            encoding="utf-8",
        )
        require_known_failure(
            "catalog availability mismatch",
            lambda: validate_catalog_inventory(catalog_availability_fixture),
        )
        completed.append("catalog_availability_mismatch")

        error_growth_fixture = temporary / "error-growth"
        error_growth_fixture.mkdir()
        shutil.copytree(root / "assets", error_growth_fixture / "assets")
        error_path = error_growth_fixture / "assets/specifications/error-codes.json"
        error_catalog = json.loads(error_path.read_text(encoding="utf-8"))
        error_catalog["errors"].append({
            "code": "FUTURE_ERROR", "exit_code": 1, "retryable": False,
            "summary": "Unapproved growth.",
        })
        error_path.write_text(json.dumps(error_catalog) + "\n", encoding="utf-8")
        require_known_failure("silent error growth", lambda: validate_catalog_inventory(error_growth_fixture))
        completed.append("silent_error_growth")

        profile_root = temporary / "read-profile"
        shutil.copytree(root / "assets", profile_root / "assets")
        answers_path = profile_root / CURRENT_ANSWERS_PATH
        answers_path.parent.mkdir(parents=True)
        shutil.copy2(root / CURRENT_ANSWERS_PATH, answers_path)
        validate_read_profile(profile_root)

        def reserve_served_handshake(profile: dict[str, Any], _observe: dict[str, Any]) -> None:
            rows = profile["read_schemas"]
            handshake = next(row for row in rows if row["command"] == "version --read-schemas")
            rows.remove(handshake)
            profile["reserved_read_schemas"].append(handshake)

        for label, change in {
            "unknown_key": lambda profile, observe: observe.update(unknown=True),
            "unknown_variant_key": lambda profile, observe: observe["variants"][0].update(unknown=True),
            "empty_variants": lambda profile, observe: observe.update(variants=[]),
            "duplicate_read": lambda profile, observe: profile["read_schemas"].append(observe),
            "mixed_selectors": lambda profile, observe: observe["variants"][0].update(selector_value=None),
            "boolean_selector": lambda profile, observe: observe["variants"][0].update(selector_value=True),
            "missing_generation": lambda profile, observe: observe["variants"].pop(),
            "unapproved_remote": lambda profile, observe: next(
                row for row in profile["read_schemas"] if row["command"] == "history item"
            ).update(remote=True),
            "missing_read": lambda profile, observe: profile["read_schemas"].remove(observe),
            "unexpected_reserved_read": reserve_served_handshake,
            "missing_error": lambda profile, observe: profile["error_actions"].pop("SESSION_NOT_FOUND"),
            "missing_retry": lambda profile, observe: profile["error_actions"].update(WORKSPACE_BUSY="refresh"),
        }.items():
            profile = read_json(root, READ_PROFILE_PATH, "read profile sentinel source")
            observe = next(row for row in profile["read_schemas"] if row["route"] == "session.observe")
            change(profile, observe)
            (profile_root / READ_PROFILE_PATH).write_text(json.dumps(profile) + "\n", encoding="utf-8")
            expected_message = (
                "only WORKSPACE_BUSY and WORKSPACE_MAINTENANCE may retry the same request"
                if label == "missing_retry" else None
            )
            require_known_failure(label, lambda: validate_read_profile(profile_root), expected_message=expected_message)
            completed.append(f"read_profile_{label}")
        shutil.copy2(root / READ_PROFILE_PATH, profile_root / READ_PROFILE_PATH)

        answers = read_json(profile_root, CURRENT_ANSWERS_PATH, "read profile known answer sentinel source")
        stale = next(row for row in answers["fixtures"]["podway.read-profile-result/v1"]["errors"]
                     if row["code"] == "HISTORY_PAGE_TOKEN_STALE")
        stale["retryable"] = True
        answers_path.write_text(json.dumps(answers) + "\n", encoding="utf-8")
        require_known_failure("published stale token retry", lambda: validate_read_profile(profile_root))
        completed.append("read_profile_stale_token_retry")
        shutil.copy2(root / CURRENT_ANSWERS_PATH, answers_path)

        profile_error_path = Path("assets/specifications/error-codes.json")
        profile_errors = read_json(profile_root, profile_error_path, "read profile error catalog sentinel source")
        next(row for row in profile_errors["errors"] if row["exit_code"] == 1)["exit_code"] = True
        (profile_root / profile_error_path).write_text(json.dumps(profile_errors) + "\n", encoding="utf-8")
        require_known_failure("boolean exit code", lambda: validate_read_profile(profile_root))
        completed.append("read_profile_boolean_exit_code")

        xrefs_root = temporary / "session-context"
        shutil.copytree(root / "assets", xrefs_root / "assets")
        shutil.copytree(root / "contracts", xrefs_root / "contracts")
        xrefs_answers_path = xrefs_root / CURRENT_ANSWERS_PATH
        xrefs_answers_path.parent.mkdir(parents=True)
        shutil.copy2(root / CURRENT_ANSWERS_PATH, xrefs_answers_path)
        validate_session_context_contract(xrefs_root)

        xrefs_output_path = xrefs_root / "assets/schemas/output-v4.schema.json"
        xrefs_output = json.loads(xrefs_output_path.read_text(encoding="utf-8"))
        xrefs_output["$defs"]["sessionContext"]["properties"]["command"]["const"] = "session.status"
        xrefs_output_path.write_text(json.dumps(xrefs_output) + "\n", encoding="utf-8")
        require_known_failure(
            "sessionContext Output v4 branch drift",
            lambda: validate_session_context_contract(xrefs_root),
        )
        shutil.copy2(root / "assets/schemas/output-v4.schema.json", xrefs_output_path)
        completed.append("session_context_branch_drift")

        xrefs_schema_path = xrefs_root / "assets/schemas/session-context-result-v1.schema.json"
        xrefs_schema = json.loads(xrefs_schema_path.read_text(encoding="utf-8"))
        xrefs_schema["properties"]["context_refs"]["items"]["pattern"] = "^aq:[a-z]+:[a-z]+:.+$"
        xrefs_schema_path.write_text(json.dumps(xrefs_schema) + "\n", encoding="utf-8")
        require_known_failure(
            "session context schema grammar drift",
            lambda: validate_session_context_contract(xrefs_root),
        )
        shutil.copy2(root / "assets/schemas/session-context-result-v1.schema.json", xrefs_schema_path)
        completed.append("session_context_grammar_drift")

        xrefs_schema = json.loads(xrefs_schema_path.read_text(encoding="utf-8"))
        xrefs_schema["properties"]["context_refs"]["maxItems"] = 17
        xrefs_schema_path.write_text(json.dumps(xrefs_schema) + "\n", encoding="utf-8")
        require_known_failure(
            "session context schema bounds drift",
            lambda: validate_session_context_contract(xrefs_root),
        )
        shutil.copy2(root / "assets/schemas/session-context-result-v1.schema.json", xrefs_schema_path)
        completed.append("session_context_bounds_drift")

        xrefs_answers = json.loads(xrefs_answers_path.read_text(encoding="utf-8"))
        xrefs_answers["fixtures"]["podway.session-context-result/v1"]["session_ref"] = (
            "aq:podway:session:00000000-0000-4000-8000-000000000099"
        )
        xrefs_answers_path.write_text(json.dumps(xrefs_answers) + "\n", encoding="utf-8")
        require_known_failure(
            "session context fixture session_ref mismatch",
            lambda: validate_session_context_contract(xrefs_root),
        )
        shutil.copy2(root / CURRENT_ANSWERS_PATH, xrefs_answers_path)
        completed.append("session_context_fixture_mismatch")

        xrefs_profile_path = xrefs_root / READ_PROFILE_PATH
        xrefs_profile = json.loads(xrefs_profile_path.read_text(encoding="utf-8"))
        xrefs_profile["read_schemas"] = [
            row for row in xrefs_profile["read_schemas"] if row.get("route") != "session.context"
        ]
        xrefs_profile_path.write_text(json.dumps(xrefs_profile) + "\n", encoding="utf-8")
        require_known_failure(
            "missing session.context in active read_schemas",
            lambda: validate_session_context_contract(xrefs_root),
        )
        shutil.copy2(root / READ_PROFILE_PATH, xrefs_profile_path)
        completed.append("session_context_missing_read_profile")

        xrefs_profile = json.loads(xrefs_profile_path.read_text(encoding="utf-8"))
        next(
            row for row in xrefs_profile["read_schemas"] if row.get("route") == "session.context"
        )["remote"] = False
        xrefs_profile_path.write_text(json.dumps(xrefs_profile) + "\n", encoding="utf-8")
        require_known_failure(
            "non-remote session.context in active read_schemas",
            lambda: validate_session_context_contract(xrefs_root),
        )
        shutil.copy2(root / READ_PROFILE_PATH, xrefs_profile_path)
        completed.append("session_context_non_remote_read_profile")

        xrefs_routes_path = xrefs_root / ROUTES_PATH
        xrefs_routes = json.loads(xrefs_routes_path.read_text(encoding="utf-8"))
        xrefs_routes["routes"] = [
            row for row in xrefs_routes["routes"] if row.get("command") != "session.context"
        ]
        xrefs_routes_path.write_text(json.dumps(xrefs_routes) + "\n", encoding="utf-8")
        require_known_failure(
            "missing session.context in command-routes.json",
            lambda: validate_session_context_contract(xrefs_root),
        )
        shutil.copy2(root / ROUTES_PATH, xrefs_routes_path)
        completed.append("session_context_missing_command_route")

        dirws_root = temporary / "dirws-contracts"
        shutil.copytree(root / "assets", dirws_root / "assets")
        validate_dirws_contracts(dirws_root)

        dirws_ws_path = dirws_root / "assets/schemas/workspace-v4.schema.json"
        dirws_ws = json.loads(dirws_ws_path.read_text(encoding="utf-8"))
        dirws_ws["properties"]["default_preset"] = {"type": "string"}
        dirws_ws_path.write_text(json.dumps(dirws_ws) + "\n", encoding="utf-8")
        require_known_failure(
            "workspace v4 inert default_preset regression",
            lambda: validate_dirws_contracts(dirws_root),
        )
        shutil.copy2(root / "assets/schemas/workspace-v4.schema.json", dirws_ws_path)
        completed.append("dirws_workspace_v4_drift")

        dirws_marker_path = dirws_root / "assets/schemas/workspace-reset-marker-v2.schema.json"
        dirws_marker = json.loads(dirws_marker_path.read_text(encoding="utf-8"))
        dirws_marker["properties"]["root_identity"]["oneOf"].pop()
        dirws_marker_path.write_text(json.dumps(dirws_marker) + "\n", encoding="utf-8")
        require_known_failure(
            "marker v2 missing directory branch",
            lambda: validate_dirws_contracts(dirws_root),
        )
        shutil.copy2(root / "assets/schemas/workspace-reset-marker-v2.schema.json", dirws_marker_path)
        completed.append("dirws_marker_root_identity_drift")

        dirws_legacy_path = dirws_root / "assets/schemas/legacy-runtime-state-unsupported-details-v4.schema.json"
        dirws_legacy = json.loads(dirws_legacy_path.read_text(encoding="utf-8"))
        dirws_legacy["properties"]["store_schema_version"]["maximum"] = 16
        dirws_legacy_path.write_text(json.dumps(dirws_legacy) + "\n", encoding="utf-8")
        require_known_failure(
            "store 18 legacy details v4 bound drift",
            lambda: validate_dirws_contracts(dirws_root),
        )
        shutil.copy2(
            root / "assets/schemas/legacy-runtime-state-unsupported-details-v4.schema.json",
            dirws_legacy_path,
        )
        completed.append("dirws_store18_details_v4_drift")

        dirws_recipe_path = dirws_root / "assets/schemas/recovery-recipe-v3.schema.json"
        dirws_recipe = json.loads(dirws_recipe_path.read_text(encoding="utf-8"))
        for branch in dirws_recipe["oneOf"]:
            if branch["properties"]["command"] == {"const": "workspace.init"}:
                branch["properties"]["argv"]["oneOf"][2]["prefixItems"][4] = {"const": "git_worktree"}
        dirws_recipe_path.write_text(json.dumps(dirws_recipe) + "\n", encoding="utf-8")
        require_known_failure(
            "recovery recipe v3 directory argv prefix drift",
            lambda: validate_dirws_contracts(dirws_root),
        )
        shutil.copy2(root / "assets/schemas/recovery-recipe-v3.schema.json", dirws_recipe_path)
        completed.append("dirws_recovery_recipe_v3_drift")

        dirws_error_path = dirws_root / "assets/schemas/error-v2.schema.json"
        dirws_error = json.loads(dirws_error_path.read_text(encoding="utf-8"))
        for rule in dirws_error["allOf"]:
            if rule.get("if", {}).get("properties", {}).get("code") == {"const": "WORKSPACE_MAINTENANCE"}:
                rule["then"]["properties"]["details"] = {
                    "$ref": "urn:podway:schema:workspace-maintenance-details:v1"
                }
        dirws_error_path.write_text(json.dumps(dirws_error) + "\n", encoding="utf-8")
        require_known_failure(
            "error v2 WORKSPACE_MAINTENANCE oneOf v2 removal",
            lambda: validate_dirws_contracts(dirws_root),
        )
        shutil.copy2(root / "assets/schemas/error-v2.schema.json", dirws_error_path)
        completed.append("dirws_error_v2_maintenance_oneof_drift")

        diagnostic_overlap_fixture = temporary / "diagnostic-overlap"
        diagnostic_overlap_fixture.mkdir()
        shutil.copytree(root / "assets", diagnostic_overlap_fixture / "assets")
        diagnostic_path = diagnostic_overlap_fixture / "assets/specifications/authoring-diagnostics.json"
        diagnostic_catalog = json.loads(diagnostic_path.read_text(encoding="utf-8"))
        diagnostic_catalog["diagnostics"][0]["code"] = "PROCEDURE_INVALID"
        diagnostic_path.write_text(json.dumps(diagnostic_catalog) + "\n", encoding="utf-8")
        require_known_failure(
            "runtime authoring overlap",
            lambda: validate_catalog_inventory(diagnostic_overlap_fixture),
        )
        completed.append("runtime_authoring_overlap")

        generations_fixture = temporary / "contract-generations"
        generations_fixture.mkdir()
        shutil.copytree(root / "assets", generations_fixture / "assets")
        copy_contracts(root, generations_fixture)
        declaration_path = generations_fixture / "assets/specifications/contract-generations.json"

        def reset_generation_assets() -> None:
            shutil.copy2(root / CONTRACT_GENERATIONS_PATH, generations_fixture / CONTRACT_GENERATIONS_PATH)
            shutil.copy2(
                root / "assets/schemas/error-v2.schema.json",
                generations_fixture / "assets/schemas/error-v2.schema.json",
            )
            shutil.copy2(
                root / "assets/schemas/output-v4.schema.json",
                generations_fixture / "assets/schemas/output-v4.schema.json",
            )
            shutil.copy2(
                root / "assets/specifications/error-codes.json",
                generations_fixture / "assets/specifications/error-codes.json",
            )

        def mutate_declaration(mutator: Callable[[dict[str, Any]], None], label: str) -> None:
            declaration = json.loads(declaration_path.read_text(encoding="utf-8"))
            mutator(declaration)
            declaration_path.write_text(
                json.dumps(declaration, sort_keys=True) + "\n", encoding="utf-8"
            )
            require_known_failure(label, lambda: validate_contract_generations(generations_fixture))
            reset_generation_assets()

        def citation_branches(schema: dict[str, Any]) -> list[dict[str, Any]]:
            return next(
                rule["then"]["properties"]["details"]["oneOf"]
                for rule in schema["allOf"]
                if rule.get("if", {}).get("properties", {}).get("code", {}).get("const")
                == "CRITERION_CITATION_INVALID"
            )

        def mutate_generation_schema(
            relative: str, mutator: Callable[[dict[str, Any]], None], label: str
        ) -> None:
            path = generations_fixture / relative
            document = json.loads(path.read_text(encoding="utf-8"))
            mutator(document)
            path.write_text(json.dumps(document, sort_keys=True) + "\n", encoding="utf-8")
            require_known_failure(label, lambda: validate_contract_generations(generations_fixture))
            reset_generation_assets()

        mutate_declaration(
            lambda value: value.update(schema="podway.contract-generations/v2"),
            "contract generations identity drift",
        )
        completed.append("contract_generations_identity_drift")
        mutate_declaration(
            lambda value: value["generations"][1].update(status="active"),
            "contract generations status drift",
        )
        completed.append("contract_generations_status_drift")
        mutate_declaration(
            lambda value: value.update(default=3),
            "contract generations default drift",
        )
        completed.append("contract_generations_default_drift")
        mutate_declaration(
            lambda value: value["generations"][1]["selections"].update(
                CRITERION_CITATION_INVALID="podway.v2-runtime-error-details/v3"
            ),
            "contract generations selection drift",
        )
        completed.append("contract_generations_selection_drift")
        mutate_generation_schema(
            "assets/schemas/error-v2.schema.json",
            lambda schema: citation_branches(schema)[1].update(
                **{"$ref": "urn:podway:schema:criterion-citation-invalid-details:v2"}
            ),
            "contract generations schema selection drift",
        )
        completed.append("contract_generations_schema_selection_drift")
        mutate_generation_schema(
            "assets/schemas/output-v4.schema.json",
            lambda schema: schema["$defs"]["successorObservation"]["properties"]["result"]["oneOf"].pop(),
            "contract generations observation selection drift",
        )
        completed.append("contract_generations_observation_selection_drift")
        mutate_declaration(
            lambda value: value["generations"][0]["selections"].pop("session.observe"),
            "contract generations missing default selections",
        )
        completed.append("contract_generations_missing_default_selections")

        catalog_path = generations_fixture / "assets/specifications/error-codes.json"
        catalog = json.loads(catalog_path.read_text(encoding="utf-8"))
        for entry in catalog["errors"]:
            if entry["code"] == "WORKSPACE_CONTRACT_MISMATCH":
                entry["details_schema"] = "podway.workspace-contract-mismatch-details/v2"
        catalog_path.write_text(json.dumps(catalog, sort_keys=True) + "\n", encoding="utf-8")
        require_known_failure(
            "default generation catalog disagreement",
            lambda: validate_contract_generations(generations_fixture),
        )
        reset_generation_assets()
        mutate_generation_schema(
            "assets/schemas/error-v2.schema.json",
            lambda schema: citation_branches(schema)[0].update(
                **{"$ref": "urn:podway:schema:v2-runtime-error-details/v3"}
            ),
            "default generation schema branch drift",
        )
        completed.append("contract_generations_default_catalog_disagreement")
        mutate_declaration(
            lambda value: value["generations"][0].update(status="reserved"),
            "default naming a reserved generation",
        )
        completed.append("contract_generations_default_reserved")

        error_path = generations_fixture / "assets/schemas/error-v2.schema.json"
        error_schema = json.loads(error_path.read_text(encoding="utf-8"))
        citation_branches(error_schema)[0]["$ref"] = "urn:podway:schema:v2-runtime-error-details:v3"
        error_path.write_text(json.dumps(error_schema, sort_keys=True) + "\n", encoding="utf-8")
        require_known_failure(
            "catalog inventory oneOf family drift",
            lambda: validate_catalog_inventory(generations_fixture),
        )
        citation_branches(error_schema)[0]["$ref"] = "urn:podway:schema:scoped-criterion-citation-invalid-details:v1"
        citation_branches(error_schema)[1]["$ref"] = (
            "urn:podway:schema:criterion-citation-invalid-details/v2"
        )
        error_path.write_text(json.dumps(error_schema, sort_keys=True) + "\n", encoding="utf-8")
        require_known_failure(
            "catalog inventory oneOf successor drift",
            lambda: validate_catalog_inventory(generations_fixture),
        )
        reset_generation_assets()
        completed.append("catalog_inventory_details_oneof_drift")

        v1_surface_fixture = temporary / "procedure-v1-surface"
        (v1_surface_fixture / "crates/podway-core/src").mkdir(parents=True)
        (v1_surface_fixture / V2_ONLY_ADR.parent).mkdir(parents=True)
        (v1_surface_fixture / V2_ONLY_ADR).write_text(
            "\n".join(V2_ONLY_ADR_MARKERS) + "\n", encoding="utf-8"
        )
        (v1_surface_fixture / "crates/podway-core/src/lib.rs").write_text(
            "pub struct StageId(String);\n", encoding="utf-8"
        )
        require_known_failure(
            "Procedure v1 symbol reintroduction",
            lambda: validate_v2_only_surface(v1_surface_fixture),
        )
        completed.append("procedure_v1_surface")
        completed.extend(f"contract_manifest_{item}" for item in contract_manifest.self_test(root))
    return completed


def receipt(mode: str, ok: bool, **details: Any) -> None:
    print(json.dumps({"mode": mode, "ok": ok, **details}, sort_keys=True, separators=(",", ":")))


def production_checks(root: Path) -> dict[str, int]:
    return {
        "canonical_assets": repository_assets.validate_layout(root),
        "contract_identifiers": validate_contract_identifiers(root),
        "v2_only_surface": validate_v2_only_surface(root),
        "catalog_inventory": validate_catalog_inventory(root),
        "contract_generations": validate_contract_generations(root),
        "read_profile": validate_read_profile(root),
        "session_context": validate_session_context_contract(root),
        "dirws_contracts": validate_dirws_contracts(root),
        "cargo_adjacency": validate_adjacency(root),
        "command_routes": validate_routes(root),
        "direct_contracts": validate_direct_contracts(root),
        "makefile_contract": validate_makefile_contract(root),
        "release_contract_verifier": validate_release_contract_verifier(root),
        "contract_manifest_assets": contract_manifest.check(root),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--check", action="store_true", help="run all production contract validations")
    mode.add_argument("--sentinels", action="store_true", help="run isolated known-fail controls in temporary copies")
    mode.add_argument("--all", action="store_true", help="run production validations and isolated sentinels")
    arguments = parser.parse_args()
    selected_mode = "check" if arguments.check else "sentinels" if arguments.sentinels else "all"
    try:
        details: dict[str, Any] = {}
        if arguments.check or arguments.all:
            details["checks"] = production_checks(ROOT)
        if arguments.sentinels or arguments.all:
            details["sentinels"] = run_sentinels(ROOT)
        receipt(selected_mode, True, **details)
    except (
        VerificationError,
        repository_assets.AssetError,
        contract_manifest.ManifestError,
        OSError,
        tomllib.TOMLDecodeError,
    ) as error:
        if isinstance(error, VerificationError):
            code = error.code
        elif isinstance(error, contract_manifest.ManifestError):
            code = "contract_manifest_invalid"
        else:
            code = "contract_verification_failed"
        receipt(selected_mode, False, error={"code": code, "message": str(error)})
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
