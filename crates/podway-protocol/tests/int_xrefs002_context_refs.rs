use podway_core::{
    ContextRefErrorV1, ContextRefListErrorV1, ContextRefListV1, ContextRefV1, MAX_CONTEXT_REFS_V1,
};
use podway_protocol::{
    AmbientContextDecodeV1, AmbientContextDiagnosticV1, AmbientContextIgnoreReasonV1,
    MAX_AQUARIUM_CONTEXT_BYTES_V1, MAX_JSON_DEPTH_V1, decode_ambient_aquarium_context_v1,
    resolve_start_context_refs_v1,
};

const CANARY_REF: &str = "CANARY_SECRET_REF_9f8e7d";
const CANARY_AMBIENT: &str = "CANARY_AMBIENT_PAYLOAD_7a6b5c";

fn sample_ref(prefix: &str, index: usize) -> String {
    format!("aq:{prefix}:kind-name:id.{index}")
}

fn assert_clean_fixed_stderr_line(diagnostic: AmbientContextDiagnosticV1, forbidden: &[&str]) {
    let line = diagnostic.fixed_stderr_line();
    assert!(!line.is_empty(), "diagnostic line must not be empty");
    assert!(line.is_ascii(), "diagnostic line must be ASCII: {line:?}");
    assert!(
        !line.contains('\n') && !line.contains('\r'),
        "diagnostic line must be a single line: {line:?}"
    );
    assert!(
        line.len() <= 160,
        "diagnostic line must remain tightly bounded: {line:?}"
    );
    for token in forbidden {
        assert!(
            !line.contains(token),
            "diagnostic line leaked forbidden token {token:?}: {line:?}"
        );
    }
}

#[test]
fn xrefs002_ambient_raw_byte_bounds_and_multibyte_utf8() {
    // Exact 4096-byte ASCII JSON passes.
    let prefix = r#"{"v":1,"refs":["aq:aquarium:epic:XREFS"]"#;
    let suffix = "}";
    let pad_len = MAX_AQUARIUM_CONTEXT_BYTES_V1 - prefix.len() - suffix.len();
    let exact_ascii = format!("{prefix}{}{suffix}", " ".repeat(pad_len));
    assert_eq!(exact_ascii.len(), MAX_AQUARIUM_CONTEXT_BYTES_V1);
    assert_eq!(
        decode_ambient_aquarium_context_v1(exact_ascii.as_bytes()),
        AmbientContextDecodeV1::Parsed {
            refs: vec![ContextRefV1::parse("aq:aquarium:epic:XREFS").unwrap()],
            dropped_non_string: 0,
            dropped_invalid: 0,
        }
    );

    // 4097-byte ASCII JSON fails open as ExceedsMaxBytes.
    let over_ascii = format!("{prefix}{}{suffix}", " ".repeat(pad_len + 1));
    assert_eq!(over_ascii.len(), MAX_AQUARIUM_CONTEXT_BYTES_V1 + 1);
    assert_eq!(
        decode_ambient_aquarium_context_v1(over_ascii.as_bytes()),
        AmbientContextDecodeV1::Ignored {
            reason: AmbientContextIgnoreReasonV1::ExceedsMaxBytes,
        }
    );

    // 4097 raw bytes of invalid UTF-8 triggers ExceedsMaxBytes (size checked BEFORE UTF-8).
    let invalid_utf8_over = vec![0xffu8; MAX_AQUARIUM_CONTEXT_BYTES_V1 + 1];
    assert_eq!(
        decode_ambient_aquarium_context_v1(&invalid_utf8_over),
        AmbientContextDecodeV1::Ignored {
            reason: AmbientContextIgnoreReasonV1::ExceedsMaxBytes,
        }
    );

    // Multi-byte UTF-8 unknown key: fewer than 4096 Unicode scalars, but 4097 raw bytes -> ExceedsMaxBytes.
    let utf8_prefix = r#"{"v":1,"refs":[],"note":""#;
    let utf8_suffix = r#""}"#;
    let remaining_4096 = MAX_AQUARIUM_CONTEXT_BYTES_V1 - utf8_prefix.len() - utf8_suffix.len();
    // Each 'é' is 2 UTF-8 bytes.
    let pairs = remaining_4096 / 2;
    let exact_utf8 = format!(
        "{utf8_prefix}{}{}{utf8_suffix}",
        "é".repeat(pairs),
        "a".repeat(remaining_4096 % 2)
    );
    assert_eq!(exact_utf8.len(), MAX_AQUARIUM_CONTEXT_BYTES_V1);
    assert!(exact_utf8.chars().count() < MAX_AQUARIUM_CONTEXT_BYTES_V1);
    assert_eq!(
        decode_ambient_aquarium_context_v1(exact_utf8.as_bytes()),
        AmbientContextDecodeV1::Parsed {
            refs: Vec::new(),
            dropped_non_string: 0,
            dropped_invalid: 0,
        }
    );

    let over_utf8 = format!("{utf8_prefix}{}é{utf8_suffix}", "é".repeat(pairs));
    assert!(over_utf8.len() > MAX_AQUARIUM_CONTEXT_BYTES_V1);
    assert!(over_utf8.chars().count() < MAX_AQUARIUM_CONTEXT_BYTES_V1);
    assert_eq!(
        decode_ambient_aquarium_context_v1(over_utf8.as_bytes()),
        AmbientContextDecodeV1::Ignored {
            reason: AmbientContextIgnoreReasonV1::ExceedsMaxBytes,
        }
    );
}

