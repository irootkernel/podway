//! Resolver orchestration and descriptor-anchored local-artifact hashing.

use podway_core::{Sha256Digest, WorkspaceId};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;
#[cfg(test)]
use std::sync::{Arc, Barrier, Mutex};
use uuid::Uuid;

use crate::native;
use crate::{
    ContainmentMetadataV1, DurableDirectoryIdentityV1, DurableWorkspaceIdentityV1,
    DurableWorktreeIdentityV1, GitInvariantViolationV1, GitReadOperationV1, GitResolverContractV1,
    GitResolverErrorV1, HashedLocalArtifactV1, LocalArtifactStampV1, LocalPathPresenceV1,
    LosslessPathV1, PodwayCandidateHandleV1, ReadLocalFileV1, TransientDirectoryEvidenceV1,
    TransientWorktreeEvidenceV1, ValidatedDirectoryWorkspaceV1, ValidatedWorktreeV1,
    WORKTREE_SELECTOR_VERSION_V1, WorkspaceIdentityStateV1, WorktreeMoveMetadataV1,
    WorktreePodwayInspectionV1, WorktreeRootsV1, WorktreeSelectorV1,
};

/// A zero-configuration, read-only resolver for supported native Unix Git worktrees.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct NativeGitResolverV1;

#[cfg(test)]
static CONTAINMENT_SNAPSHOT_BARRIER: Mutex<Option<(PathBuf, Arc<Barrier>)>> = Mutex::new(None);

#[cfg(test)]
pub(crate) fn install_containment_snapshot_hook_for_test(root: PathBuf, barrier: Arc<Barrier>) {
    *CONTAINMENT_SNAPSHOT_BARRIER
        .lock()
        .expect("containment snapshot test hook lock") = Some((root, barrier));
}

#[cfg(test)]
fn synchronize_containment_snapshot_for_test(root: &Path) {
    let barrier = {
        let mut configured = CONTAINMENT_SNAPSHOT_BARRIER
            .lock()
            .expect("containment snapshot test hook lock");
        if configured
            .as_ref()
            .is_some_and(|(expected_root, _)| expected_root == root)
        {
            configured.take().map(|(_, barrier)| barrier)
        } else {
            None
        }
    };
    if let Some(barrier) = barrier {
        barrier.wait();
        barrier.wait();
    }
}

impl NativeGitResolverV1 {
    /// Creates a resolver that performs no process execution or filesystem mutation.
    pub const fn new() -> Self {
        Self
    }

    /// Observes whether one canonical local path currently exists without following a symlink.
    pub fn observe_local_path(
        &self,
        path: &LosslessPathV1,
    ) -> Result<LocalPathPresenceV1, GitResolverErrorV1> {
        let path = native::decode_lossless_path(path)?;
        native::path_is_missing(&path, GitReadOperationV1::CanonicalizePath).map(|missing| {
            if missing {
                LocalPathPresenceV1::Missing
            } else {
                LocalPathPresenceV1::Present
            }
        })
    }

    /// Revalidates a caller-opened descriptor against one exact resolved worktree root.
    ///
    /// The descriptor remains read-only authority owned by the caller. This crate performs no
    /// mutation; it only proves that the open directory has the same request-local object evidence
    /// as the supplied Git resolution and that the absolute root has not been substituted.
    pub fn validate_open_worktree_root(
        &self,
        worktree: &ValidatedWorktreeV1,
        directory: &File,
    ) -> Result<(), GitResolverErrorV1> {
        native::validate_open_worktree_root(directory, worktree)
    }

    /// Revalidates a caller-opened descriptor against one exact resolved standalone directory root.
    pub fn validate_open_directory_root(
        &self,
        workspace: &ValidatedDirectoryWorkspaceV1,
        directory: &File,
    ) -> Result<(), GitResolverErrorV1> {
        native::validate_open_directory_root(directory, workspace)
    }

    /// Re-verifies that a validated standalone directory workspace has not been replaced and that
    /// no enclosing or same-root `.git` or bare repository signature appeared concurrently.
    pub fn verify_no_enclosing_git(
        &self,
        workspace: &ValidatedDirectoryWorkspaceV1,
    ) -> Result<(), GitResolverErrorV1> {
        let layout = self.reestablish_directory_layout(
            workspace,
            GitInvariantViolationV1::MetadataChangedDuringResolution,
        )?;
        layout.validate_resolution()
    }

    /// Hashes a stable regular artifact strictly beneath a freshly revalidated standalone
    /// directory workspace root, re-verifying root object evidence and absence of enclosing Git.
    pub fn hash_directory_local_artifact(
        &self,
        workspace: &ValidatedDirectoryWorkspaceV1,
        artifact: &LosslessPathV1,
    ) -> Result<HashedLocalArtifactV1, GitResolverErrorV1> {
        self.hash_directory_artifact(workspace, artifact, None)
    }

    /// Observes actual streaming beneath a standalone directory workspace root.
    #[doc(hidden)]
    pub fn hash_directory_local_artifact_with_observer_v1(
        &self,
        workspace: &ValidatedDirectoryWorkspaceV1,
        artifact: &LosslessPathV1,
        observer: &dyn Fn(u64),
    ) -> Result<HashedLocalArtifactV1, GitResolverErrorV1> {
        self.hash_directory_artifact(workspace, artifact, Some(observer))
    }

    fn hash_directory_artifact(
        &self,
        workspace: &ValidatedDirectoryWorkspaceV1,
        artifact: &LosslessPathV1,
        observer: Option<&dyn Fn(u64)>,
    ) -> Result<HashedLocalArtifactV1, GitResolverErrorV1> {
        let layout = self.reestablish_directory_layout(
            workspace,
            GitInvariantViolationV1::MetadataChangedDuringArtifactHash,
        )?;
        let supplied = native::decode_lossless_path(artifact)?;
        if !native::is_strictly_contained(layout.root.path(), &supplied) {
            return Err(GitResolverErrorV1::PathEscape {
                path: artifact.clone(),
            });
        }

        let mut opened = native::open_artifact_beneath(&layout.root, &supplied)
            .map_err(map_snapshot_change_to_artifact)?;
        let mut hasher = Sha256::new();
        let mut buffer = [0_u8; 64 * 1024];
        let mut byte_length = 0_u64;
        loop {
            let count = opened.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
            byte_length = byte_length
                .checked_add(count as u64)
                .ok_or_else(artifact_metadata_changed)?;
            if byte_length > opened.expected_size() {
                return Err(artifact_metadata_changed());
            }
            if let Some(observer) = observer {
                observer(byte_length);
            }
        }

        #[cfg(test)]
        native::synchronize_artifact_hash_replacement_for_test(opened.path());
        if byte_length != opened.expected_size() {
            return Err(artifact_metadata_changed());
        }
        layout.validate_artifact_snapshot()?;
        self.ensure_directory_layout_matches(
            workspace,
            &layout,
            GitInvariantViolationV1::MetadataChangedDuringArtifactHash,
        )?;
        opened.validate()?;

        Ok(HashedLocalArtifactV1::new(
            native::lossless_path(opened.path())?,
            sha256_digest(hasher)?,
            byte_length,
            opened.stamp(),
        ))
    }

