use std::collections::BTreeSet;

use podway_core::{
    AttemptId, ContextRefErrorV1, ContextRefListErrorV1, ContextRefListV1, ContextRefV1,
    MAX_CONTEXT_REF_BYTES_V1, MAX_CONTEXT_REF_KIND_BYTES_V1, MAX_CONTEXT_REF_NATIVE_ID_BYTES_V1,
    MAX_CONTEXT_REF_TOOL_BYTES_V1, MAX_CONTEXT_REFS_V1, MIN_CONTEXT_REF_BYTES_V1,
    PODWAY_ATTEMPT_CONTEXT_REF_PREFIX_V1, PODWAY_GROUP_EXECUTION_CONTEXT_REF_PREFIX_V1,
    PODWAY_SESSION_CONTEXT_REF_PREFIX_V1, SessionId, execution_groups::GroupExecutionIdV1,
};

const CANARY: &str = "CANARY_SECRET_TOKEN_9f8e7d";

fn sample_ref(index: usize) -> String {
    format!("aq:tool{index}:kind-name:id.{index}_a-b")
}

#[test]
fn xrefs002_context_ref_grammar_bounds_and_accessors() {
    let min_ref = ContextRefV1::parse("aq:a:b:c").unwrap();
    assert_eq!(min_ref.as_str().len(), MIN_CONTEXT_REF_BYTES_V1);
    assert_eq!(min_ref.as_str(), "aq:a:b:c");
    assert_eq!(min_ref.tool(), "a");
    assert_eq!(min_ref.kind(), "b");
    assert_eq!(min_ref.native_id(), "c");
    assert_eq!(min_ref.to_string(), "aq:a:b:c");
    assert_eq!(min_ref.as_ref(), "aq:a:b:c");
    assert_eq!(min_ref.clone().into_string(), "aq:a:b:c");
    assert_eq!(
        "aq:a:b:c".parse::<ContextRefV1>().unwrap(),
        ContextRefV1::try_from("aq:a:b:c").unwrap()
    );

    let max_tool = format!("a{}", "0".repeat(MAX_CONTEXT_REF_TOOL_BYTES_V1 - 1));
    let max_kind = format!("k{}", "-".repeat(MAX_CONTEXT_REF_KIND_BYTES_V1 - 1));
    let max_id = format!("A{}", "._-9z".repeat(37) + "0");
    let max_raw = format!("aq:{max_tool}:{max_kind}:{max_id}");
    assert_eq!(max_raw.len(), MAX_CONTEXT_REF_BYTES_V1);
    let max_ref = ContextRefV1::parse(&max_raw).unwrap();
    assert_eq!(max_ref.tool(), max_tool);
    assert_eq!(max_ref.kind(), max_kind);
    assert_eq!(max_ref.native_id(), max_id);

    // 257-byte total length rejected as TooLong.
    let too_long = format!("{max_raw}x");
    assert_eq!(too_long.len(), MAX_CONTEXT_REF_BYTES_V1 + 1);
    assert_eq!(
        ContextRefV1::parse(&too_long),
        Err(ContextRefErrorV1::TooLong {
            maximum: MAX_CONTEXT_REF_BYTES_V1,
            actual: MAX_CONTEXT_REF_BYTES_V1 + 1,
        })
    );

    // Segment length +1 rejections while total length <= 256.
    assert_eq!(
        ContextRefV1::parse(&format!(
            "aq:{}:b:c",
            "a".repeat(MAX_CONTEXT_REF_TOOL_BYTES_V1 + 1)
        )),
        Err(ContextRefErrorV1::InvalidTool)
    );
    assert_eq!(
        ContextRefV1::parse(&format!(
            "aq:a:{}:c",
            "b".repeat(MAX_CONTEXT_REF_KIND_BYTES_V1 + 1)
        )),
        Err(ContextRefErrorV1::InvalidKind)
    );
    assert_eq!(
        ContextRefV1::parse(&format!(
            "aq:a:b:{}",
            "c".repeat(MAX_CONTEXT_REF_NATIVE_ID_BYTES_V1 + 1)
        )),
        Err(ContextRefErrorV1::InvalidNativeId)
    );

    // Character set and structure rejections.
    let invalid_cases = [
        ("", ContextRefErrorV1::Empty),
        ("AQ:a:b:c", ContextRefErrorV1::InvalidPrefix),
        ("other:a:b:c", ContextRefErrorV1::InvalidPrefix),
        ("aq", ContextRefErrorV1::InvalidPrefix),
        ("aq:", ContextRefErrorV1::InvalidStructure),
        ("aq:a:b", ContextRefErrorV1::InvalidStructure),
        ("aq:a:b:c:d", ContextRefErrorV1::InvalidStructure),
        ("aq::b:c", ContextRefErrorV1::InvalidTool),
        ("aq:0a:b:c", ContextRefErrorV1::InvalidTool),
        ("aq:Tool:b:c", ContextRefErrorV1::InvalidTool),
        ("aq:a-b:c:d", ContextRefErrorV1::InvalidTool),
        ("aq:a_b:c:d", ContextRefErrorV1::InvalidTool),
        ("aq:aé:b:c", ContextRefErrorV1::InvalidTool),
        ("aq:a::c", ContextRefErrorV1::InvalidKind),
        ("aq:a:0b:c", ContextRefErrorV1::InvalidKind),
        ("aq:a:-b:c", ContextRefErrorV1::InvalidKind),
        ("aq:a:Kind:c", ContextRefErrorV1::InvalidKind),
        ("aq:a:b_c:d", ContextRefErrorV1::InvalidKind),
        ("aq:a:b.c:d", ContextRefErrorV1::InvalidKind),
        ("aq:a:bé:c", ContextRefErrorV1::InvalidKind),
        ("aq:a:b:", ContextRefErrorV1::InvalidNativeId),
        ("aq:a:b:.leading", ContextRefErrorV1::InvalidNativeId),
        ("aq:a:b:_leading", ContextRefErrorV1::InvalidNativeId),
        ("aq:a:b:-leading", ContextRefErrorV1::InvalidNativeId),
        ("aq:a:b:bad/slash", ContextRefErrorV1::InvalidNativeId),
        ("aq:a:b:bad space", ContextRefErrorV1::InvalidNativeId),
        ("aq:a:b:bad\nline", ContextRefErrorV1::InvalidNativeId),
        ("aq:a:b:bad\0nul", ContextRefErrorV1::InvalidNativeId),
        ("aq:a:b:nonasciié", ContextRefErrorV1::InvalidNativeId),
    ];
    for (raw, expected) in invalid_cases {
        assert_eq!(
            ContextRefV1::parse(raw),
            Err(expected),
            "unexpected outcome for {raw:?}"
        );
    }

    // Valid native-id leading alphanumeric variants and ordering/hashing.
    let set: BTreeSet<ContextRefV1> = ["aq:a:b:9._-", "aq:a:b:A._-", "aq:a:b:z._-"]
        .into_iter()
        .map(|raw| ContextRefV1::parse(raw).unwrap())
        .collect();
    assert_eq!(set.len(), 3);
}

