//! DIRWS-002 standalone directory workspace resolver, enclosing-Git guards,
//! pre-canonicalization symlink-leaf rejection, intermediate `.podway` nofollow
//! enumeration/bounded reads, and `.gitignore`-free directory layout initialization.

use std::fs::{self, File};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use podway_core::{Sha256Digest, WorkspaceId, WorkspaceKindV1};
use podway_git::{
    ContainmentMetadataV1, DiagnosticPathDisplayV1, DurableDirectoryIdentityV1,
    GitInvariantViolationV1, GitRepresentationProblemV1, GitResolverContractV1, GitResolverErrorV1,
    LocalPathPresenceV1, LosslessPathV1, NativeGitResolverV1, ValidatedDirectoryWorkspaceV1,
    ValidatedWorktreeValidationErrorV1, WORKTREE_SELECTOR_VERSION_V1,
    WorkspaceLayoutElementStatusV1, WorkspaceLayoutErrorV1, WorkspaceLayoutInitializerV1,
    WorktreeSelectorV1, canonicalize_directory_selector_v1,
};
use tempfile::TempDir;

const DIR_CONFIG_V4: &[u8] = b"schema: podway.workspace/v4\nworkspace_kind: directory\nprocedure_paths:\n  - .podway/procedures\nui:\n  show_stage_in_prompt: false\n";

fn temp() -> TempDir {
    tempfile::tempdir().expect("temporary fixture root")
}

fn lossless(path: &Path) -> LosslessPathV1 {
    LosslessPathV1::from_raw_bytes(
        path.as_os_str().as_bytes(),
        DiagnosticPathDisplayV1::new(path.to_string_lossy()).expect("valid display"),
    )
    .expect("valid canonical lossless path")
}

fn selector(path: &Path, durable: Option<DurableDirectoryIdentityV1>) -> WorktreeSelectorV1 {
    let canonical = fs::canonicalize(path).expect("canonical path");
    WorktreeSelectorV1::new_directory(WORKTREE_SELECTOR_VERSION_V1, durable, lossless(&canonical))
        .expect("valid selector")
}

fn create_bare(root: &Path) {
    fs::create_dir_all(root.join("objects")).expect("objects");
    fs::create_dir_all(root.join("refs")).expect("refs");
    fs::write(root.join("HEAD"), b"ref: refs/heads/main\n").expect("HEAD");
}

fn create_main(root: &Path) {
    create_bare(&root.join(".git"));
}

fn create_linked(worktree: &Path, common: &Path, name: &str) {
    let admin = common.join("worktrees").join(name);
    fs::create_dir_all(&admin).expect("linked admin");
    fs::create_dir_all(worktree).expect("linked worktree");
    fs::write(admin.join("HEAD"), b"ref: refs/heads/linked\n").expect("linked HEAD");
    fs::write(admin.join("commondir"), b"../..\n").expect("commondir");
    let canonical_worktree = fs::canonicalize(worktree).expect("canonical linked worktree");
    let canonical_admin = fs::canonicalize(&admin).expect("canonical admin");
    let mut gitdir = canonical_worktree
        .join(".git")
        .as_os_str()
        .as_bytes()
        .to_vec();
    gitdir.push(b'\n');
    fs::write(admin.join("gitdir"), gitdir).expect("linked backlink");
    let mut marker = b"gitdir: ".to_vec();
    marker.extend_from_slice(canonical_admin.as_os_str().as_bytes());
    marker.push(b'\n');
    fs::write(worktree.join(".git"), marker).expect("linked .git file");
}

fn create_fifo(path: &Path) {
    let status = Command::new("mkfifo")
        .arg(path)
        .status()
        .expect("mkfifo command");
    assert!(status.success(), "mkfifo failed for {}", path.display());
}

#[test]
fn dirws002_exact_root_only_discovery_never_walks_upward_for_podway() {
    let temporary = temp();
    let parent = temporary.path().join("initiative");
    let child = parent.join("subproject-dir");
    fs::create_dir_all(parent.join(".podway/runtime")).expect("parent .podway");
    fs::write(parent.join(".podway/config.yaml"), DIR_CONFIG_V4).expect("parent config");
    fs::create_dir_all(&child).expect("child directory");

    let canonical_parent = fs::canonicalize(&parent).expect("canonical parent");
    let canonical_child = fs::canonicalize(&child).expect("canonical child");
    let resolver = NativeGitResolverV1::new();

    let resolved_child = resolver
        .resolve_directory(selector(&canonical_child, None))
        .expect("child resolves at exact root");
    assert_eq!(resolved_child.workspace_kind(), WorkspaceKindV1::Directory);
    assert_eq!(resolved_child.root(), &lossless(&canonical_child));
    assert_eq!(
        resolved_child.containment().podway_directory(),
        &lossless(&canonical_child.join(".podway"))
    );
    assert_eq!(
        resolved_child.containment().runtime_directory(),
        &lossless(&canonical_child.join(".podway/runtime"))
    );
    // Child itself has no .podway — inspect_directory_podway MUST NOT walk up to parent/.podway!
    assert!(
        resolver
            .inspect_directory_podway(&resolved_child)
            .expect("inspect child podway")
            .is_none()
    );

    let resolved_parent = resolver
        .resolve_directory(selector(&canonical_parent, None))
        .expect("parent resolves at exact root");
    assert_eq!(resolved_parent.root(), &lossless(&canonical_parent));
    let parent_podway = resolver
        .inspect_directory_podway(&resolved_parent)
        .expect("inspect parent podway")
        .expect("parent has .podway");
    assert_eq!(
        parent_podway
            .read_bounded_config(64 * 1024)
            .expect("read config")
            .expect("config present")
            .bytes(),
        DIR_CONFIG_V4
    );
    assert_ne!(
        resolved_child.directory_root_identity(),
        resolved_parent.directory_root_identity()
    );
}

