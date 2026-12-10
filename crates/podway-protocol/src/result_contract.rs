use std::{
    collections::{HashMap, HashSet},
    error::Error,
    io,
    sync::{Arc, OnceLock},
};

use jsonschema::{Retrieve, Uri, Validator};
use serde_json::{Map, Value};

use crate::{
    CommandNameV1, MAX_WORKSPACE_ROOT_SCALARS_V1, OUTPUT_SCHEMA_V4, ProtocolError, RequestIdV1,
    Rfc3339MillisV1,
    read_profile::{READ_PROFILE_RESULT_SCHEMA_V1, validate_read_profile_semantics},
    serialized_json_len_v1, validate_json_document_depth, validate_json_map_depth,
};

mod embedded_schemas {
    include!(concat!(env!("OUT_DIR"), "/embedded_json_schemas.rs"));
}
mod successor;
pub use successor::scoped_running_template_arguments_v1;

const EMBEDDED_SCHEMA_BASE_V2: &str = "https://podway.invalid/schemas/";
const MAX_DELEGATION_WORK_PACKAGE_BYTES_V1: usize =
    podway_core::MAX_DELEGATION_WORK_PACKAGE_BYTES_V1;
const MAX_DELEGATION_ACCEPT_INPUT_BYTES_V1: usize = 32_768;
const MAX_DELEGATION_RECEIPT_BYTES_V1: usize = podway_core::MAX_DELEGATION_RECEIPT_BYTES_V1;
const MAX_DELEGATION_PROJECTION_BYTES_V1: usize = 16_384;
const MAX_DELEGATION_PACKAGE_RESULT_BYTES_V1: usize =
    podway_core::MAX_DELEGATION_PACKAGE_RESULT_BYTES_V1;
const MAX_DELEGATION_ACCEPT_RESULT_BYTES_V1: usize = 8192;

#[derive(Clone)]
struct EmbeddedSchemaRetrieverV2(Arc<HashMap<String, Value>>);

impl Retrieve for EmbeddedSchemaRetrieverV2 {
    fn retrieve(&self, uri: &Uri<String>) -> Result<Value, Box<dyn Error + Send + Sync>> {
        self.0.get(uri.as_str()).cloned().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("unregistered embedded schema URI: {uri}"),
            )
            .into()
        })
    }
}

fn embedded_schema_resources_v2() -> Result<EmbeddedSchemaRetrieverV2, String> {
    let mut resources = HashMap::new();
    for (id, filename, source) in embedded_schemas::EMBEDDED_JSON_SCHEMAS_V1 {
        let schema: Value = serde_json::from_str(source)
            .map_err(|error| format!("embedded schema {filename} is invalid: {error}"))?;
        if resources.insert((*id).to_owned(), schema.clone()).is_some() {
            return Err(format!("duplicate embedded schema identifier {id}"));
        }
        let local_uri = format!("{EMBEDDED_SCHEMA_BASE_V2}{filename}");
        if resources.insert(local_uri.clone(), schema).is_some() {
            return Err(format!("duplicate embedded schema URI {local_uri}"));
        }
    }
    Ok(EmbeddedSchemaRetrieverV2(Arc::new(resources)))
}

pub fn validate_delegation_document_v1(schema: &str, value: &Value) -> bool {
    let max_bytes = match schema {
        "podway.delegation-work-package/v1" => MAX_DELEGATION_WORK_PACKAGE_BYTES_V1,
        "podway.delegation-accept-input/v1" => MAX_DELEGATION_ACCEPT_INPUT_BYTES_V1,
        "podway.delegation-receipt/v1" => MAX_DELEGATION_RECEIPT_BYTES_V1,
        _ => return false,
    };
    if !validate_selected_direct_schema_v1(schema, "", value)
        || serialized_json_len_v1(value).map_or(true, |length| length > max_bytes)
    {
        return false;
    }
    let Some(document) = value.as_object() else {
        return false;
    };
    let bounded = |object: &Map<String, Value>, field: &str, limit: usize| {
        object
            .get(field)
            .and_then(Value::as_str)
            .is_some_and(|value| value.len() <= limit)
    };
    match schema {
        "podway.delegation-work-package/v1" => {
            let Some(declaration) = document.get("delegation").and_then(Value::as_object) else {
                return false;
            };
            if !bounded(declaration, "role_ref", 256) {
                return false;
            }
            document
                .get("evidence")
                .and_then(Value::as_array)
                .is_some_and(|entries| {
                    let mut selectors = Vec::new();
                    entries.iter().all(|entry| {
                        entry.get("selector").is_some_and(|selector| {
                            if selectors.contains(&selector) {
                                false
                            } else {
                                selectors.push(selector);
                                entry
                                    .get("items")
                                    .and_then(Value::as_array)
                                    .is_some_and(|items| {
                                        let mut ids = Vec::new();
                                        items.iter().all(|item| {
                                            item.get("item_id").is_some_and(|id| {
                                                if ids.contains(&id) {
                                                    false
                                                } else {
                                                    ids.push(id);
                                                    true
                                                }
                                            })
                                        })
                                    })
                            }
                        })
                    })
                })
        }
        "podway.delegation-accept-input/v1" | "podway.delegation-receipt/v1" => {
            let Some(execution) = document.get("execution").and_then(Value::as_object) else {
                return false;
            };
            if ![
                "scope_ref",
                "supervisor_ref",
                "worker_ref",
                "task_ref",
                "role_ref",
            ]
            .iter()
            .all(|field| bounded(execution, field, 256))
                || !bounded(document, "summary", 4096)
            {
                return false;
            }
            if schema == "podway.delegation-accept-input/v1" {
                bounded(document, "idempotency_key", 256)
                    && document
                        .get("session_revision")
                        .and_then(Value::as_u64)
                        .is_some()
                    && document
                        .get("rounds_used")
                        .and_then(Value::as_u64)
                        .is_some()
            } else {
                let Some(declaration) = document.get("delegation").and_then(Value::as_object)
                else {
                    return false;
                };
                bounded(declaration, "role_ref", 256)
                    && ["binding_ref", "role_ref", "role_snapshot_digest"]
                        .iter()
                        .all(|field| declaration.get(*field) == execution.get(*field))
                    && document
                        .get("rounds_used")
                        .and_then(Value::as_u64)
                        .zip(declaration.get("max_rounds").and_then(Value::as_u64))
                        .is_some_and(|(used, maximum)| used <= maximum)
            }
        }
        _ => false,
    }
}

/// A closed result family selected by the public contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResultSchemaContractV2 {
    pub schema: &'static str,
    pub schema_path: &'static str,
    pub commands: &'static [&'static str],
}

pub const EXISTING_ROUTE_RESULT_SCHEMAS_V2: &[ResultSchemaContractV2] = &[result_schema_v2(
    "podway.procedure-validation-result/v2",
    "schemas/procedure-validation-result-v2.schema.json",
    &["procedure.validate"],
)];
pub const PROCEDURE_DIAGNOSTICS_RESULT_SCHEMA_V1: &str = "podway.procedure-diagnostics-result/v1";
const SUCCESSOR_AUTHORING_RESULT_SCHEMA: &str = "podway.successor-authoring-result/v1";
const SUCCESSOR_PRESET_RESULT_SCHEMA: &str = "podway.successor-preset-result/v1";
const SESSION_CONTEXT_RESULT_SCHEMA_V1: &str = "podway.session-context-result/v1";
const SUCCESSOR_INPUT_DOCUMENT_SCHEMAS_V1: &[ResultSchemaContractV2] = &[
    result_schema_v2(
        "podway.successor-cursor/v1",
        "schemas/successor-cursor-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        crate::GROUP_ACTIVATE_INPUT_SCHEMA,
        "schemas/group-activate-input-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        crate::GROUP_REPLAN_INPUT_SCHEMA,
        "schemas/group-replan-input-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        crate::SCOPED_CRITERION_INPUT_SCHEMA,
        "schemas/scoped-criterion-assessment-input-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        crate::SCOPED_ITEM_RECORD_MANY_INPUT_SCHEMA,
        "schemas/scoped-item-record-many-input-v1.schema.json",
        &[],
    ),
];
const SUCCESSOR_LOCAL_RESULT_SCHEMAS: &[ResultSchemaContractV2] = &[
    result_schema_v2(
        SUCCESSOR_AUTHORING_RESULT_SCHEMA,
        "schemas/successor-authoring-result-v1.schema.json",
        &[
            "procedure.validate",
            "procedure.show",
            "procedure.format",
            "procedure.vet",
            "procedure.graph",
            "procedure.preview",
            "procedure.lint",
            "procedure.check",
            "procedure.scaffold",
        ],
    ),
    result_schema_v2(
        SUCCESSOR_PRESET_RESULT_SCHEMA,
        "schemas/successor-preset-result-v1.schema.json",
        &["preset.list", "preset.show", "preset.explain"],
    ),
];
pub const NEW_ROUTE_RESULT_SCHEMAS_V1: &[ResultSchemaContractV2] = &[
    result_schema_v2(
        PROCEDURE_DIAGNOSTICS_RESULT_SCHEMA_V1,
        "schemas/procedure-diagnostics-result-v1.schema.json",
        &[
            "procedure.format",
            "procedure.validate",
            "procedure.vet",
            "procedure.lint",
            "procedure.check",
            "procedure.graph",
            "procedure.scaffold",
        ],
    ),
    result_schema_v2(
        "podway.delegation-package-result/v1",
        "schemas/delegation-package-result-v1.schema.json",
        &["delegation.package"],
    ),
    result_schema_v2(
        "podway.delegation-receipt-result/v1",
        "schemas/delegation-receipt-result-v1.schema.json",
        &["delegation.receipt"],
    ),
    result_schema_v2(
        "podway.procedure-graph-result/v2",
        "schemas/procedure-graph-result-v2.schema.json",
        &["procedure.graph"],
    ),
    result_schema_v2(
        "podway.procedure-preview-result/v2",
        "schemas/procedure-preview-result-v2.schema.json",
        &["procedure.preview"],
    ),
    result_schema_v2(
        "podway.evidence-read-result/v1",
        "schemas/evidence-read-result-v1.schema.json",
        &["evidence.read"],
    ),
    result_schema_v2(
        "podway.procedure-source-result/v1",
        "schemas/procedure-source-result-v1.schema.json",
        &["procedure.format", "procedure.scaffold"],
    ),
    result_schema_v2(
        "podway.procedure-graph-result/v1",
        "schemas/procedure-graph-result-v1.schema.json",
        &["procedure.graph"],
    ),
    result_schema_v2(
        "podway.procedure-preview-result/v1",
        "schemas/procedure-preview-result-v1.schema.json",
        &["procedure.preview"],
    ),
];
const DELEGATION_DOCUMENT_SCHEMAS_V1: &[ResultSchemaContractV2] = &[
    result_schema_v2(
        crate::SCOPED_DELEGATION_ACCEPT_INPUT_SCHEMA,
        "schemas/delegation-accept-input-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.delegation-work-package/v2",
        "schemas/delegation-work-package-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.delegation-receipt/v2",
        "schemas/delegation-receipt-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.delegation-accept-input/v1",
        "schemas/delegation-accept-input-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.delegation-work-package/v1",
        "schemas/delegation-work-package-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.delegation-receipt/v1",
        "schemas/delegation-receipt-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.delegation-projection/v1",
        "schemas/delegation-projection-v1.schema.json",
        &[],
    ),
];