    /// Reobserves a regular file beneath a standalone directory workspace root without reading bytes.
    pub fn observe_directory_local_artifact_stamp_v1(
        &self,
        workspace: &ValidatedDirectoryWorkspaceV1,
        artifact: &LosslessPathV1,
    ) -> Result<LocalArtifactStampV1, GitResolverErrorV1> {
        let layout = self.reestablish_directory_layout(
            workspace,
            GitInvariantViolationV1::MetadataChangedDuringArtifactHash,
        )?;
        let supplied = native::decode_lossless_path(artifact)?;
        if !native::is_strictly_contained(layout.root.path(), &supplied) {
            return Err(GitResolverErrorV1::PathEscape {
                path: artifact.clone(),
            });
        }
        let opened = native::open_artifact_beneath(&layout.root, &supplied)
            .map_err(map_snapshot_change_to_artifact)?;
        layout.validate_artifact_snapshot()?;
        self.ensure_directory_layout_matches(
            workspace,
            &layout,
            GitInvariantViolationV1::MetadataChangedDuringArtifactHash,
        )?;
        opened.validate()?;
        Ok(opened.stamp())
    }

    /// Reads one stable regular file beneath a freshly revalidated standalone directory root.
    pub fn read_bounded_directory_local_file(
        &self,
        workspace: &ValidatedDirectoryWorkspaceV1,
        file: &LosslessPathV1,
        max_bytes: usize,
    ) -> Result<ReadLocalFileV1, GitResolverErrorV1> {
        let layout = self.reestablish_directory_layout(
            workspace,
            GitInvariantViolationV1::MetadataChangedDuringArtifactHash,
        )?;
        let supplied = native::decode_lossless_path(file)?;
        if !native::is_strictly_contained(layout.root.path(), &supplied) {
            return Err(GitResolverErrorV1::PathEscape { path: file.clone() });
        }

        let mut opened = native::open_artifact_beneath(&layout.root, &supplied)
            .map_err(map_snapshot_change_to_artifact)?;
        if opened.expected_size() > max_bytes as u64 {
            return Err(GitResolverErrorV1::Representation {
                problem: crate::GitRepresentationProblemV1::LocalFileTooLarge,
            });
        }
        let mut bytes = Vec::with_capacity(opened.expected_size() as usize);
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let count = opened.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            if bytes.len().saturating_add(count) > max_bytes {
                return Err(GitResolverErrorV1::Representation {
                    problem: crate::GitRepresentationProblemV1::LocalFileTooLarge,
                });
            }
            bytes.extend_from_slice(&buffer[..count]);
        }

        #[cfg(test)]
        native::synchronize_artifact_hash_replacement_for_test(opened.path());
        if bytes.len() as u64 != opened.expected_size() {
            return Err(artifact_metadata_changed());
        }
        layout.validate_artifact_snapshot()?;
        self.ensure_directory_layout_matches(
            workspace,
            &layout,
            GitInvariantViolationV1::MetadataChangedDuringArtifactHash,
        )?;
        opened.validate()?;