#[test]
fn dirws002_directory_root_identity_is_domain_separated_and_rejects_moves_and_copies() {
    let temporary = temp();
    let root = temporary.path().join("workspace-dir");
    fs::create_dir_all(&root).expect("directory root");
    let canonical = fs::canonicalize(&root).expect("canonical root");
    let resolver = NativeGitResolverV1::new();

    let first = resolver
        .resolve_directory(selector(&canonical, None))
        .expect("initial directory resolution");
    let bound = DurableDirectoryIdentityV1::new(
        first.identity().workspace_id().clone(),
        first.directory_root_identity().clone(),
        first.root().clone(),
    );
    assert!(bound.is_store_bound());
    assert_eq!(bound.workspace_kind(), WorkspaceKindV1::Directory);

    // Permission bit changes do not change durable directory_root_identity.
    let original_mode = fs::metadata(&canonical).expect("meta").permissions().mode();
    fs::set_permissions(&canonical, fs::Permissions::from_mode(0o750)).expect("chmod 750");
    let re_resolved = resolver
        .resolve_directory(selector(&canonical, Some(bound.clone())))
        .expect("bound identity re-resolves after chmod");
    fs::set_permissions(&canonical, fs::Permissions::from_mode(original_mode))
        .expect("restore mode");
    assert_eq!(
        re_resolved.directory_root_identity(),
        first.directory_root_identity()
    );
    assert!(first.same_transient_object_evidence(&re_resolved));
    assert!(!first.same_transient_object_evidence(&first.long_lived_snapshot()));

    // Verify domain tag separation against Git worktree-root/common/worktree-administration on the
    // exact same canonical path bytes!
    let git_copy = temporary.path().join("git-check");
    fs::create_dir_all(&git_copy).expect("git-check dir");
    let git_canonical = fs::canonicalize(&git_copy).expect("canonical git-check");
    let dir_digest = resolver
        .resolve_directory(selector(&git_canonical, None))
        .expect("dir digest before .git")
        .directory_root_identity()
        .clone();
    create_main(&git_canonical);
    let git_resolved = resolver
        .resolve(
            WorktreeSelectorV1::new(WORKTREE_SELECTOR_VERSION_V1, None, lossless(&git_canonical))
                .expect("git selector"),
        )
        .expect("git resolve");
    assert_ne!(
        Some(&dir_digest),
        git_resolved.identity().root_directory_fingerprint(),
        "directory-root domain tag must be distinct from worktree-root"
    );
    assert_ne!(
        &dir_digest,
        git_resolved.identity().common_directory_fingerprint()
    );
    assert_ne!(
        &dir_digest,
        git_resolved
            .identity()
            .worktree_administration_fingerprint()
    );

    // Copy / move fails closed with MoveConflict (no move-rebind in v1).
    let moved = temporary.path().join("workspace-dir-moved");
    fs::rename(&canonical, &moved).expect("move directory");
    let canonical_moved = fs::canonicalize(&moved).expect("canonical moved");
    assert!(matches!(
        resolver.resolve_directory(selector(&canonical_moved, Some(bound.clone()))),
        Err(GitResolverErrorV1::MoveConflict { .. })
    ));

    // Deleted directory with bound identity fails with WorktreeDeleted.
    fs::remove_dir_all(&canonical_moved).expect("delete moved directory");
    assert_eq!(
        resolver.resolve_directory(
            WorktreeSelectorV1::new_directory(
                WORKTREE_SELECTOR_VERSION_V1,
                Some(bound.clone()),
                lossless(&canonical),
            )
            .expect("deleted selector")
        ),
        Err(GitResolverErrorV1::WorktreeDeleted)
    );

    // Kind-mismatched durable identities fail closed in both directions.
    assert!(matches!(
        resolver.resolve(
            WorktreeSelectorV1::new_directory(
                WORKTREE_SELECTOR_VERSION_V1,
                Some(bound),
                lossless(&git_canonical),
            )
            .expect("dir identity on git path")
        ),
        Err(GitResolverErrorV1::MoveConflict { .. })
    ));
    let other_dir = temporary.path().join("other-standalone");
    fs::create_dir_all(&other_dir).expect("other standalone");
    let other_canonical = fs::canonicalize(&other_dir).expect("canonical other");
    assert!(matches!(
        resolver.resolve_directory(
            WorktreeSelectorV1::new(
                WORKTREE_SELECTOR_VERSION_V1,
                Some(git_resolved.identity().clone()),
                lossless(&other_canonical),
            )
            .expect("git identity on dir path")
        ),
        Err(GitResolverErrorV1::MoveConflict { .. })
    ));
}

