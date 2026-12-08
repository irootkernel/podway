#![forbid(unsafe_code)]

//! Read-only Git worktree resolution contract for Podway.
//!
//! The contract carries encoded native path bytes alongside bounded diagnostic
//! display strings. It deliberately exposes no Git mutation operation.

use podway_core::{Sha256Digest, WorkspaceId, WorkspaceKindV1};
use std::fs::File;
use std::path::Path;
use std::sync::Arc;

mod layout;
mod native;
mod resolver;

#[cfg(feature = "test-support")]
pub mod test_support;

pub use layout::{
    DirectoryWorkspaceLayoutReportV1, WorkspaceLayoutElementStatusV1, WorkspaceLayoutInitializerV1,
    WorkspaceLayoutReportV1,
};
pub use native::{canonicalize_directory_selector_v1, observe_local_artifact_presence_v1};
pub use resolver::NativeGitResolverV1;

pub const WORKTREE_SELECTOR_VERSION_V1: u16 = 1;
pub const MAX_SELECTOR_COMPONENT_BYTES_V1: usize = 16 * 1024;
pub const MAX_INTERMEDIATE_PODWAY_CANDIDATES_V1: usize = MAX_SELECTOR_COMPONENT_BYTES_V1 / 64;

/// Resolves one selector into a verified, non-bare Git worktree or standalone directory workspace.
pub trait GitResolverContractV1: Send + Sync {
    fn resolve(
        &self,
        selector: WorktreeSelectorV1,
    ) -> Result<ValidatedWorktreeV1, GitResolveErrorV1>;

    fn resolve_directory(
        &self,
        _selector: WorktreeSelectorV1,
    ) -> Result<ValidatedDirectoryWorkspaceV1, GitResolveErrorV1> {
        Err(GitResolveErrorV1::Representation {
            problem: GitRepresentationProblemV1::UnsupportedRepositoryLayout,
        })
    }
}

/// One no-follow observation of a canonical local path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocalPathPresenceV1 {
    Present,
    Missing,
}

/// An unpadded base64url encoding of canonical, absolute local native path bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Base64UrlPathBytesV1(String);

impl Base64UrlPathBytesV1 {
    pub fn from_raw_bytes(value: impl AsRef<[u8]>) -> Result<Self, SelectorValidationErrorV1> {
        let value = value.as_ref();
        validate_path_bytes(value)?;
        let encoded = encode_base64url(value);
        validate_component_size(&encoded, "path_bytes_base64url")?;
        Ok(Self(encoded))
    }