const fn result_schema_v2(
    schema: &'static str,
    schema_path: &'static str,
    commands: &'static [&'static str],
) -> ResultSchemaContractV2 {
    ResultSchemaContractV2 {
        schema,
        schema_path,
        commands,
    }
}

pub const DAEMON_FREE_DOCUMENT_SCHEMAS_V1: &[ResultSchemaContractV2] = &[
    result_schema_v2(
        "podway.session-archive-limit-details/v2",
        "schemas/session-archive-limit-details-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.attempt-conflict-details/v3",
        "schemas/attempt-conflict-details-v3.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.blocker-limit-details/v2",
        "schemas/blocker-limit-details-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.command-retired-details/v1",
        "schemas/command-retired-details-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.compact-status-result/v5",
        "schemas/compact-status-result-v5.schema.json",
        &["session.status"],
    ),
    result_schema_v2(
        "podway.contract-manifest/v2",
        "schemas/contract-manifest-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.criterion-assessment-many-input/v1",
        "schemas/criterion-assessment-many-input-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.criterion-assessment-many-result/v1",
        "schemas/criterion-assessment-many-result-v1.schema.json",
        &["goal.assess_criteria"],
    ),
    result_schema_v2(
        "podway.criterion-assessment-result/v2",
        "schemas/criterion-assessment-result-v2.schema.json",
        &["goal.assess_criterion"],
    ),
    result_schema_v2(
        "podway.criterion-citation-invalid-details/v1",
        "schemas/criterion-citation-invalid-details-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.decision-result/v2",
        "schemas/decision-result-v2.schema.json",
        &["session.decide"],
    ),
    result_schema_v2(
        "podway.delegation-accept-result/v2",
        "schemas/delegation-accept-result-v2.schema.json",
        &["delegation.accept"],
    ),
    result_schema_v2(
        "podway.delegation-error-details/v2",
        "schemas/delegation-error-details-v2.schema.json",
        &[],
    ),
    result_schema_v2("podway.error/v2", "schemas/error-v2.schema.json", &[]),
    result_schema_v2(
        "podway.goal-definition-result/v2",
        "schemas/goal-definition-result-v2.schema.json",
        &["goal.define"],
    ),
    result_schema_v2(
        "podway.goal-revision-result/v2",
        "schemas/goal-revision-result-v2.schema.json",
        &["goal.revise"],
    ),
    result_schema_v2(
        "podway.idempotency-key-reused-details/v2",
        "schemas/idempotency-key-reused-details-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.internal-error-details/v2",
        "schemas/internal-error-details-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.item-mutation-result/v3",
        "schemas/item-mutation-result-v3.schema.json",
        &[
            "item.check",
            "item.uncheck",
            "item.set",
            "item.add",
            "item.remove",
            "item.attach",
            "item.clear",
        ],
    ),
    result_schema_v2(
        "podway.item-record-many-result/v2",
        "schemas/item-record-many-result-v2.schema.json",
        &["item.record_many"],
    ),
    result_schema_v2(
        "podway.legacy-runtime-state-unsupported-details/v4",
        "schemas/legacy-runtime-state-unsupported-details-v4.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.legacy-runtime-state-unsupported-details/v3",
        "schemas/legacy-runtime-state-unsupported-details-v3.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.legacy-runtime-state-unsupported-details/v2",
        "schemas/legacy-runtime-state-unsupported-details-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.legacy-runtime-state-unsupported-details/v1",
        "schemas/legacy-runtime-state-unsupported-details-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.mutation-observation-result/v1",
        "schemas/mutation-observation-result-v1.schema.json",
        &[
            "session.start",
            "session.begin",
            "item.record_many",
            "session.complete",
            "session.decide",
            "goal.assess_criteria",
        ],
    ),
    result_schema_v2(
        "podway.mutation-outcome-unknown-details/v3",
        "schemas/mutation-outcome-unknown-details-v3.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.next-result/v5",
        "schemas/next-result-v5.schema.json",
        &["session.next"],
    ),
    result_schema_v2(
        "podway.observation-result/v5",
        "schemas/observation-result-v5.schema.json",
        &["session.observe"],
    ),
    result_schema_v2(
        "podway.observation-result/v6",
        "schemas/observation-result-v6.schema.json",
        &["session.observe"],
    ),
    result_schema_v2(
        "podway.outcome-lookup-result/v1",
        "schemas/outcome-lookup-result-v1.schema.json",
        &["outcome.lookup"],
    ),
    result_schema_v2(
        "podway.integration-settings-result/v1",
        "schemas/integration-settings-result-v1.schema.json",
        &["integration.show"],
    ),
    result_schema_v2("podway.output/v4", "schemas/output-v4.schema.json", &[]),
    result_schema_v2(
        "podway.prepared-next-result/v3",
        "schemas/prepared-next-result-v3.schema.json",
        &["session.next"],
    ),
    result_schema_v2(
        "podway.procedure-digest-mismatch-details/v3",
        "schemas/procedure-digest-mismatch-details-v3.schema.json",
        &[],
    ),
    result_schema_v2(
        READ_PROFILE_RESULT_SCHEMA_V1,
        "schemas/read-profile-result-v1.schema.json",
        &["version"],
    ),
    result_schema_v2(
        "podway.recoverable-v2-runtime-error-details/v2",
        "schemas/recoverable-v2-runtime-error-details-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.recovery-recipe/v2",
        "schemas/recovery-recipe-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.recovery-recipe/v3",
        "schemas/recovery-recipe-v3.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.revision-conflict-details/v3",
        "schemas/revision-conflict-details-v3.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.rework-result/v2",
        "schemas/rework-result-v2.schema.json",
        &["session.rework"],
    ),
    result_schema_v2(
        "podway.session-archive-list-result/v2",
        "schemas/session-archive-list-result-v2.schema.json",
        &["session.archive_list"],
    ),
    result_schema_v2(
        "podway.session-archive-list-result/v3",
        "schemas/session-archive-list-result-v3.schema.json",
        &["session.archive_list"],
    ),
    result_schema_v2(
        "podway.session-archive-not-eligible-details/v2",
        "schemas/session-archive-not-eligible-details-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.session-archive-not-found-details/v2",
        "schemas/session-archive-not-found-details-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.session-archive-purge-result/v1",
        "schemas/session-archive-purge-result-v1.schema.json",
        &["session.archive_purge"],
    ),
    result_schema_v2(
        "podway.session-archive-result/v2",
        "schemas/session-archive-result-v2.schema.json",
        &["session.archive"],
    ),
    result_schema_v2(
        "podway.session-archive-show-result/v3",
        "schemas/session-archive-show-result-v3.schema.json",
        &["session.archive_show"],
    ),
    result_schema_v2(
        "podway.session-begin-result/v2",
        "schemas/session-begin-result-v2.schema.json",
        &["session.begin"],
    ),
    result_schema_v2(
        SESSION_CONTEXT_RESULT_SCHEMA_V1,
        "schemas/session-context-result-v1.schema.json",
        &["session.context"],
    ),
    result_schema_v2(
        "podway.session-id-mismatch-details/v3",
        "schemas/session-id-mismatch-details-v3.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.session-reset-not-eligible-details/v2",
        "schemas/session-reset-not-eligible-details-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.session-reset-result/v2",
        "schemas/session-reset-result-v2.schema.json",
        &["session.reset"],
    ),
    result_schema_v2(
        "podway.session-start-decision-required-details/v2",
        "schemas/session-start-decision-required-details-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.session-start-result/v4",
        "schemas/session-start-result-v4.schema.json",
        &["session.start", "session.start_replace"],
    ),
    result_schema_v2(
        "podway.session-start-state-conflict-details/v2",
        "schemas/session-start-state-conflict-details-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.stage-transition-result/v3",
        "schemas/stage-transition-result-v3.schema.json",
        &[
            "session.complete",
            "session.skip",
            "session.retry",
            "session.block",
            "session.unblock",
            "session.cancel",
            "session.reset",
        ],
    ),
    result_schema_v2(
        "podway.status-result/v5",
        "schemas/status-result-v5.schema.json",
        &["session.status"],
    ),
    result_schema_v2(
        "podway.terminal-disposition-result/v2",
        "schemas/terminal-disposition-result-v2.schema.json",
        &["session.terminal_disposition"],
    ),
    result_schema_v2(
        "podway.v2-runtime-error-details/v2",
        "schemas/v2-runtime-error-details-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.version-result/v2",
        "schemas/version-result-v2.schema.json",
        &["version"],
    ),
    result_schema_v2(
        "podway.workspace-busy-details/v1",
        "schemas/workspace-busy-details-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.workspace-contract-mismatch-details/v1",
        "schemas/workspace-contract-mismatch-details-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.workspace-contract-mismatch-details/v2",
        "schemas/workspace-contract-mismatch-details-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.workspace-init-result/v2",
        "schemas/workspace-init-result-v2.schema.json",
        &["workspace.init"],
    ),
    result_schema_v2(
        "podway.workspace-maintenance-details/v1",
        "schemas/workspace-maintenance-details-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.workspace-maintenance-details/v2",
        "schemas/workspace-maintenance-details-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.workspace-maintenance-intent-marker/v1",
        "schemas/workspace-maintenance-intent-marker-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.workspace-maintenance-intent-marker/v2",
        "schemas/workspace-maintenance-intent-marker-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.workspace-recovery-details/v2",
        "schemas/workspace-recovery-details-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.workspace-removal-marker/v2",
        "schemas/workspace-removal-marker-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.workspace-removal-marker/v3",
        "schemas/workspace-removal-marker-v3.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.workspace-removal-result/v2",
        "schemas/workspace-removal-result-v2.schema.json",
        &["workspace.remove"],
    ),
    result_schema_v2(
        "podway.workspace-reset-marker/v1",
        "schemas/workspace-reset-marker-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.workspace-reset-marker/v2",
        "schemas/workspace-reset-marker-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.workspace-schema-unsupported-details/v4",
        "schemas/workspace-schema-unsupported-details-v4.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.workspace-schema-unsupported-details/v3",
        "schemas/workspace-schema-unsupported-details-v3.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.workspace-schema-unsupported-details/v2",
        "schemas/workspace-schema-unsupported-details-v2.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.workspace-schema-unsupported-details/v1",
        "schemas/workspace-schema-unsupported-details-v1.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.workspace-uuid-mismatch-details/v3",
        "schemas/workspace-uuid-mismatch-details-v3.schema.json",
        &[],
    ),
    result_schema_v2(
        "podway.writer-predecessor-declaration/v1",
        "schemas/writer-predecessor-declaration-v1.schema.json",
        &[],
    ),
];

/// Opt-in contract generation of ADR-0039. The default remains generation 1
/// until its removal; selection is presentation-only and never part of request
/// identity, idempotency or stored outcomes.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub enum ContractGenerationV1 {
    #[default]
    Generation1,
    Generation2,
}

impl ContractGenerationV1 {
    pub fn as_u64(self) -> u64 {
        match self {
            Self::Generation1 => 1,
            Self::Generation2 => 2,
        }
    }

    /// Parse one `--contract-generation` value; every other spelling,
    /// including an empty value, fails closed before workspace access.
    pub fn parse_generation_value_v1(value: &str) -> Option<Self> {
        match value {
            "1" => Some(Self::Generation1),
            "2" => Some(Self::Generation2),
            _ => None,
        }
    }
}

