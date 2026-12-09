use std::path::PathBuf;

use podway_config::{
    CanonicalDigest, CanonicalJson, ConfigError, DEFAULT_DIRECTORY_WORKSPACE_CONFIG_YAML_V4,
    DEFAULT_WORKSPACE_CONFIG_YAML_V1, DolgoraeIntegrationV1, IntegrationSettingsV1, UiConfigV1,
    WORKSPACE_SCHEMA_V1, WORKSPACE_SCHEMA_V2, WORKSPACE_SCHEMA_V3, WORKSPACE_SCHEMA_V4,
    WorkspaceConfigParseLimitsV1, WorkspaceConfigV1, parse_directory_workspace_config_v4,
    parse_workspace_config_any_kind_v1, parse_workspace_config_for_kind_v1,
    parse_workspace_config_v1, parse_workspace_config_v1_with_limits,
    render_directory_workspace_config_yaml_v4,
};
use podway_core::WorkspaceKindV1;
use serde_json::Value;

fn load_workspace_v4_schema() -> jsonschema::Validator {
    let schema_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/schemas/workspace-v4.schema.json");
    let raw = std::fs::read_to_string(&schema_path).expect("workspace-v4 schema file");
    let schema: Value = serde_json::from_str(&raw).expect("workspace-v4 schema JSON");
    jsonschema::validator_for(&schema).expect("compiled workspace-v4 validator")
}

#[test]
fn dirws002_default_directory_v4_bytes_are_explicit_canonical_and_schema_valid() {
    assert_eq!(
        DEFAULT_DIRECTORY_WORKSPACE_CONFIG_YAML_V4,
        b"schema: podway.workspace/v4\nworkspace_kind: directory\nprocedure_paths:\n  - .podway/procedures\nui:\n  show_stage_in_prompt: false\n",
    );
    assert_eq!(
        DEFAULT_WORKSPACE_CONFIG_YAML_V1,
        b"schema: podway.workspace/v1\nprocedure_paths:\n  - .podway/procedures\nui:\n  show_stage_in_prompt: false\n",
    );

    let parsed =
        parse_directory_workspace_config_v4(DEFAULT_DIRECTORY_WORKSPACE_CONFIG_YAML_V4).unwrap();
    let defaults = WorkspaceConfigV1::default_directory_v4();
    assert_eq!(parsed, defaults);
    assert_eq!(parsed.schema, WORKSPACE_SCHEMA_V4);
    assert_eq!(parsed.workspace_kind, Some(WorkspaceKindV1::Directory));
    assert_eq!(parsed.resolved_workspace_kind(), WorkspaceKindV1::Directory);

    let rendered = render_directory_workspace_config_yaml_v4(&defaults).unwrap();
    assert_eq!(rendered, DEFAULT_DIRECTORY_WORKSPACE_CONFIG_YAML_V4);

    let canonical = parsed.canonical_json_v1().unwrap();
    assert_eq!(
        canonical.as_str(),
        concat!(
            r#"{"procedure_paths":[".podway/procedures"],"#,
            r#""schema":"podway.workspace/v4","#,
            r#""ui":{"show_stage_in_prompt":false},"#,
            r#""workspace_kind":"directory"}"#,
        ),
    );
    let canonical_value: Value = serde_json::from_str(canonical.as_str()).unwrap();
    assert!(canonical_value.get("default_preset").is_none());
    let validator = load_workspace_v4_schema();
    assert!(validator.is_valid(&canonical_value));
    assert_eq!(
        parsed.canonical_digest_v1().unwrap(),
        defaults.canonical_digest_v1().unwrap()
    );
}