#[test]
fn xrefs002_ambient_whole_value_ignore_triggers_and_json_depth() {
    // Invalid UTF-8 within 4096 bytes.
    assert_eq!(
        decode_ambient_aquarium_context_v1(b"{\"v\":1,\"refs\":[],\"bad\":\"\xff\"}"),
        AmbientContextDecodeV1::Ignored {
            reason: AmbientContextIgnoreReasonV1::InvalidUtf8,
        }
    );

    // Invalid JSON forms.
    for invalid_json in [
        b"".as_slice(),
        b"   ",
        b"{",
        b"{\"v\":1,\"refs\":[]} trailing",
    ] {
        assert_eq!(
            decode_ambient_aquarium_context_v1(invalid_json),
            AmbientContextDecodeV1::Ignored {
                reason: AmbientContextIgnoreReasonV1::InvalidJson,
            }
        );
    }

    // JSON depth boundary: depth 64 passes, depth 65 and depth 500 fail cleanly without stack overflow.
    // Root object is depth 0, `"deep"` value starts at depth 1.
    // Nesting 63 arrays around empty array puts innermost `[]` at depth 64 (valid).
    let depth_64 = format!(
        "{{\"v\":1,\"refs\":[],\"deep\":{}{}}}",
        "[".repeat(MAX_JSON_DEPTH_V1),
        "]".repeat(MAX_JSON_DEPTH_V1)
    );
    assert!(depth_64.len() <= MAX_AQUARIUM_CONTEXT_BYTES_V1);
    assert_eq!(
        decode_ambient_aquarium_context_v1(depth_64.as_bytes()),
        AmbientContextDecodeV1::Parsed {
            refs: Vec::new(),
            dropped_non_string: 0,
            dropped_invalid: 0,
        }
    );

    // Adding a leaf inside 64 arrays places the leaf at depth 65 (> MAX_JSON_DEPTH_V1).
    let depth_65 = format!(
        "{{\"v\":1,\"refs\":[],\"deep\":{}1{}}}",
        "[".repeat(MAX_JSON_DEPTH_V1),
        "]".repeat(MAX_JSON_DEPTH_V1)
    );
    assert!(depth_65.len() <= MAX_AQUARIUM_CONTEXT_BYTES_V1);
    assert_eq!(
        decode_ambient_aquarium_context_v1(depth_65.as_bytes()),
        AmbientContextDecodeV1::Ignored {
            reason: AmbientContextIgnoreReasonV1::InvalidJson,
        }
    );

    // Deeply nested 500-level array (1000 bytes <= 4096) fails cleanly as InvalidJson without stack overflow.
    let depth_500 = format!("{}{}", "[".repeat(500), "]".repeat(500));
    assert!(depth_500.len() <= MAX_AQUARIUM_CONTEXT_BYTES_V1);
    assert_eq!(
        decode_ambient_aquarium_context_v1(depth_500.as_bytes()),
        AmbientContextDecodeV1::Ignored {
            reason: AmbientContextIgnoreReasonV1::InvalidJson,
        }
    );

    // Non-object top-level JSON values.
    for non_object in [b"[]".as_slice(), b"\"str\"", b"1", b"true", b"null"] {
        assert_eq!(
            decode_ambient_aquarium_context_v1(non_object),
            AmbientContextDecodeV1::Ignored {
                reason: AmbientContextIgnoreReasonV1::NotObject,
            }
        );
    }

    // Unsupported or non-exact-integer `v`.
    for bad_version in [
        r#"{"refs":[]}"#,
        r#"{"v":null,"refs":[]}"#,
        r#"{"v":0,"refs":[]}"#,
        r#"{"v":2,"refs":[]}"#,
        r#"{"v":-1,"refs":[]}"#,
        r#"{"v":1.0,"refs":[]}"#,
        r#"{"v":1e0,"refs":[]}"#,
        r#"{"v":"1","refs":[]}"#,
        r#"{"v":true,"refs":[]}"#,
    ] {
        assert_eq!(
            decode_ambient_aquarium_context_v1(bad_version.as_bytes()),
            AmbientContextDecodeV1::Ignored {
                reason: AmbientContextIgnoreReasonV1::UnsupportedVersion,
            },
            "expected UnsupportedVersion for {bad_version}"
        );
    }

    // Missing, null, or non-array `refs`.
    for bad_refs in [
        r#"{"v":1}"#,
        r#"{"v":1,"refs":null}"#,
        r#"{"v":1,"refs":"aq:a:b:c"}"#,
        r#"{"v":1,"refs":{}}"#,
        r#"{"v":1,"refs":1}"#,
        r#"{"v":1,"refs":true}"#,
    ] {
        assert_eq!(
            decode_ambient_aquarium_context_v1(bad_refs.as_bytes()),
            AmbientContextDecodeV1::Ignored {
                reason: AmbientContextIgnoreReasonV1::MissingOrInvalidRefs,
            },
            "expected MissingOrInvalidRefs for {bad_refs}"
        );
    }
}