        Ok(ReadLocalFileV1::new(
            native::lossless_path(opened.path())?,
            bytes,
        ))
    }

    /// Enumerates bounded nofollow `.podway` candidates along `P .. G` (excluding `G`) and at
    /// `G` itself without taking any lease or creating any files.
    pub fn inspect_worktree_podway_candidates(
        &self,
        selector_path: &LosslessPathV1,
        worktree: &ValidatedWorktreeV1,
    ) -> Result<WorktreePodwayInspectionV1, GitResolverErrorV1> {
        self.inspect_worktree_podway_candidates_inner(selector_path, worktree, false)
    }

    /// Enumerates `.podway` candidates along `P .. G` and at `G` for `integration show`
    /// without failing on unreadable, symlinked, or non-directory `.podway/runtime` entries.
    pub fn inspect_worktree_podway_candidates_for_integration(
        &self,
        selector_path: &LosslessPathV1,
        worktree: &ValidatedWorktreeV1,
    ) -> Result<WorktreePodwayInspectionV1, GitResolverErrorV1> {
        self.inspect_worktree_podway_candidates_inner(selector_path, worktree, true)
    }

    fn inspect_worktree_podway_candidates_inner(
        &self,
        selector_path: &LosslessPathV1,
        worktree: &ValidatedWorktreeV1,
        for_integration: bool,
    ) -> Result<WorktreePodwayInspectionV1, GitResolverErrorV1> {
        let selected = native::decode_lossless_path(selector_path)?;
        let layout = native::discover_worktree(selected)?;
        self.ensure_resolution_layout_matches(worktree, &layout)?;

        let mut intermediate_candidates = Vec::new();
        for candidate in &layout.discovery_candidates {
            let opened = if for_integration {
                native::inspect_podway_candidate_for_integration_at(
                    &candidate.directory,
                    false,
                    true,
                )?
            } else {
                native::inspect_podway_candidate_at(&candidate.directory, false, true)?
            };
            if let Some(opened) = opened {
                intermediate_candidates.push(PodwayCandidateHandleV1::new(opened));
            }
        }
        let worktree_root_candidate = if for_integration {
            native::inspect_podway_candidate_for_integration_at(&layout.worktree_root, true, true)?
        } else {
            native::inspect_podway_candidate_at(&layout.worktree_root, true, false)?
        }
        .map(PodwayCandidateHandleV1::new);

        layout.validate_resolution()?;
        for candidate in &intermediate_candidates {
            candidate.validate_unchanged()?;
        }
        if let Some(root_candidate) = &worktree_root_candidate {
            root_candidate.validate_unchanged()?;
        }
        Ok(WorktreePodwayInspectionV1::new(
            intermediate_candidates,
            worktree_root_candidate,
        ))
    }

    /// Inspects a validated standalone directory workspace's `.podway` directory without taking
    /// any lease or creating any files.
    pub fn inspect_directory_podway(
        &self,
        workspace: &ValidatedDirectoryWorkspaceV1,
    ) -> Result<Option<PodwayCandidateHandleV1>, GitResolverErrorV1> {
        self.inspect_directory_podway_inner(workspace, false)
    }

    /// Inspects a validated standalone directory workspace's `.podway` directory for
    /// `integration show` without failing on unreadable or non-directory `.podway/runtime`.
    pub fn inspect_directory_podway_for_integration(
        &self,
        workspace: &ValidatedDirectoryWorkspaceV1,
    ) -> Result<Option<PodwayCandidateHandleV1>, GitResolverErrorV1> {
        self.inspect_directory_podway_inner(workspace, true)
    }

    fn inspect_directory_podway_inner(
        &self,
        workspace: &ValidatedDirectoryWorkspaceV1,
        for_integration: bool,
    ) -> Result<Option<PodwayCandidateHandleV1>, GitResolverErrorV1> {
        let layout = self.reestablish_directory_layout(
            workspace,
            GitInvariantViolationV1::MetadataChangedDuringResolution,
        )?;
        let candidate = if for_integration {
            native::inspect_podway_candidate_for_integration_at(&layout.root, false, false)?
        } else {
            native::inspect_podway_candidate_at(&layout.root, false, false)?
        }
        .map(PodwayCandidateHandleV1::new);
        layout.validate_resolution()?;
        if let Some(candidate) = &candidate {
            candidate.validate_unchanged()?;
        }
        Ok(candidate)
    }

    /// Hashes a stable regular artifact strictly beneath a freshly revalidated worktree root.
    ///
    /// Every directory component and the final artifact are opened relative to an
    /// already-opened parent descriptor with no-follow semantics. Symlinks are
    /// therefore rejected uniformly, including in-tree aliases.
    pub fn hash_local_artifact(
        &self,
        worktree: &ValidatedWorktreeV1,
        artifact: &LosslessPathV1,
    ) -> Result<HashedLocalArtifactV1, GitResolverErrorV1> {
        self.hash_artifact(worktree, artifact, None)
    }

    /// Observes actual streaming for native qualification without a product flag.
    #[doc(hidden)]
    pub fn hash_local_artifact_with_observer_v1(
        &self,
        worktree: &ValidatedWorktreeV1,
        artifact: &LosslessPathV1,
        observer: &dyn Fn(u64),
    ) -> Result<HashedLocalArtifactV1, GitResolverErrorV1> {
        self.hash_artifact(worktree, artifact, Some(observer))
    }

    fn hash_artifact(
        &self,
        worktree: &ValidatedWorktreeV1,
        artifact: &LosslessPathV1,
        observer: Option<&dyn Fn(u64)>,
    ) -> Result<HashedLocalArtifactV1, GitResolverErrorV1> {
        let layout = self.reestablish_artifact_layout(worktree)?;
        let supplied = native::decode_lossless_path(artifact)?;
        if !native::is_strictly_contained(layout.worktree_root.path(), &supplied) {
            return Err(GitResolverErrorV1::PathEscape {
                path: artifact.clone(),
            });
        }

        let mut opened = native::open_artifact_beneath(&layout.worktree_root, &supplied)
            .map_err(map_snapshot_change_to_artifact)?;
        let mut hasher = Sha256::new();
        let mut buffer = [0_u8; 64 * 1024];
        let mut byte_length = 0_u64;
        loop {
            let count = opened.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
            byte_length = byte_length
                .checked_add(count as u64)
                .ok_or_else(artifact_metadata_changed)?;
            if byte_length > opened.expected_size() {
                return Err(artifact_metadata_changed());
            }
            if let Some(observer) = observer {
                observer(byte_length);
            }
        }

        #[cfg(test)]
        native::synchronize_artifact_hash_replacement_for_test(opened.path());
        if byte_length != opened.expected_size() {
            return Err(artifact_metadata_changed());
        }
        layout.validate_artifact_snapshot()?;
        self.ensure_artifact_layout_matches(worktree, &layout)?;
        opened.validate()?;

        Ok(HashedLocalArtifactV1::new(
            native::lossless_path(opened.path())?,
            sha256_digest(hasher)?,
            byte_length,
            opened.stamp(),
        ))
    }

    /// Reobserves a regular file through the same no-follow descriptor chain,
    /// without reading artifact bytes. Git and parent identities are revalidated.
    pub fn observe_local_artifact_stamp_v1(
        &self,
        worktree: &ValidatedWorktreeV1,
        artifact: &LosslessPathV1,
    ) -> Result<LocalArtifactStampV1, GitResolverErrorV1> {
        let layout = self.reestablish_artifact_layout(worktree)?;
        let supplied = native::decode_lossless_path(artifact)?;
        if !native::is_strictly_contained(layout.worktree_root.path(), &supplied) {
            return Err(GitResolverErrorV1::PathEscape {
                path: artifact.clone(),
            });
        }
        let opened = native::open_artifact_beneath(&layout.worktree_root, &supplied)
            .map_err(map_snapshot_change_to_artifact)?;
        layout.validate_artifact_snapshot()?;
        self.ensure_artifact_layout_matches(worktree, &layout)?;
        opened.validate()?;
        Ok(opened.stamp())
    }

    /// Reads one stable regular file beneath a freshly revalidated worktree root.
    ///
    /// The same descriptor-anchored and post-read identity checks used for local artifacts apply.
    /// The caller-provided bound is checked before allocation and during streaming.
    pub fn read_bounded_local_file(
        &self,
        worktree: &ValidatedWorktreeV1,
        file: &LosslessPathV1,
        max_bytes: usize,
    ) -> Result<ReadLocalFileV1, GitResolverErrorV1> {
        let layout = self.reestablish_artifact_layout(worktree)?;
        let supplied = native::decode_lossless_path(file)?;
        if !native::is_strictly_contained(layout.worktree_root.path(), &supplied) {
            return Err(GitResolverErrorV1::PathEscape { path: file.clone() });
        }

        let mut opened = native::open_artifact_beneath(&layout.worktree_root, &supplied)
            .map_err(map_snapshot_change_to_artifact)?;
        if opened.expected_size() > max_bytes as u64 {
            return Err(GitResolverErrorV1::Representation {
                problem: crate::GitRepresentationProblemV1::LocalFileTooLarge,
            });
        }
        let mut bytes = Vec::with_capacity(opened.expected_size() as usize);
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let count = opened.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            if bytes.len().saturating_add(count) > max_bytes {
                return Err(GitResolverErrorV1::Representation {
                    problem: crate::GitRepresentationProblemV1::LocalFileTooLarge,
                });
            }
            bytes.extend_from_slice(&buffer[..count]);
        }

        #[cfg(test)]
        native::synchronize_artifact_hash_replacement_for_test(opened.path());
        if bytes.len() as u64 != opened.expected_size() {
            return Err(artifact_metadata_changed());
        }
        layout.validate_artifact_snapshot()?;
        self.ensure_artifact_layout_matches(worktree, &layout)?;
        opened.validate()?;

        Ok(ReadLocalFileV1::new(
            native::lossless_path(opened.path())?,
            bytes,
        ))
    }

    /// Discover native Git authority without inspecting `.podway` or runtime containment.
    /// Returned containment paths are lexical locations, not workspace admission evidence.
    pub fn resolve_git_only(
        &self,
        selector: WorktreeSelectorV1,
    ) -> Result<ValidatedWorktreeV1, GitResolverErrorV1> {
        self.resolve_native_with_containment(selector, false)
    }

    /// Validates an exact standalone non-Git directory workspace root and its `.podway`
    /// containment without walking upward to discover `.podway`.
    pub fn resolve_directory(
        &self,
        selector: WorktreeSelectorV1,
    ) -> Result<ValidatedDirectoryWorkspaceV1, GitResolverErrorV1> {
        self.resolve_directory_with_containment(selector, true)
    }

    /// Validates an exact standalone non-Git directory workspace root without inspecting `.podway`
    /// containment (for maintenance and pre-init checks).
    pub fn resolve_directory_without_containment(
        &self,
        selector: WorktreeSelectorV1,
    ) -> Result<ValidatedDirectoryWorkspaceV1, GitResolverErrorV1> {
        self.resolve_directory_with_containment(selector, false)
    }

    /// Validates a raw filesystem path selector pre-canonicalization (rejecting `/` and symlink
    /// target leaves while preserving OS ancestor symlinks) and resolves it as a standalone
    /// directory workspace.
    pub fn resolve_directory_path(
        &self,
        raw_path: &Path,
        durable_identity: Option<DurableDirectoryIdentityV1>,
    ) -> Result<ValidatedDirectoryWorkspaceV1, GitResolverErrorV1> {
        let canonical = native::canonicalize_directory_selector_v1(raw_path)?;
        let selector = WorktreeSelectorV1::new_directory(
            WORKTREE_SELECTOR_VERSION_V1,
            durable_identity,
            canonical,
        )
        .map_err(GitResolverErrorV1::Selector)?;
        self.resolve_directory(selector)
    }

    fn resolve_directory_with_containment(
        &self,
        selector: WorktreeSelectorV1,
        inspect_workspace: bool,
    ) -> Result<ValidatedDirectoryWorkspaceV1, GitResolverErrorV1> {
        if let Some(DurableWorkspaceIdentityV1::GitWorktree(expected)) =
            selector.workspace_durable_identity()
        {
            return Err(GitResolverErrorV1::MoveConflict {
                previous_root: expected.last_validated_root().clone(),
                current_root: selector.path().clone(),
            });
        }
        let selected = native::decode_lossless_path(selector.path())?;
        if let Some(durable_identity) = selector.directory_durable_identity()
            && native::path_is_missing(&selected, GitReadOperationV1::CanonicalizePath)?
        {
            let durable_root =
                native::decode_lossless_path(durable_identity.last_validated_root())?;
            if native::path_is_missing(&durable_root, GitReadOperationV1::CanonicalizePath)? {
                return Err(GitResolverErrorV1::WorktreeDeleted);
            }
        }

        let layout = native::discover_directory_root(selected)?;
        let directory_root_identity = native::fingerprint_directory_root(
            &layout.root,
            GitInvariantViolationV1::MetadataChangedDuringResolution,
        )?;
        let root_object_evidence = native::object_evidence_directory_root(
            &layout.root,
            GitInvariantViolationV1::MetadataChangedDuringResolution,
        )?;
        let containment_snapshot = if inspect_workspace {
            Some(native::inspect_containment(&layout.root)?)
        } else {
            None
        };
        #[cfg(test)]
        if inspect_workspace {
            synchronize_containment_snapshot_for_test(layout.root.path());
        }

        layout.validate_resolution()?;
        if let Some(containment_snapshot) = &containment_snapshot {
            containment_snapshot.validate(
                &layout.root,
                GitInvariantViolationV1::MetadataChangedDuringResolution,
            )?;
        }
        layout.validate_resolution()?;

        let directory_root = native::lossless_path(layout.root.path())?;
        let containment = ContainmentMetadataV1::new(
            directory_root.clone(),
            native::lossless_path(
                &containment_snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.podway_path(layout.root.path()))
                    .unwrap_or_else(|| layout.root.path().join(".podway")),
            )?,
            native::lossless_path(
                &containment_snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.runtime_path(layout.root.path()))
                    .unwrap_or_else(|| layout.root.path().join(".podway/runtime")),
            )?,
        );

        let identity = match selector.directory_durable_identity() {
            Some(expected) => {
                if expected.state() == &WorkspaceIdentityStateV1::UnvalidatedLegacy
                    || expected.directory_root_identity() != &directory_root_identity
                    || expected.last_validated_root() != &directory_root
                {
                    return Err(GitResolverErrorV1::MoveConflict {
                        previous_root: expected.last_validated_root().clone(),
                        current_root: directory_root,
                    });
                }
                match expected.state() {
                    WorkspaceIdentityStateV1::Candidate => {
                        DurableDirectoryIdentityV1::new_candidate(
                            expected.workspace_id().clone(),
                            directory_root_identity,
                            directory_root.clone(),
                        )
                    }
                    WorkspaceIdentityStateV1::Bound
                    | WorkspaceIdentityStateV1::UnvalidatedLegacy => {
                        DurableDirectoryIdentityV1::new(
                            expected.workspace_id().clone(),
                            directory_root_identity,
                            directory_root.clone(),
                        )
                    }
                }
            }
            None => DurableDirectoryIdentityV1::new_candidate(
                fresh_workspace_id()?,
                directory_root_identity,
                directory_root.clone(),
            ),
        };

        let held_root = native::retain_directory(&layout.root)?;
        let object_evidence = TransientDirectoryEvidenceV1::native(root_object_evidence, held_root);
        ValidatedDirectoryWorkspaceV1::new_with_object_evidence(
            identity,
            object_evidence,
            directory_root,
            containment,
        )
        .map_err(|_| GitResolverErrorV1::Invariant {
            problem: GitInvariantViolationV1::MetadataChangedDuringResolution,
        })
    }

    fn resolve_native(
        &self,
        selector: WorktreeSelectorV1,
    ) -> Result<ValidatedWorktreeV1, GitResolverErrorV1> {
        self.resolve_native_with_containment(selector, true)
    }

    fn resolve_native_with_containment(
        &self,
        selector: WorktreeSelectorV1,
        inspect_workspace: bool,
    ) -> Result<ValidatedWorktreeV1, GitResolverErrorV1> {
        if let Some(DurableWorkspaceIdentityV1::Directory(expected)) =
            selector.workspace_durable_identity()
        {
            return Err(GitResolverErrorV1::MoveConflict {
                previous_root: expected.last_validated_root().clone(),
                current_root: selector.path().clone(),
            });
        }
        let selected = native::decode_lossless_path(selector.path())?;
        match selector.durable_identity() {
            Some(durable_identity)
                if native::path_is_missing(&selected, GitReadOperationV1::CanonicalizePath)? =>
            {
                let durable_root =
                    native::decode_lossless_path(durable_identity.last_validated_root())?;
                if native::path_is_missing(&durable_root, GitReadOperationV1::CanonicalizePath)? {
                    return Err(GitResolverErrorV1::WorktreeDeleted);
                }
            }
            _ => {}
        }
        let layout = native::discover_worktree(selected)?;
        let root_fingerprint =
            native::fingerprint_directory(&layout.worktree_root, b"worktree-root", &layout.kind)?;
        let root_object_evidence = native::object_evidence_directory(
            &layout.worktree_root,
            b"worktree-root",
            &layout.kind,
        )?;
        let common_object_evidence = native::object_evidence_directory(
            &layout.common_directory_root,
            b"common",
            &layout.kind,
        )?;
        let administration_object_evidence = native::object_evidence_directory(
            &layout.worktree_administration_root,
            b"worktree-administration",
            &layout.kind,
        )?;
        let common_fingerprint =
            native::fingerprint_directory(&layout.common_directory_root, b"common", &layout.kind)?;
        let administration_fingerprint = native::fingerprint_directory(
            &layout.worktree_administration_root,
            b"worktree-administration",
            &layout.kind,
        )?;
        let containment_snapshot = if inspect_workspace {
            Some(native::inspect_containment(&layout.worktree_root)?)
        } else {
            None
        };
        #[cfg(test)]
        if inspect_workspace {
            synchronize_containment_snapshot_for_test(layout.worktree_root.path());
        }

        // The result must describe one coherent snapshot, not a mixture of records
        // observed before and after a directory replacement.
        layout.validate_resolution()?;
        if let Some(containment_snapshot) = &containment_snapshot {
            containment_snapshot.validate(
                &layout.worktree_root,
                GitInvariantViolationV1::MetadataChangedDuringResolution,
            )?;
        }
        layout.validate_resolution()?;

        let worktree_root = native::lossless_path(layout.worktree_root.path())?;
        let common_root = native::lossless_path(layout.common_directory_root.path())?;
        let administration_root =
            native::lossless_path(layout.worktree_administration_root.path())?;
        let containment = ContainmentMetadataV1::new(
            worktree_root.clone(),
            native::lossless_path(
                &containment_snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.podway_path(layout.worktree_root.path()))
                    .unwrap_or_else(|| layout.worktree_root.path().join(".podway")),
            )?,
            native::lossless_path(
                &containment_snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.runtime_path(layout.worktree_root.path()))
                    .unwrap_or_else(|| layout.worktree_root.path().join(".podway/runtime")),
            )?,
        );
        let roots = WorktreeRootsV1::new(worktree_root.clone(), common_root, administration_root);

        let (identity, move_metadata) = match selector.durable_identity() {
            Some(expected) => {
                let actual = identity_with_state(
                    expected.state(),
                    expected.workspace_id().clone(),
                    common_fingerprint.clone(),
                    administration_fingerprint.clone(),
                    root_fingerprint.clone(),
                    worktree_root.clone(),
                );
                let previous_root = native::decode_lossless_path(expected.last_validated_root())?;
                let moved = previous_root != layout.worktree_root.path();
                if expected.common_directory_fingerprint() != &common_fingerprint
                    || expected.worktree_administration_fingerprint() != &administration_fingerprint
                    || (!moved && expected.root_directory_fingerprint() != Some(&root_fingerprint))
                {
                    return Err(GitResolverErrorV1::IdentityMismatch {
                        expected: Box::new(expected.clone()),
                        actual: Box::new(actual),
                    });
                }

                let move_metadata = if moved {
                    WorktreeMoveMetadataV1::relocated(
                        expected.last_validated_root().clone(),
                        worktree_root.clone(),
                    )
                    .map_err(|_| GitResolverErrorV1::Invariant {
                        problem: GitInvariantViolationV1::MetadataChangedDuringResolution,
                    })?
                } else {
                    WorktreeMoveMetadataV1::stationary(worktree_root.clone())
                };
                if expected.state() == &WorkspaceIdentityStateV1::UnvalidatedLegacy {
                    return Err(GitResolverErrorV1::IdentityMismatch {
                        expected: Box::new(expected.clone()),
                        actual: Box::new(actual),
                    });
                }
                (actual, move_metadata)
            }
            None => {
                let identity = candidate_identity(
                    fresh_workspace_id()?,
                    common_fingerprint,
                    administration_fingerprint,
                    root_fingerprint,
                    worktree_root.clone(),
                );
                (
                    identity,
                    WorktreeMoveMetadataV1::stationary(worktree_root.clone()),
                )
            }
        };

        let held_directories = [
            native::retain_directory(&layout.worktree_root)?,
            native::retain_directory(&layout.common_directory_root)?,
            native::retain_directory(&layout.worktree_administration_root)?,
        ];
        let object_evidence = TransientWorktreeEvidenceV1::native(
            root_object_evidence,
            common_object_evidence,
            administration_object_evidence,
            held_directories,
        );
        ValidatedWorktreeV1::new_with_object_evidence(
            identity,
            object_evidence,
            roots,
            layout.kind,
            containment,
            move_metadata,
        )
        .map_err(|_| GitResolverErrorV1::Invariant {
            problem: GitInvariantViolationV1::MetadataChangedDuringResolution,
        })
    }

    fn reestablish_artifact_layout(
        &self,
        worktree: &ValidatedWorktreeV1,
    ) -> Result<native::DiscoveredLayout, GitResolverErrorV1> {
        let declared_root = native::decode_lossless_path(worktree.roots().worktree_root())?;
        let layout = native::discover_worktree(declared_root.clone())
            .map_err(map_snapshot_change_to_artifact)?;
        self.ensure_artifact_layout_matches(worktree, &layout)?;
        layout.validate_artifact_snapshot()?;
        Ok(layout)
    }

    fn ensure_artifact_layout_matches(
        &self,
        worktree: &ValidatedWorktreeV1,
        layout: &native::DiscoveredLayout,
    ) -> Result<(), GitResolverErrorV1> {
        let declared_root = native::decode_lossless_path(worktree.roots().worktree_root())?;
        let declared_common =
            native::decode_lossless_path(worktree.roots().common_directory_root())?;
        let declared_administration =
            native::decode_lossless_path(worktree.roots().worktree_administration_root())?;
        let durable_root = native::decode_lossless_path(worktree.identity().last_validated_root())?;
        if layout.worktree_root.path() != declared_root
            || layout.worktree_root.path() != durable_root
            || layout.common_directory_root.path() != declared_common
            || layout.worktree_administration_root.path() != declared_administration
            || &layout.kind != worktree.kind()
        {
            return Err(artifact_metadata_changed());
        }

        let root_fingerprint =
            artifact_fingerprint(&layout.worktree_root, b"worktree-root", &layout.kind)?;
        let common_fingerprint =
            artifact_fingerprint(&layout.common_directory_root, b"common", &layout.kind)?;
        let administration_fingerprint = artifact_fingerprint(
            &layout.worktree_administration_root,
            b"worktree-administration",
            &layout.kind,
        )?;
        if worktree.identity().root_directory_fingerprint() != Some(&root_fingerprint)
            || worktree.identity().common_directory_fingerprint() != &common_fingerprint
            || worktree.identity().worktree_administration_fingerprint()
                != &administration_fingerprint
        {
            return Err(artifact_metadata_changed());
        }
        let root_object_evidence = native::object_evidence_directory(
            &layout.worktree_root,
            b"worktree-root",
            &layout.kind,
        )
        .map_err(map_snapshot_change_to_artifact)?;
        if worktree.root_object_evidence() != Some(&root_object_evidence) {
            return Err(artifact_metadata_changed());
        }
        let common_object_evidence = native::object_evidence_directory(
            &layout.common_directory_root,
            b"common",
            &layout.kind,
        )
        .map_err(map_snapshot_change_to_artifact)?;
        let administration_object_evidence = native::object_evidence_directory(
            &layout.worktree_administration_root,
            b"worktree-administration",
            &layout.kind,
        )
        .map_err(map_snapshot_change_to_artifact)?;
        if worktree.common_object_evidence() != Some(&common_object_evidence)
            || worktree.administration_object_evidence() != Some(&administration_object_evidence)
        {
            return Err(artifact_metadata_changed());
        }
        Ok(())
    }

    fn ensure_resolution_layout_matches(
        &self,
        worktree: &ValidatedWorktreeV1,
        layout: &native::DiscoveredLayout,
    ) -> Result<(), GitResolverErrorV1> {
        self.ensure_artifact_layout_matches(worktree, layout)
            .map_err(|error| match error {
                GitResolverErrorV1::Invariant {
                    problem: GitInvariantViolationV1::MetadataChangedDuringArtifactHash,
                } => GitResolverErrorV1::Invariant {
                    problem: GitInvariantViolationV1::MetadataChangedDuringResolution,
                },
                other => other,
            })
    }

    fn reestablish_directory_layout(
        &self,
        workspace: &ValidatedDirectoryWorkspaceV1,
        invariant: GitInvariantViolationV1,
    ) -> Result<native::DiscoveredDirectoryLayout, GitResolverErrorV1> {
        let declared_root = native::decode_lossless_path(workspace.root())?;
        let layout = native::discover_directory_root(declared_root).map_err(|error| {
            if invariant == GitInvariantViolationV1::MetadataChangedDuringArtifactHash {
                map_snapshot_change_to_artifact(error)
            } else {
                error
            }
        })?;
        self.ensure_directory_layout_matches(workspace, &layout, invariant.clone())?;
        if invariant == GitInvariantViolationV1::MetadataChangedDuringArtifactHash {
            layout.validate_artifact_snapshot()?;
        } else {
            layout.validate_resolution()?;
        }
        Ok(layout)
    }

    fn ensure_directory_layout_matches(
        &self,
        workspace: &ValidatedDirectoryWorkspaceV1,
        layout: &native::DiscoveredDirectoryLayout,
        invariant: GitInvariantViolationV1,
    ) -> Result<(), GitResolverErrorV1> {
        let declared_root = native::decode_lossless_path(workspace.root())?;
        let durable_root =
            native::decode_lossless_path(workspace.identity().last_validated_root())?;
        if layout.root.path() != declared_root || layout.root.path() != durable_root {
            return Err(GitResolverErrorV1::Invariant { problem: invariant });
        }
        let root_fingerprint = native::fingerprint_directory_root(&layout.root, invariant.clone())?;
        if workspace.directory_root_identity() != &root_fingerprint {
            return Err(GitResolverErrorV1::Invariant { problem: invariant });
        }
        let root_object_evidence =
            native::object_evidence_directory_root(&layout.root, invariant.clone())?;
        if workspace.root_object_evidence() != Some(&root_object_evidence) {
            return Err(GitResolverErrorV1::Invariant { problem: invariant });
        }
        Ok(())
    }
}