#[test]
fn dirws002_git_worktree_validation_admits_v1_to_v4_git_and_rejects_v4_directory_immediately() {
    let validator = load_workspace_v4_schema();
    let git_v4_yaml = concat!(
        "schema: podway.workspace/v4\n",
        "workspace_kind: git_worktree\n",
        "procedure_paths:\n",
        "  - .podway/procedures\n",
        "  - custom/procs\n",
        "ui:\n",
        "  show_stage_in_prompt: true\n",
        "integrations:\n",
        "  dolgorae:\n",
        "    enabled: true\n",
    );
    let git_v4 = parse_workspace_config_v1(git_v4_yaml).unwrap();
    assert_eq!(git_v4.schema, WORKSPACE_SCHEMA_V4);
    assert_eq!(git_v4.workspace_kind, Some(WorkspaceKindV1::GitWorktree));
    assert_eq!(
        git_v4.resolved_workspace_kind(),
        WorkspaceKindV1::GitWorktree
    );
    assert_eq!(
        git_v4
            .integrations
            .as_ref()
            .and_then(IntegrationSettingsV1::dolgorae_enabled),
        Some(true)
    );
    let git_v4_json: Value =
        serde_json::from_str(git_v4.canonical_json_v1().unwrap().as_str()).unwrap();
    assert!(git_v4_json.get("default_preset").is_none());
    assert!(validator.is_valid(&git_v4_json));

    // Git-worktree validation must reject workspace_kind: directory immediately.
    assert_eq!(
        parse_workspace_config_v1(DEFAULT_DIRECTORY_WORKSPACE_CONFIG_YAML_V4),
        Err(ConfigError::InvalidValue {
            field: "workspace_kind",
            reason: "git_worktree workspace cannot declare workspace_kind directory",
        })
    );
    assert_eq!(
        WorkspaceConfigV1::default_directory_v4().validate(),
        Err(ConfigError::InvalidValue {
            field: "workspace_kind",
            reason: "git_worktree workspace cannot declare workspace_kind directory",
        })
    );
    // Any-kind parser still parses it cleanly so podway-engine can classify kind conflicts.
    let any = parse_workspace_config_any_kind_v1(DEFAULT_DIRECTORY_WORKSPACE_CONFIG_YAML_V4)
        .expect("any-kind parser must expose workspace_kind for conflict classification");
    assert_eq!(any.resolved_workspace_kind(), WorkspaceKindV1::Directory);
}

#[test]
fn dirws002_v1_v2_v3_are_strictly_git_worktree_only_and_reject_workspace_kind() {
    for schema in [
        WORKSPACE_SCHEMA_V1,
        WORKSPACE_SCHEMA_V2,
        WORKSPACE_SCHEMA_V3,
    ] {
        let minimal = format!("schema: {schema}\n");
        let parsed = parse_workspace_config_v1(&minimal).unwrap();
        assert_eq!(
            parsed.resolved_workspace_kind(),
            WorkspaceKindV1::GitWorktree
        );
        assert_eq!(parsed.workspace_kind, None);
        let canonical: Value =
            serde_json::from_str(parsed.canonical_json_v1().unwrap().as_str()).unwrap();
        assert!(canonical.get("workspace_kind").is_none());

        assert_eq!(
            parse_directory_workspace_config_v4(&minimal),
            Err(ConfigError::InvalidSchema {
                expected: WORKSPACE_SCHEMA_V4,
                actual: schema.to_owned(),
            })
        );
        for kind in ["git_worktree", "directory"] {
            let with_kind = format!("schema: {schema}\nworkspace_kind: {kind}\n");
            assert_eq!(
                parse_workspace_config_any_kind_v1(&with_kind),
                Err(ConfigError::InvalidValue {
                    field: "workspace_kind",
                    reason: "requires workspace schema v4",
                })
            );
        }
    }

    // Directory validation rejects v4 with workspace_kind: git_worktree.
    assert_eq!(
        parse_directory_workspace_config_v4(
            "schema: podway.workspace/v4\nworkspace_kind: git_worktree\n"
        ),
        Err(ConfigError::InvalidValue {
            field: "workspace_kind",
            reason: "directory workspace requires workspace_kind directory",
        })
    );
}