#[test]
fn xrefs002_resolve_start_explicit_first_unknown_keys_and_silent_dedup() {
    // Callers validate explicit refs fail-closed BEFORE reading or decoding ambient bytes.
    let seventeen_dups = vec!["aq:aquarium:epic:XREFS"; MAX_CONTEXT_REFS_V1 + 1];
    assert_eq!(
        ContextRefListV1::from_explicit(seventeen_dups),
        Err(ContextRefListErrorV1::TooManyExplicitRefs {
            maximum: MAX_CONTEXT_REFS_V1,
        })
    );
    assert_eq!(
        ContextRefListV1::from_explicit(["aq:bad:ref"]),
        Err(ContextRefListErrorV1::InvalidRef {
            index: 0,
            error: ContextRefErrorV1::InvalidStructure,
        })
    );

    // Absent ambient produces no diagnostic.
    let no_ambient = resolve_start_context_refs_v1(
        ContextRefListV1::from_explicit(["aq:a:k:e1"]).unwrap(),
        None,
    );
    assert_eq!(no_ambient.diagnostic(), None);
    assert_eq!(no_ambient.refs().len(), 1);

    // Unknown top-level keys and duplicates of explicit/ambient refs produce NO diagnostic.
    let ambient = br#"{
        "v": 1,
        "refs": ["aq:a:k:e1", "aq:a:k:a1", "aq:a:k:a1", "aq:a:k:a2"],
        "unknown_top_level": {"nested": [1, 2, 3]},
        "launcher": "aquarium"
    }"#;
    let clean = resolve_start_context_refs_v1(
        ContextRefListV1::from_explicit(["aq:a:k:e1", "aq:a:k:e2"]).unwrap(),
        Some(ambient),
    );
    assert_eq!(clean.diagnostic(), None);
    assert_eq!(
        clean
            .refs()
            .as_slice()
            .iter()
            .map(ContextRefV1::as_str)
            .collect::<Vec<_>>(),
        vec!["aq:a:k:e1", "aq:a:k:e2", "aq:a:k:a1", "aq:a:k:a2"]
    );

    // 16 explicit + duplicate ambient -> 0 overflow drops and NO diagnostic.
    let sixteen_explicit =
        ContextRefListV1::from_explicit((0..MAX_CONTEXT_REFS_V1).map(|i| sample_ref("exp", i)))
            .unwrap();
    let dup_ambient = format!(
        r#"{{"v":1,"refs":["{}","{}"]}}"#,
        sample_ref("exp", 0),
        sample_ref("exp", 15)
    );
    let resolved_dups =
        resolve_start_context_refs_v1(sixteen_explicit, Some(dup_ambient.as_bytes()));
    assert_eq!(resolved_dups.diagnostic(), None);
    assert_eq!(resolved_dups.refs().len(), MAX_CONTEXT_REFS_V1);
}