/// Released contract-manifest digests, appended once per stable release
/// (ADR-0039 decision 5); the runtime skill's digest table mirrors it.
pub const RELEASED_CONTRACT_MANIFESTS_V1: &[(&str, &str)] = &[
    (
        "v0.2.13",
        "sha256:dc47bcc5449f7c2e60c920c5b820eb793405b5f2d2f573346ee326f90264d2aa",
    ),
    (
        "v0.2.14",
        "sha256:c699977dd232891041f4063d66295b94004702875855baace876f8a7e0c6391d",
    ),
    (
        "v0.2.15",
        "sha256:293cfcf7bcaebb55b55b9e7cabb5842df228dbd9afacea5d1ae78474c25ae01b",
    ),
    (
        "v0.2.16",
        "sha256:57cb8463f0f24033f9bd0437ed1943e77b21b754a888e654bd847bec13f4b91d",
    ),
    (
        "v0.2.17",
        "sha256:f5e56e344a79022766fb69af7991c60d57e7793495b2599c1c3d3ef296309100",
    ),
    (
        "v0.2.18",
        "sha256:689a35e3bb5c4551d40d8c57dd723cca4a8b5657e15af08181b6f971551d2e4d",
    ),
    (
        "v0.2.19",
        "sha256:5adf1b330eadafaf6f5e72f3741d0289c76a6d1753fb39a88ee0fd3ccae0c5ea",
    ),
    (
        "v0.2.20",
        "sha256:313a71b0c85195731a364ec61b7ebc2477d6a6568a439cc8391633e979d22804",
    ),
];

/// Map a stored writer manifest digest to its release, or `None` when the
/// digest belongs to no released manifest.
pub fn released_writer_release_v1(manifest_digest: &str) -> Option<&'static str> {
    RELEASED_CONTRACT_MANIFESTS_V1
        .iter()
        .find(|(_, digest)| *digest == manifest_digest)
        .map(|(release, _)| *release)
}

