//! Pure session correlation ref values, bounds, and explicit-then-ambient merge (ADR-0046).
//!
//! Context refs are attribution hints, never operational authority. This module enforces only the
//! Aquarium Interface Set v1 Rev 1.5.0 grammar, byte bounds, and deterministic merge order.

use std::{collections::HashSet, fmt, str::FromStr};

use serde::Serialize;

use crate::{AttemptId, SessionId, execution_groups::GroupExecutionIdV1};

/// Maximum number of unique correlation refs recorded on a single session.
pub const MAX_CONTEXT_REFS_V1: usize = 16;
/// Maximum UTF-8/ASCII byte length of a single correlation ref (`2 + 1 + 32 + 1 + 32 + 1 + 187`).
pub const MAX_CONTEXT_REF_BYTES_V1: usize = 256;
/// Minimum UTF-8/ASCII byte length of a single correlation ref (`aq:a:b:c`).
pub const MIN_CONTEXT_REF_BYTES_V1: usize = 8;
/// Maximum byte length of the `<tool>` segment (`[a-z][a-z0-9]{0,31}`).
pub const MAX_CONTEXT_REF_TOOL_BYTES_V1: usize = 32;
/// Maximum byte length of the `<kind>` segment (`[a-z][a-z0-9-]{0,31}`).
pub const MAX_CONTEXT_REF_KIND_BYTES_V1: usize = 32;
/// Maximum byte length of the `<native-id>` segment (`[A-Za-z0-9][A-Za-z0-9._-]{0,186}`).
pub const MAX_CONTEXT_REF_NATIVE_ID_BYTES_V1: usize = 187;

/// Native Podway session ref prefix (`aq:podway:session:<uuid>`).
pub const PODWAY_SESSION_CONTEXT_REF_PREFIX_V1: &str = "aq:podway:session:";
/// Native Podway attempt ref prefix (`aq:podway:attempt:<uuid>`).
pub const PODWAY_ATTEMPT_CONTEXT_REF_PREFIX_V1: &str = "aq:podway:attempt:";
/// Native Podway group-execution ref prefix (`aq:podway:group-execution:<uuid>`).
pub const PODWAY_GROUP_EXECUTION_CONTEXT_REF_PREFIX_V1: &str = "aq:podway:group-execution:";

/// Typed validation failure for a single [`ContextRefV1`].
///
/// Display output uses fixed Podway-owned descriptions and never echoes raw input bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContextRefErrorV1 {
    Empty,
    TooLong { maximum: usize, actual: usize },
    InvalidPrefix,
    InvalidStructure,
    InvalidTool,
    InvalidKind,
    InvalidNativeId,
}

impl fmt::Display for ContextRefErrorV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("context ref must not be empty"),
            Self::TooLong { maximum, actual } => write!(
                formatter,
                "context ref exceeds its maximum of {maximum} bytes (received {actual})"
            ),
            Self::InvalidPrefix => {
                formatter.write_str("context ref must start with the aq: prefix")
            }
            Self::InvalidStructure => formatter.write_str(
                "context ref must have the four-segment form aq:<tool>:<kind>:<native-id>",
            ),
            Self::InvalidTool => {
                formatter.write_str("context ref tool segment must match [a-z][a-z0-9]{0,31}")
            }
            Self::InvalidKind => {
                formatter.write_str("context ref kind segment must match [a-z][a-z0-9-]{0,31}")
            }
            Self::InvalidNativeId => formatter.write_str(
                "context ref native-id segment must match [A-Za-z0-9][A-Za-z0-9._-]{0,186}",
            ),
        }
    }
}

impl std::error::Error for ContextRefErrorV1 {}

/// Typed validation failure for a bounded [`ContextRefListV1`].
///
/// Display output uses fixed Podway-owned descriptions and never echoes raw input bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContextRefListErrorV1 {
    TooManyExplicitRefs {
        maximum: usize,
    },
    TooManyRefs {
        maximum: usize,
    },
    DuplicateRef {
        index: usize,
    },
    InvalidRef {
        index: usize,
        error: ContextRefErrorV1,
    },
}