    pub fn new(value: impl Into<String>) -> Result<Self, SelectorValidationErrorV1> {
        let value = value.into();
        validate_component_size(&value, "path_bytes_base64url")?;
        let decoded = decode_base64url(&value)?;
        validate_path_bytes(&decoded)?;
        if encode_base64url(&decoded) != value {
            return Err(SelectorValidationErrorV1::NonCanonicalBase64Url);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn decode(&self) -> Result<Vec<u8>, SelectorValidationErrorV1> {
        decode_base64url(&self.0)
    }
}

/// Bounded UTF-8 path text intended only for local diagnostics.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiagnosticPathDisplayV1(String);

impl DiagnosticPathDisplayV1 {
    pub fn new(value: impl Into<String>) -> Result<Self, SelectorValidationErrorV1> {
        let value = value.into();
        if value.is_empty() {
            return Err(SelectorValidationErrorV1::EmptyDisplay);
        }
        if value.as_bytes().contains(&0) {
            return Err(SelectorValidationErrorV1::NulInDisplay);
        }
        validate_component_size(&value, "display")?;
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One canonical, absolute local native path represented without UTF-8 loss and with a diagnostic display.
/// Equality is based only on native path bytes; diagnostic display text is never identity.
#[derive(Clone, Debug)]
pub struct LosslessPathV1 {
    path_bytes_base64url: Base64UrlPathBytesV1,
    display: DiagnosticPathDisplayV1,
}

impl LosslessPathV1 {
    pub fn from_raw_bytes(
        path_bytes: impl AsRef<[u8]>,
        display: DiagnosticPathDisplayV1,
    ) -> Result<Self, SelectorValidationErrorV1> {
        Ok(Self {
            path_bytes_base64url: Base64UrlPathBytesV1::from_raw_bytes(path_bytes)?,
            display,
        })
    }

    pub fn from_base64url(
        path_bytes_base64url: Base64UrlPathBytesV1,
        display: DiagnosticPathDisplayV1,
    ) -> Self {
        Self {
            path_bytes_base64url,
            display,
        }
    }

    pub fn path_bytes_base64url(&self) -> &Base64UrlPathBytesV1 {
        &self.path_bytes_base64url
    }

    pub fn display(&self) -> &DiagnosticPathDisplayV1 {
        &self.display
    }

    pub fn decode_path_bytes(&self) -> Result<Vec<u8>, SelectorValidationErrorV1> {
        self.path_bytes_base64url.decode()
    }

    fn same_canonical_path(&self, other: &Self) -> bool {
        self.path_bytes_base64url.as_str() == other.path_bytes_base64url.as_str()
    }
}
impl PartialEq for LosslessPathV1 {
    fn eq(&self, other: &Self) -> bool {
        self.path_bytes_base64url == other.path_bytes_base64url
    }
}

impl Eq for LosslessPathV1 {}

/// Git and Podway identity whose binding state is explicit at the Git/store boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DurableWorktreeIdentityV1 {
    workspace_id: WorkspaceId,
    common_directory_fingerprint: Sha256Digest,
    worktree_administration_fingerprint: Sha256Digest,
    root_directory_fingerprint: Option<Sha256Digest>,
    last_validated_root: LosslessPathV1,
    state: WorkspaceIdentityStateV1,
}

/// Whether a Git identity is a store-bound durable value or only a fresh candidate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorkspaceIdentityStateV1 {
    /// A fresh UUID candidate that must be atomically bound by the store.
    Candidate,
    /// A root-evidenced identity supplied from a durable store binding.
    Bound,
    /// A source-compatible identity that lacks the evidence required for validation.
    UnvalidatedLegacy,
}

impl DurableWorktreeIdentityV1 {
    /// Constructs a source-compatible identity that must be revalidated before use.
    pub fn new(
        workspace_id: WorkspaceId,
        common_directory_fingerprint: Sha256Digest,
        worktree_administration_fingerprint: Sha256Digest,
        last_validated_root: LosslessPathV1,
    ) -> Self {
        Self {
            workspace_id,
            common_directory_fingerprint,
            worktree_administration_fingerprint,
            root_directory_fingerprint: None,
            last_validated_root,
            state: WorkspaceIdentityStateV1::UnvalidatedLegacy,
        }
    }

    /// Constructs a store-bound identity with canonical root-path evidence.
    pub fn new_with_root_directory_fingerprint(
        workspace_id: WorkspaceId,
        common_directory_fingerprint: Sha256Digest,
        worktree_administration_fingerprint: Sha256Digest,
        root_directory_fingerprint: Sha256Digest,
        last_validated_root: LosslessPathV1,
    ) -> Self {
        Self {
            workspace_id,
            common_directory_fingerprint,
            worktree_administration_fingerprint,
            root_directory_fingerprint: Some(root_directory_fingerprint),
            last_validated_root,
            state: WorkspaceIdentityStateV1::Bound,
        }
    }

    pub(crate) fn new_candidate_with_root_directory_fingerprint(
        workspace_id: WorkspaceId,
        common_directory_fingerprint: Sha256Digest,
        worktree_administration_fingerprint: Sha256Digest,
        root_directory_fingerprint: Sha256Digest,
        last_validated_root: LosslessPathV1,
    ) -> Self {
        Self {
            workspace_id,
            common_directory_fingerprint,
            worktree_administration_fingerprint,
            root_directory_fingerprint: Some(root_directory_fingerprint),
            last_validated_root,
            state: WorkspaceIdentityStateV1::Candidate,
        }
    }

    pub fn workspace_id(&self) -> &WorkspaceId {
        &self.workspace_id
    }

    pub fn common_directory_fingerprint(&self) -> &Sha256Digest {
        &self.common_directory_fingerprint
    }

    pub fn worktree_administration_fingerprint(&self) -> &Sha256Digest {
        &self.worktree_administration_fingerprint
    }

    /// Returns canonical root-path evidence when the identity was produced natively.
    pub fn root_directory_fingerprint(&self) -> Option<&Sha256Digest> {
        self.root_directory_fingerprint.as_ref()
    }

    /// Returns whether this identity is a fresh candidate or a store-bound value.
    pub fn state(&self) -> &WorkspaceIdentityStateV1 {
        &self.state
    }

    /// Returns true only after the workspace UUID has been atomically bound by the store.
    pub fn is_store_bound(&self) -> bool {
        self.state == WorkspaceIdentityStateV1::Bound
    }

    pub fn last_validated_root(&self) -> &LosslessPathV1 {
        &self.last_validated_root
    }
}

/// Standalone directory workspace identity bound to a canonical root path digest.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DurableDirectoryIdentityV1 {
    workspace_id: WorkspaceId,
    directory_root_identity: Sha256Digest,
    last_validated_root: LosslessPathV1,
    state: WorkspaceIdentityStateV1,
}

impl DurableDirectoryIdentityV1 {
    /// Constructs a store-bound standalone directory identity.
    pub fn new(
        workspace_id: WorkspaceId,
        directory_root_identity: Sha256Digest,
        last_validated_root: LosslessPathV1,
    ) -> Self {
        Self {
            workspace_id,
            directory_root_identity,
            last_validated_root,
            state: WorkspaceIdentityStateV1::Bound,
        }
    }

    pub(crate) fn new_candidate(
        workspace_id: WorkspaceId,
        directory_root_identity: Sha256Digest,
        last_validated_root: LosslessPathV1,
    ) -> Self {
        Self {
            workspace_id,
            directory_root_identity,
            last_validated_root,
            state: WorkspaceIdentityStateV1::Candidate,
        }
    }

    pub fn workspace_id(&self) -> &WorkspaceId {
        &self.workspace_id
    }

    pub const fn workspace_kind(&self) -> WorkspaceKindV1 {
        WorkspaceKindV1::Directory
    }

    pub fn directory_root_identity(&self) -> &Sha256Digest {
        &self.directory_root_identity
    }

    pub fn last_validated_root(&self) -> &LosslessPathV1 {
        &self.last_validated_root
    }

    pub fn state(&self) -> &WorkspaceIdentityStateV1 {
        &self.state
    }

    pub fn is_store_bound(&self) -> bool {
        self.state == WorkspaceIdentityStateV1::Bound
    }
}

/// Discriminated durable workspace identity for either a Git worktree or a standalone directory.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DurableWorkspaceIdentityV1 {
    GitWorktree(DurableWorktreeIdentityV1),
    Directory(DurableDirectoryIdentityV1),
}

impl DurableWorkspaceIdentityV1 {
    pub fn workspace_id(&self) -> &WorkspaceId {
        match self {
            Self::GitWorktree(identity) => identity.workspace_id(),
            Self::Directory(identity) => identity.workspace_id(),
        }
    }