pub fn decode_result_schema_contract_v2(result: &Value) -> Option<&'static ResultSchemaContractV2> {
    let object = result.as_object()?;
    let schema = object.get("schema")?.as_str()?;
    let contract = result_schema_contracts_v2().find(|contract| contract.schema == schema)?;
    (validate_json_map_depth(object, 1).is_ok()
        && validate_selected_direct_schema_v1(schema, "", result)
        && validate_result_correlations_v2(schema, object))
    .then_some(contract)
}
pub fn result_schema_contracts_v2() -> impl Iterator<Item = &'static ResultSchemaContractV2> {
    EXISTING_ROUTE_RESULT_SCHEMAS_V2
        .iter()
        .chain(NEW_ROUTE_RESULT_SCHEMAS_V1)
        .chain(successor::RESULT_SCHEMAS)
        .chain(SUCCESSOR_LOCAL_RESULT_SCHEMAS)
        .chain(
            DAEMON_FREE_DOCUMENT_SCHEMAS_V1
                .iter()
                .filter(|contract| !contract.commands.is_empty()),
        )
}
pub fn result_schema_top_level_fields_v2(
    schema: &str,
) -> Option<(&'static [&'static str], &'static [&'static str])> {
    match schema {
        "podway.procedure-diagnostics-result/v1" => Some((
            &[
                "schema",
                "operation",
                "procedure_schema",
                "file",
                "valid",
                "diagnostics",
                "diagnostics_truncated",
                "diagnostics_total",
            ],
            &[
                "schema",
                "operation",
                "procedure_schema",
                "file",
                "digest",
                "valid",
                "diagnostics",
                "diagnostics_truncated",
                "diagnostics_total",
            ],
        )),
        "podway.procedure-validation-result/v2" => Some((
            &["schema", "file", "procedure_schema", "digest", "valid"],
            &["schema", "file", "procedure_schema", "digest", "valid"],
        )),
        "podway.delegation-package-result/v1" => Some((
            &[
                "schema",
                "package",
                "package_digest",
                "workspace_uuid",
                "session_id",
                "session_revision",
                "attempt_id",
            ],
            &[
                "schema",
                "package",
                "package_digest",
                "workspace_uuid",
                "session_id",
                "session_revision",
                "attempt_id",
            ],
        )),
        "podway.delegation-receipt-result/v1" => Some((
            &[
                "schema",
                "session_id",
                "attempt_id",
                "receipt",
                "applicability",
                "reason",
            ],
            &[
                "schema",
                "session_id",
                "attempt_id",
                "receipt",
                "applicability",
                "reason",
            ],
        )),
        "podway.procedure-graph-result/v2" => Some((
            &[
                "schema",
                "procedure_schema",
                "procedure_digest",
                "format",
                "projection_digest",
                "projection",
                "delegated_placement_count",
                "delegated_placements",
            ],
            &[
                "schema",
                "procedure_schema",
                "procedure_digest",
                "format",
                "projection_digest",
                "projection",
                "delegated_placement_count",
                "delegated_placements",
            ],
        )),
        "podway.procedure-preview-result/v2" => Some((
            &[
                "schema",
                "file",
                "admissible",
                "checks",
                "diagnostics",
                "diagnostics_truncated",
                "diagnostics_total",
                "delegated_placement_count",
                "delegated_placements",
            ],
            &[
                "schema",
                "file",
                "admissible",
                "procedure_schema",
                "procedure_id",
                "procedure_version",
                "purpose",
                "procedure_digest",
                "goal_tracking",
                "goal_assessment_graph_node_ids",
                "summary",
                "checks",
                "graph",
                "mermaid",
                "start_suggestion",
                "diagnostics",
                "diagnostics_truncated",
                "diagnostics_total",
                "delegated_placement_count",
                "delegated_placements",
            ],
        )),
        "podway.evidence-read-result/v1" => Some((
            &[
                "schema",
                "procedure_schema",
                "consumer",
                "source",
                "item",
                "value_digest",
                "total_size",
                "size_unit",
                "page",
                "truncated",
                "next_page_token",
                "page_token_version",
            ],
            &[
                "schema",
                "procedure_schema",
                "consumer",
                "source",
                "item",
                "value_digest",
                "total_size",
                "size_unit",
                "page",
                "truncated",
                "next_page_token",
                "page_token_version",
            ],
        )),
        "podway.procedure-source-result/v1" => Some((
            &[
                "schema",
                "operation",
                "target_schema",
                "document",
                "target_digest",
            ],
            &[
                "schema",
                "operation",
                "target_schema",
                "document",
                "target_digest",
                "file",
                "mode",
                "changed",
                "template",
                "source_schema",
                "source_digest",
            ],
        )),
        "podway.procedure-graph-result/v1" => Some((
            &[
                "schema",
                "procedure_schema",
                "procedure_digest",
                "format",
                "projection_digest",
                "projection",
            ],
            &[
                "schema",
                "procedure_schema",
                "procedure_digest",
                "format",
                "projection_digest",
                "projection",
            ],
        )),
        "podway.procedure-preview-result/v1" => Some((
            &[
                "schema",
                "file",
                "admissible",
                "checks",
                "diagnostics",
                "diagnostics_truncated",
                "diagnostics_total",
            ],
            &[
                "schema",
                "file",
                "admissible",
                "procedure_schema",
                "procedure_id",
                "procedure_version",
                "purpose",
                "procedure_digest",
                "goal_tracking",
                "goal_assessment_graph_node_ids",
                "summary",
                "checks",
                "graph",
                "mermaid",
                "start_suggestion",
                "diagnostics",
                "diagnostics_truncated",
                "diagnostics_total",
            ],
        )),
        "podway.compact-status-result/v5" => Some((
            &[
                "schema",
                "procedure",
                "session",
                "current",
                "goal_tracking",
                "goal_defined",
                "trace_length",
                "counters",
                "items",
            ],
            &[
                "schema",
                "procedure",
                "session",
                "current",
                "goal_tracking",
                "goal_defined",
                "goal_revision",
                "latest_goal_outcome",
                "trace_length",
                "counters",
                "items",
                "delegation",
            ],
        )),
        "podway.criterion-assessment-many-result/v1" => Some((
            &[
                "schema",
                "graph_node_id",
                "attempt_id",
                "goal_revision",
                "mode",
                "results",
                "complete",
                "revision",
            ],
            &[
                "schema",
                "graph_node_id",
                "attempt_id",
                "goal_revision",
                "mode",
                "results",
                "complete",
                "determined_outcome",
                "revision",
            ],
        )),
        "podway.criterion-assessment-result/v2" => Some((
            &[
                "schema",
                "graph_node_id",
                "attempt_id",
                "goal_revision",
                "mode",
                "result",
                "complete",
                "revision",
            ],
            &[
                "schema",
                "graph_node_id",
                "attempt_id",
                "goal_revision",
                "mode",
                "result",
                "complete",
                "determined_outcome",
                "revision",
            ],
        )),
        "podway.criterion-citation-invalid-details/v1" => Some((
            &[
                "schema",
                "criterion_id",
                "citation",
                "citable_evidence_source_nodes",
                "citable_item_ids",
            ],
            &[
                "schema",
                "criterion_id",
                "citation",
                "citable_evidence_source_nodes",
                "citable_item_ids",
            ],
        )),
        "podway.decision-result/v2" => Some((
            &[
                "schema",
                "graph_node_id",
                "attempt_id",
                "attempt_number",
                "option_id",
                "effect",
                "target_graph_node_id",
                "target_attempt_id",
                "revision",
                "session_state",
                "record",
            ],
            &[
                "schema",
                "graph_node_id",
                "attempt_id",
                "attempt_number",
                "option_id",
                "effect",
                "target_graph_node_id",
                "target_attempt_id",
                "revision",
                "session_state",
                "record",
            ],
        )),
        "podway.delegation-accept-result/v2" => Some((
            &[
                "schema",
                "receipt_id",
                "workspace_uuid",
                "session_id",
                "session_revision",
                "attempt_id",
                "package_digest",
                "result_digest",
                "acceptance_state",
            ],
            &[
                "schema",
                "receipt_id",
                "workspace_uuid",
                "session_id",
                "session_revision",
                "attempt_id",
                "package_digest",
                "result_digest",
                "acceptance_state",
            ],
        )),
        "podway.goal-definition-result/v2" => Some((
            &[
                "schema",
                "goal_revision",
                "statement",
                "criteria",
                "recorded_at",
                "revision",
            ],
            &[
                "schema",
                "goal_revision",
                "statement",
                "criteria",
                "actor",
                "recorded_at",
                "revision",
            ],
        )),
        "podway.goal-revision-result/v2" => Some((
            &[
                "schema",
                "goal_revision",
                "statement",
                "criteria",
                "reason",
                "recorded_at",
                "rework_to",
                "reactivated",
                "revision",
            ],
            &[
                "schema",
                "goal_revision",
                "statement",
                "criteria",
                "reason",
                "actor",
                "recorded_at",
                "rework_to",
                "reactivated",
                "revision",
            ],
        )),
        "podway.item-mutation-result/v3" => Some((
            &[
                "schema",
                "changed",
                "graph_node_id",
                "attempt_id",
                "attempt_number",
                "item_id",
                "revision",
            ],
            &[
                "schema",
                "changed",
                "graph_node_id",
                "attempt_id",
                "attempt_number",
                "item_id",
                "revision",
                "value_digest",
            ],
        )),
        "podway.item-record-many-result/v2" => Some((
            &[
                "schema",
                "changed",
                "graph_node_id",
                "attempt_id",
                "attempt_number",
                "revision",
                "items",
            ],
            &[
                "schema",
                "changed",
                "graph_node_id",
                "attempt_id",
                "attempt_number",
                "revision",
                "items",
            ],
        )),
        "podway.mutation-observation-result/v1" => Some((
            &[
                "schema",
                "mutation_result",
                "observation",
                "workspace_sequence",
            ],
            &[
                "schema",
                "mutation_result",
                "observation",
                "workspace_sequence",
            ],
        )),
        "podway.next-result/v5" => Some((
            &[
                "schema",
                "procedure_schema",
                "procedure_digest",
                "goal_tracking",
                "goal_defined",
                "node",
                "attempt",
                "trace_length",
                "counters",
                "revision",
                "readiness",
                "missing_required_item_count",
                "blockers_total",
                "allowed_actions",
                "suggestions",
                "suggestions_total",
                "suggestions_truncated",
                "references",
                "readback",
                "readback_items_total",
                "readback_items_truncated",
                "allowed_manual_rework_targets",
            ],
            &[
                "schema",
                "procedure_schema",
                "procedure_digest",
                "goal_tracking",
                "goal_defined",
                "goal_revision",
                "latest_goal_outcome",
                "goal",
                "node",
                "attempt",
                "trace_length",
                "counters",
                "revision",
                "readiness",
                "title",
                "intent",
                "description",
                "objective",
                "prompt",
                "reason_policy",
                "instructions",
                "missing_required_item_count",
                "missing_required_items",
                "missing_required_items_truncated",
                "options",
                "allowed_option_ids",
                "option_guard_statuses",
                "evidence_guidance",
                "next_graph_node_id",
                "terminal",
                "skip",
                "allowed_manual_rework_targets",
                "allowed_actions",
                "suggestions",
                "suggestions_total",
                "suggestions_truncated",
                "references",
                "readback",
                "readback_items_total",
                "readback_items_truncated",
                "blockers_total",
                "blockers",
                "blockers_truncated",
                "delegation",
            ],
        )),
        "podway.observation-result/v5" => Some((
            &[
                "schema",
                "status",
                "guidance",
                "active_items",
                "active_items_total",
                "active_items_truncated",
                "mutation_templates",
                "mutation_templates_total",
                "mutation_templates_truncated",
            ],
            &[
                "schema",
                "status",
                "guidance",
                "active_items",
                "active_items_total",
                "active_items_truncated",
                "mutation_templates",
                "mutation_templates_total",
                "mutation_templates_truncated",
            ],
        )),
        "podway.observation-result/v6" => Some((
            &[
                "schema",
                "status",
                "guidance",
                "active_items",
                "active_items_total",
                "active_items_truncated",
                "mutation_templates",
                "mutation_templates_total",
                "mutation_templates_truncated",
            ],
            &[
                "schema",
                "status",
                "guidance",
                "active_items",
                "active_items_total",
                "active_items_truncated",
                "mutation_templates",
                "mutation_templates_total",
                "mutation_templates_truncated",
            ],
        )),
        "podway.integration-settings-result/v1" => Some((
            &["schema", "integration", "enabled", "source"],
            &["schema", "integration", "enabled", "source"],
        )),
        "podway.outcome-lookup-result/v1" => Some((
            &["schema", "idempotency_key", "found", "outcome"],
            &["schema", "idempotency_key", "found", "outcome"],
        )),
        "podway.prepared-next-result/v3" => Some((
            &[
                "schema",
                "procedure_schema",
                "procedure_digest",
                "session_id",
                "session_state",
                "revision",
                "goal_tracking",
                "goal_defined",
                "trace_length",
                "allowed_actions",
                "suggestions",
            ],
            &[
                "schema",
                "procedure_schema",
                "procedure_digest",
                "session_id",
                "session_state",
                "revision",
                "goal_tracking",
                "goal_defined",
                "trace_length",
                "allowed_actions",
                "suggestions",
                "delegated_placement_count",
            ],
        )),
        "podway.rework-result/v2" => Some((
            &[
                "schema",
                "from_graph_node_id",
                "to_graph_node_id",
                "target_attempt_id",
                "reason",
                "reactivated",
                "revision",
            ],
            &[
                "schema",
                "from_graph_node_id",
                "to_graph_node_id",
                "target_attempt_id",
                "reason",
                "reactivated",
                "revision",
            ],
        )),
        "podway.session-archive-result/v2" => Some((
            &[
                "schema",
                "session_id",
                "session_revision",
                "activity",
                "lifecycle",
            ],
            &[
                "schema",
                "session_id",
                "session_revision",
                "activity",
                "lifecycle",
            ],
        )),
        "podway.session-archive-show-result/v3" => Some((
            &[
                "schema",
                "activity",
                "archive",
                "terminal_disposition",
                "state",
            ],
            &[
                "schema",
                "activity",
                "archive",
                "terminal_disposition",
                "state",
                "receipt_summaries",
                "receipt_summaries_total",
                "receipt_summaries_truncated",
            ],
        )),
        "podway.session-begin-result/v2" => Some((
            &[
                "schema",
                "procedure_schema",
                "procedure_digest",
                "session_id",
                "revision",
                "session_state",
                "entry_graph_node_id",
                "attempt",
                "goal_tracking",
                "goal_defined",
                "goal_revision",
            ],
            &[
                "schema",
                "procedure_schema",
                "procedure_digest",
                "session_id",
                "revision",
                "session_state",
                "entry_graph_node_id",
                "attempt",
                "goal_tracking",
                "goal_defined",
                "goal_revision",
            ],
        )),
        "podway.session-reset-result/v2" => Some((
            &[
                "schema",
                "dry_run",
                "mode",
                "session_id",
                "session_revision",
                "lifecycle",
                "current_terminal_disposition",
                "eligible",
                "required_action",
                "reset",
            ],
            &[
                "schema",
                "dry_run",
                "mode",
                "session_id",
                "session_revision",
                "lifecycle",
                "current_terminal_disposition",
                "eligible",
                "required_action",
                "reset",
            ],
        )),
        "podway.session-start-result/v4" => Some((
            &[
                "schema",
                "procedure_schema",
                "procedure_digest",
                "dry_run",
                "session_state",
                "goal_tracking",
                "goal_defined",
                "active_attempt",
                "goal_revision",
            ],
            &[
                "schema",
                "procedure_schema",
                "procedure_digest",
                "dry_run",
                "session_state",
                "goal_tracking",
                "goal_defined",
                "active_attempt",
                "goal_revision",
                "entry_graph_node_id",
                "session_id",
                "revision",
                "existing_session",
            ],
        )),
        "podway.stage-transition-result/v3" => Some((
            &["schema", "transition", "revision"],
            &[
                "schema",
                "transition",
                "from_graph_node_id",
                "from_attempt_id",
                "to_graph_node_id",
                "to_attempt_id",
                "blocker_id",
                "all",
                "reason",
                "reset",
                "revision",
                "session_state",
            ],
        )),
        "podway.status-result/v5" => Some((
            &[
                "schema",
                "tier",
                "procedure",
                "session",
                "current",
                "purpose",
                "goal_tracking",
                "goal_defined",
                "trace_length",
                "counters",
                "items",
                "missing_required_item_ids",
                "blocker_window",
                "blockers_truncated",
                "item_values",
                "items_total",
                "items_truncated",
                "references",
                "allowed_option_ids",
                "allowed_manual_rework_targets",
            ],
            &[
                "schema",
                "tier",
                "procedure",
                "session",
                "current",
                "purpose",
                "goal_tracking",
                "goal_defined",
                "goal_revision",
                "latest_goal_outcome",
                "goal",
                "trace_length",
                "counters",
                "items",
                "missing_required_item_ids",
                "blocker_window",
                "blockers_truncated",
                "item_values",
                "items_total",
                "items_truncated",
                "references",
                "allowed_option_ids",
                "next_graph_node_id",
                "terminal",
                "skip",
                "allowed_manual_rework_targets",
                "current_trace_history",
                "stale_attempt_history",
                "decision_history",
                "rework_history",
                "stale_goal_revision_history",
                "stale_goal_assessment_history",
                "delegation",
                "receipt_summaries",
                "receipt_summaries_total",
                "receipt_summaries_truncated",
            ],
        )),
        "podway.terminal-disposition-result/v2" => Some((
            &["schema", "session_id", "session_revision", "disposition"],
            &["schema", "session_id", "session_revision", "disposition"],
        )),
        "podway.version-result/v2" => Some((
            &[
                "schema",
                "product",
                "version",
                "target",
                "build_identity",
                "source_commit",
                "contract_manifest_schema",
                "contract_manifest_digest",
            ],
            &[
                "schema",
                "product",
                "version",
                "target",
                "build_identity",
                "source_commit",
                "contract_manifest_schema",
                "contract_manifest_digest",
            ],
        )),
        "podway.workspace-contract-mismatch-details/v2" => Some((
            &[
                "schema",
                "expected_contract_manifest_digest",
                "actual_contract_manifest_digest",
                "actual_product_version",
                "recovery",
            ],
            &[
                "schema",
                "expected_contract_manifest_digest",
                "actual_contract_manifest_digest",
                "actual_product_version",
                "recovery",
            ],
        )),
        "podway.workspace-init-result/v2" => Some((
            &["schema", "initialized", "revision"],
            &["schema", "initialized", "revision"],
        )),
        "podway.workspace-removal-result/v2" => Some((
            &[
                "schema",
                "worktree_root",
                "workspace_uuid",
                "podway_directory_removed",
                "already_absent",
            ],
            &[
                "schema",
                "worktree_root",
                "workspace_uuid",
                "podway_directory_removed",
                "already_absent",
            ],
        )),
        _ => None,
    }
}
fn validate_session_context_semantics(result: &Map<String, Value>) -> bool {
    let Some(session) = result.get("session").and_then(Value::as_str) else {
        return false;
    };
    let Some(session_ref) = result.get("session_ref").and_then(Value::as_str) else {
        return false;
    };
    if session_ref.strip_prefix(podway_core::PODWAY_SESSION_CONTEXT_REF_PREFIX_V1) != Some(session)
    {
        return false;
    }
    let Some(context_refs) = result.get("context_refs").and_then(Value::as_array) else {
        return false;
    };
    if context_refs.len() > podway_core::MAX_CONTEXT_REFS_V1 {
        return false;
    }
    let mut seen = HashSet::with_capacity(context_refs.len());
    context_refs.iter().all(|entry| {
        entry.as_str().is_some_and(|value| {
            podway_core::ContextRefV1::parse(value).is_ok() && seen.insert(value)
        })
    })
}