#[test]
fn dirws002_strict_non_git_gate_fails_closed_on_corrupted_symlinked_and_unreadable_git() {
    let temporary = temp();
    let resolver = NativeGitResolverV1::new();

    // 1. Malformed .git file at target or ancestor never falls back to directory.
    let bad_file_root = temporary.path().join("bad-git-file");
    let bad_file_child = bad_file_root.join("child");
    fs::create_dir_all(&bad_file_child).expect("bad file child");
    fs::write(bad_file_root.join(".git"), b"not-a-gitdir-line\n").expect("bad .git file");
    for path in [&bad_file_root, &bad_file_child] {
        assert_eq!(
            resolver.resolve_directory(selector(path, None)),
            Err(GitResolverErrorV1::Representation {
                problem: GitRepresentationProblemV1::MalformedGitFile,
            })
        );
    }

    // 2. Partial/corrupted .git directory fails closed.
    let partial_git = temporary.path().join("partial-git");
    fs::create_dir_all(partial_git.join(".git")).expect("empty .git dir");
    assert_eq!(
        resolver.resolve_directory(selector(&partial_git, None)),
        Err(GitResolverErrorV1::Representation {
            problem: GitRepresentationProblemV1::UnsupportedRepositoryLayout,
        })
    );

    // 3. FIFO .git fails closed without blocking.
    let fifo_root = temporary.path().join("fifo-git");
    fs::create_dir_all(&fifo_root).expect("fifo root");
    create_fifo(&fifo_root.join(".git"));
    assert_eq!(
        resolver.resolve_directory(selector(&fifo_root, None)),
        Err(GitResolverErrorV1::Representation {
            problem: GitRepresentationProblemV1::MalformedGitDirectory,
        })
    );

    // 4. Symlinked .git at target or ancestor fails closed with SymlinkEscape.
    let real_git_target = temporary.path().join("real-git-target");
    create_bare(&real_git_target);
    let sym_git_root = temporary.path().join("symlink-git");
    let sym_git_child = sym_git_root.join("sub");
    fs::create_dir_all(&sym_git_child).expect("sym git child");
    symlink(&real_git_target, sym_git_root.join(".git")).expect("symlink .git");
    for path in [&sym_git_root, &sym_git_child] {
        assert!(matches!(
            resolver.resolve_directory(selector(path, None)),
            Err(GitResolverErrorV1::SymlinkEscape { .. })
        ));
    }

    // 5. Unreadable / permission-denied .git fails closed (skipped if running as root).
    let locked_root = temporary.path().join("locked-git");
    let locked_child = locked_root.join("sub");
    fs::create_dir_all(&locked_child).expect("locked child");
    create_main(&locked_root);
    let git_dir = locked_root.join(".git");
    fs::set_permissions(&git_dir, fs::Permissions::from_mode(0o000)).expect("chmod 000 .git");
    let probe_denied = fs::read_dir(&git_dir).is_err();
    if probe_denied {
        assert!(matches!(
            resolver.resolve_directory(selector(&locked_child, None)),
            Err(GitResolverErrorV1::PermissionDenied { .. })
        ));
    }
    fs::set_permissions(&git_dir, fs::Permissions::from_mode(0o755)).expect("restore .git perms");
}

