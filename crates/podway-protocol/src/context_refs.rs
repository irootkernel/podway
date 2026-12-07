//! Bounded raw-byte decoding of ambient `AQUARIUM_CONTEXT` and start ref resolution (ADR-0046).
//!
//! This module performs zero environment access: `podway-cli` alone reads `AQUARIUM_CONTEXT` and
//! supplies raw bytes here.

use std::fmt;

use podway_core::{ContextRefListV1, ContextRefV1};
use serde_json::Value;

use crate::MAX_JSON_DEPTH_V1;

/// Maximum serialized raw byte length of `AQUARIUM_CONTEXT` counted before UTF-8 validation or
/// JSON parsing, including whitespace and separators.
pub const MAX_AQUARIUM_CONTEXT_BYTES_V1: usize = 4096;

/// Closed reason codes when an ambient `AQUARIUM_CONTEXT` value is ignored as a whole.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AmbientContextIgnoreReasonV1 {
    ExceedsMaxBytes,
    InvalidUtf8,
    InvalidJson,
    NotObject,
    UnsupportedVersion,
    MissingOrInvalidRefs,
}

impl AmbientContextIgnoreReasonV1 {
    pub const fn reason_code(self) -> &'static str {
        match self {
            Self::ExceedsMaxBytes => "exceeds_max_bytes",
            Self::InvalidUtf8 => "invalid_utf8",
            Self::InvalidJson => "invalid_json",
            Self::NotObject => "not_object",
            Self::UnsupportedVersion => "unsupported_version",
            Self::MissingOrInvalidRefs => "missing_or_invalid_refs",
        }
    }
}

/// Fail-open decode outcome for raw `AQUARIUM_CONTEXT` bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AmbientContextDecodeV1 {
    Ignored {
        reason: AmbientContextIgnoreReasonV1,
    },
    Parsed {
        refs: Vec<ContextRefV1>,
        dropped_non_string: usize,
        dropped_invalid: usize,
    },
}

impl AmbientContextDecodeV1 {
    pub fn refs(&self) -> &[ContextRefV1] {
        match self {
            Self::Ignored { .. } => &[],
            Self::Parsed { refs, .. } => refs,
        }
    }

    pub const fn ignore_reason(&self) -> Option<AmbientContextIgnoreReasonV1> {
        match self {
            Self::Ignored { reason } => Some(*reason),
            Self::Parsed { .. } => None,
        }
    }

    pub const fn dropped_non_string(&self) -> usize {
        match self {
            Self::Ignored { .. } => 0,
            Self::Parsed {
                dropped_non_string, ..
            } => *dropped_non_string,
        }
    }

    pub const fn dropped_invalid(&self) -> usize {
        match self {
            Self::Ignored { .. } => 0,
            Self::Parsed {
                dropped_invalid, ..
            } => *dropped_invalid,
        }
    }
}

/// Bounded diagnostic describing a whole-value ignore or per-entry ambient ref drop on `start`.
///
/// Contains only a closed reason code or integer counts — never any ref value, ambient bytes, or
/// raw parser text (ADR-0046).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AmbientContextDiagnosticV1 {
    Ignored {
        reason: AmbientContextIgnoreReasonV1,
    },
    DroppedEntries {
        dropped_non_string: usize,
        dropped_invalid: usize,
        dropped_overflow: usize,
    },
}

impl AmbientContextDiagnosticV1 {
    /// Formats exactly one bounded ASCII diagnostic line (no trailing newline) for `stderr`.
    pub fn fixed_stderr_line(&self) -> String {
        match self {
            Self::Ignored { reason } => format!(
                "podway: ignored AQUARIUM_CONTEXT (reason={})",
                reason.reason_code()
            ),
            Self::DroppedEntries {
                dropped_non_string,
                dropped_invalid,
                dropped_overflow,
            } => format!(
                "podway: dropped AQUARIUM_CONTEXT refs (non_string={dropped_non_string}, invalid={dropped_invalid}, overflow={dropped_overflow})"
            ),
        }
    }
}

impl fmt::Display for AmbientContextDiagnosticV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.fixed_stderr_line())
    }
}

/// Resolved start correlation refs and optional ambient `stderr` diagnostic.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedStartContextRefsV1 {
    refs: ContextRefListV1,
    diagnostic: Option<AmbientContextDiagnosticV1>,
}

impl ResolvedStartContextRefsV1 {
    pub fn refs(&self) -> &ContextRefListV1 {
        &self.refs
    }

    pub fn into_refs(self) -> ContextRefListV1 {
        self.refs
    }

    pub const fn diagnostic(&self) -> Option<AmbientContextDiagnosticV1> {
        self.diagnostic
    }

    pub fn into_parts(self) -> (ContextRefListV1, Option<AmbientContextDiagnosticV1>) {
        (self.refs, self.diagnostic)
    }
}