fn validate_result_correlations_v2(schema: &str, result: &Map<String, Value>) -> bool {
    match schema {
        READ_PROFILE_RESULT_SCHEMA_V1 => validate_read_profile_semantics(result),
        SESSION_CONTEXT_RESULT_SCHEMA_V1 => validate_session_context_semantics(result),
        "podway.terminal-disposition-result/v2" => result
            .get("session_revision")
            .zip(
                result
                    .get("disposition")
                    .and_then(Value::as_object)
                    .and_then(|value| value.get("session_revision")),
            )
            .is_some_and(|(session, disposition)| session == disposition),
        "podway.delegation-package-result/v1" => {
            let Some(package_value) = result.get("package") else {
                return false;
            };
            let Some(package) = package_value.as_object() else {
                return false;
            };
            result_json_within_bound_v2(result, MAX_DELEGATION_PACKAGE_RESULT_BYTES_V1)
                && validate_delegation_document_v1(
                    "podway.delegation-work-package/v1",
                    package_value,
                )
                && ["workspace_uuid", "session_id", "attempt_id"]
                    .iter()
                    .all(|field| result.get(*field) == package.get(*field))
        }
        "podway.delegation-receipt-result/v1" => result
            .get("receipt")
            .filter(|receipt| !receipt.is_null())
            .is_some_and(|receipt| {
                validate_delegation_document_v1("podway.delegation-receipt/v1", receipt)
                    && ["session_id", "attempt_id"]
                        .iter()
                        .all(|field| result.get(*field) == receipt.get(*field))
            }),
        "podway.delegation-accept-result/v2" => {
            result_json_within_bound_v2(result, MAX_DELEGATION_ACCEPT_RESULT_BYTES_V1)
        }
        "podway.status-result/v5" | "podway.compact-status-result/v5" => {
            delegation_projection_matches_current_attempt_v2(result)
        }
        "podway.next-result/v5" => {
            let attempt = result
                .get("attempt")
                .and_then(|value| value.get("attempt_id"));
            result.get("delegation").is_none_or(|projection| {
                delegation_projection_matches_attempt_v2(projection, attempt)
            })
        }
        "podway.observation-result/v5" => result
            .get("status")
            .and_then(Value::as_object)
            .is_some_and(delegation_projection_matches_current_attempt_v2),
        "podway.observation-result/v6" => observation_v6_correlations_v2(result),
        "podway.criterion-assessment-many-result/v1" => {
            criterion_assessment_many_result_v1_correlations(result)
        }
        "podway.mutation-observation-result/v1" => {
            mutation_observation_result_v1_correlations(result)
        }
        "podway.session-archive-show-result/v3" => result
            .get("state")
            .and_then(Value::as_object)
            .is_some_and(delegation_projection_matches_current_attempt_v2),
        "podway.decision-result/v2" => {
            let Some(record) = result.get("record").and_then(Value::as_object) else {
                return false;
            };
            [
                "graph_node_id",
                "attempt_id",
                "attempt_number",
                "option_id",
                "effect",
                "target_graph_node_id",
            ]
            .iter()
            .all(|field| {
                result
                    .get(*field)
                    .zip(record.get(*field))
                    .is_some_and(|(projected, recorded)| projected == recorded)
            })
        }
        _ => true,
    }
}

fn result_json_within_bound_v2(result: &Map<String, Value>, limit: usize) -> bool {
    serialized_json_len_v1(result).is_ok_and(|length| length <= limit)
}

fn delegation_projection_matches_current_attempt_v2(result: &Map<String, Value>) -> bool {
    let attempt = result
        .get("current")
        .and_then(|current| current.get("attempt"))
        .and_then(|attempt| attempt.get("attempt_id"));
    result
        .get("delegation")
        .is_none_or(|projection| delegation_projection_matches_attempt_v2(projection, attempt))
}

fn delegation_projection_matches_attempt_v2(projection: &Value, attempt: Option<&Value>) -> bool {
    let Some(state) = projection.get("state").and_then(Value::as_str) else {
        return false;
    };
    if !serialized_json_len_v1(projection)
        .is_ok_and(|length| length <= MAX_DELEGATION_PROJECTION_BYTES_V1)
    {
        return false;
    }
    match attempt {
        Some(attempt_id) => {
            state != "inactive"
                && projection
                    .get("receipt")
                    .filter(|receipt| !receipt.is_null())
                    .is_none_or(|receipt| receipt.get("attempt_id") == Some(attempt_id))
        }
        None => state == "inactive",
    }
}

const LIFECYCLE_COMMANDS_V6: &[&str] = &[
    "session.begin",
    "session.terminal_disposition",
    "session.reset",
    "session.start_replace",
    "session.start",
    "session.archive",
];
const IDEMPOTENCY_KEY_PLACEHOLDER_V1: &str = "<idempotency-key>";
const LIFECYCLE_ARGV_FENCE_FLAGS_V6: &[&str] = &[
    "--if-workspace-uuid",
    "--if-session-id",
    "--if-session-revision",
    "--idempotency-key",
];

/// Generation-2 observation correlations: the v5 delegation projection rule
/// plus the four reserved lifecycle-template correlations (ADR-0039, GUIDE-007).
fn observation_v6_correlations_v2(result: &Map<String, Value>) -> bool {
    result
        .get("status")
        .and_then(Value::as_object)
        .is_some_and(delegation_projection_matches_current_attempt_v2)
        && observation_v6_templates_correlate_v2(result)
}

fn observation_v6_templates_correlate_v2(result: &Map<String, Value>) -> bool {
    let Some(session) = result
        .get("status")
        .and_then(|status| status.get("session"))
        .and_then(Value::as_object)
    else {
        return false;
    };
    let Some(templates) = result.get("mutation_templates").and_then(Value::as_array) else {
        return false;
    };
    templates.iter().all(|template| {
        let Some(object) = template.as_object() else {
            return false;
        };
        let Some(command) = object.get("command").and_then(Value::as_str) else {
            return false;
        };
        let Some(argv) = object.get("argv").and_then(Value::as_array) else {
            return false;
        };
        let Some(preconditions) = object.get("preconditions").and_then(Value::as_object) else {
            return false;
        };
        // Exactly one key placeholder, counted across argv and stdin_template.
        let argv_keys = argv
            .iter()
            .filter(|token| token.as_str() == Some(IDEMPOTENCY_KEY_PLACEHOLDER_V1))
            .count();
        let stdin_keys = object
            .get("stdin_template")
            .and_then(Value::as_str)
            .map_or(0, |text| {
                text.matches(IDEMPOTENCY_KEY_PLACEHOLDER_V1).count()
            });
        if argv_keys + stdin_keys != 1 {
            return false;
        }
        // stdin-template identities equal the template preconditions.
        if let Some(stdin) = object.get("stdin_template").and_then(Value::as_str) {
            let Ok(parsed) = serde_json::from_str::<Value>(stdin) else {
                return false;
            };
            let Some(identities) = parsed.as_object() else {
                return false;
            };
            for field in [
                "workspace_uuid",
                "session_id",
                "session_revision",
                "attempt_id",
            ] {
                match (preconditions.get(field), identities.get(field)) {
                    (Some(expected), Some(observed)) if expected == observed => {}
                    (None, None) => {}
                    _ => return false,
                }
            }
        }
        if !LIFECYCLE_COMMANDS_V6.contains(&command) {
            return true;
        }
        // Lifecycle argv fences equal the preconditions: the exact tail.
        let Some(workspace_uuid) = preconditions.get("workspace_uuid").and_then(Value::as_str)
        else {
            return false;
        };
        let Some(session_id) = preconditions.get("session_id").and_then(Value::as_str) else {
            return false;
        };
        let Some(session_revision) = preconditions.get("session_revision") else {
            return false;
        };
        // The argv token is the canonical JSON-number text of the revision.
        let revision_text = session_revision.to_string();
        let expected_tail = [
            "--if-workspace-uuid",
            workspace_uuid,
            "--if-session-id",
            session_id,
            "--if-session-revision",
            &revision_text,
            "--idempotency-key",
            IDEMPOTENCY_KEY_PLACEHOLDER_V1,
        ];
        if argv.len() < expected_tail.len() {
            return false;
        }
        let split = argv.len() - expected_tail.len();
        let tail_matches = argv[split..]
            .iter()
            .zip(expected_tail)
            .all(|(token, expected)| token.as_str() == Some(expected));
        let fences_only_in_tail = argv[..split].iter().all(|token| {
            token
                .as_str()
                .is_none_or(|text| !LIFECYCLE_ARGV_FENCE_FLAGS_V6.contains(&text))
        });
        // Lifecycle preconditions equal the status session.
        let session_matches = preconditions.get("session_id") == session.get("id")
            && preconditions.get("session_revision") == session.get("revision");
        tail_matches && fences_only_in_tail && session_matches
    })
}

/// Generation-2 mismatch details agree with the released-manifest table: a
/// known digest requires its exact release, an unknown digest requires null.
fn workspace_mismatch_v2_release_agrees_v1(details: &Map<String, Value>) -> bool {
    let Some(actual) = details
        .get("actual_contract_manifest_digest")
        .and_then(Value::as_str)
    else {
        return false;
    };
    let release = released_writer_release_v1(actual);
    match details.get("actual_product_version") {
        Some(Value::Null) => release.is_none(),
        Some(Value::String(version)) => release == Some(version.as_str()),
        _ => false,
    }
}

fn criterion_assessment_many_input_v1_correlations(value: &Map<String, Value>) -> bool {
    if !value
        .get("idempotency_key")
        .and_then(Value::as_str)
        .is_some_and(|key| crate::IdempotencyKeyV1::new(key).is_ok())
    {
        return false;
    }
    let Some(assessments) = value.get("assessments").and_then(Value::as_array) else {
        return false;
    };
    if !(1..=16).contains(&assessments.len()) {
        return false;
    }
    let mut seen = std::collections::BTreeSet::new();
    assessments.iter().all(|entry| {
        entry
            .get("criterion_id")
            .and_then(Value::as_str)
            .is_some_and(|id| seen.insert(id))
    })
}

fn criterion_assessment_many_result_v1_correlations(result: &Map<String, Value>) -> bool {
    let Some(mode) = result.get("mode").and_then(Value::as_str) else {
        return false;
    };
    let Some(complete) = result.get("complete").and_then(Value::as_bool) else {
        return false;
    };
    let Some(results) = result.get("results").and_then(Value::as_array) else {
        return false;
    };
    if !(1..=16).contains(&results.len()) {
        return false;
    }
    let mut seen_criteria = std::collections::BTreeSet::new();
    let mut has_unsatisfied = false;
    for item_value in results {
        let Some(item) = item_value.as_object() else {
            return false;
        };
        let Some(criterion_id) = item.get("criterion_id").and_then(Value::as_str) else {
            return false;
        };
        if !seen_criteria.insert(criterion_id) {
            return false;
        }
        let Some(status) = item.get("status").and_then(Value::as_str) else {
            return false;
        };
        let Some(citations) = item.get("citations").and_then(Value::as_array) else {
            return false;
        };
        if citations.len() > podway_core::MAX_CRITERION_CITATIONS_V2 {
            return false;
        }
        let mut seen_citations = Vec::with_capacity(citations.len());
        for citation in citations {
            if seen_citations.contains(&citation) {
                return false;
            }
            seen_citations.push(citation);
        }
        match mode {
            "assessment" => match status {
                "satisfied" => {}
                "unsatisfied" => has_unsatisfied = true,
                _ => return false,
            },
            "applicability" => {
                if status != "not_applicable" || !citations.is_empty() {
                    return false;
                }
            }
            _ => return false,
        }
    }

    if !complete {
        return !result.contains_key("determined_outcome");
    }

    let Some(determined_outcome) = result.get("determined_outcome").and_then(Value::as_str) else {
        return false;
    };
    match mode {
        "applicability" => determined_outcome == "superseded",
        "assessment" => {
            if has_unsatisfied {
                determined_outcome == "not_achieved"
            } else {
                matches!(determined_outcome, "achieved" | "not_achieved")
            }
        }
        _ => false,
    }
}

fn mutation_observation_result_v1_correlations(result: &Map<String, Value>) -> bool {
    let Some(observation) = result.get("observation").and_then(Value::as_object) else {
        return false;
    };
    if observation.get("schema").and_then(Value::as_str) != Some("podway.observation-result/v6")
        || !observation_v6_correlations_v2(observation)
    {
        return false;
    }
    let Some(mutation_result_val) = result.get("mutation_result") else {
        return false;
    };
    let Some(mutation_result) = mutation_result_val.as_object() else {
        return false;
    };
    let Some(inner_schema) = mutation_result.get("schema").and_then(Value::as_str) else {
        return false;
    };
    if !matches!(
        inner_schema,
        "podway.session-start-result/v4"
            | "podway.session-begin-result/v2"
            | "podway.item-record-many-result/v2"
            | "podway.stage-transition-result/v3"
            | "podway.decision-result/v2"
            | "podway.criterion-assessment-many-result/v1"
    ) {
        return false;
    }
    validate_daemon_free_document_v1(inner_schema, mutation_result_val)
        && validate_result_correlations_v2(inner_schema, mutation_result)
}