    pub const fn workspace_kind(&self) -> WorkspaceKindV1 {
        match self {
            Self::GitWorktree(_) => WorkspaceKindV1::GitWorktree,
            Self::Directory(_) => WorkspaceKindV1::Directory,
        }
    }

    pub fn last_validated_root(&self) -> &LosslessPathV1 {
        match self {
            Self::GitWorktree(identity) => identity.last_validated_root(),
            Self::Directory(identity) => identity.last_validated_root(),
        }
    }

    pub fn state(&self) -> &WorkspaceIdentityStateV1 {
        match self {
            Self::GitWorktree(identity) => identity.state(),
            Self::Directory(identity) => identity.state(),
        }
    }

    pub fn is_store_bound(&self) -> bool {
        match self {
            Self::GitWorktree(identity) => identity.is_store_bound(),
            Self::Directory(identity) => identity.is_store_bound(),
        }
    }
}

/// Versioned resolver input with an optional previously durable identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorktreeSelectorV1 {
    version: u16,
    durable_identity: Option<DurableWorkspaceIdentityV1>,
    path: LosslessPathV1,
}

impl WorktreeSelectorV1 {
    pub fn new(
        version: u16,
        durable_identity: Option<DurableWorktreeIdentityV1>,
        path: LosslessPathV1,
    ) -> Result<Self, SelectorValidationErrorV1> {
        Self::new_with_workspace_identity(
            version,
            durable_identity.map(DurableWorkspaceIdentityV1::GitWorktree),
            path,
        )
    }

    pub fn new_directory(
        version: u16,
        durable_identity: Option<DurableDirectoryIdentityV1>,
        path: LosslessPathV1,
    ) -> Result<Self, SelectorValidationErrorV1> {
        Self::new_with_workspace_identity(
            version,
            durable_identity.map(DurableWorkspaceIdentityV1::Directory),
            path,
        )
    }

    pub fn new_with_workspace_identity(
        version: u16,
        durable_identity: Option<DurableWorkspaceIdentityV1>,
        path: LosslessPathV1,
    ) -> Result<Self, SelectorValidationErrorV1> {
        if version != WORKTREE_SELECTOR_VERSION_V1 {
            return Err(SelectorValidationErrorV1::UnsupportedVersion { found: version });
        }
        Ok(Self {
            version,
            durable_identity,
            path,
        })
    }

    pub fn version(&self) -> u16 {
        self.version
    }

    pub fn durable_identity(&self) -> Option<&DurableWorktreeIdentityV1> {
        match &self.durable_identity {
            Some(DurableWorkspaceIdentityV1::GitWorktree(identity)) => Some(identity),
            _ => None,
        }
    }

    pub fn directory_durable_identity(&self) -> Option<&DurableDirectoryIdentityV1> {
        match &self.durable_identity {
            Some(DurableWorkspaceIdentityV1::Directory(identity)) => Some(identity),
            _ => None,
        }
    }

    pub fn workspace_durable_identity(&self) -> Option<&DurableWorkspaceIdentityV1> {
        self.durable_identity.as_ref()
    }

    pub fn path(&self) -> &LosslessPathV1 {
        &self.path
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorktreeKindV1 {
    Main,
    Linked,
}

/// Canonical native roots discovered from validated Git administrative metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorktreeRootsV1 {
    worktree_root: LosslessPathV1,
    common_directory_root: LosslessPathV1,
    worktree_administration_root: LosslessPathV1,
}

impl WorktreeRootsV1 {
    pub fn new(
        worktree_root: LosslessPathV1,
        common_directory_root: LosslessPathV1,
        worktree_administration_root: LosslessPathV1,
    ) -> Self {
        Self {
            worktree_root,
            common_directory_root,
            worktree_administration_root,
        }
    }

    pub fn worktree_root(&self) -> &LosslessPathV1 {
        &self.worktree_root
    }

    pub fn common_directory_root(&self) -> &LosslessPathV1 {
        &self.common_directory_root
    }

    pub fn worktree_administration_root(&self) -> &LosslessPathV1 {
        &self.worktree_administration_root
    }
}

/// Filesystem boundaries established during worktree validation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContainmentMetadataV1 {
    workspace_root: LosslessPathV1,
    podway_directory: LosslessPathV1,
    runtime_directory: LosslessPathV1,
}

impl ContainmentMetadataV1 {
    pub fn new(
        workspace_root: LosslessPathV1,
        podway_directory: LosslessPathV1,
        runtime_directory: LosslessPathV1,
    ) -> Self {
        Self {
            workspace_root,
            podway_directory,
            runtime_directory,
        }
    }

    pub fn workspace_root(&self) -> &LosslessPathV1 {
        &self.workspace_root
    }

    pub fn podway_directory(&self) -> &LosslessPathV1 {
        &self.podway_directory
    }

    pub fn runtime_directory(&self) -> &LosslessPathV1 {
        &self.runtime_directory
    }
}

/// Read-only evidence of relocation from a previously bound worktree root.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorktreeMoveMetadataV1 {
    previous_root: Option<LosslessPathV1>,
    current_root: LosslessPathV1,
}

impl WorktreeMoveMetadataV1 {
    pub fn stationary(current_root: LosslessPathV1) -> Self {
        Self {
            previous_root: None,
            current_root,
        }
    }

    pub fn relocated(
        previous_root: LosslessPathV1,
        current_root: LosslessPathV1,
    ) -> Result<Self, ValidatedWorktreeValidationErrorV1> {
        if previous_root.same_canonical_path(&current_root) {
            return Err(ValidatedWorktreeValidationErrorV1::RelocationWithoutRootChange);
        }
        Ok(Self {
            previous_root: Some(previous_root),
            current_root,
        })
    }

