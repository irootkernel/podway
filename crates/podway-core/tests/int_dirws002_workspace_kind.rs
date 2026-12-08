use std::str::FromStr;

use podway_core::{DomainError, WorkspaceKindV1};

#[test]
fn dirws002_workspace_kind_wire_and_string_round_trip() {
    assert_eq!(WorkspaceKindV1::default(), WorkspaceKindV1::GitWorktree);
    assert_eq!(WorkspaceKindV1::GitWorktree.as_str(), "git_worktree");
    assert_eq!(WorkspaceKindV1::Directory.as_str(), "directory");
    assert_eq!(WorkspaceKindV1::GitWorktree.to_string(), "git_worktree");
    assert_eq!(WorkspaceKindV1::Directory.to_string(), "directory");
    assert!(WorkspaceKindV1::GitWorktree.is_git_worktree());
    assert!(!WorkspaceKindV1::GitWorktree.is_directory());
    assert!(WorkspaceKindV1::Directory.is_directory());
    assert!(!WorkspaceKindV1::Directory.is_git_worktree());

    assert_eq!(
        WorkspaceKindV1::parse("git_worktree"),
        Ok(WorkspaceKindV1::GitWorktree)
    );
    assert_eq!(
        WorkspaceKindV1::parse("directory"),
        Ok(WorkspaceKindV1::Directory)
    );
    assert_eq!(
        WorkspaceKindV1::from_str("git_worktree"),
        Ok(WorkspaceKindV1::GitWorktree)
    );
    assert_eq!(
        WorkspaceKindV1::from_str("directory"),
        Ok(WorkspaceKindV1::Directory)
    );

    assert_eq!(
        serde_json::to_string(&WorkspaceKindV1::GitWorktree).unwrap(),
        r#""git_worktree""#
    );
    assert_eq!(
        serde_json::to_string(&WorkspaceKindV1::Directory).unwrap(),
        r#""directory""#
    );
    assert_eq!(
        serde_json::from_str::<WorkspaceKindV1>(r#""git_worktree""#).unwrap(),
        WorkspaceKindV1::GitWorktree
    );
    assert_eq!(
        serde_json::from_str::<WorkspaceKindV1>(r#""directory""#).unwrap(),
        WorkspaceKindV1::Directory
    );
}

#[test]
fn dirws002_workspace_kind_rejects_unknown_or_noncanonical_values() {
    for invalid in [
        "",
        "git-worktree",
        "GitWorktree",
        "Directory",
        "DIRECTORY",
        "worktree",
        "dir",
        "directory ",
    ] {
        assert!(
            matches!(
                WorkspaceKindV1::parse(invalid),
                Err(DomainError::InvalidState { .. })
            ),
            "parse must reject {invalid:?}"
        );
        assert!(
            WorkspaceKindV1::from_str(invalid).is_err(),
            "FromStr must reject {invalid:?}"
        );
        let quoted = serde_json::to_string(invalid).unwrap();
        assert!(
            serde_json::from_str::<WorkspaceKindV1>(&quoted).is_err(),
            "serde must reject {invalid:?}"
        );
    }
}