// Generation-family correlations for standalone documents and the envelopes
// carrying them, layered after schema validation like the recovery identity.
fn daemon_free_generation_correlations_v1(schema: &str, value: &Value) -> bool {
    match schema {
        "podway.observation-result/v6" => value
            .as_object()
            .is_some_and(observation_v6_correlations_v2),
        "podway.criterion-assessment-many-input/v1" => value
            .as_object()
            .is_some_and(criterion_assessment_many_input_v1_correlations),
        "podway.criterion-assessment-many-result/v1" => value
            .as_object()
            .is_some_and(criterion_assessment_many_result_v1_correlations),
        "podway.mutation-observation-result/v1" => value
            .as_object()
            .is_some_and(mutation_observation_result_v1_correlations),
        "podway.outcome-lookup-result/v1" => {
            let response = &value["outcome"]["response"];
            response.is_null()
                || daemon_free_generation_correlations_v1("podway.output/v4", response)
        }
        "podway.workspace-contract-mismatch-details/v2" => value
            .as_object()
            .is_some_and(workspace_mismatch_v2_release_agrees_v1),
        "podway.output/v4" => {
            let result = &value["result"];
            if let Some(valid) = successor::envelope_correlations(value, result) {
                return valid;
            }
            if result.get("schema").and_then(Value::as_str) == Some("podway.observation-result/v6")
            {
                result
                    .as_object()
                    .is_some_and(observation_v6_correlations_v2)
            } else if result.get("schema").and_then(Value::as_str)
                == Some("podway.mutation-observation-result/v1")
            {
                value
                    .get("command")
                    .and_then(Value::as_str)
                    .is_some_and(|command| {
                        validate_mutation_observation_command_result_v1(command, result).is_ok()
                    })
                    && value
                        .get("workspace")
                        .and_then(|workspace| workspace.get("latest_workspace_sequence"))
                        .and_then(Value::as_u64)
                        == result.get("workspace_sequence").and_then(Value::as_u64)
            } else if result.get("schema").and_then(Value::as_str)
                == Some("podway.outcome-lookup-result/v1")
            {
                let response = &result["outcome"]["response"];
                response.is_null()
                    || daemon_free_generation_correlations_v1("podway.output/v4", response)
            } else {
                true
            }
        }
        "podway.error/v2" => {
            let details = &value["details"];
            if details.get("schema").and_then(Value::as_str)
                == Some("podway.workspace-contract-mismatch-details/v2")
            {
                details
                    .as_object()
                    .is_some_and(workspace_mismatch_v2_release_agrees_v1)
            } else {
                true
            }
        }
        _ => true,
    }
}

pub const MAX_V2_OUTPUT_WARNINGS: usize = 4;
pub const MAX_V2_WARNING_CODE_CHARS: usize = 64;
pub const MAX_V2_WARNING_PATH_CHARS: usize = 256;
pub const MAX_V2_WARNING_MESSAGE_CHARS: usize = 512;

const PROCEDURE_INDEPENDENT_OUTPUT_COMMANDS_V1: &[&str] = &[
    "help",
    "version",
    "completions",
    "preset.list",
    "preset.show",
    "preset.explain",
    "procedure.show",
    "__complete",
];
pub fn validate_v2_output_warnings(warnings: &[Map<String, Value>]) -> bool {
    warnings.len() <= MAX_V2_OUTPUT_WARNINGS
        && warnings.iter().all(|warning| {
            warning.len() == 3
                && warning
                    .keys()
                    .all(|field| matches!(field.as_str(), "code" | "path" | "message"))
                && warning
                    .get("code")
                    .and_then(Value::as_str)
                    .is_some_and(|value| {
                        !value.is_empty() && value.chars().count() <= MAX_V2_WARNING_CODE_CHARS
                    })
                && warning
                    .get("path")
                    .and_then(Value::as_str)
                    .is_some_and(|value| {
                        !value.is_empty() && value.chars().count() <= MAX_V2_WARNING_PATH_CHARS
                    })
                && warning
                    .get("message")
                    .and_then(Value::as_str)
                    .is_some_and(|value| {
                        !value.is_empty() && value.chars().count() <= MAX_V2_WARNING_MESSAGE_CHARS
                    })
        })
}

pub fn validate_command_result_v2(command: &str, result: &Value) -> Result<(), ProtocolError> {
    if !successor::command_agrees(command, result) {
        return Err(ProtocolError::InvalidCommandResult {
            command: command.to_owned(),
        });
    }
    if result.get("schema").and_then(Value::as_str) == Some("podway.mutation-observation-result/v1")
    {
        return validate_mutation_observation_command_result_v1(command, result);
    }
    if decode_result_schema_contract_v2(result)
        .is_some_and(|contract| contract.commands.contains(&command))
        || (PROCEDURE_INDEPENDENT_OUTPUT_COMMANDS_V1.contains(&command)
            && validate_procedure_independent_result_v1(command, result).is_ok())
    {
        Ok(())
    } else {
        Err(ProtocolError::InvalidCommandResult {
            command: command.to_owned(),
        })
    }
}

pub fn validate_mutation_observation_command_result_v1(
    command: &str,
    result: &Value,
) -> Result<(), ProtocolError> {
    if !validate_daemon_free_document_v1("podway.mutation-observation-result/v1", result) {
        return Err(ProtocolError::InvalidCommandResult {
            command: command.to_owned(),
        });
    }
    let mutation_result = &result["mutation_result"];
    let inner_schema = mutation_result["schema"].as_str();
    let valid_pair = match (command, inner_schema) {
        ("session.start", Some("podway.session-start-result/v4")) => {
            mutation_result.get("dry_run") == Some(&Value::Bool(false))
        }
        ("session.begin", Some("podway.session-begin-result/v2")) => true,
        ("item.record_many", Some("podway.item-record-many-result/v2")) => true,
        ("session.complete", Some("podway.stage-transition-result/v3")) => {
            mutation_result.get("transition").and_then(Value::as_str) == Some("complete")
        }
        ("session.decide", Some("podway.decision-result/v2")) => true,
        ("goal.assess_criteria", Some("podway.criterion-assessment-many-result/v1")) => true,
        _ => false,
    };
    if valid_pair {
        Ok(())
    } else {
        Err(ProtocolError::InvalidCommandResult {
            command: command.to_owned(),
        })
    }
}

pub fn validate_mutation_observation_output_envelope_v1(
    envelope: &Value,
) -> Result<(), ProtocolError> {
    let command = envelope
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let invalid = || ProtocolError::InvalidCommandResult {
        command: command.clone(),
    };
    validate_json_document_depth(envelope)?;
    let byte_len = serialized_json_len_v1(envelope).map_err(|_| invalid())?;
    if byte_len > MAX_DIRECT_OUTPUT_BYTES_V1 {
        return Err(invalid());
    }
    let Some(object) = envelope.as_object() else {
        return Err(invalid());
    };
    const EXPECTED_KEYS: &[&str] = &[
        "schema",
        "request_id",
        "command",
        "generated_at",
        "workspace",
        "session",
        "result",
        "warnings",
    ];
    if object.len() != EXPECTED_KEYS.len()
        || !EXPECTED_KEYS.iter().all(|key| object.contains_key(*key))
    {
        return Err(invalid());
    }
    if object.get("schema").and_then(Value::as_str) != Some("podway.output/v4") {
        return Err(invalid());
    }
    let Some(request_id) = object.get("request_id").and_then(Value::as_str) else {
        return Err(invalid());
    };
    RequestIdV1::new(request_id).map_err(|_| invalid())?;
    CommandNameV1::new(command.clone()).map_err(|_| invalid())?;
    let Some(generated_at) = object.get("generated_at").and_then(Value::as_str) else {
        return Err(invalid());
    };
    Rfc3339MillisV1::new(generated_at).map_err(|_| invalid())?;

    let Some(workspace) = object.get("workspace").and_then(Value::as_object) else {
        return Err(invalid());
    };
    if workspace.len() != 3 {
        return Err(invalid());
    }
    let Some(workspace_uuid) = workspace.get("uuid").and_then(Value::as_str) else {
        return Err(invalid());
    };
    podway_core::WorkspaceId::new(workspace_uuid).map_err(|_| invalid())?;
    let Some(workspace_root) = workspace.get("root").and_then(Value::as_str) else {
        return Err(invalid());
    };
    let root_scalars = workspace_root.chars().count();
    if !workspace_root.starts_with('/')
        || !(1..=MAX_WORKSPACE_ROOT_SCALARS_V1).contains(&root_scalars)
    {
        return Err(invalid());
    }
    let Some(latest_workspace_sequence) = workspace
        .get("latest_workspace_sequence")
        .and_then(Value::as_u64)
    else {
        return Err(invalid());
    };

    let Some(session) = object.get("session").and_then(Value::as_object) else {
        return Err(invalid());
    };
    if session.len() != 5 {
        return Err(invalid());
    }
    let Some(session_id) = session.get("id").and_then(Value::as_str) else {
        return Err(invalid());
    };
    podway_core::SessionId::new(session_id).map_err(|_| invalid())?;
    let Some(title) = session.get("title").and_then(Value::as_str) else {
        return Err(invalid());
    };
    if title.chars().count() > 256 {
        return Err(invalid());
    }
    let Some(lifecycle) = session.get("lifecycle").and_then(Value::as_str) else {
        return Err(invalid());
    };
    if !matches!(
        lifecycle,
        "prepared" | "running" | "completed" | "cancelled"
    ) {
        return Err(invalid());
    }
    if session
        .get("revision_before")
        .and_then(Value::as_u64)
        .is_none()
        || session
            .get("revision_after")
            .and_then(Value::as_u64)
            .is_none()
    {
        return Err(invalid());
    }

    let Some(warnings_array) = object.get("warnings").and_then(Value::as_array) else {
        return Err(invalid());
    };
    let mut warnings = Vec::with_capacity(warnings_array.len());
    for warning in warnings_array {
        let Some(warning_obj) = warning.as_object() else {
            return Err(invalid());
        };
        warnings.push(warning_obj.clone());
    }
    if !validate_v2_output_warnings(&warnings) {
        return Err(invalid());
    }

    let Some(result) = object.get("result") else {
        return Err(invalid());
    };
    validate_mutation_observation_command_result_v1(&command, result)?;
    if result.get("workspace_sequence").and_then(Value::as_u64) != Some(latest_workspace_sequence) {
        return Err(invalid());
    }
    validate_direct_outcome_lookup_headroom_v1(envelope)
}