#[test]
fn xrefs002_resolve_start_mixed_drops_overflow_and_canary_isolation() {
    // 15 explicit refs + ambient with non-strings, invalid strings, duplicates, 1 fitting ref, and 2 unique overflow refs.
    let fifteen_explicit =
        ContextRefListV1::from_explicit((0..15).map(|i| sample_ref("exp", i))).unwrap();
    let ambient_payload = format!(
        r#"{{
            "v": 1,
            "secret_key": "{CANARY_AMBIENT}",
            "refs": [
                null,
                123,
                {{"leak": "{CANARY_AMBIENT}"}},
                "aq:bad:{CANARY_REF}",
                "aq:tool:kind:bad/{CANARY_REF}",
                "{dup_exp}",
                "aq:amb:k:slot16",
                "aq:amb:k:slot16",
                "aq:amb:k:{CANARY_REF}",
                "aq:amb:k:{CANARY_REF}",
                "aq:amb:k:overflow2"
            ]
        }}"#,
        dup_exp = sample_ref("exp", 0),
    );

    let resolved =
        resolve_start_context_refs_v1(fifteen_explicit, Some(ambient_payload.as_bytes()));
    assert_eq!(resolved.refs().len(), MAX_CONTEXT_REFS_V1);
    assert_eq!(resolved.refs().as_slice()[15].as_str(), "aq:amb:k:slot16");
    let diagnostic = resolved.diagnostic().expect("expected drop diagnostic");
    assert_eq!(
        diagnostic,
        AmbientContextDiagnosticV1::DroppedEntries {
            dropped_non_string: 3,
            dropped_invalid: 2,
            dropped_overflow: 2,
        }
    );
    assert_clean_fixed_stderr_line(
        diagnostic,
        &[CANARY_REF, CANARY_AMBIENT, "slot16", "overflow2"],
    );
    assert_eq!(
        diagnostic.fixed_stderr_line(),
        "podway: dropped AQUARIUM_CONTEXT refs (non_string=3, invalid=2, overflow=2)"
    );

    // Every whole-value ignore reason with canary bytes never echoes payload or parser text.
    let oversize_canary = format!(
        "{{\"v\":1,\"refs\":[],\"secret\":\"{CANARY_AMBIENT}{}\"}}",
        "x".repeat(MAX_AQUARIUM_CONTEXT_BYTES_V1)
    );
    let mut invalid_utf8_canary = CANARY_AMBIENT.as_bytes().to_vec();
    invalid_utf8_canary.push(0xff);

    let ignore_cases: Vec<(Vec<u8>, AmbientContextIgnoreReasonV1, &str)> = vec![
        (
            oversize_canary.into_bytes(),
            AmbientContextIgnoreReasonV1::ExceedsMaxBytes,
            "exceeds_max_bytes",
        ),
        (
            invalid_utf8_canary,
            AmbientContextIgnoreReasonV1::InvalidUtf8,
            "invalid_utf8",
        ),
        (
            format!("{{ broken {CANARY_AMBIENT}").into_bytes(),
            AmbientContextIgnoreReasonV1::InvalidJson,
            "invalid_json",
        ),
        (
            format!(r#""{CANARY_AMBIENT}""#).into_bytes(),
            AmbientContextIgnoreReasonV1::NotObject,
            "not_object",
        ),
        (
            format!(r#"{{"v":"{CANARY_AMBIENT}","refs":[]}}"#).into_bytes(),
            AmbientContextIgnoreReasonV1::UnsupportedVersion,
            "unsupported_version",
        ),
        (
            format!(r#"{{"v":1,"refs":"{CANARY_AMBIENT}"}}"#).into_bytes(),
            AmbientContextIgnoreReasonV1::MissingOrInvalidRefs,
            "missing_or_invalid_refs",
        ),
    ];

    for (raw, expected_reason, expected_code) in ignore_cases {
        let resolved = resolve_start_context_refs_v1(
            ContextRefListV1::from_explicit(["aq:a:k:kept"]).unwrap(),
            Some(&raw),
        );
        assert_eq!(resolved.refs().as_slice()[0].as_str(), "aq:a:k:kept");
        let diagnostic = resolved.diagnostic().expect("expected ignore diagnostic");
        assert_eq!(
            diagnostic,
            AmbientContextDiagnosticV1::Ignored {
                reason: expected_reason,
            }
        );
        assert_eq!(
            diagnostic.fixed_stderr_line(),
            format!("podway: ignored AQUARIUM_CONTEXT (reason={expected_code})")
        );
        assert_clean_fixed_stderr_line(
            diagnostic,
            &[CANARY_REF, CANARY_AMBIENT, "broken", "expected", "line"],
        );
    }
}
