use std::collections::HashSet;

use serde_json::{Map, Value, json};

use crate::{ERROR_SCHEMA_V2, OUTPUT_SCHEMA_V4, build_identity_v1};

pub(crate) const READ_PROFILE_RESULT_SCHEMA_V1: &str = "podway.read-profile-result/v1";

/// Returns the read contract enrolled by the same manifest as the build identity.
pub fn read_profile_result_v1() -> Map<String, Value> {
    let identity = build_identity_v1();
    let mut result: Map<String, Value> = serde_json::from_slice(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/read_profile.json"
    )))
    .expect("the build-generated read profile is a JSON object");
    result.extend([
        ("schema".to_owned(), json!(READ_PROFILE_RESULT_SCHEMA_V1)),
        ("product".to_owned(), json!(identity.product())),
        ("version".to_owned(), json!(identity.version())),
        (
            "contract_manifest_schema".to_owned(),
            json!(identity.contract_manifest_schema()),
        ),
        (
            "contract_manifest_digest".to_owned(),
            json!(identity.contract_manifest_digest()),
        ),
        (
            "envelopes".to_owned(),
            json!({"success": OUTPUT_SCHEMA_V4, "error": ERROR_SCHEMA_V2}),
        ),
    ]);
    result
}

// JSON Schema's uniqueItems compares whole rows. The contract also requires
// uniqueness when rows share a key and differ in other fields.
pub(crate) fn validate_read_profile_semantics(result: &Map<String, Value>) -> bool {
    let mut reads = HashSet::new();
    let mut errors = HashSet::new();
    result["read_schemas"].as_array().is_some_and(|rows| {
        rows.iter().all(|row| {
            row["route"]
                .as_str()
                .zip(row["command"].as_str())
                .is_some_and(|key| reads.insert(key))
                && row["variants"]
                    .as_array()
                    .is_some_and(|variants| match variants.as_slice() {
                        [shared] => shared.get("selector_value").is_some_and(Value::is_null),
                        [first, second] => {
                            first["selector_value"].as_u64() == Some(1)
                                && second["selector_value"].as_u64() == Some(2)
                        }
                        _ => false,
                    })
        })
    }) && result["errors"].as_array().is_some_and(|rows| {
        rows.iter()
            .all(|row| row["code"].as_str().is_some_and(|code| errors.insert(code)))
    })
}