    pub fn previous_root(&self) -> Option<&LosslessPathV1> {
        self.previous_root.as_ref()
    }

    pub fn current_root(&self) -> &LosslessPathV1 {
        &self.current_root
    }

    pub fn relocated_from_prior_root(&self) -> bool {
        self.previous_root.is_some()
    }
}

/// Complete result of read-only Git discovery and validation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ValidatedWorktreeV1 {
    identity: DurableWorktreeIdentityV1,
    object_evidence: TransientWorktreeEvidenceV1,
    roots: WorktreeRootsV1,
    kind: WorktreeKindV1,
    containment: ContainmentMetadataV1,
    move_metadata: WorktreeMoveMetadataV1,
}

/// Request-local object evidence is deliberately separate from durable workspace identity.
/// Native observations retain the original descriptors only while a resolution value remains
/// request-local. Long-lived snapshots and manually constructed values carry no object evidence.
#[derive(Clone)]
pub(crate) enum TransientWorktreeEvidenceV1 {
    Unavailable,
    Native {
        root: Sha256Digest,
        common: Sha256Digest,
        administration: Sha256Digest,
        _held_directories: Arc<[File; 3]>,
    },
}

impl std::fmt::Debug for TransientWorktreeEvidenceV1 {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable => formatter.write_str("TransientWorktreeEvidenceV1::Unavailable"),
            Self::Native {
                root,
                common,
                administration,
                ..
            } => formatter
                .debug_struct("TransientWorktreeEvidenceV1::Native")
                .field("root", root)
                .field("common", common)
                .field("administration", administration)
                .finish_non_exhaustive(),
        }
    }
}

impl PartialEq for TransientWorktreeEvidenceV1 {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Unavailable, Self::Unavailable) => true,
            (
                Self::Native {
                    root,
                    common,
                    administration,
                    ..
                },
                Self::Native {
                    root: other_root,
                    common: other_common,
                    administration: other_administration,
                    ..
                },
            ) => {
                root == other_root
                    && common == other_common
                    && administration == other_administration
            }
            _ => false,
        }
    }
}

impl Eq for TransientWorktreeEvidenceV1 {}

impl TransientWorktreeEvidenceV1 {
    pub(crate) fn native(
        root: Sha256Digest,
        common: Sha256Digest,
        administration: Sha256Digest,
        held_directories: [File; 3],
    ) -> Self {
        Self::Native {
            root,
            common,
            administration,
            _held_directories: Arc::new(held_directories),
        }
    }

    fn root(&self) -> Option<&Sha256Digest> {
        match self {
            Self::Unavailable => None,
            Self::Native { root, .. } => Some(root),
        }
    }

    fn common(&self) -> Option<&Sha256Digest> {
        match self {
            Self::Unavailable => None,
            Self::Native { common, .. } => Some(common),
        }
    }

    fn administration(&self) -> Option<&Sha256Digest> {
        match self {
            Self::Unavailable => None,
            Self::Native { administration, .. } => Some(administration),
        }
    }

    fn same_native(&self, other: &Self) -> bool {
        matches!((self, other), (Self::Native { .. }, Self::Native { .. })) && self == other
    }
}

impl ValidatedWorktreeV1 {
    pub fn new(
        identity: DurableWorktreeIdentityV1,
        roots: WorktreeRootsV1,
        kind: WorktreeKindV1,
        containment: ContainmentMetadataV1,
        move_metadata: WorktreeMoveMetadataV1,
    ) -> Result<Self, ValidatedWorktreeValidationErrorV1> {
        Self::new_with_object_evidence(
            identity,
            TransientWorktreeEvidenceV1::Unavailable,
            roots,
            kind,
            containment,
            move_metadata,
        )
    }

    pub(crate) fn new_with_object_evidence(
        identity: DurableWorktreeIdentityV1,
        object_evidence: TransientWorktreeEvidenceV1,
        roots: WorktreeRootsV1,
        kind: WorktreeKindV1,
        containment: ContainmentMetadataV1,
        move_metadata: WorktreeMoveMetadataV1,
    ) -> Result<Self, ValidatedWorktreeValidationErrorV1> {
        if identity.root_directory_fingerprint().is_none() {
            return Err(ValidatedWorktreeValidationErrorV1::MissingRootDirectoryFingerprint);
        }
        if identity.state() == &WorkspaceIdentityStateV1::UnvalidatedLegacy {
            return Err(ValidatedWorktreeValidationErrorV1::UnvalidatedLegacyIdentity);
        }
        if !identity
            .last_validated_root()
            .same_canonical_path(roots.worktree_root())
        {
            return Err(ValidatedWorktreeValidationErrorV1::IdentityRootMismatch);
        }
        if !containment
            .workspace_root()
            .same_canonical_path(roots.worktree_root())
        {
            return Err(ValidatedWorktreeValidationErrorV1::ContainmentRootMismatch);
        }
        if !has_exact_containment_path(
            roots.worktree_root(),
            containment.podway_directory(),
            b".podway",
        ) {
            return Err(ValidatedWorktreeValidationErrorV1::PodwayDirectoryOutsideWorkspace);
        }
        if !has_exact_containment_path(
            roots.worktree_root(),
            containment.runtime_directory(),
            b".podway/runtime",
        ) {
            return Err(ValidatedWorktreeValidationErrorV1::RuntimeDirectoryOutsidePodway);
        }
        if !move_metadata
            .current_root()
            .same_canonical_path(roots.worktree_root())
        {
            return Err(ValidatedWorktreeValidationErrorV1::MoveRootMismatch);
        }
        Ok(Self {
            identity,
            object_evidence,
            roots,
            kind,
            containment,
            move_metadata,
        })
    }