#[test]
fn dirws002_v4_rejects_legacy_fields_missing_kind_unknown_fields_and_unsafe_yaml() {
    assert_eq!(
        parse_workspace_config_any_kind_v1("schema: podway.workspace/v4\n"),
        Err(ConfigError::InvalidValue {
            field: "workspace_kind",
            reason: "required for workspace schema v4",
        })
    );
    // Reject default_preset even when set to the legacy default value.
    for preset in ["sw-dev-v3", "sw-dev-v2"] {
        let yaml = format!(
            "schema: podway.workspace/v4\nworkspace_kind: directory\ndefault_preset: {preset}\n"
        );
        assert_eq!(
            parse_directory_workspace_config_v4(&yaml),
            Err(ConfigError::InvalidValue {
                field: "default_preset",
                reason: "legacy default_preset is not allowed in workspace v4",
            })
        );
        let git_yaml = format!(
            "schema: podway.workspace/v4\nworkspace_kind: git_worktree\ndefault_preset: {preset}\n"
        );
        assert_eq!(
            parse_workspace_config_v1(&git_yaml),
            Err(ConfigError::InvalidValue {
                field: "default_preset",
                reason: "legacy default_preset is not allowed in workspace v4",
            })
        );
    }
    assert_eq!(
        parse_directory_workspace_config_v4(
            "schema: podway.workspace/v4\nworkspace_kind: directory\nmode: prod\n"
        ),
        Err(ConfigError::InvalidValue {
            field: "mode",
            reason: "legacy mode is not allowed in workspace v4",
        })
    );
    assert_eq!(
        parse_directory_workspace_config_v4(
            "schema: podway.workspace/v4\nworkspace_kind: directory\njob_queue: {}\n"
        ),
        Err(ConfigError::InvalidValue {
            field: "job_queue",
            reason: "legacy job_queue is not allowed in workspace v4",
        })
    );

    for invalid_body in [
        "workspace_kind: null",
        "workspace_kind: invalid",
        "workspace_kind: directory\nunknown: true",
        "workspace_kind: directory\nprocedure_paths: []",
        "workspace_kind: directory\nprocedure_paths: [true]",
        "workspace_kind: directory\nprocedure_paths: [True]",
        "workspace_kind: directory\nprocedure_paths: [123]",
        "workspace_kind: directory\nprocedure_paths: [../escape]",
        "workspace_kind: directory\nprocedure_paths: [.podway/procedures, .podway/procedures]",
        "workspace_kind: directory\nintegrations: null",
        "workspace_kind: directory\nintegrations: {other: {}}",
        "workspace_kind: directory\nintegrations: {dolgorae: {enabled: 'true'}}",
        "workspace_kind: directory\nworkspace_kind: directory",
        "workspace_kind: &k directory",
        "workspace_kind: !tag directory",
    ] {
        let doc = format!("schema: podway.workspace/v4\n{invalid_body}\n");
        assert!(
            parse_workspace_config_any_kind_v1(&doc).is_err(),
            "v4 must reject: {invalid_body}"
        );
    }

    // Bounds check still enforced on v4.
    assert!(matches!(
        parse_workspace_config_v1_with_limits(
            "schema: podway.workspace/v4\nworkspace_kind: git_worktree\n",
            WorkspaceConfigParseLimitsV1 {
                max_bytes: 16,
                max_depth: 16,
                max_nodes: 1_024,
            }
        ),
        Err(ConfigError::InputTooLarge { .. })
    ));
}

#[test]
fn dirws002_directory_v4_rendering_round_trips_custom_settings_and_rejects_git_kind() {
    let validator = load_workspace_v4_schema();
    let custom = WorkspaceConfigV1::new_v4(
        WorkspaceKindV1::Directory,
        vec![
            ".podway/procedures".to_owned(),
            "shared/my procedures".to_owned(),
            "true".to_owned(),
            "1e5".to_owned(),
            "0x10".to_owned(),
            "2024_01".to_owned(),
            "0o10".to_owned(),
            ".inf".to_owned(),
            ".nan".to_owned(),
        ],
        UiConfigV1 {
            show_stage_in_prompt: true,
        },
        Some(IntegrationSettingsV1 {
            dolgorae: Some(DolgoraeIntegrationV1 {
                enabled: Some(false),
            }),
        }),
    )
    .unwrap();
    let rendered = render_directory_workspace_config_yaml_v4(&custom).unwrap();
    let reparsed = parse_workspace_config_for_kind_v1(&rendered, WorkspaceKindV1::Directory)
        .expect("rendered v4 directory config must round-trip");
    assert_eq!(reparsed, custom);
    let canonical_value: Value =
        serde_json::from_str(reparsed.canonical_json_v1().unwrap().as_str()).unwrap();
    assert!(validator.is_valid(&canonical_value));

    let git_v4 = WorkspaceConfigV1::new_v4(
        WorkspaceKindV1::GitWorktree,
        vec![".podway/procedures".to_owned()],
        UiConfigV1::default(),
        None,
    )
    .unwrap();
    assert!(render_directory_workspace_config_yaml_v4(&git_v4).is_err());
    assert!(render_directory_workspace_config_yaml_v4(&WorkspaceConfigV1::default()).is_err());
}