impl GitResolverContractV1 for NativeGitResolverV1 {
    fn resolve(
        &self,
        selector: WorktreeSelectorV1,
    ) -> Result<ValidatedWorktreeV1, GitResolverErrorV1> {
        self.resolve_native(selector)
    }

    fn resolve_directory(
        &self,
        selector: WorktreeSelectorV1,
    ) -> Result<ValidatedDirectoryWorkspaceV1, GitResolverErrorV1> {
        self.resolve_directory_with_containment(selector, true)
    }
}

fn identity_with_state(
    state: &WorkspaceIdentityStateV1,
    workspace_id: WorkspaceId,
    common_directory_fingerprint: Sha256Digest,
    worktree_administration_fingerprint: Sha256Digest,
    root_directory_fingerprint: Sha256Digest,
    last_validated_root: LosslessPathV1,
) -> DurableWorktreeIdentityV1 {
    match state {
        WorkspaceIdentityStateV1::Candidate => candidate_identity(
            workspace_id,
            common_directory_fingerprint,
            worktree_administration_fingerprint,
            root_directory_fingerprint,
            last_validated_root,
        ),
        WorkspaceIdentityStateV1::Bound | WorkspaceIdentityStateV1::UnvalidatedLegacy => {
            durable_identity(
                workspace_id,
                common_directory_fingerprint,
                worktree_administration_fingerprint,
                root_directory_fingerprint,
                last_validated_root,
            )
        }
    }
}