    pub fn identity(&self) -> &DurableWorktreeIdentityV1 {
        &self.identity
    }

    pub(crate) fn root_object_evidence(&self) -> Option<&Sha256Digest> {
        self.object_evidence.root()
    }

    pub(crate) fn common_object_evidence(&self) -> Option<&Sha256Digest> {
        self.object_evidence.common()
    }

    pub(crate) fn administration_object_evidence(&self) -> Option<&Sha256Digest> {
        self.object_evidence.administration()
    }

    /// Returns true only for two native observations of the same request-local filesystem objects.
    pub fn same_transient_object_evidence(&self, other: &Self) -> bool {
        self.object_evidence.same_native(&other.object_evidence)
    }

    /// Returns a long-lived structural snapshot with every retained filesystem descriptor removed.
    ///
    /// The result remains suitable for durable identity and layout comparison, but it must never
    /// be used as request-local replacement-race evidence.
    pub fn long_lived_snapshot(&self) -> Self {
        let mut snapshot = self.clone();
        snapshot.object_evidence = TransientWorktreeEvidenceV1::Unavailable;
        snapshot
    }

    pub fn roots(&self) -> &WorktreeRootsV1 {
        &self.roots
    }

    pub fn kind(&self) -> &WorktreeKindV1 {
        &self.kind
    }

    pub fn containment(&self) -> &ContainmentMetadataV1 {
        &self.containment
    }

    pub fn move_metadata(&self) -> &WorktreeMoveMetadataV1 {
        &self.move_metadata
    }
}

/// Complete result of read-only standalone directory workspace validation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ValidatedDirectoryWorkspaceV1 {
    identity: DurableDirectoryIdentityV1,
    object_evidence: TransientDirectoryEvidenceV1,
    root: LosslessPathV1,
    containment: ContainmentMetadataV1,
}

#[derive(Clone)]
pub(crate) enum TransientDirectoryEvidenceV1 {
    Unavailable,
    Native {
        root: Sha256Digest,
        _held_root: Arc<File>,
    },
}

impl std::fmt::Debug for TransientDirectoryEvidenceV1 {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable => formatter.write_str("TransientDirectoryEvidenceV1::Unavailable"),
            Self::Native { root, .. } => formatter
                .debug_struct("TransientDirectoryEvidenceV1::Native")
                .field("root", root)
                .finish_non_exhaustive(),
        }
    }
}

impl PartialEq for TransientDirectoryEvidenceV1 {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Unavailable, Self::Unavailable) => true,
            (Self::Native { root, .. }, Self::Native { root: other, .. }) => root == other,
            _ => false,
        }
    }
}

impl Eq for TransientDirectoryEvidenceV1 {}

impl TransientDirectoryEvidenceV1 {
    pub(crate) fn native(root: Sha256Digest, held_root: File) -> Self {
        Self::Native {
            root,
            _held_root: Arc::new(held_root),
        }
    }

    fn root(&self) -> Option<&Sha256Digest> {
        match self {
            Self::Unavailable => None,
            Self::Native { root, .. } => Some(root),
        }
    }

    fn same_native(&self, other: &Self) -> bool {
        matches!((self, other), (Self::Native { .. }, Self::Native { .. })) && self == other
    }
}

impl ValidatedDirectoryWorkspaceV1 {
    pub fn new(
        identity: DurableDirectoryIdentityV1,
        root: LosslessPathV1,
        containment: ContainmentMetadataV1,
    ) -> Result<Self, ValidatedWorktreeValidationErrorV1> {
        Self::new_with_object_evidence(
            identity,
            TransientDirectoryEvidenceV1::Unavailable,
            root,
            containment,
        )
    }

    pub(crate) fn new_with_object_evidence(
        identity: DurableDirectoryIdentityV1,
        object_evidence: TransientDirectoryEvidenceV1,
        root: LosslessPathV1,
        containment: ContainmentMetadataV1,
    ) -> Result<Self, ValidatedWorktreeValidationErrorV1> {
        if identity.state() == &WorkspaceIdentityStateV1::UnvalidatedLegacy {
            return Err(ValidatedWorktreeValidationErrorV1::UnvalidatedLegacyIdentity);
        }
        if root.decode_path_bytes().is_ok_and(|bytes| bytes == b"/") {
            return Err(ValidatedWorktreeValidationErrorV1::FilesystemRootUnsupported);
        }
        if !identity.last_validated_root().same_canonical_path(&root) {
            return Err(ValidatedWorktreeValidationErrorV1::IdentityRootMismatch);
        }
        if !containment.workspace_root().same_canonical_path(&root) {
            return Err(ValidatedWorktreeValidationErrorV1::ContainmentRootMismatch);
        }
        if !has_exact_containment_path(&root, containment.podway_directory(), b".podway") {
            return Err(ValidatedWorktreeValidationErrorV1::PodwayDirectoryOutsideWorkspace);
        }
        if !has_exact_containment_path(&root, containment.runtime_directory(), b".podway/runtime") {
            return Err(ValidatedWorktreeValidationErrorV1::RuntimeDirectoryOutsidePodway);
        }
        Ok(Self {
            identity,
            object_evidence,
            root,
            containment,
        })
    }

    pub fn identity(&self) -> &DurableDirectoryIdentityV1 {
        &self.identity
    }

    pub const fn workspace_kind(&self) -> WorkspaceKindV1 {
        WorkspaceKindV1::Directory
    }

    pub fn directory_root_identity(&self) -> &Sha256Digest {
        self.identity.directory_root_identity()
    }

    pub fn root(&self) -> &LosslessPathV1 {
        &self.root
    }