#[test]
fn dirws002_enclosing_bare_symlinked_bare_and_non_bare_git_are_refused() {
    let temporary = temp();
    let resolver = NativeGitResolverV1::new();

    // Real bare repo (target and child).
    let bare = temporary.path().join("bare-repo");
    let bare_child = bare.join("nested");
    create_bare(&bare);
    fs::create_dir_all(&bare_child).expect("bare child");
    for path in [&bare, &bare_child] {
        assert_eq!(
            resolver.resolve(
                WorktreeSelectorV1::new(
                    WORKTREE_SELECTOR_VERSION_V1,
                    None,
                    lossless(&fs::canonicalize(path).unwrap())
                )
                .unwrap()
            ),
            Err(GitResolverErrorV1::BareRepository)
        );
        assert_eq!(
            resolver.resolve_directory(selector(path, None)),
            Err(GitResolverErrorV1::BareRepository)
        );
    }

    // Hardened bare detection: symlinked HEAD, symlinked objects, symlinked refs, and all three.
    let target_bare = temporary.path().join("bare-targets");
    create_bare(&target_bare);
    for (name, sym_head, sym_objects, sym_refs) in [
        ("sym-head", true, false, false),
        ("sym-objects", false, true, false),
        ("sym-refs", false, false, true),
        ("sym-all", true, true, true),
    ] {
        let dir = temporary.path().join(name);
        let child = dir.join("inside");
        fs::create_dir_all(&child).expect("sym bare child");
        if sym_head {
            symlink(target_bare.join("HEAD"), dir.join("HEAD")).expect("symlink HEAD");
        } else {
            fs::write(dir.join("HEAD"), b"ref: refs/heads/main\n").expect("real HEAD");
        }
        if sym_objects {
            symlink(target_bare.join("objects"), dir.join("objects")).expect("symlink objects");
        } else {
            fs::create_dir_all(dir.join("objects")).expect("real objects");
        }
        if sym_refs {
            symlink(target_bare.join("refs"), dir.join("refs")).expect("symlink refs");
        } else {
            fs::create_dir_all(dir.join("refs")).expect("real refs");
        }
        for path in [&dir, &child] {
            let canonical = fs::canonicalize(path).expect("canonical sym bare");
            assert_eq!(
                resolver.resolve(
                    WorktreeSelectorV1::new(
                        WORKTREE_SELECTOR_VERSION_V1,
                        None,
                        lossless(&canonical)
                    )
                    .unwrap()
                ),
                Err(GitResolverErrorV1::BareRepository),
                "Git resolve must refuse symlinked bare marker fixture {name}"
            );
            assert_eq!(
                resolver.resolve_directory(selector(&canonical, None)),
                Err(GitResolverErrorV1::BareRepository),
                "directory resolve must refuse symlinked bare marker fixture {name}"
            );
        }
    }

    // Enclosing non-bare main repo and linked worktree fail with DirectoryInsideGitRepository.
    let main_repo = temporary.path().join("main-repo");
    let main_child = main_repo.join("sub");
    create_main(&main_repo);
    fs::create_dir_all(&main_child).expect("main child");
    for path in [&main_repo, &main_child] {
        assert_eq!(
            resolver.resolve_directory(selector(path, None)),
            Err(GitResolverErrorV1::Representation {
                problem: GitRepresentationProblemV1::DirectoryInsideGitRepository,
            })
        );
    }

    let linked_wt = temporary.path().join("linked-wt");
    let linked_child = linked_wt.join("deep");
    create_linked(&linked_wt, &main_repo.join(".git"), "wt1");
    fs::create_dir_all(&linked_child).expect("linked child");
    for path in [&linked_wt, &linked_child] {
        assert_eq!(
            resolver.resolve_directory(selector(path, None)),
            Err(GitResolverErrorV1::Representation {
                problem: GitRepresentationProblemV1::DirectoryInsideGitRepository,
            })
        );
    }

    // verify_no_enclosing_git passes before .git appears and fails immediately once .git appears.
    let standalone_parent = temporary.path().join("later-git-parent");
    let standalone = standalone_parent.join("workspace");
    fs::create_dir_all(&standalone).expect("standalone");
    let validated = resolver
        .resolve_directory(selector(&standalone, None))
        .expect("standalone valid before .git");
    resolver
        .verify_no_enclosing_git(&validated)
        .expect("no enclosing git initially");
    create_main(&standalone_parent);
    assert_eq!(
        resolver.verify_no_enclosing_git(&validated),
        Err(GitResolverErrorV1::Representation {
            problem: GitRepresentationProblemV1::DirectoryInsideGitRepository,
        })
    );
}