fn candidate_identity(
    workspace_id: WorkspaceId,
    common_directory_fingerprint: Sha256Digest,
    worktree_administration_fingerprint: Sha256Digest,
    root_directory_fingerprint: Sha256Digest,
    last_validated_root: LosslessPathV1,
) -> DurableWorktreeIdentityV1 {
    DurableWorktreeIdentityV1::new_candidate_with_root_directory_fingerprint(
        workspace_id,
        common_directory_fingerprint,
        worktree_administration_fingerprint,
        root_directory_fingerprint,
        last_validated_root,
    )
}

fn durable_identity(
    workspace_id: WorkspaceId,
    common_directory_fingerprint: Sha256Digest,
    worktree_administration_fingerprint: Sha256Digest,
    root_directory_fingerprint: Sha256Digest,
    last_validated_root: LosslessPathV1,
) -> DurableWorktreeIdentityV1 {
    DurableWorktreeIdentityV1::new_with_root_directory_fingerprint(
        workspace_id,
        common_directory_fingerprint,
        worktree_administration_fingerprint,
        root_directory_fingerprint,
        last_validated_root,
    )
}

fn artifact_fingerprint(
    directory: &native::OpenedDirectory,
    role: &'static [u8],
    kind: &crate::WorktreeKindV1,
) -> Result<Sha256Digest, GitResolverErrorV1> {
    native::fingerprint_directory(directory, role, kind).map_err(map_snapshot_change_to_artifact)
}