    pub fn containment(&self) -> &ContainmentMetadataV1 {
        &self.containment
    }

    pub(crate) fn root_object_evidence(&self) -> Option<&Sha256Digest> {
        self.object_evidence.root()
    }

    /// Returns true only for two native observations of the same request-local root directory.
    pub fn same_transient_object_evidence(&self, other: &Self) -> bool {
        self.object_evidence.same_native(&other.object_evidence)
    }

    /// Returns a long-lived snapshot with the retained filesystem descriptor removed.
    pub fn long_lived_snapshot(&self) -> Self {
        let mut snapshot = self.clone();
        snapshot.object_evidence = TransientDirectoryEvidenceV1::Unavailable;
        snapshot
    }
}

/// Descriptor-anchored, nofollow read-only inspection handle for one `.podway` directory.
///
/// Takes no lease, creates no lockfile or SHM, and supports bounded reads of config and
/// runtime marker files so `podway-engine` can classify workspace-kind conflicts safely.
#[derive(Debug)]
pub struct PodwayCandidateHandleV1 {
    inner: native::OpenedPodwayCandidate,
}

impl PodwayCandidateHandleV1 {
    pub(crate) fn new(inner: native::OpenedPodwayCandidate) -> Self {
        Self { inner }
    }

    pub fn candidate_root(&self) -> &LosslessPathV1 {
        self.inner.candidate_root()
    }

    pub fn podway_directory(&self) -> &LosslessPathV1 {
        self.inner.podway_directory()
    }

    pub fn runtime_directory(&self) -> Option<&LosslessPathV1> {
        self.inner.runtime_directory()
    }

    pub fn is_worktree_root(&self) -> bool {
        self.inner.is_worktree_root()
    }

    /// Reads one regular file relative to `.podway/` using nofollow descriptor traversal.
    /// Returns `Ok(None)` when the file or an intermediate directory does not exist.
    pub fn read_bounded_file(
        &self,
        relative_path: &Path,
        max_bytes: usize,
    ) -> Result<Option<ReadLocalFileV1>, GitResolverErrorV1> {
        self.inner
            .read_bounded_relative_file(relative_path, max_bytes)
    }

    /// Reads `.podway/config.yaml` with a caller-supplied byte ceiling, returning `Ok(None)`
    /// if absent.
    pub fn read_bounded_config(
        &self,
        max_bytes: usize,
    ) -> Result<Option<ReadLocalFileV1>, GitResolverErrorV1> {
        self.read_bounded_file(Path::new("config.yaml"), max_bytes)
    }

    /// Reads one single-component regular file inside `.podway/runtime/` without taking a lease.
    pub fn read_bounded_runtime_file(
        &self,
        file_name: &str,
        max_bytes: usize,
    ) -> Result<Option<ReadLocalFileV1>, GitResolverErrorV1> {
        self.inner.read_bounded_runtime_file(file_name, max_bytes)
    }

    /// Observes whether one single-component regular file exists inside `.podway/runtime/`
    /// without following symlinks or creating any file.
    pub fn runtime_file_presence(
        &self,
        file_name: &str,
    ) -> Result<LocalPathPresenceV1, GitResolverErrorV1> {
        self.inner.runtime_file_presence(file_name)
    }

    /// Re-verifies that the inspected root, `.podway/`, and `.podway/runtime/` descriptors have
    /// not been replaced since enumeration.
    pub fn validate_unchanged(&self) -> Result<(), GitResolverErrorV1> {
        self.inner.validate()
    }
}

/// Bounded nofollow enumeration of `.podway` candidates along `P .. G` and at `G` itself.
#[derive(Debug)]
pub struct WorktreePodwayInspectionV1 {
    intermediate_candidates: Vec<PodwayCandidateHandleV1>,
    worktree_root_candidate: Option<PodwayCandidateHandleV1>,
}

impl WorktreePodwayInspectionV1 {
    pub(crate) fn new(
        intermediate_candidates: Vec<PodwayCandidateHandleV1>,
        worktree_root_candidate: Option<PodwayCandidateHandleV1>,
    ) -> Self {
        Self {
            intermediate_candidates,
            worktree_root_candidate,
        }
    }

    /// Intermediate `.podway` candidates from selector `P` (inclusive) up to worktree root `G`
    /// (exclusive), ordered nearest-to-`P` first. Empty when `P == G`.
    pub fn intermediate_candidates(&self) -> &[PodwayCandidateHandleV1] {
        &self.intermediate_candidates
    }

    /// The `.podway` directory at the discovered Git worktree root `G`, when present.
    pub fn worktree_root_candidate(&self) -> Option<&PodwayCandidateHandleV1> {
        self.worktree_root_candidate.as_ref()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SelectorValidationErrorV1 {
    UnsupportedVersion {
        found: u16,
    },
    EmptyPathBytes,
    EmbeddedNulPathByte,
    RelativePath,
    NonLocalPath,
    NonCanonicalPath,
    EmptyDisplay,
    NulInDisplay,
    FieldTooLong {
        field: &'static str,
        maximum_bytes: usize,
    },
    InvalidBase64Url,
    NonCanonicalBase64Url,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ValidatedWorktreeValidationErrorV1 {
    RelocationWithoutRootChange,
    MissingRootDirectoryFingerprint,
    UnvalidatedLegacyIdentity,
    FilesystemRootUnsupported,
    IdentityRootMismatch,
    ContainmentRootMismatch,
    MoveRootMismatch,
    PodwayDirectoryOutsideWorkspace,
    RuntimeDirectoryOutsidePodway,
}

/// A stable digest of one canonical local artifact inside a validated worktree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HashedLocalArtifactV1 {
    canonical_path: LosslessPathV1,
    digest: Sha256Digest,
    byte_length: u64,
    stamp: LocalArtifactStampV1,
}

/// Request-local file identity, size and nanosecond modification/change times.
/// Only descriptor-safe Git resolution can produce this opaque stamp.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LocalArtifactStampV1(native::FileSnapshot);

/// Stable bytes read from one regular file inside a validated worktree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadLocalFileV1 {
    canonical_path: LosslessPathV1,
    bytes: Vec<u8>,
}

impl ReadLocalFileV1 {
    pub(crate) fn new(canonical_path: LosslessPathV1, bytes: Vec<u8>) -> Self {
        Self {
            canonical_path,
            bytes,
        }
    }