impl fmt::Display for ContextRefListErrorV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyExplicitRefs { maximum } => write!(
                formatter,
                "explicit context refs exceed the maximum of {maximum}"
            ),
            Self::TooManyRefs { maximum } => {
                write!(
                    formatter,
                    "context ref list exceeds the maximum of {maximum}"
                )
            }
            Self::DuplicateRef { index } => {
                write!(
                    formatter,
                    "context ref list contains a duplicate ref at index {index}"
                )
            }
            Self::InvalidRef { index, error } => {
                write!(
                    formatter,
                    "context ref at index {index} is invalid: {error}"
                )
            }
        }
    }
}

impl std::error::Error for ContextRefListErrorV1 {}

/// A validated Aquarium session correlation ref (`aq:<tool>:<kind>:<native-id>`).
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct ContextRefV1(String);

impl ContextRefV1 {
    /// Parses and validates a single correlation ref against the ADR-0046 grammar and byte bounds.
    pub fn parse(value: &str) -> Result<Self, ContextRefErrorV1> {
        validate_context_ref(value)?;
        Ok(Self(value.to_owned()))
    }

    fn parse_owned(value: String) -> Result<Self, ContextRefErrorV1> {
        validate_context_ref(&value)?;
        Ok(Self(value))
    }

    /// Constructs the native Podway session correlation ref (`aq:podway:session:<uuid>`).
    pub fn for_session(session_id: &SessionId) -> Self {
        let value = format!(
            "{PODWAY_SESSION_CONTEXT_REF_PREFIX_V1}{}",
            session_id.as_str()
        );
        debug_assert!(validate_context_ref(&value).is_ok());
        Self(value)
    }

    /// Constructs the native Podway attempt correlation ref (`aq:podway:attempt:<uuid>`).
    pub fn for_attempt(attempt_id: &AttemptId) -> Self {
        let value = format!(
            "{PODWAY_ATTEMPT_CONTEXT_REF_PREFIX_V1}{}",
            attempt_id.as_str()
        );
        debug_assert!(validate_context_ref(&value).is_ok());
        Self(value)
    }

    /// Constructs the native Podway group-execution correlation ref
    /// (`aq:podway:group-execution:<uuid>`).
    pub fn for_group_execution(group_execution_id: &GroupExecutionIdV1) -> Self {
        let value = format!(
            "{PODWAY_GROUP_EXECUTION_CONTEXT_REF_PREFIX_V1}{}",
            group_execution_id.as_str()
        );
        debug_assert!(validate_context_ref(&value).is_ok());
        Self(value)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn tool(&self) -> &str {
        self.segments().0
    }

    pub fn kind(&self) -> &str {
        self.segments().1
    }

    pub fn native_id(&self) -> &str {
        self.segments().2
    }

    pub fn into_string(self) -> String {
        self.0
    }

    fn segments(&self) -> (&str, &str, &str) {
        let rest = self.0.strip_prefix("aq:").unwrap_or("");
        let mut parts = rest.split(':');
        let tool = parts.next().unwrap_or("");
        let kind = parts.next().unwrap_or("");
        let native_id = parts.next().unwrap_or("");
        (tool, kind, native_id)
    }
}

impl AsRef<str> for ContextRefV1 {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for ContextRefV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for ContextRefV1 {
    type Err = ContextRefErrorV1;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl TryFrom<&str> for ContextRefV1 {
    type Error = ContextRefErrorV1;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl TryFrom<String> for ContextRefV1 {
    type Error = ContextRefErrorV1;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse_owned(value)
    }
}

impl From<ContextRefV1> for String {
    fn from(value: ContextRefV1) -> Self {
        value.into_string()
    }
}

/// A bounded, deduplicated, ordered list of at most [`MAX_CONTEXT_REFS_V1`] unique
/// [`ContextRefV1`] values.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ContextRefListV1(Vec<ContextRefV1>);

impl ContextRefListV1 {
    /// Returns an empty correlation ref list.
    pub const fn empty() -> Self {
        Self(Vec::new())
    }