fn artifact_metadata_changed() -> GitResolverErrorV1 {
    GitResolverErrorV1::Invariant {
        problem: GitInvariantViolationV1::MetadataChangedDuringArtifactHash,
    }
}
fn map_snapshot_change_to_artifact(error: GitResolverErrorV1) -> GitResolverErrorV1 {
    match error {
        GitResolverErrorV1::Invariant {
            problem: GitInvariantViolationV1::MetadataChangedDuringResolution,
        } => artifact_metadata_changed(),
        error => error,
    }
}

fn fresh_workspace_id() -> Result<WorkspaceId, GitResolverErrorV1> {
    WorkspaceId::new(Uuid::new_v4().hyphenated().to_string()).map_err(|_| {
        GitResolverErrorV1::Invariant {
            problem: GitInvariantViolationV1::UnsupportedFilesystemIdentity,
        }
    })
}

fn sha256_digest(hasher: Sha256) -> Result<Sha256Digest, GitResolverErrorV1> {
    let bytes = hasher.finalize();
    let mut rendered = String::with_capacity("sha256:".len() + bytes.len() * 2);
    rendered.push_str("sha256:");
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(rendered, "{byte:02x}");
    }
    Sha256Digest::new(rendered).map_err(|_| GitResolverErrorV1::Invariant {
        problem: GitInvariantViolationV1::UnsupportedFilesystemIdentity,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;
    use std::sync::{Arc, Barrier, Mutex};
    use std::thread;

    static ARTIFACT_HASH_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn create_main(root: &Path) {
        let administration = root.join(".git");
        fs::create_dir_all(administration.join("objects")).expect("objects directory");
        fs::create_dir_all(administration.join("refs")).expect("refs directory");
        fs::write(administration.join("HEAD"), b"ref: refs/heads/main\n").expect("HEAD record");
    }

    fn create_common(common: &Path) {
        fs::create_dir_all(common.join("objects")).expect("objects directory");
        fs::create_dir_all(common.join("refs")).expect("refs directory");
        fs::write(common.join("HEAD"), b"ref: refs/heads/main\n").expect("HEAD record");
    }

    fn write_linked_administration(common: &Path, worktree: &Path, name: &str) {
        let administration = common.join("worktrees").join(name);
        fs::create_dir_all(&administration).expect("administration directory");
        fs::write(administration.join("HEAD"), b"ref: refs/heads/main\n")
            .expect("administration HEAD record");
        fs::write(administration.join("commondir"), b"../..\n").expect("common directory record");
        fs::write(
            administration.join("gitdir"),
            [worktree.join(".git").as_os_str().as_encoded_bytes(), b"\n"].concat(),
        )
        .expect("backlink record");
    }

    fn create_linked(
        worktree: &Path,
        common: &Path,
        name: &str,
    ) -> (std::path::PathBuf, std::path::PathBuf) {
        create_common(common);
        fs::create_dir_all(worktree).expect("worktree directory");
        let worktree = fs::canonicalize(worktree).expect("canonical worktree");
        let common = fs::canonicalize(common).expect("canonical common directory");
        let administration = common.join("worktrees").join(name);
        fs::write(
            worktree.join(".git"),
            [
                b"gitdir: ".as_slice(),
                administration.as_os_str().as_encoded_bytes(),
                b"\n",
            ]
            .concat(),
        )
        .expect("linked marker");
        write_linked_administration(&common, &worktree, name);
        (worktree, common)
    }

    fn assert_linked_replacement_rejected(replace: impl FnOnce(&Path, &Path, &str)) {
        let temporary = tempfile::tempdir().expect("temporary directory");
        let base = fs::canonicalize(temporary.path()).expect("canonical temporary directory");
        let name = "linked";
        let (worktree, common) = create_linked(&base.join("worktree"), &base.join("common"), name);
        let resolver = NativeGitResolverV1::new();
        let validated = resolver
            .resolve_native(selector(&worktree))
            .expect("validated linked worktree");
        let artifact_path = worktree.join("artifact");
        fs::write(&artifact_path, b"original artifact").expect("artifact bytes");
        let artifact = native::lossless_path(&artifact_path).expect("lossless artifact");
        let barrier = Arc::new(Barrier::new(2));
        native::install_artifact_hash_replacement_hook_for_test(
            artifact_path.clone(),
            Arc::clone(&barrier),
        );

        let hash_worktree = validated.clone();
        let hash_artifact = artifact.clone();
        let worker =
            thread::spawn(move || resolver.hash_local_artifact(&hash_worktree, &hash_artifact));

        barrier.wait();
        replace(&worktree, &common, name);
        barrier.wait();

        let result = worker.join().expect("hash worker");
        assert!(matches!(
            result,
            Err(GitResolverErrorV1::Invariant {
                problem: GitInvariantViolationV1::MetadataChangedDuringArtifactHash
            })
        ));
        assert_eq!(
            fs::read(&artifact_path).expect("artifact bytes"),
            b"original artifact"
        );
    }

    fn selector(path: &Path) -> WorktreeSelectorV1 {
        WorktreeSelectorV1::new(
            crate::WORKTREE_SELECTOR_VERSION_V1,
            None,
            native::lossless_path(path).expect("lossless selector"),
        )
        .expect("valid selector")
    }

    #[test]
    fn snapshot_changes_translate_to_artifact_metadata_changes() {
        let io = GitResolverErrorV1::Io {
            operation: GitReadOperationV1::ReadGitDirectory,
        };
        let representation = GitResolverErrorV1::Representation {
            problem: crate::GitRepresentationProblemV1::UnsupportedRepositoryLayout,
        };
        assert_eq!(map_snapshot_change_to_artifact(io.clone()), io);
        assert_eq!(
            map_snapshot_change_to_artifact(representation.clone()),
            representation
        );
        assert!(matches!(
            map_snapshot_change_to_artifact(GitResolverErrorV1::Invariant {
                problem: GitInvariantViolationV1::MetadataChangedDuringResolution,
            }),
            GitResolverErrorV1::Invariant {
                problem: GitInvariantViolationV1::MetadataChangedDuringArtifactHash
            }
        ));
    }

    #[test]
    fn linked_worktree_graph_replacements_are_rejected_after_hashing() {
        let _hook_guard = ARTIFACT_HASH_TEST_LOCK
            .lock()
            .expect("artifact hash test lock");

        assert_linked_replacement_rejected(|worktree, common, name| {
            let retired = common.with_extension("retired");
            fs::rename(common, &retired).expect("retire common directory");
            create_common(common);
            write_linked_administration(common, worktree, name);
        });
        assert_linked_replacement_rejected(|worktree, common, name| {
            let administration = common.join("worktrees").join(name);
            fs::rename(&administration, administration.with_extension("retired"))
                .expect("retire administration directory");
            write_linked_administration(common, worktree, name);
        });
        assert_linked_replacement_rejected(|worktree, _, _| {
            let marker = worktree.join(".git");
            let bytes = fs::read(&marker).expect("marker bytes");
            fs::rename(&marker, marker.with_extension("retired")).expect("retire marker");
            fs::write(&marker, bytes).expect("replacement marker");
        });
        assert_linked_replacement_rejected(|_, common, name| {
            let commondir = common.join("worktrees").join(name).join("commondir");
            let bytes = fs::read(&commondir).expect("common directory record");
            fs::rename(&commondir, commondir.with_extension("retired"))
                .expect("retire common directory record");
            fs::write(&commondir, bytes).expect("replacement common directory record");
        });
        assert_linked_replacement_rejected(|_, common, name| {
            let backlink = common.join("worktrees").join(name).join("gitdir");
            let bytes = fs::read(&backlink).expect("backlink record");
            fs::rename(&backlink, backlink.with_extension("retired"))
                .expect("retire backlink record");
            fs::write(&backlink, bytes).expect("replacement backlink record");
        });
    }
    #[test]
    fn synchronized_post_hash_root_replacement_is_rejected() {
        let _hook_guard = ARTIFACT_HASH_TEST_LOCK
            .lock()
            .expect("artifact hash test lock");
        let temporary = tempfile::tempdir().expect("temporary directory");
        let worktree = temporary.path().join("worktree");
        create_main(&worktree);
        let worktree = fs::canonicalize(&worktree).expect("canonical worktree");
        let artifact = worktree.join("artifact");
        fs::write(&artifact, b"original artifact").expect("original artifact");

        let resolver = NativeGitResolverV1::new();
        let validated = resolver
            .resolve_native(selector(&worktree))
            .expect("validated worktree");
        let artifact = native::lossless_path(&artifact).expect("lossless artifact");
        let barrier = Arc::new(Barrier::new(2));
        native::install_artifact_hash_replacement_hook_for_test(
            worktree.join("artifact"),
            Arc::clone(&barrier),
        );

        let hash_worktree = validated.clone();
        let hash_artifact = artifact.clone();
        let worker =
            thread::spawn(move || resolver.hash_local_artifact(&hash_worktree, &hash_artifact));

        barrier.wait();
        let retired = temporary.path().join("retired");
        fs::rename(&worktree, &retired).expect("retire original root");
        create_main(&worktree);
        fs::write(worktree.join("artifact"), b"replacement artifact")
            .expect("replacement artifact");
        barrier.wait();

        let result = worker.join().expect("hash worker");
        assert!(matches!(
            result,
            Err(GitResolverErrorV1::Invariant {
                problem: GitInvariantViolationV1::MetadataChangedDuringArtifactHash
            })
        ));
        assert_eq!(
            fs::read(worktree.join("artifact")).expect("replacement bytes"),
            b"replacement artifact"
        );
    }

    #[test]
    fn artifact_hash_hook_ignores_unrelated_bounded_reads() {
        let _hook_guard = ARTIFACT_HASH_TEST_LOCK
            .lock()
            .expect("artifact hash test lock");
        let temporary = tempfile::tempdir().expect("temporary directory");
        let root = temporary.path().join("worktree");
        create_main(&root);
        let root = fs::canonicalize(root).expect("canonical root");
        fs::write(root.join("artifact"), b"artifact").expect("artifact bytes");
        fs::write(root.join("procedure.yaml"), b"procedure").expect("procedure bytes");
        let resolver = NativeGitResolverV1::new();
        let worktree = resolver.resolve_native(selector(&root)).expect("worktree");
        let source = native::lossless_path(&root.join("procedure.yaml")).expect("source path");
        let barrier = Arc::new(Barrier::new(2));
        native::install_artifact_hash_replacement_hook_for_test(
            root.join("artifact"),
            Arc::clone(&barrier),
        );
        let (sender, receiver) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            let result = resolver.read_bounded_local_file(&worktree, &source, 128);
            sender.send(()).expect("completion signal");
            result
        });
        let finished = receiver
            .recv_timeout(std::time::Duration::from_millis(250))
            .is_ok();
        if !finished {
            barrier.wait();
            barrier.wait();
        }
        assert!(worker.join().expect("bounded reader").is_ok());
        native::clear_artifact_hash_replacement_hook_for_test();
        assert!(
            finished,
            "an unrelated bounded read consumed the artifact hash hook"
        );
    }

    #[test]
    fn bounded_local_file_read_rejects_oversize_and_symlink_sources() {
        let temporary = tempfile::tempdir().expect("temporary directory");
        let worktree = temporary.path().join("worktree");
        create_main(&worktree);
        let worktree = fs::canonicalize(&worktree).expect("canonical worktree");
        let source = worktree.join("procedure.yaml");
        fs::write(&source, b"stable procedure bytes").expect("procedure bytes");

        let resolver = NativeGitResolverV1::new();
        let validated = resolver
            .resolve_native(selector(&worktree))
            .expect("validated worktree");
        let source_path = native::lossless_path(&source).expect("lossless procedure path");
        let read = resolver
            .read_bounded_local_file(&validated, &source_path, 64)
            .expect("bounded regular file");
        assert_eq!(read.bytes(), b"stable procedure bytes");
        assert_eq!(read.canonical_path(), &source_path);

        assert!(matches!(
            resolver.read_bounded_local_file(&validated, &source_path, 4),
            Err(GitResolverErrorV1::Representation {
                problem: crate::GitRepresentationProblemV1::LocalFileTooLarge
            })
        ));

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&source, worktree.join("linked.yaml"))
                .expect("procedure symlink");
            let linked =
                native::lossless_path(&worktree.join("linked.yaml")).expect("lossless linked path");
            assert!(
                resolver
                    .read_bounded_local_file(&validated, &linked, 64)
                    .is_err()
            );
        }
    }

    #[test]
    fn bounded_local_file_read_rejects_a_stale_replaced_root() {
        let temporary = tempfile::tempdir().expect("temporary directory");
        let worktree = temporary.path().join("worktree");
        create_main(&worktree);
        let worktree = fs::canonicalize(&worktree).expect("canonical worktree");
        fs::write(worktree.join("procedure.yaml"), b"original procedure")
            .expect("original procedure");
        let resolver = NativeGitResolverV1::new();
        let validated = resolver
            .resolve_native(selector(&worktree))
            .expect("validated worktree");
        let source = native::lossless_path(&worktree.join("procedure.yaml"))
            .expect("lossless procedure path");

        let retired = temporary.path().join("retired");
        fs::rename(&worktree, &retired).expect("retire original worktree");
        create_main(&worktree);
        fs::write(worktree.join("procedure.yaml"), b"replacement procedure")
            .expect("replacement procedure");

        assert!(matches!(
            resolver.read_bounded_local_file(&validated, &source, 64),
            Err(GitResolverErrorV1::Invariant {
                problem: GitInvariantViolationV1::MetadataChangedDuringArtifactHash
            })
        ));
    }

    #[test]
    fn synchronized_bounded_read_rejects_post_open_root_replacement() {
        let _hook_guard = ARTIFACT_HASH_TEST_LOCK
            .lock()
            .expect("artifact hash test lock");
        let temporary = tempfile::tempdir().expect("temporary directory");
        let worktree = temporary.path().join("worktree");
        create_main(&worktree);
        let worktree = fs::canonicalize(&worktree).expect("canonical worktree");
        fs::write(worktree.join("procedure.yaml"), b"original procedure")
            .expect("original procedure");

        let resolver = NativeGitResolverV1::new();
        let validated = resolver
            .resolve_native(selector(&worktree))
            .expect("validated worktree");
        let source = native::lossless_path(&worktree.join("procedure.yaml"))
            .expect("lossless procedure path");
        let barrier = Arc::new(Barrier::new(2));
        native::install_artifact_hash_replacement_hook_for_test(
            worktree.join("procedure.yaml"),
            Arc::clone(&barrier),
        );

        let worker =
            thread::spawn(move || resolver.read_bounded_local_file(&validated, &source, 64));
        barrier.wait();
        let retired = temporary.path().join("retired");
        fs::rename(&worktree, &retired).expect("retire original worktree");
        create_main(&worktree);
        fs::write(worktree.join("procedure.yaml"), b"replacement procedure")
            .expect("replacement procedure");
        barrier.wait();

        assert!(matches!(
            worker.join().expect("read worker"),
            Err(GitResolverErrorV1::Invariant {
                problem: GitInvariantViolationV1::MetadataChangedDuringArtifactHash
            })
        ));
    }

    #[test]
    fn dirws002_synchronized_directory_artifact_hash_rejects_post_open_root_replacement() {
        let _hook_guard = ARTIFACT_HASH_TEST_LOCK
            .lock()
            .expect("artifact hash test lock");
        let temporary = tempfile::tempdir().expect("temporary directory");
        let dir_root = temporary.path().join("standalone");
        fs::create_dir_all(&dir_root).expect("standalone directory");
        let dir_root = fs::canonicalize(&dir_root).expect("canonical directory");
        let artifact_file = dir_root.join("evidence.txt");
        fs::write(&artifact_file, b"original directory evidence").expect("evidence bytes");

        let resolver = NativeGitResolverV1::new();
        let validated = resolver
            .resolve_directory(selector(&dir_root))
            .expect("validated directory workspace");
        let artifact = native::lossless_path(&artifact_file).expect("lossless artifact path");
        let barrier = Arc::new(Barrier::new(2));
        native::install_artifact_hash_replacement_hook_for_test(
            artifact_file.clone(),
            Arc::clone(&barrier),
        );

        let worker =
            thread::spawn(move || resolver.hash_directory_local_artifact(&validated, &artifact));
        barrier.wait();
        let retired = temporary.path().join("retired-standalone");
        fs::rename(&dir_root, &retired).expect("retire original directory");
        fs::create_dir_all(&dir_root).expect("replacement directory");
        fs::write(
            dir_root.join("evidence.txt"),
            b"replaced directory evidence",
        )
        .expect("replacement evidence");
        barrier.wait();

        assert!(matches!(
            worker.join().expect("hash worker"),
            Err(GitResolverErrorV1::Invariant {
                problem: GitInvariantViolationV1::MetadataChangedDuringArtifactHash
            })
        ));
    }

    #[test]
    fn dirws002_synchronized_directory_bounded_read_rejects_concurrent_ancestor_git_creation() {
        let _hook_guard = ARTIFACT_HASH_TEST_LOCK
            .lock()
            .expect("artifact hash test lock");
        let temporary = tempfile::tempdir().expect("temporary directory");
        let parent = temporary.path().join("parent");
        let dir_root = parent.join("standalone");
        fs::create_dir_all(&dir_root).expect("standalone directory");
        let parent = fs::canonicalize(&parent).expect("canonical parent");
        let dir_root = fs::canonicalize(&dir_root).expect("canonical directory");
        let config_file = dir_root.join("note.yaml");
        fs::write(&config_file, b"original note bytes").expect("note bytes");

        let resolver = NativeGitResolverV1::new();
        let validated = resolver
            .resolve_directory(selector(&dir_root))
            .expect("validated directory workspace");
        let note_path = native::lossless_path(&config_file).expect("lossless note path");
        let barrier = Arc::new(Barrier::new(2));
        native::install_artifact_hash_replacement_hook_for_test(
            config_file.clone(),
            Arc::clone(&barrier),
        );

        let worker = thread::spawn(move || {
            resolver.read_bounded_directory_local_file(&validated, &note_path, 64)
        });
        barrier.wait();
        create_main(&parent);
        barrier.wait();

        assert!(matches!(
            worker.join().expect("read worker"),
            Err(GitResolverErrorV1::Invariant {
                problem: GitInvariantViolationV1::MetadataChangedDuringArtifactHash
            })
        ));
    }
}