#[test]
fn xrefs002_native_podway_constructors_use_declared_prefixes() {
    let uuid = "123e4567-e89b-12d3-a456-426614174000";
    let session = SessionId::new(uuid).unwrap();
    let attempt = AttemptId::new(uuid).unwrap();
    let group = GroupExecutionIdV1::new(uuid).unwrap();

    assert_eq!(
        ContextRefV1::for_session(&session).as_str(),
        format!("{PODWAY_SESSION_CONTEXT_REF_PREFIX_V1}{uuid}")
    );
    assert_eq!(
        ContextRefV1::for_attempt(&attempt).as_str(),
        format!("{PODWAY_ATTEMPT_CONTEXT_REF_PREFIX_V1}{uuid}")
    );
    assert_eq!(
        ContextRefV1::for_group_execution(&group).as_str(),
        format!("{PODWAY_GROUP_EXECUTION_CONTEXT_REF_PREFIX_V1}{uuid}")
    );
}

#[test]
fn xrefs002_try_from_and_serialization_enforce_bounds_and_uniqueness() {
    let valid = ContextRefV1::parse("aq:aquarium:task:XREFS-002").unwrap();
    let encoded = serde_json::to_string(&valid).unwrap();
    assert_eq!(encoded, r#""aq:aquarium:task:XREFS-002""#);

    let sixteen: Vec<ContextRefV1> = (0..MAX_CONTEXT_REFS_V1)
        .map(|index| ContextRefV1::parse(&sample_ref(index)).unwrap())
        .collect();
    let valid_list = ContextRefListV1::try_from(sixteen.clone()).unwrap();
    assert_eq!(valid_list.len(), MAX_CONTEXT_REFS_V1);
    let encoded_list = serde_json::to_string(&valid_list).unwrap();
    let expected_json =
        serde_json::to_string(&(0..MAX_CONTEXT_REFS_V1).map(sample_ref).collect::<Vec<_>>())
            .unwrap();
    assert_eq!(encoded_list, expected_json);

    // 17 elements rejected by TryFrom<Vec<ContextRefV1>>.
    let mut seventeen = sixteen;
    seventeen.push(ContextRefV1::parse(&sample_ref(MAX_CONTEXT_REFS_V1)).unwrap());
    let over_err = ContextRefListV1::try_from(seventeen).unwrap_err();
    assert_eq!(
        over_err,
        ContextRefListErrorV1::TooManyRefs {
            maximum: MAX_CONTEXT_REFS_V1,
        }
    );
    assert!(!over_err.to_string().contains("aq:"));

    // Duplicate elements rejected by TryFrom<Vec<ContextRefV1>> without echoing ref text.
    let dup = ContextRefV1::parse(&format!("aq:aquarium:epic:{CANARY}")).unwrap();
    let dup_err = ContextRefListV1::try_from(vec![dup.clone(), dup]).unwrap_err();
    assert_eq!(dup_err, ContextRefListErrorV1::DuplicateRef { index: 1 });
    assert!(
        !dup_err.to_string().contains(CANARY),
        "TryFrom DuplicateRef leaked canary: {dup_err}"
    );
}

#[test]
fn xrefs002_explicit_list_fails_closed_before_dedup_and_preserves_argv_order() {
    assert!(ContextRefListV1::empty().is_empty());
    assert_eq!(ContextRefListV1::empty().len(), 0);

    // 16 unique explicit refs pass.
    let sixteen =
        ContextRefListV1::from_explicit((0..MAX_CONTEXT_REFS_V1).map(sample_ref)).unwrap();
    assert_eq!(sixteen.len(), MAX_CONTEXT_REFS_V1);

    // 16 explicit refs with duplicates pass and keep first occurrence in argv order.
    let mut with_dups: Vec<String> = vec![
        "aq:aquarium:epic:XREFS".to_owned(),
        "aq:aquarium:task:XREFS-002".to_owned(),
        "aq:aquarium:epic:XREFS".to_owned(),
        "aq:git:commit:abc1234".to_owned(),
        "aq:aquarium:task:XREFS-002".to_owned(),
    ];
    while with_dups.len() < MAX_CONTEXT_REFS_V1 {
        with_dups.push("aq:aquarium:epic:XREFS".to_owned());
    }
    let deduped = ContextRefListV1::from_explicit(with_dups).unwrap();
    assert_eq!(
        deduped
            .as_slice()
            .iter()
            .map(ContextRefV1::as_str)
            .collect::<Vec<_>>(),
        vec![
            "aq:aquarium:epic:XREFS",
            "aq:aquarium:task:XREFS-002",
            "aq:git:commit:abc1234",
        ]
    );

    // 17 explicit refs fail closed EVEN WHEN all 17 are identical duplicates.
    let seventeen_dups = vec!["aq:aquarium:epic:XREFS"; MAX_CONTEXT_REFS_V1 + 1];
    assert_eq!(
        ContextRefListV1::from_explicit(seventeen_dups),
        Err(ContextRefListErrorV1::TooManyExplicitRefs {
            maximum: MAX_CONTEXT_REFS_V1,
        })
    );

    // 17 explicit unique refs fail closed.
    assert_eq!(
        ContextRefListV1::from_explicit((0..=MAX_CONTEXT_REFS_V1).map(sample_ref)),
        Err(ContextRefListErrorV1::TooManyExplicitRefs {
            maximum: MAX_CONTEXT_REFS_V1,
        })
    );

    // Malformed explicit ref fails closed with exact index and never echoes raw input.
    let err = ContextRefListV1::from_explicit([
        "aq:aquarium:epic:XREFS",
        &format!("aq:tool:kind:{CANARY}/bad"),
    ])
    .unwrap_err();
    assert_eq!(
        err,
        ContextRefListErrorV1::InvalidRef {
            index: 1,
            error: ContextRefErrorV1::InvalidNativeId,
        }
    );
    assert!(
        !err.to_string().contains(CANARY),
        "ContextRefListErrorV1 leaked canary: {err}"
    );
}

#[test]
fn xrefs002_merge_ambient_preserves_order_silent_dedup_and_unique_overflow_count() {
    let explicit = ContextRefListV1::from_explicit(["aq:a:k:e1", "aq:a:k:e2"]).unwrap();
    let ambient: Vec<ContextRefV1> = [
        "aq:a:k:e2",
        "aq:a:k:a1",
        "aq:a:k:e1",
        "aq:a:k:a2",
        "aq:a:k:a1",
    ]
    .into_iter()
    .map(|raw| ContextRefV1::parse(raw).unwrap())
    .collect();

    let merged = explicit.merge_ambient(&ambient);
    assert_eq!(merged.dropped_overflow(), 0);
    assert_eq!(
        merged
            .refs()
            .as_slice()
            .iter()
            .map(ContextRefV1::as_str)
            .collect::<Vec<_>>(),
        vec!["aq:a:k:e1", "aq:a:k:e2", "aq:a:k:a1", "aq:a:k:a2"]
    );

    // Full 16 explicit refs + ambient containing only duplicates of explicit -> 0 overflow drops.
    let full_explicit =
        ContextRefListV1::from_explicit((0..MAX_CONTEXT_REFS_V1).map(sample_ref)).unwrap();
    let duplicate_ambient = vec![
        full_explicit.as_slice()[0].clone(),
        full_explicit.as_slice()[15].clone(),
    ];
    let merged_dups = full_explicit.merge_ambient(&duplicate_ambient);
    assert_eq!(merged_dups.dropped_overflow(), 0);
    assert_eq!(merged_dups.refs(), &full_explicit);

    // 15 explicit refs + ambient [e0, a0, a0, a1, a1, a2] -> a0 kept in slot 16, duplicates of e0/a0
    // silently deduplicated, unique overflow entries a1 and a2 counted once each (2 total).
    let fifteen_explicit = ContextRefListV1::from_explicit((0..15).map(sample_ref)).unwrap();
    let overflow_ambient: Vec<ContextRefV1> = [
        sample_ref(0),
        "aq:amb:k:a0".to_owned(),
        "aq:amb:k:a0".to_owned(),
        "aq:amb:k:a1".to_owned(),
        "aq:amb:k:a1".to_owned(),
        "aq:amb:k:a2".to_owned(),
    ]
    .into_iter()
    .map(|raw| ContextRefV1::parse(&raw).unwrap())
    .collect();
    let merged_overflow = fifteen_explicit.merge_ambient(&overflow_ambient);
    assert_eq!(merged_overflow.refs().len(), MAX_CONTEXT_REFS_V1);
    assert_eq!(
        merged_overflow.refs().as_slice()[15].as_str(),
        "aq:amb:k:a0"
    );
    assert_eq!(merged_overflow.dropped_overflow(), 2);
}

#[test]
fn xrefs002_error_display_never_echoes_raw_ref_input() {
    let inputs = [
        format!("bad-prefix-{CANARY}"),
        format!("aq:bad-structure-{CANARY}"),
        format!("aq:BadTool{CANARY}:kind:id"),
        format!("aq:tool:BadKind{CANARY}:id"),
        format!("aq:tool:kind:bad/{CANARY}"),
        format!(
            "aq:tool:kind:{CANARY}{}",
            "a".repeat(MAX_CONTEXT_REF_BYTES_V1)
        ),
    ];
    for raw in inputs {
        let error = ContextRefV1::parse(&raw).unwrap_err();
        let display = error.to_string();
        assert!(
            !display.contains(CANARY),
            "ContextRefErrorV1 Display leaked canary: {display}"
        );
        assert!(display.is_ascii());
        assert!(!display.contains('\n'));
    }
}