pub fn validate_direct_outcome_lookup_headroom_v1(
    stored_envelope: &Value,
) -> Result<(), ProtocolError> {
    if !stored_envelope.is_object() {
        return Err(ProtocolError::InvalidCommandResult {
            command: "outcome.lookup".to_owned(),
        });
    }
    let max_root = format!("/{}", "\u{001f}".repeat(4095));
    let max_idempotency_key = "\u{001f}".repeat(256);
    let lookup_value = serde_json::json!({
        "schema": "podway.output/v4",
        "request_id": "ffffffff-ffff-4fff-bfff-ffffffffffff",
        "command": "outcome.lookup",
        "generated_at": "9999-12-31T23:59:59.999Z",
        "workspace": {
            "uuid": "ffffffff-ffff-4fff-bfff-ffffffffffff",
            "root": max_root,
            "latest_workspace_sequence": u64::MAX,
        },
        "result": {
            "schema": "podway.outcome-lookup-result/v1",
            "idempotency_key": max_idempotency_key,
            "found": true,
            "outcome": {
                "request_digest": "sha256:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
                "recorded_at": "9999-12-31T23:59:59.999Z",
                "scope": "workspace",
                "response": stored_envelope.clone(),
            },
        },
        "warnings": [],
    });
    validate_json_document_depth(&lookup_value)?;
    let actual =
        serialized_json_len_v1(&lookup_value).map_err(|_| ProtocolError::InvalidCommandResult {
            command: "outcome.lookup".to_owned(),
        })?;
    if actual > MAX_DIRECT_OUTPUT_BYTES_V1 {
        return Err(ProtocolError::ValueTooLong {
            field: "outcome.lookup response",
            maximum: MAX_DIRECT_OUTPUT_BYTES_V1,
            actual,
        });
    }
    Ok(())
}
pub fn ensure_procedure_independent_result_schema_v1(
    command: &str,
    result: &mut Map<String, Value>,
) {
    if command == "version" {
        result
            .entry("schema".to_owned())
            .or_insert_with(|| Value::String("podway.version-result/v2".to_owned()));
    }
}
pub fn validate_procedure_independent_result_v1(
    command: &str,
    result: &Value,
) -> Result<(), ProtocolError> {
    let valid = if command == "version" {
        validate_daemon_free_document_v1("podway.version-result/v2", result)
    } else {
        PROCEDURE_INDEPENDENT_OUTPUT_COMMANDS_V1.contains(&command)
            && result
                .as_object()
                .is_some_and(|object| !object.contains_key("schema"))
    };
    if valid {
        Ok(())
    } else {
        Err(ProtocolError::InvalidCommandResult {
            command: command.to_owned(),
        })
    }
}
/// Preserved input and output budgets, independent of IPC framing.
pub const MAX_DIRECT_INPUT_BYTES_V1: usize = 1_048_576;
pub const MAX_DIRECT_OUTPUT_BYTES_V1: usize = 1_048_576;

type DirectValidatorCellV1 = OnceLock<Result<Validator, String>>;
type DirectValidatorRegistryV1 = HashMap<(String, String), DirectValidatorCellV1>;

static DAEMON_FREE_VALIDATORS_V1: OnceLock<Result<DirectValidatorRegistryV1, String>> =
    OnceLock::new();
static DIRECT_SCHEMA_RESOURCES_V1: OnceLock<Result<EmbeddedSchemaRetrieverV2, String>> =
    OnceLock::new();

fn direct_document_contracts_v1() -> impl Iterator<Item = &'static ResultSchemaContractV2> {
    DAEMON_FREE_DOCUMENT_SCHEMAS_V1
        .iter()
        .chain(EXISTING_ROUTE_RESULT_SCHEMAS_V2)
        .chain(NEW_ROUTE_RESULT_SCHEMAS_V1)
        .chain(successor::RESULT_SCHEMAS)
        .chain(SUCCESSOR_LOCAL_RESULT_SCHEMAS)
        .chain(DELEGATION_DOCUMENT_SCHEMAS_V1)
        .chain(SUCCESSOR_INPUT_DOCUMENT_SCHEMAS_V1)
}
fn direct_schema_source_v1(contract: &ResultSchemaContractV2) -> Result<Value, String> {
    let filename = contract
        .schema_path
        .strip_prefix("schemas/")
        .ok_or_else(|| "invalid daemon-free schema path".to_owned())?;
    let source = embedded_schemas::EMBEDDED_JSON_SCHEMAS_V1
        .iter()
        .find(|(_, name, _)| *name == filename)
        .ok_or_else(|| format!("missing daemon-free schema {filename}"))?
        .2;
    serde_json::from_str(source).map_err(|error| error.to_string())
}

fn direct_command_matches_v1(branch: &Value, command: &str) -> bool {
    let constraint = &branch["properties"]["command"];
    constraint["const"].as_str() == Some(command)
        || constraint["enum"]
            .as_array()
            .is_some_and(|values| values.iter().any(|value| value.as_str() == Some(command)))
}

fn direct_validator_registry_v1() -> Result<DirectValidatorRegistryV1, String> {
    let mut registry = HashMap::new();
    for contract in direct_document_contracts_v1() {
        registry.insert((contract.schema.to_owned(), String::new()), OnceLock::new());
        // The finite keys come from the canonical schemas, never from a caller.
        // Each invocation compiles only the applicable command or error family.
        if contract.schema == "podway.output/v4" {
            let source = direct_schema_source_v1(contract)?;
            let definitions = source["$defs"]
                .as_object()
                .ok_or_else(|| "missing output definitions".to_owned())?;
            for branch in definitions.values() {
                let constraint = &branch["properties"]["command"];
                if let Some(command) = constraint["const"].as_str() {
                    registry.insert(
                        (contract.schema.to_owned(), command.to_owned()),
                        OnceLock::new(),
                    );
                }
                if let Some(commands) = constraint["enum"].as_array() {
                    for command in commands {
                        let command = command
                            .as_str()
                            .ok_or_else(|| "invalid output command".to_owned())?;
                        registry.insert(
                            (contract.schema.to_owned(), command.to_owned()),
                            OnceLock::new(),
                        );
                    }
                }
            }
        } else if contract.schema == "podway.error/v2" {
            let source = direct_schema_source_v1(contract)?;
            let codes = source["properties"]["code"]["enum"]
                .as_array()
                .ok_or_else(|| "missing direct error catalog".to_owned())?;
            for code in codes {
                let code = code
                    .as_str()
                    .ok_or_else(|| "invalid error code".to_owned())?;
                registry.insert(
                    (contract.schema.to_owned(), code.to_owned()),
                    OnceLock::new(),
                );
            }
        }
    }
    Ok(registry)
}

fn build_direct_validator_v1(schema_id: &str, discriminator: &str) -> Result<Validator, String> {
    let contract = direct_document_contracts_v1()
        .find(|contract| contract.schema == schema_id)
        .ok_or_else(|| "unknown direct schema".to_owned())?;
    let filename = contract
        .schema_path
        .strip_prefix("schemas/")
        .ok_or_else(|| "invalid daemon-free schema path".to_owned())?;
    let mut schema = direct_schema_source_v1(contract)?;
    if schema_id == "podway.output/v4" && !discriminator.is_empty() {
        let branches = schema["oneOf"]
            .as_array()
            .ok_or_else(|| "missing output branches".to_owned())?
            .iter()
            .filter(|branch| {
                branch["$ref"]
                    .as_str()
                    .and_then(|reference| reference.strip_prefix('#'))
                    .and_then(|pointer| schema.pointer(pointer))
                    .is_some_and(|branch| direct_command_matches_v1(branch, discriminator))
            })
            .cloned()
            .collect::<Vec<_>>();
        if branches.is_empty() {
            return Err("unknown direct output command".to_owned());
        }
        // Removed alternatives have a disjoint canonical command constraint.
        // Keep every matching alternative, including status and reset variants.
        schema["oneOf"] = Value::Array(branches);
    } else if schema_id == "podway.error/v2" && !discriminator.is_empty() {
        let rules = schema["allOf"]
            .as_array()
            .ok_or_else(|| "missing error rules".to_owned())?
            .iter()
            .filter(|rule| {
                rule["if"]["properties"]["code"]["const"].as_str() == Some(discriminator)
            })
            .cloned()
            .collect::<Vec<_>>();
        if rules.is_empty() {
            return Err("unknown direct error rule".to_owned());
        }
        schema["allOf"] = Value::Array(rules);
    }
    schema
        .as_object_mut()
        .ok_or_else(|| "invalid direct schema object".to_owned())?
        .remove("$id");
    let retriever = DIRECT_SCHEMA_RESOURCES_V1
        .get_or_init(embedded_schema_resources_v2)
        .as_ref()
        .map_err(Clone::clone)?;
    jsonschema::draft202012::options()
        .with_base_uri(format!("{EMBEDDED_SCHEMA_BASE_V2}{filename}"))
        .with_retriever(retriever.clone())
        .should_validate_formats(true)
        .build(&schema)
        .map_err(|error| format!("direct schema {filename} does not compile: {error}"))
}

#[cfg(test)]
fn build_daemon_free_validators_v1() -> Result<HashMap<&'static str, Validator>, String> {
    let retriever = embedded_schema_resources_v2()?;
    let mut validators = HashMap::new();
    for contract in direct_document_contracts_v1() {
        let filename = contract
            .schema_path
            .strip_prefix("schemas/")
            .ok_or_else(|| "invalid daemon-free schema path".to_owned())?;
        let source = embedded_schemas::EMBEDDED_JSON_SCHEMAS_V1
            .iter()
            .find(|(_, name, _)| *name == filename)
            .ok_or_else(|| format!("missing daemon-free schema {filename}"))?
            .2;
        let mut schema: Value = serde_json::from_str(source).map_err(|error| error.to_string())?;
        schema
            .as_object_mut()
            .ok_or_else(|| "invalid daemon-free schema object".to_owned())?
            .remove("$id");
        let validator = jsonschema::draft202012::options()
            .with_base_uri(format!("{EMBEDDED_SCHEMA_BASE_V2}{filename}"))
            .with_retriever(retriever.clone())
            .should_validate_formats(true)
            .build(&schema)
            .map_err(|error| format!("daemon-free schema {filename} does not compile: {error}"))?;
        validators.insert(contract.schema, validator);
    }
    Ok(validators)
}

/// Validate one current or explicitly reserved document against its canonical schema.
pub fn validate_daemon_free_document_v1(schema: &str, value: &Value) -> bool {
    let discriminator = match schema {
        "podway.output/v4" => value["command"].as_str(),
        "podway.error/v2" => value["code"].as_str(),
        _ => Some(""),
    };
    let Some(discriminator) = discriminator.filter(|value| value.len() <= 128) else {
        return false;
    };
    validate_json_document_depth(value).is_ok()
        && serialized_json_len_v1(value).is_ok_and(|length| length <= MAX_DIRECT_OUTPUT_BYTES_V1)
        && validate_selected_direct_schema_v1(schema, discriminator, value)
        && daemon_free_recovery_identity_v1(schema, value)
        && daemon_free_generation_correlations_v1(schema, value)
        && match schema {
            READ_PROFILE_RESULT_SCHEMA_V1 => value
                .as_object()
                .is_some_and(validate_read_profile_semantics),
            OUTPUT_SCHEMA_V4 if value["result"]["schema"] == READ_PROFILE_RESULT_SCHEMA_V1 => value
                ["result"]
                .as_object()
                .is_some_and(validate_read_profile_semantics),
            SESSION_CONTEXT_RESULT_SCHEMA_V1 => value
                .as_object()
                .is_some_and(validate_session_context_semantics),
            OUTPUT_SCHEMA_V4 if value["result"]["schema"] == SESSION_CONTEXT_RESULT_SCHEMA_V1 => {
                value["result"]
                    .as_object()
                    .is_some_and(validate_session_context_semantics)
            }
            _ => true,
        }
}

// Shared delegation callers retain their own budgets and correlations. Select
// only their canonical schema instead of initializing the legacy result family.
fn validate_selected_direct_schema_v1(schema: &str, discriminator: &str, value: &Value) -> bool {
    DAEMON_FREE_VALIDATORS_V1
        .get_or_init(direct_validator_registry_v1)
        .as_ref()
        .ok()
        .and_then(|validators| validators.get(&(schema.to_owned(), discriminator.to_owned())))
        .and_then(|cell| {
            cell.get_or_init(|| build_direct_validator_v1(schema, discriminator))
                .as_ref()
                .ok()
        })
        .is_some_and(|validator| validator.is_valid(value))
}