#[test]
fn dirws002_legacy_v1_through_v3_procedure_paths_preserve_raw_scalar_coercion() {
    for schema in [
        WORKSPACE_SCHEMA_V1,
        WORKSPACE_SCHEMA_V2,
        WORKSPACE_SCHEMA_V3,
    ] {
        let yaml_true = format!("schema: {schema}\nprocedure_paths: [True]\n");
        let parsed = parse_workspace_config_v1(&yaml_true)
            .expect("legacy v1-v3 must preserve scalar coercion");
        assert_eq!(parsed.procedure_paths, vec!["True".to_owned()]);

        let yaml_distinct = format!("schema: {schema}\nprocedure_paths: [True, 'true']\n");
        let parsed_distinct = parse_workspace_config_v1(&yaml_distinct)
            .expect("legacy v1-v3 must treat True and 'true' as distinct strings");
        assert_eq!(
            parsed_distinct.procedure_paths,
            vec!["True".to_owned(), "true".to_owned()]
        );
    }
}

#[test]
fn dirws006_yaml_comments_and_special_scalars_never_panic_and_round_trip_v4() {
    // Comment-only, trailing-comment-without-newline, and multi-doc inputs fail cleanly without panicking.
    for invalid in [
        "# comment only",
        "# comment only\n",
        "---\n# comment\n",
        "schema: podway.workspace/v4\nworkspace_kind: directory\n---\nschema: podway.workspace/v4\nworkspace_kind: directory\n",
        "schema: podway.workspace/v4\nworkspace_kind: directory\nprocedure_paths:\n  - [unterminated",
    ] {
        assert!(
            parse_workspace_config_any_kind_v1(invalid).is_err(),
            "must fail cleanly without panic: {invalid:?}"
        );
    }

    // Leading, inline, and trailing YAML comments on valid v4 documents parse cleanly.
    let commented = concat!(
        "# header comment\n",
        "schema: podway.workspace/v4 # inline schema comment\n",
        "workspace_kind: directory # inline kind comment\n",
        "procedure_paths:\n",
        "  # list item comment\n",
        "  - .podway/procedures # inline item comment\n",
        "ui:\n",
        "  show_stage_in_prompt: false # inline bool comment\n",
        "# trailing comment without newline",
    );
    let parsed = parse_directory_workspace_config_v4(commented)
        .expect("commented v4 config must parse cleanly");
    assert_eq!(parsed, WorkspaceConfigV1::default_directory_v4());

    // Rendering and reparsing procedure_paths containing comment hashes, markers, and U+FFFE/U+FFFF
    // round-trips without loss or panic.
    let tricky = WorkspaceConfigV1::new_v4(
        WorkspaceKindV1::Directory,
        vec![
            ".podway/procedures".to_owned(),
            "#leading-hash".to_owned(),
            "dir #embedded-comment".to_owned(),
            "dir#inline-hash".to_owned(),
            "...".to_owned(),
            "---".to_owned(),
            "nonchar/\u{fffe}a".to_owned(),
            "nonchar/\u{ffff}b".to_owned(),
        ],
        UiConfigV1::default(),
        None,
    )
    .unwrap();
    let rendered = render_directory_workspace_config_yaml_v4(&tricky).unwrap();
    let reparsed = parse_directory_workspace_config_v4(&rendered)
        .expect("tricky YAML scalars must round-trip cleanly");
    assert_eq!(reparsed, tricky);
}