#[test]
fn dirws002_rejects_filesystem_root_and_symlink_leaf_while_preserving_os_ancestor_symlinks() {
    let temporary = temp();
    let resolver = NativeGitResolverV1::new();

    // Filesystem root forms are rejected pre-canonicalization and directly in resolve_directory.
    for root_raw in ["/", "/.", "/./.", "/./"] {
        assert_eq!(
            canonicalize_directory_selector_v1(Path::new(root_raw)),
            Err(GitResolverErrorV1::Representation {
                problem: GitRepresentationProblemV1::FilesystemRootUnsupported,
            }),
            "must reject root selector {root_raw:?}"
        );
    }
    for parent_to_root in ["/..", "/tmp/../.."] {
        assert_eq!(
            canonicalize_directory_selector_v1(Path::new(parent_to_root)),
            Err(GitResolverErrorV1::Representation {
                problem: GitRepresentationProblemV1::FilesystemRootUnsupported,
            }),
            "must reject path canonicalizing to /: {parent_to_root:?}"
        );
    }
    for non_local in ["///", "//host/workspace"] {
        assert_eq!(
            canonicalize_directory_selector_v1(Path::new(non_local)),
            Err(GitResolverErrorV1::Selector(
                podway_git::SelectorValidationErrorV1::NonLocalPath,
            )),
            "must reject non-local selector {non_local:?}"
        );
    }
    let root_selector = WorktreeSelectorV1::new_directory(
        WORKTREE_SELECTOR_VERSION_V1,
        None,
        lossless(Path::new("/")),
    )
    .expect("syntactically valid root selector");
    assert_eq!(
        resolver.resolve_directory(root_selector),
        Err(GitResolverErrorV1::Representation {
            problem: GitRepresentationProblemV1::FilesystemRootUnsupported,
        })
    );
    // Manual ValidatedDirectoryWorkspaceV1 construction also rejects `/`.
    let dummy_digest = Sha256Digest::new(format!("sha256:{}", "a".repeat(64))).unwrap();
    let dummy_id = WorkspaceId::new("00000000-0000-4000-8000-000000000099").unwrap();
    assert_eq!(
        ValidatedDirectoryWorkspaceV1::new(
            DurableDirectoryIdentityV1::new(dummy_id, dummy_digest, lossless(Path::new("/"))),
            lossless(Path::new("/")),
            ContainmentMetadataV1::new(
                lossless(Path::new("/")),
                lossless(Path::new("/.podway")),
                lossless(Path::new("/.podway/runtime")),
            ),
        ),
        Err(ValidatedWorktreeValidationErrorV1::FilesystemRootUnsupported)
    );

    // Symlink target leaf forms (`link`, `link/`, `link/.`, `link/./`, `link///`) fail closed.
    let real_dir = temporary.path().join("real-target");
    fs::create_dir_all(&real_dir).expect("real dir");
    let link = temporary.path().join("link");
    symlink(&real_dir, &link).expect("symlink leaf");
    let link_str = link.to_string_lossy().into_owned();
    for raw in [
        link_str.clone(),
        format!("{link_str}/"),
        format!("{link_str}/."),
        format!("{link_str}/./"),
        format!("{link_str}///"),
        format!("{link_str}/./."),
    ] {
        assert!(
            matches!(
                canonicalize_directory_selector_v1(Path::new(&raw)),
                Err(GitResolverErrorV1::SymlinkEscape { .. })
            ),
            "must reject symlink leaf form {raw:?}"
        );
        assert!(
            matches!(
                resolver.resolve_directory_path(Path::new(&raw), None),
                Err(GitResolverErrorV1::SymlinkEscape { .. })
            ),
            "resolve_directory_path must reject symlink leaf form {raw:?}"
        );
    }

    // Dangling symlink and regular file and missing path fail closed.
    let dangling = temporary.path().join("dangling");
    symlink(temporary.path().join("missing-target"), &dangling).expect("dangling symlink");
    assert!(matches!(
        canonicalize_directory_selector_v1(&dangling),
        Err(GitResolverErrorV1::SymlinkEscape { .. })
    ));
    let regular_file = temporary.path().join("file.txt");
    fs::write(&regular_file, b"hi").expect("regular file");
    assert_eq!(
        canonicalize_directory_selector_v1(&regular_file),
        Err(GitResolverErrorV1::Representation {
            problem: GitRepresentationProblemV1::UnsupportedRepositoryLayout,
        })
    );
    assert_eq!(
        canonicalize_directory_selector_v1(&temporary.path().join("does-not-exist")),
        Err(GitResolverErrorV1::Representation {
            problem: GitRepresentationProblemV1::DirectoryTargetNotFound,
        })
    );

    // Ancestor symlink (like macOS /tmp -> /private/tmp or symlink parent) with REAL leaf directory
    // succeeds and canonicalizes to the real directory!
    let ancestor_alias = temporary.path().join("ancestor-alias");
    let parent_real = temporary.path().join("parent-real");
    let nested_real = parent_real.join("leaf-real");
    fs::create_dir_all(&nested_real).expect("nested real");
    symlink(&parent_real, &ancestor_alias).expect("ancestor alias");
    let through_alias = ancestor_alias.join("leaf-real");
    let through_alias_slash = PathBuf::from(format!("{}/", through_alias.display()));
    let through_alias_dot = PathBuf::from(format!("{}/.", through_alias.display()));
    let expected_canonical = lossless(&fs::canonicalize(&nested_real).expect("canonical nested"));
    for raw in [&through_alias, &through_alias_slash, &through_alias_dot] {
        let canonical = canonicalize_directory_selector_v1(raw)
            .expect("ancestor symlink with real leaf must succeed");
        assert_eq!(canonical, expected_canonical);
        let resolved = resolver
            .resolve_directory_path(raw, None)
            .expect("resolve_directory_path through ancestor symlink must succeed");
        assert_eq!(resolved.root(), &expected_canonical);
    }

    // On macOS, verify `/tmp` OS ancestor symlink specifically when `/tmp` is a symlink.
    if fs::symlink_metadata("/tmp").is_ok_and(|meta| meta.file_type().is_symlink()) {
        let mac_tmp = tempfile::Builder::new()
            .prefix("podway-dirws002-")
            .tempdir_in("/tmp")
            .expect("tempdir in /tmp");
        let leaf_in_tmp = Path::new("/tmp").join(mac_tmp.path().file_name().unwrap());
        let resolved = resolver
            .resolve_directory_path(&leaf_in_tmp, None)
            .expect("real directory under macOS /tmp symlink must succeed");
        assert_eq!(
            resolved.root(),
            &lossless(&fs::canonicalize(&leaf_in_tmp).expect("canonical /private/tmp"))
        );
        // While `/tmp` itself IS a symlink leaf and must be rejected!
        assert!(matches!(
            canonicalize_directory_selector_v1(Path::new("/tmp")),
            Err(GitResolverErrorV1::SymlinkEscape { .. })
        ));
    }
}