fn daemon_free_recovery_identity_v1(schema: &str, value: &Value) -> bool {
    let details = match schema {
        "podway.mutation-outcome-unknown-details/v3" => value,
        "podway.error/v2" if value["code"] == "MUTATION_OUTCOME_UNKNOWN" => &value["details"],
        _ => return true,
    };
    let Some(key) = details["idempotency_key"].as_str() else {
        return false;
    };
    details["reconcile"]["idempotency_key"].as_str() == Some(key)
        && details["recovery"]["argv"][5].as_str() == Some(key)
}

#[cfg(test)]
mod daemon_free_tests {
    #[test]
    fn frame001_successor_schemas_are_embedded_without_runtime_admission() {
        let registry = super::embedded_schema_resources_v2().unwrap();
        for id in [
            "urn:podway:schema:procedure:v3",
            "urn:podway:schema:execution-group:v1",
            "urn:podway:schema:execution-group-records:v1",
        ] {
            assert!(registry.0.contains_key(id));
        }
        assert!(
            super::DAEMON_FREE_DOCUMENT_SCHEMAS_V1
                .iter()
                .all(|contract| contract.schema != "podway.procedure/v3")
        );
    }

    const DELEGATION_COLD_SCHEMA: &str = "PODWAY_DELEGATION_COLD_SCHEMA";
    const DELEGATION_SCHEMAS: &[&str] = &[
        "podway.delegation-work-package/v1",
        "podway.delegation-accept-input/v1",
        "podway.delegation-receipt/v1",
    ];

    fn delegation_fixtures() -> serde_json::Value {
        serde_json::from_str(include_str!(
            "../../../tests/fixtures/v2/protocol/current-contracts.json"
        ))
        .unwrap()
    }

    #[test]
    fn delegation_cold_child() {
        let Ok(schema) = std::env::var(DELEGATION_COLD_SCHEMA) else {
            return;
        };
        assert!(DELEGATION_SCHEMAS.contains(&schema.as_str()));
        assert!(super::DIRECT_SCHEMA_RESOURCES_V1.get().is_none());
        assert!(super::DAEMON_FREE_VALIDATORS_V1.get().is_none());
        let value = delegation_fixtures()["fixtures"][&schema].clone();
        assert!(super::validate_delegation_document_v1(&schema, &value));
        let registry = super::DAEMON_FREE_VALIDATORS_V1
            .get()
            .unwrap()
            .as_ref()
            .unwrap();
        assert_eq!(
            registry
                .values()
                .filter(|cell| cell.get().is_some())
                .count(),
            1
        );
        assert!(
            registry[&(schema.clone(), String::new())]
                .get()
                .unwrap()
                .is_ok()
        );

        let mut invalid = value.clone();
        invalid["schema"] = serde_json::json!("unknown");
        assert!(!super::validate_delegation_document_v1(&schema, &invalid));
        assert!(super::validate_delegation_document_v1(&schema, &value));
        assert_eq!(
            registry
                .values()
                .filter(|cell| cell.get().is_some())
                .count(),
            1
        );
    }

    #[test]
    fn delegation_validation_compiles_only_its_selected_schema_in_a_cold_process() {
        use std::{
            process::Command,
            time::{Duration, Instant},
        };
        for schema in DELEGATION_SCHEMAS {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "result_contract::daemon_free_tests::delegation_cold_child",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(DELEGATION_COLD_SCHEMA, schema)
                .spawn()
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(status) = child.try_wait().unwrap() {
                    assert!(status.success(), "cold schema validation failed: {schema}");
                    break;
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("cold schema validation deadline expired: {schema}");
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }

    #[test]
    fn selected_delegation_validators_match_full_canonical_validation() {
        let full = super::build_daemon_free_validators_v1().unwrap();
        let fixtures = delegation_fixtures();
        for schema in DELEGATION_SCHEMAS {
            let value = fixtures["fixtures"][schema].clone();
            assert!(full[schema].is_valid(&value));
            let compare = |candidate: &serde_json::Value| {
                assert_eq!(
                    super::validate_selected_direct_schema_v1(schema, "", candidate),
                    full[schema].is_valid(candidate),
                    "{schema}: {candidate}"
                );
            };
            compare(&value);
            for field in value.as_object().unwrap().keys() {
                let mut candidate = value.clone();
                candidate.as_object_mut().unwrap().remove(field);
                compare(&candidate);
                let mut candidate = value.clone();
                candidate[field] = serde_json::Value::Null;
                compare(&candidate);
            }
            let mut unknown = value.clone();
            unknown["credential"] = serde_json::json!("unexpected");
            compare(&unknown);
            if let Some(execution) = value["execution"].as_object() {
                for field in execution.keys() {
                    let mut candidate = value.clone();
                    candidate["execution"]
                        .as_object_mut()
                        .unwrap()
                        .remove(field);
                    compare(&candidate);
                }
            }
            let mut invalid = value.clone();
            invalid["session_id"] = serde_json::json!("not-a-uuid");
            compare(&invalid);
        }
    }

    #[test]
    fn all_reserved_schemas_compile() {
        super::build_daemon_free_validators_v1().expect("reserved schema compilation");
    }

    #[test]
    fn selected_direct_validators_match_full_canonical_validation() {
        let validators = super::build_daemon_free_validators_v1().unwrap();
        let answers: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/v2/protocol/current-contracts.json"
        ))
        .unwrap();
        let mut cases = answers["fixtures"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(schema, value)| (schema.clone(), value.clone()))
            .collect::<Vec<_>>();
        cases.extend(answers["cases"].as_array().unwrap().iter().map(|case| {
            (
                case["schema"].as_str().unwrap().to_owned(),
                case["value"].clone(),
            )
        }));
        for (schema, value) in cases {
            if !matches!(schema.as_str(), "podway.output/v4" | "podway.error/v2") {
                continue;
            }
            let validator = &validators[schema.as_str()];
            let compare = |candidate: &serde_json::Value| {
                assert_eq!(
                    super::validate_daemon_free_document_v1(&schema, candidate),
                    validator.is_valid(candidate)
                        && super::daemon_free_recovery_identity_v1(&schema, candidate),
                    "{schema}: {candidate}"
                );
            };
            compare(&value);
            for field in value.as_object().unwrap().keys() {
                let mut candidate = value.clone();
                candidate.as_object_mut().unwrap().remove(field);
                compare(&candidate);
                let mut candidate = value.clone();
                candidate[field] = serde_json::Value::Null;
                compare(&candidate);
            }
            for command in [
                "session.status",
                "session.reset",
                "procedure.validate",
                "workspace.doctor",
                "daemon.status",
                "unknown",
            ] {
                let mut candidate = value.clone();
                candidate["command"] = serde_json::json!(command);
                compare(&candidate);
            }
            for field in ["admission", "queue", "job"] {
                let mut candidate = value.clone();
                candidate[field] = serde_json::json!({});
                compare(&candidate);
            }
        }
    }
}

#[cfg(test)]
mod guide007_generation_tests {
    use super::{ContractGenerationV1, RELEASED_CONTRACT_MANIFESTS_V1, released_writer_release_v1};

    #[test]
    fn guide007_generation_type_parses_only_closed_values() {
        assert_eq!(
            ContractGenerationV1::default(),
            ContractGenerationV1::Generation1
        );
        assert_eq!(
            ContractGenerationV1::parse_generation_value_v1("1"),
            Some(ContractGenerationV1::Generation1)
        );
        assert_eq!(
            ContractGenerationV1::parse_generation_value_v1("2"),
            Some(ContractGenerationV1::Generation2)
        );
        for rejected in ["", "0", "3", "v2", " 1", "1 ", "-1", "02"] {
            assert_eq!(
                ContractGenerationV1::parse_generation_value_v1(rejected),
                None
            );
        }
        assert_eq!(ContractGenerationV1::Generation1.as_u64(), 1);
        assert_eq!(ContractGenerationV1::Generation2.as_u64(), 2);
    }

    #[test]
    fn guide007_released_manifest_table_pins_published_digests() {
        assert_eq!(
            RELEASED_CONTRACT_MANIFESTS_V1,
            &[
                (
                    "v0.2.13",
                    "sha256:dc47bcc5449f7c2e60c920c5b820eb793405b5f2d2f573346ee326f90264d2aa"
                ),
                (
                    "v0.2.14",
                    "sha256:c699977dd232891041f4063d66295b94004702875855baace876f8a7e0c6391d"
                ),
                (
                    "v0.2.15",
                    "sha256:293cfcf7bcaebb55b55b9e7cabb5842df228dbd9afacea5d1ae78474c25ae01b"
                ),
                (
                    "v0.2.16",
                    "sha256:57cb8463f0f24033f9bd0437ed1943e77b21b754a888e654bd847bec13f4b91d"
                ),
                (
                    "v0.2.17",
                    "sha256:f5e56e344a79022766fb69af7991c60d57e7793495b2599c1c3d3ef296309100"
                ),
                (
                    "v0.2.18",
                    "sha256:689a35e3bb5c4551d40d8c57dd723cca4a8b5657e15af08181b6f971551d2e4d"
                ),
                (
                    "v0.2.19",
                    "sha256:5adf1b330eadafaf6f5e72f3741d0289c76a6d1753fb39a88ee0fd3ccae0c5ea"
                ),
                (
                    "v0.2.20",
                    "sha256:313a71b0c85195731a364ec61b7ebc2477d6a6568a439cc8391633e979d22804"
                ),
            ]
        );
        assert_eq!(
            released_writer_release_v1(
                "sha256:dc47bcc5449f7c2e60c920c5b820eb793405b5f2d2f573346ee326f90264d2aa"
            ),
            Some("v0.2.13")
        );
        assert_eq!(
            released_writer_release_v1(
                "sha256:c699977dd232891041f4063d66295b94004702875855baace876f8a7e0c6391d"
            ),
            Some("v0.2.14")
        );
        assert_eq!(
            released_writer_release_v1(
                "sha256:293cfcf7bcaebb55b55b9e7cabb5842df228dbd9afacea5d1ae78474c25ae01b"
            ),
            Some("v0.2.15")
        );
        assert_eq!(
            released_writer_release_v1(
                "sha256:57cb8463f0f24033f9bd0437ed1943e77b21b754a888e654bd847bec13f4b91d"
            ),
            Some("v0.2.16")
        );
        assert_eq!(
            released_writer_release_v1(
                "sha256:f5e56e344a79022766fb69af7991c60d57e7793495b2599c1c3d3ef296309100"
            ),
            Some("v0.2.17")
        );
        assert_eq!(
            released_writer_release_v1(
                "sha256:689a35e3bb5c4551d40d8c57dd723cca4a8b5657e15af08181b6f971551d2e4d"
            ),
            Some("v0.2.18")
        );
        assert_eq!(
            released_writer_release_v1(
                "sha256:5adf1b330eadafaf6f5e72f3741d0289c76a6d1753fb39a88ee0fd3ccae0c5ea"
            ),
            Some("v0.2.19")
        );
        assert_eq!(
            released_writer_release_v1(
                "sha256:313a71b0c85195731a364ec61b7ebc2477d6a6568a439cc8391633e979d22804"
            ),
            Some("v0.2.20")
        );
        assert_eq!(
            released_writer_release_v1(
                "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
            ),
            None
        );
    }
}