    /// Validates explicit `--context-ref` values fail-closed.
    ///
    /// Rejects more than [`MAX_CONTEXT_REFS_V1`] explicit entries counted BEFORE deduplication,
    /// rejects any malformed or oversize entry, and deduplicates keeping first occurrence in argv
    /// order.
    pub fn from_explicit<I, S>(refs: I) -> Result<Self, ContextRefListErrorV1>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut kept = Vec::new();
        let mut raw_count: usize = 0;
        let mut first_invalid: Option<(usize, ContextRefErrorV1)> = None;

        for (index, raw) in refs.into_iter().enumerate() {
            raw_count = raw_count.saturating_add(1);
            if raw_count > MAX_CONTEXT_REFS_V1 {
                return Err(ContextRefListErrorV1::TooManyExplicitRefs {
                    maximum: MAX_CONTEXT_REFS_V1,
                });
            }
            match ContextRefV1::parse(raw.as_ref()) {
                Ok(parsed) => {
                    if first_invalid.is_none() && !kept.contains(&parsed) {
                        kept.push(parsed);
                    }
                }
                Err(error) => {
                    if first_invalid.is_none() {
                        first_invalid = Some((index, error));
                    }
                }
            }
        }

        if let Some((index, error)) = first_invalid {
            return Err(ContextRefListErrorV1::InvalidRef { index, error });
        }

        Ok(Self(kept))
    }

    /// Merges ambient refs after `self` (explicit refs first in argv order, then ambient refs in
    /// given order), deduplicating keeping first occurrence.
    ///
    /// Duplicates of already-kept explicit or ambient entries are deduplicated silently and never
    /// counted as overflow drops. Only unique ambient entries that cannot fit past slot
    /// [`MAX_CONTEXT_REFS_V1`] increment [`MergedContextRefsV1::dropped_overflow`].
    pub fn merge_ambient(&self, ambient: &[ContextRefV1]) -> MergedContextRefsV1 {
        let mut kept = self.0.clone();
        let mut seen: HashSet<&ContextRefV1> = HashSet::with_capacity(self.0.len() + ambient.len());
        for entry in &self.0 {
            seen.insert(entry);
        }

        let mut dropped_overflow: usize = 0;
        for entry in ambient {
            if !seen.insert(entry) {
                continue;
            }
            if kept.len() < MAX_CONTEXT_REFS_V1 {
                kept.push(entry.clone());
            } else {
                dropped_overflow += 1;
            }
        }

        MergedContextRefsV1 {
            refs: Self(kept),
            dropped_overflow,
        }
    }

    pub fn as_slice(&self) -> &[ContextRefV1] {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, ContextRefV1> {
        self.0.iter()
    }

    pub fn into_vec(self) -> Vec<ContextRefV1> {
        self.0
    }
}

impl AsRef<[ContextRefV1]> for ContextRefListV1 {
    fn as_ref(&self) -> &[ContextRefV1] {
        self.as_slice()
    }
}

impl IntoIterator for ContextRefListV1 {
    type Item = ContextRefV1;
    type IntoIter = std::vec::IntoIter<ContextRefV1>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a> IntoIterator for &'a ContextRefListV1 {
    type Item = &'a ContextRefV1;
    type IntoIter = std::slice::Iter<'a, ContextRefV1>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl TryFrom<Vec<ContextRefV1>> for ContextRefListV1 {
    type Error = ContextRefListErrorV1;