#[test]
fn dirws002_safe_nofollow_bounded_enumeration_and_reads_of_intermediate_podway_candidates() {
    let temporary = temp();
    let git_root = temporary.path().join("repo");
    let level_a = git_root.join("a");
    let level_b = level_a.join("b");
    let level_c = level_b.join("c");
    create_main(&git_root);
    fs::create_dir_all(&level_c).expect("nested subdirectories");

    // Place .podway at G, G/a, and G/a/b (not at G/a/b/c).
    fs::create_dir_all(git_root.join(".podway/runtime")).expect("G .podway");
    fs::write(
        git_root.join(".podway/config.yaml"),
        b"schema: podway.workspace/v1\n",
    )
    .expect("G config");
    fs::create_dir_all(level_a.join(".podway/runtime")).expect("a .podway");
    fs::write(
        level_a.join(".podway/runtime/reset-all.marker"),
        b"{\"workspace_kind\":\"directory\"}\n",
    )
    .expect("a reset marker");
    fs::create_dir_all(level_b.join(".podway/runtime")).expect("b .podway");
    fs::write(level_b.join(".podway/config.yaml"), DIR_CONFIG_V4).expect("b config");
    fs::write(
        level_b.join(".podway/runtime/maintenance-intent.json"),
        b"{\"schema\":\"podway.workspace-maintenance-intent-marker/v2\"}\n",
    )
    .expect("b intent marker");
    fs::write(level_b.join(".podway/runtime/state.sqlite"), b"stub").expect("b store file");

    let canonical_g = fs::canonicalize(&git_root).expect("canonical G");
    let canonical_a = fs::canonicalize(&level_a).expect("canonical a");
    let canonical_b = fs::canonicalize(&level_b).expect("canonical b");
    let canonical_c = fs::canonicalize(&level_c).expect("canonical c");
    let resolver = NativeGitResolverV1::new();

    let worktree = resolver
        .resolve(
            WorktreeSelectorV1::new(WORKTREE_SELECTOR_VERSION_V1, None, lossless(&canonical_c))
                .expect("selector at P=G/a/b/c"),
        )
        .expect("resolve Git worktree G from P");
    assert_eq!(worktree.roots().worktree_root(), &lossless(&canonical_g));

    let inspection = resolver
        .inspect_worktree_podway_candidates(&lossless(&canonical_c), &worktree)
        .expect("inspect candidates along P..G and G");
    assert_eq!(inspection.intermediate_candidates().len(), 2);
    // Ordered nearest-to-P first: G/a/b then G/a.
    let cand_b = &inspection.intermediate_candidates()[0];
    let cand_a = &inspection.intermediate_candidates()[1];
    assert_eq!(cand_b.candidate_root(), &lossless(&canonical_b));
    assert!(!cand_b.is_worktree_root());
    assert_eq!(cand_a.candidate_root(), &lossless(&canonical_a));
    assert!(!cand_a.is_worktree_root());

    // Bounded config and marker reads on G/a/b/.podway without creating any lockfile or SHM.
    assert_eq!(
        cand_b
            .read_bounded_config(64 * 1024)
            .expect("read b config")
            .expect("b config exists")
            .bytes(),
        DIR_CONFIG_V4
    );
    assert_eq!(
        cand_b
            .read_bounded_runtime_file("maintenance-intent.json", 4096)
            .expect("read b intent")
            .expect("b intent exists")
            .bytes(),
        b"{\"schema\":\"podway.workspace-maintenance-intent-marker/v2\"}\n"
    );
    assert_eq!(
        cand_b
            .runtime_file_presence("state.sqlite")
            .expect("presence of store file"),
        LocalPathPresenceV1::Present
    );
    assert_eq!(
        cand_b
            .runtime_file_presence("nonexistent.marker")
            .expect("presence of missing marker"),
        LocalPathPresenceV1::Missing
    );
    // Oversize read fails closed with LocalFileTooLarge.
    assert_eq!(
        cand_b.read_bounded_config(8),
        Err(GitResolverErrorV1::Representation {
            problem: GitRepresentationProblemV1::LocalFileTooLarge,
        })
    );
    // Path traversal inside candidate handle fails closed.
    assert!(
        cand_b
            .read_bounded_file(Path::new("../outside"), 4096)
            .is_err()
    );
    assert!(
        cand_b
            .read_bounded_runtime_file("../config.yaml", 4096)
            .is_err()
    );

    // G/a/.podway has no config.yaml, has reset-all.marker.
    assert!(cand_a.read_bounded_config(64 * 1024).unwrap().is_none());
    assert_eq!(
        cand_a
            .read_bounded_runtime_file("reset-all.marker", 4096)
            .unwrap()
            .unwrap()
            .bytes(),
        b"{\"workspace_kind\":\"directory\"}\n"
    );

    // G/.podway is exposed separately as worktree_root_candidate.
    let cand_g = inspection
        .worktree_root_candidate()
        .expect("G/.podway handle");
    assert!(cand_g.is_worktree_root());
    assert_eq!(cand_g.candidate_root(), &lossless(&canonical_g));
    assert_eq!(
        cand_g
            .read_bounded_config(64 * 1024)
            .unwrap()
            .unwrap()
            .bytes(),
        b"schema: podway.workspace/v1\n"
    );

    // No lockfiles or SHM files were created anywhere during inspection!
    for dir in [&canonical_g, &canonical_a, &canonical_b] {
        assert!(!dir.join(".podway/runtime/maintenance-intent.lock").exists());
        assert!(!dir.join(".podway/runtime/state.sqlite-shm").exists());
    }

    // When P == G, intermediate_candidates is empty while worktree_root_candidate is present.
    let at_g = resolver
        .inspect_worktree_podway_candidates(&lossless(&canonical_g), &worktree)
        .expect("inspect at G");
    assert!(at_g.intermediate_candidates().is_empty());
    assert!(at_g.worktree_root_candidate().is_some());

    // Symlinked config.yaml inside candidate is rejected with SymlinkEscape.
    let outside_secret = temporary.path().join("secret.yaml");
    fs::write(&outside_secret, b"secret").expect("secret");
    symlink(&outside_secret, level_a.join(".podway/config.yaml")).expect("symlink config");
    assert!(matches!(
        cand_a.read_bounded_config(4096),
        Err(GitResolverErrorV1::SymlinkEscape { .. })
    ));

    // Symlinked intermediate .podway at G/a/b/c fails closed with SymlinkEscape!
    symlink(level_b.join(".podway"), level_c.join(".podway"))
        .expect("symlink intermediate .podway");
    assert!(matches!(
        resolver.inspect_worktree_podway_candidates(&lossless(&canonical_c), &worktree),
        Err(GitResolverErrorV1::SymlinkEscape { .. })
    ));
}