    /// Returns the canonical, native-byte-preserving path that was read.
    pub fn canonical_path(&self) -> &LosslessPathV1 {
        &self.canonical_path
    }

    /// Returns the immutable bytes observed through the validated descriptor chain.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl HashedLocalArtifactV1 {
    pub(crate) fn new(
        canonical_path: LosslessPathV1,
        digest: Sha256Digest,
        byte_length: u64,
        stamp: LocalArtifactStampV1,
    ) -> Self {
        Self {
            canonical_path,
            digest,
            byte_length,
            stamp,
        }
    }

    /// Returns the canonical, native-byte-preserving path that was hashed.
    pub fn canonical_path(&self) -> &LosslessPathV1 {
        &self.canonical_path
    }

    /// Returns the SHA-256 digest of the stable artifact bytes.
    pub fn digest(&self) -> &Sha256Digest {
        &self.digest
    }

    /// Returns the exact number of streamed artifact bytes.
    pub fn byte_length(&self) -> u64 {
        self.byte_length
    }

    /// Returns the unchanged descriptor snapshot captured before streaming.
    pub fn stamp(&self) -> LocalArtifactStampV1 {
        self.stamp
    }
}

/// Frozen contract name for typed failures at the read-only Git/filesystem boundary.
pub type GitResolveErrorV1 = GitResolverErrorV1;

/// Typed failures at the read-only Git/filesystem boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GitResolverErrorV1 {
    Selector(SelectorValidationErrorV1),
    NonGitRepository,
    BareRepository,
    PathEscape {
        path: LosslessPathV1,
    },
    SymlinkEscape {
        path: LosslessPathV1,
    },
    IdentityMismatch {
        expected: Box<DurableWorktreeIdentityV1>,
        actual: Box<DurableWorktreeIdentityV1>,
    },
    MoveConflict {
        previous_root: LosslessPathV1,
        current_root: LosslessPathV1,
    },
    WorktreeDeleted,
    PermissionDenied {
        path: LosslessPathV1,
    },
    Io {
        operation: GitReadOperationV1,
    },
    Representation {
        problem: GitRepresentationProblemV1,
    },
    Invariant {
        problem: GitInvariantViolationV1,
    },
    /// A primary layout failure whose required rollback or cleanup also failed.
    WorkspaceLayoutCleanup {
        primary: Box<GitResolverErrorV1>,
        cleanup: Box<GitResolverErrorV1>,
    },
}
/// Typed failures while initializing the worktree-local Podway layout.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorkspaceLayoutErrorV1 {
    /// The supplied validation no longer describes the Git worktree.
    Revalidation { source: GitResolveErrorV1 },
    /// A descriptor-anchored layout operation failed.
    Initialization { source: GitResolverErrorV1 },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GitReadOperationV1 {
    DiscoverRepository,
    ReadGitFile,
    ReadGitDirectory,
    CanonicalizePath,
    ReadWorktreeMetadata,
    /// Validates the linked common directory record and target.
    ValidateCommonDirectory,
    /// Validates the linked worktree administration graph.
    ValidateWorktreeAdministration,
    /// Inspects `.podway` and its runtime directory.
    InspectRuntimeDirectory,
    /// Inspects a `.podway` candidate without taking a maintenance lease.
    InspectPodwayCandidate,
    /// Opens a local artifact with no-follow semantics.
    OpenLocalArtifact,
    /// Streams a local artifact after it was opened.
    ReadLocalArtifact,
    /// Creates or verifies the worktree-local Podway layout.
    InitializeWorkspaceLayout,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GitRepresentationProblemV1 {
    MalformedGitDirectory,
    MalformedGitFile,
    /// The linked `commondir` record is malformed or inaccessible.
    MalformedCommonDirectory,
    /// The linked worktree reciprocal `gitdir` record is malformed.
    MalformedLinkedBacklink,
    /// The linked administration directory is not under `<common>/worktrees/<name>`.
    UnsupportedAdministrationRelationship,
    UnsupportedRepositoryLayout,
    /// An artifact is not a regular file.
    NonRegularArtifact,
    /// A bounded local-file read exceeded the caller's explicit byte limit.
    LocalFileTooLarge,
    InvalidPathEncoding,
    /// A required worktree-local layout component is not a directory.
    WorkspaceLayoutComponentNotDirectory,
    /// The worktree-local ignore file is not a regular file.
    WorkspaceLayoutIgnoreNotRegular,
    /// The worktree-local ignore file exceeds the bounded initialization size.
    WorkspaceLayoutIgnoreFileTooLarge,
    /// Standalone directory workspaces cannot use filesystem root `/`.
    FilesystemRootUnsupported,
    /// Standalone directory workspace target lies inside a non-bare Git repository or worktree.
    DirectoryInsideGitRepository,
    /// Standalone directory workspace target does not exist.
    DirectoryTargetNotFound,
    /// Target workspace or worktree selector path exists but is not a directory.
    TargetNotDirectory,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GitInvariantViolationV1 {
    WorktreeRootIsBare,
    CommonDirectoryIdentityMissing,
    WorktreeAdministrationIdentityMissing,
    RuntimeDirectoryIsSymlink,
    /// Metadata changed while a directory layout was being validated.
    MetadataChangedDuringResolution,
    /// Metadata changed while an artifact was opened or streamed.
    MetadataChangedDuringArtifactHash,
    /// A worktree-local layout entry changed while it was being initialized.
    MetadataChangedDuringWorkspaceLayout,
    /// The platform cannot provide the required local filesystem identity.
    UnsupportedFilesystemIdentity,
}

fn has_exact_containment_path(
    root: &LosslessPathV1,
    candidate: &LosslessPathV1,
    suffix: &[u8],
) -> bool {
    let (Ok(mut expected), Ok(candidate)) =
        (root.decode_path_bytes(), candidate.decode_path_bytes())
    else {
        return false;
    };
    if expected != b"/" {
        expected.push(b'/');
    }
    expected.extend_from_slice(suffix);
    expected == candidate
}

fn validate_component_size(
    value: &str,
    field: &'static str,
) -> Result<(), SelectorValidationErrorV1> {
    if value.len() > MAX_SELECTOR_COMPONENT_BYTES_V1 {
        return Err(SelectorValidationErrorV1::FieldTooLong {
            field,
            maximum_bytes: MAX_SELECTOR_COMPONENT_BYTES_V1,
        });
    }
    Ok(())
}

fn validate_path_bytes(value: &[u8]) -> Result<(), SelectorValidationErrorV1> {
    if value.is_empty() {
        return Err(SelectorValidationErrorV1::EmptyPathBytes);
    }
    if value.contains(&0) {
        return Err(SelectorValidationErrorV1::EmbeddedNulPathByte);
    }
    if value.len() > MAX_SELECTOR_COMPONENT_BYTES_V1 {
        return Err(SelectorValidationErrorV1::FieldTooLong {
            field: "path_bytes",
            maximum_bytes: MAX_SELECTOR_COMPONENT_BYTES_V1,
        });
    }
    if is_non_local_path_representation(value) {
        return Err(SelectorValidationErrorV1::NonLocalPath);
    }
    if value.first() != Some(&b'/') {
        return Err(SelectorValidationErrorV1::RelativePath);
    }
    if value != b"/"
        && value[1..]
            .split(|byte| *byte == b'/')
            .any(|component| component.is_empty() || component == b"." || component == b"..")
    {
        return Err(SelectorValidationErrorV1::NonCanonicalPath);
    }
    Ok(())
}

fn is_non_local_path_representation(value: &[u8]) -> bool {
    value.starts_with(b"//")
        || value.starts_with(b"\\\\")
        || value.starts_with(b"file:")
        || (value.len() >= 3
            && value[0].is_ascii_alphabetic()
            && value[1] == b':'
            && matches!(value[2], b'/' | b'\\'))
}

fn encode_base64url(value: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

    let mut encoded = String::with_capacity(value.len().div_ceil(3) * 4);
    for chunk in value.chunks(3) {
        let first = chunk[0];
        encoded.push(char::from(ALPHABET[usize::from(first >> 2)]));
        match chunk.len() {
            1 => {
                encoded.push(char::from(
                    ALPHABET[usize::from((first & 0b0000_0011) << 4)],
                ));
            }
            2 => {
                let second = chunk[1];
                encoded.push(char::from(
                    ALPHABET[usize::from(((first & 0b0000_0011) << 4) | (second >> 4))],
                ));
                encoded.push(char::from(
                    ALPHABET[usize::from((second & 0b0000_1111) << 2)],
                ));
            }
            3 => {
                let second = chunk[1];
                let third = chunk[2];
                encoded.push(char::from(
                    ALPHABET[usize::from(((first & 0b0000_0011) << 4) | (second >> 4))],
                ));
                encoded.push(char::from(
                    ALPHABET[usize::from(((second & 0b0000_1111) << 2) | (third >> 6))],
                ));
                encoded.push(char::from(ALPHABET[usize::from(third & 0b0011_1111)]));
            }
            _ => unreachable!(),
        }
    }
    encoded
}

fn decode_base64url(value: &str) -> Result<Vec<u8>, SelectorValidationErrorV1> {
    if value.is_empty() || value.len() % 4 == 1 {
        return Err(SelectorValidationErrorV1::InvalidBase64Url);
    }

    let mut decoded = Vec::with_capacity(value.len() / 4 * 3 + 2);
    let mut buffer = 0_u32;
    let mut buffered_bits = 0_u8;
    for byte in value.bytes() {
        let sextet = decode_base64url_byte(byte)?;
        buffer = (buffer << 6) | u32::from(sextet);
        buffered_bits += 6;
        while buffered_bits >= 8 {
            buffered_bits -= 8;
            decoded.push(((buffer >> buffered_bits) & 0xff) as u8);
            if buffered_bits == 0 {
                buffer = 0;
            } else {
                buffer &= (1_u32 << buffered_bits) - 1;
            }
        }
    }
    if buffer != 0 {
        return Err(SelectorValidationErrorV1::NonCanonicalBase64Url);
    }
    Ok(decoded)
}

fn decode_base64url_byte(value: u8) -> Result<u8, SelectorValidationErrorV1> {
    match value {
        b'A'..=b'Z' => Ok(value - b'A'),
        b'a'..=b'z' => Ok(value - b'a' + 26),
        b'0'..=b'9' => Ok(value - b'0' + 52),
        b'-' => Ok(62),
        b'_' => Ok(63),
        _ => Err(SelectorValidationErrorV1::InvalidBase64Url),
    }
}