    fn try_from(values: Vec<ContextRefV1>) -> Result<Self, Self::Error> {
        if values.len() > MAX_CONTEXT_REFS_V1 {
            return Err(ContextRefListErrorV1::TooManyRefs {
                maximum: MAX_CONTEXT_REFS_V1,
            });
        }
        let mut unique = Vec::with_capacity(values.len());
        for (index, value) in values.into_iter().enumerate() {
            if unique.contains(&value) {
                return Err(ContextRefListErrorV1::DuplicateRef { index });
            }
            unique.push(value);
        }
        Ok(Self(unique))
    }
}

impl From<ContextRefListV1> for Vec<ContextRefV1> {
    fn from(value: ContextRefListV1) -> Self {
        value.into_vec()
    }
}

/// Result of merging explicit and ambient correlation refs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergedContextRefsV1 {
    refs: ContextRefListV1,
    dropped_overflow: usize,
}

impl MergedContextRefsV1 {
    pub fn refs(&self) -> &ContextRefListV1 {
        &self.refs
    }

    pub fn into_refs(self) -> ContextRefListV1 {
        self.refs
    }

    pub const fn dropped_overflow(&self) -> usize {
        self.dropped_overflow
    }
}

fn validate_context_ref(value: &str) -> Result<(), ContextRefErrorV1> {
    if value.is_empty() {
        return Err(ContextRefErrorV1::Empty);
    }
    if value.len() > MAX_CONTEXT_REF_BYTES_V1 {
        return Err(ContextRefErrorV1::TooLong {
            maximum: MAX_CONTEXT_REF_BYTES_V1,
            actual: value.len(),
        });
    }
    let Some(rest) = value.strip_prefix("aq:") else {
        return Err(ContextRefErrorV1::InvalidPrefix);
    };
    let mut parts = rest.split(':');
    let (Some(tool), Some(kind), Some(native_id), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(ContextRefErrorV1::InvalidStructure);
    };
    if !is_valid_tool(tool) {
        return Err(ContextRefErrorV1::InvalidTool);
    }
    if !is_valid_kind(kind) {
        return Err(ContextRefErrorV1::InvalidKind);
    }
    if !is_valid_native_id(native_id) {
        return Err(ContextRefErrorV1::InvalidNativeId);
    }
    debug_assert!(value.len() >= MIN_CONTEXT_REF_BYTES_V1);
    Ok(())
}

fn is_valid_tool(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    (1..=MAX_CONTEXT_REF_TOOL_BYTES_V1).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

fn is_valid_kind(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    (1..=MAX_CONTEXT_REF_KIND_BYTES_V1).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

fn is_valid_native_id(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    (1..=MAX_CONTEXT_REF_NATIVE_ID_BYTES_V1).contains(&bytes.len())
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_UUID: &str = "123e4567-e89b-12d3-a456-426614174000";

    #[test]
    fn context_ref_constants_match_adr_0046_bounds() {
        assert_eq!(MAX_CONTEXT_REFS_V1, 16);
        assert_eq!(MAX_CONTEXT_REF_BYTES_V1, 256);
        assert_eq!(MIN_CONTEXT_REF_BYTES_V1, 8);
        assert_eq!(MAX_CONTEXT_REF_TOOL_BYTES_V1, 32);
        assert_eq!(MAX_CONTEXT_REF_KIND_BYTES_V1, 32);
        assert_eq!(MAX_CONTEXT_REF_NATIVE_ID_BYTES_V1, 187);
        assert_eq!(
            "aq:".len()
                + MAX_CONTEXT_REF_TOOL_BYTES_V1
                + 1
                + MAX_CONTEXT_REF_KIND_BYTES_V1
                + 1
                + MAX_CONTEXT_REF_NATIVE_ID_BYTES_V1,
            MAX_CONTEXT_REF_BYTES_V1
        );
    }

    #[test]
    fn native_podway_constructors_produce_exact_canonical_refs() {
        let session = SessionId::new(SAMPLE_UUID).unwrap();
        let attempt = AttemptId::new(SAMPLE_UUID).unwrap();
        let group = GroupExecutionIdV1::new(SAMPLE_UUID).unwrap();

        let session_ref = ContextRefV1::for_session(&session);
        assert_eq!(
            session_ref.as_str(),
            format!("aq:podway:session:{SAMPLE_UUID}")
        );
        assert_eq!(session_ref.tool(), "podway");
        assert_eq!(session_ref.kind(), "session");
        assert_eq!(session_ref.native_id(), SAMPLE_UUID);

        let attempt_ref = ContextRefV1::for_attempt(&attempt);
        assert_eq!(
            attempt_ref.as_str(),
            format!("aq:podway:attempt:{SAMPLE_UUID}")
        );
        assert_eq!(attempt_ref.tool(), "podway");
        assert_eq!(attempt_ref.kind(), "attempt");
        assert_eq!(attempt_ref.native_id(), SAMPLE_UUID);

        let group_ref = ContextRefV1::for_group_execution(&group);
        assert_eq!(
            group_ref.as_str(),
            format!("aq:podway:group-execution:{SAMPLE_UUID}")
        );
        assert_eq!(group_ref.tool(), "podway");
        assert_eq!(group_ref.kind(), "group-execution");
        assert_eq!(group_ref.native_id(), SAMPLE_UUID);
    }

    #[test]
    fn context_ref_grammar_and_segment_bounds_are_exact() {
        let min_ref = ContextRefV1::parse("aq:a:b:0").unwrap();
        assert_eq!(min_ref.as_str().len(), MIN_CONTEXT_REF_BYTES_V1);
        assert_eq!(min_ref.tool(), "a");
        assert_eq!(min_ref.kind(), "b");
        assert_eq!(min_ref.native_id(), "0");

        let max_tool = format!("a{}", "9".repeat(MAX_CONTEXT_REF_TOOL_BYTES_V1 - 1));
        let max_kind = format!("b{}", "-".repeat(MAX_CONTEXT_REF_KIND_BYTES_V1 - 1));
        let max_id = format!("Z{}", "._-a0".repeat(37) + "x");
        assert_eq!(max_id.len(), MAX_CONTEXT_REF_NATIVE_ID_BYTES_V1);
        let max_ref_str = format!("aq:{max_tool}:{max_kind}:{max_id}");
        assert_eq!(max_ref_str.len(), MAX_CONTEXT_REF_BYTES_V1);

        let max_ref = ContextRefV1::parse(&max_ref_str).unwrap();
        assert_eq!(max_ref.tool(), max_tool);
        assert_eq!(max_ref.kind(), max_kind);
        assert_eq!(max_ref.native_id(), max_id);

        let too_long_total = format!("{max_ref_str}a");
        assert_eq!(too_long_total.len(), MAX_CONTEXT_REF_BYTES_V1 + 1);
        assert_eq!(
            ContextRefV1::parse(&too_long_total),
            Err(ContextRefErrorV1::TooLong {
                maximum: MAX_CONTEXT_REF_BYTES_V1,
                actual: MAX_CONTEXT_REF_BYTES_V1 + 1,
            })
        );

        let tool_33 = format!("aq:{}:b:c", "a".repeat(MAX_CONTEXT_REF_TOOL_BYTES_V1 + 1));
        assert_eq!(
            ContextRefV1::parse(&tool_33),
            Err(ContextRefErrorV1::InvalidTool)
        );
        let kind_33 = format!("aq:a:{}:c", "b".repeat(MAX_CONTEXT_REF_KIND_BYTES_V1 + 1));
        assert_eq!(
            ContextRefV1::parse(&kind_33),
            Err(ContextRefErrorV1::InvalidKind)
        );
        let id_188 = format!(
            "aq:a:b:{}",
            "c".repeat(MAX_CONTEXT_REF_NATIVE_ID_BYTES_V1 + 1)
        );
        assert_eq!(
            ContextRefV1::parse(&id_188),
            Err(ContextRefErrorV1::InvalidNativeId)
        );
    }
}