#[test]
fn dirws002_directory_layout_creates_no_gitignore_preserves_existing_gitignore_and_enforces_0700() {
    let temporary = temp();
    let dir_root = temporary.path().join("standalone-init");
    fs::create_dir_all(&dir_root).expect("standalone dir");
    let canonical = fs::canonicalize(&dir_root).expect("canonical dir");
    let resolver = NativeGitResolverV1::new();
    let initializer = WorkspaceLayoutInitializerV1::new();

    let workspace = resolver
        .resolve_directory(selector(&canonical, None))
        .expect("resolved standalone directory");
    let first = initializer
        .initialize_directory_with_config(&workspace, DIR_CONFIG_V4)
        .expect("directory layout init");
    assert_eq!(
        first.podway_directory(),
        WorkspaceLayoutElementStatusV1::Created
    );
    assert_eq!(
        first.procedures_directory(),
        WorkspaceLayoutElementStatusV1::Created
    );
    assert_eq!(
        first.runtime_directory(),
        WorkspaceLayoutElementStatusV1::Created
    );
    assert_eq!(
        first.config_file(),
        Some(WorkspaceLayoutElementStatusV1::Created)
    );
    assert!(canonical.join(".podway").is_dir());
    assert!(canonical.join(".podway/procedures").is_dir());
    assert!(canonical.join(".podway/runtime").is_dir());
    assert_eq!(
        fs::metadata(canonical.join(".podway/runtime"))
            .expect("runtime meta")
            .permissions()
            .mode()
            & 0o777,
        0o700,
        "runtime directory must be exact mode 0700"
    );
    assert_eq!(
        fs::read(canonical.join(".podway/config.yaml")).expect("config.yaml"),
        DIR_CONFIG_V4
    );
    // CRITICAL: NO `.podway/.gitignore` created and NO SQLite database created!
    assert!(
        !canonical.join(".podway/.gitignore").exists(),
        "directory layout must NEVER create .podway/.gitignore"
    );
    assert!(
        fs::read_dir(canonical.join(".podway/runtime"))
            .expect("read runtime dir")
            .next()
            .is_none(),
        "DIRWS-002 layout init must create zero Store SQLite files"
    );

    // Idempotent replay preserves existing custom config.yaml and still creates no .gitignore.
    let custom_config = b"schema: podway.workspace/v4\nworkspace_kind: directory\nprocedure_paths:\n  - .podway/procedures\n  - custom\n";
    fs::write(canonical.join(".podway/config.yaml"), custom_config).expect("custom config");
    let re_workspace = resolver
        .resolve_directory(selector(&canonical, None))
        .expect("re-resolved standalone directory");
    let replay = initializer
        .initialize_directory_with_config(&re_workspace, DIR_CONFIG_V4)
        .expect("idempotent replay");
    assert_eq!(
        replay.podway_directory(),
        WorkspaceLayoutElementStatusV1::AlreadyValid
    );
    assert_eq!(
        replay.procedures_directory(),
        WorkspaceLayoutElementStatusV1::AlreadyValid
    );
    assert_eq!(
        replay.runtime_directory(),
        WorkspaceLayoutElementStatusV1::AlreadyValid
    );
    assert_eq!(
        replay.config_file(),
        Some(WorkspaceLayoutElementStatusV1::AlreadyValid)
    );
    assert_eq!(
        fs::read(canonical.join(".podway/config.yaml")).expect("preserved custom config"),
        custom_config
    );
    assert!(!canonical.join(".podway/.gitignore").exists());

    // Pre-existing `.podway/.gitignore` is left completely untouched!
    let custom_ignore = b"# user-owned ignore\nsecret/\n";
    fs::write(canonical.join(".podway/.gitignore"), custom_ignore).expect("pre-existing gitignore");
    initializer
        .initialize_directory(&re_workspace)
        .expect("initialize_directory leaves existing .gitignore untouched");
    assert_eq!(
        fs::read(canonical.join(".podway/.gitignore")).expect("untouched gitignore"),
        custom_ignore
    );

    // Enclosing .git appearing before directory layout initialization fails closed without writes.
    let guarded_parent = temporary.path().join("guarded-parent");
    let guarded_dir = guarded_parent.join("standalone");
    fs::create_dir_all(&guarded_dir).expect("guarded dir");
    let guarded_canonical = fs::canonicalize(&guarded_dir).expect("canonical guarded");
    let guarded_ws = resolver
        .resolve_directory(selector(&guarded_canonical, None))
        .expect("resolved before .git");
    create_main(&guarded_parent);
    assert!(matches!(
        initializer.initialize_directory_with_config(&guarded_ws, DIR_CONFIG_V4),
        Err(WorkspaceLayoutErrorV1::Revalidation {
            source: GitResolverErrorV1::Representation {
                problem: GitRepresentationProblemV1::DirectoryInsideGitRepository,
            }
        })
    ));
    assert!(
        !guarded_canonical.join(".podway").exists(),
        "no .podway may be created after enclosing .git appeared"
    );
}