/// Decodes raw `AQUARIUM_CONTEXT` bytes fail-open under the ADR-0046 contract.
pub fn decode_ambient_aquarium_context_v1(raw: &[u8]) -> AmbientContextDecodeV1 {
    if raw.len() > MAX_AQUARIUM_CONTEXT_BYTES_V1 {
        return AmbientContextDecodeV1::Ignored {
            reason: AmbientContextIgnoreReasonV1::ExceedsMaxBytes,
        };
    }

    let Ok(text) = std::str::from_utf8(raw) else {
        return AmbientContextDecodeV1::Ignored {
            reason: AmbientContextIgnoreReasonV1::InvalidUtf8,
        };
    };

    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return AmbientContextDecodeV1::Ignored {
            reason: AmbientContextIgnoreReasonV1::InvalidJson,
        };
    };

    if exceeds_json_depth(&value, MAX_JSON_DEPTH_V1) {
        return AmbientContextDecodeV1::Ignored {
            reason: AmbientContextIgnoreReasonV1::InvalidJson,
        };
    }

    let Value::Object(mut object) = value else {
        return AmbientContextDecodeV1::Ignored {
            reason: AmbientContextIgnoreReasonV1::NotObject,
        };
    };

    let version_is_exact_one = object
        .get("v")
        .and_then(Value::as_u64)
        .is_some_and(|version| version == 1);
    if !version_is_exact_one {
        return AmbientContextDecodeV1::Ignored {
            reason: AmbientContextIgnoreReasonV1::UnsupportedVersion,
        };
    }

    let Some(Value::Array(entries)) = object.remove("refs") else {
        return AmbientContextDecodeV1::Ignored {
            reason: AmbientContextIgnoreReasonV1::MissingOrInvalidRefs,
        };
    };

    let mut refs = Vec::new();
    let mut dropped_non_string: usize = 0;
    let mut dropped_invalid: usize = 0;

    for entry in entries {
        match entry {
            Value::String(raw_ref) => match ContextRefV1::try_from(raw_ref) {
                Ok(parsed) => refs.push(parsed),
                Err(_) => dropped_invalid += 1,
            },
            _ => dropped_non_string += 1,
        }
    }

    AmbientContextDecodeV1::Parsed {
        refs,
        dropped_non_string,
        dropped_invalid,
    }
}

/// Decodes and merges optional ambient `AQUARIUM_CONTEXT` bytes fail-open onto already-validated
/// explicit `--context-ref` values.
///
/// Requiring a validated [`ContextRefListV1`] ensures callers fail closed on explicit refs before
/// reading `AQUARIUM_CONTEXT` from the process environment (ADR-0046).
pub fn resolve_start_context_refs_v1(
    explicit: ContextRefListV1,
    ambient_raw: Option<&[u8]>,
) -> ResolvedStartContextRefsV1 {
    let Some(raw) = ambient_raw else {
        return ResolvedStartContextRefsV1 {
            refs: explicit,
            diagnostic: None,
        };
    };

    match decode_ambient_aquarium_context_v1(raw) {
        AmbientContextDecodeV1::Ignored { reason } => ResolvedStartContextRefsV1 {
            refs: explicit,
            diagnostic: Some(AmbientContextDiagnosticV1::Ignored { reason }),
        },
        AmbientContextDecodeV1::Parsed {
            refs: ambient_refs,
            dropped_non_string,
            dropped_invalid,
        } => {
            let merged = explicit.merge_ambient(&ambient_refs);
            let dropped_overflow = merged.dropped_overflow();
            let diagnostic =
                if dropped_non_string > 0 || dropped_invalid > 0 || dropped_overflow > 0 {
                    Some(AmbientContextDiagnosticV1::DroppedEntries {
                        dropped_non_string,
                        dropped_invalid,
                        dropped_overflow,
                    })
                } else {
                    None
                };
            ResolvedStartContextRefsV1 {
                refs: merged.into_refs(),
                diagnostic,
            }
        }
    }
}

/// Iterative JSON depth check matching `validate_json_document_depth` without call-stack recursion.
fn exceeds_json_depth(root: &Value, max_depth: usize) -> bool {
    let mut stack = vec![(root, 0usize)];
    while let Some((value, depth)) = stack.pop() {
        if depth > max_depth {
            return true;
        }
        match value {
            Value::Array(items) => {
                for item in items {
                    stack.push((item, depth + 1));
                }
            }
            Value::Object(map) => {
                for item in map.values() {
                    stack.push((item, depth + 1));
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iterative_depth_check_matches_protocol_depth_helper() {
        let mut at_limit = Value::Null;
        for _ in 0..MAX_JSON_DEPTH_V1 {
            at_limit = Value::Array(vec![at_limit]);
        }
        assert!(crate::validate_json_document_depth(&at_limit).is_ok());
        assert!(!exceeds_json_depth(&at_limit, MAX_JSON_DEPTH_V1));

        let over_limit = Value::Array(vec![at_limit]);
        assert!(crate::validate_json_document_depth(&over_limit).is_err());
        assert!(exceeds_json_depth(&over_limit, MAX_JSON_DEPTH_V1));
    }
}