#[test]
fn dirws002_directory_containment_and_artifacts_reject_symlinks_escapes_and_stale_roots() {
    let temporary = temp();
    let dir_root = temporary.path().join("contained-dir");
    fs::create_dir_all(dir_root.join("sub")).expect("sub dir");
    let canonical = fs::canonicalize(&dir_root).expect("canonical dir");
    let file_path = canonical.join("sub/report.txt");
    fs::write(&file_path, b"directory artifact bytes").expect("artifact");
    let outside = temporary.path().join("outside.txt");
    fs::write(&outside, b"outside bytes").expect("outside");

    let resolver = NativeGitResolverV1::new();
    let workspace = resolver
        .resolve_directory(selector(&canonical, None))
        .expect("resolved directory");

    // Open root validation works for real descriptor and rejects snapshot without native evidence.
    let open_root = File::open(&canonical).expect("open root");
    resolver
        .validate_open_directory_root(&workspace, &open_root)
        .expect("matching root descriptor");
    assert!(matches!(
        resolver.validate_open_directory_root(&workspace.long_lived_snapshot(), &open_root),
        Err(GitResolverErrorV1::Invariant {
            problem: GitInvariantViolationV1::MetadataChangedDuringResolution,
        })
    ));

    // Normal artifact hash, stamp observation, and bounded read succeed.
    let hashed = resolver
        .hash_directory_local_artifact(&workspace, &lossless(&file_path))
        .expect("hash directory artifact");
    assert_eq!(
        hashed.byte_length(),
        b"directory artifact bytes".len() as u64
    );
    let stamp = resolver
        .observe_directory_local_artifact_stamp_v1(&workspace, &lossless(&file_path))
        .expect("observe stamp");
    assert_eq!(stamp, hashed.stamp());
    let read = resolver
        .read_bounded_directory_local_file(&workspace, &lossless(&file_path), 1024)
        .expect("bounded read");
    assert_eq!(read.bytes(), b"directory artifact bytes");
    assert_eq!(
        resolver.read_bounded_directory_local_file(&workspace, &lossless(&file_path), 4),
        Err(GitResolverErrorV1::Representation {
            problem: GitRepresentationProblemV1::LocalFileTooLarge,
        })
    );

    // Path outside root fails with PathEscape.
    assert!(matches!(
        resolver.hash_directory_local_artifact(
            &workspace,
            &lossless(&fs::canonicalize(&outside).unwrap())
        ),
        Err(GitResolverErrorV1::PathEscape { .. })
    ));

    // Symlinked final artifact and intermediate symlinked directory fail with SymlinkEscape.
    let sym_leaf = canonical.join("sub/link.txt");
    symlink(&file_path, &sym_leaf).expect("in-tree symlink file");
    assert!(matches!(
        resolver.hash_directory_local_artifact(&workspace, &lossless(&sym_leaf)),
        Err(GitResolverErrorV1::SymlinkEscape { .. })
    ));
    let sym_dir = canonical.join("link-sub");
    symlink(canonical.join("sub"), &sym_dir).expect("in-tree symlink dir");
    assert!(matches!(
        resolver.read_bounded_directory_local_file(
            &workspace,
            &lossless(&sym_dir.join("report.txt")),
            1024
        ),
        Err(GitResolverErrorV1::SymlinkEscape { .. })
    ));

    // Symlinked .podway and symlinked .podway/runtime are rejected by resolve_directory.
    let external_podway = temporary.path().join("external-podway");
    fs::create_dir_all(&external_podway).expect("external podway");
    symlink(&external_podway, canonical.join(".podway")).expect("symlink .podway");
    assert!(matches!(
        resolver.resolve_directory(selector(&canonical, None)),
        Err(GitResolverErrorV1::SymlinkEscape { .. })
    ));
    fs::remove_file(canonical.join(".podway")).expect("remove symlink .podway");
    fs::create_dir_all(canonical.join(".podway")).expect("real .podway");
    symlink(&external_podway, canonical.join(".podway/runtime")).expect("symlink runtime");
    assert_eq!(
        resolver.resolve_directory(selector(&canonical, None)),
        Err(GitResolverErrorV1::Invariant {
            problem: GitInvariantViolationV1::RuntimeDirectoryIsSymlink,
        })
    );
}
