//! Host-independent, read-only workspace resolution.
//!
//! Git first establishes a validated worktree snapshot. The Store binding is then inspected
//! without mutation, and Git is resolved again with the durable binding before an operation
//! consumes the qualified snapshot or updates SQLite. Paths remain diagnostic and routing data.
//! The hosting caller derives execution identity from the Store-validated UUID and Git fingerprints.

use std::{
    error::Error,
    fmt,
    fs::{self, File, Metadata},
    io,
    os::fd::OwnedFd,
    path::{Path, PathBuf},
};

#[cfg(unix)]
use std::{
    ffi::OsString,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
    },
};

#[cfg(unix)]
use nix::{
    dir::Dir,
    errno::Errno,
    fcntl::{AtFlags, OFlag, open, openat},
    sys::stat::{Mode, SFlag},
    unistd::{UnlinkatFlags, getuid, unlinkat},
};
use podway_core::{WorkspaceId, WorkspaceKindV1};
use podway_git::{
    ContainmentMetadataV1, DiagnosticPathDisplayV1, DurableDirectoryIdentityV1,
    DurableWorktreeIdentityV1 as GitWorktreeIdentityV1, GitInvariantViolationV1,
    GitRepresentationProblemV1, GitResolveErrorV1, GitResolverContractV1, LocalPathPresenceV1,
    LosslessPathV1, NativeGitResolverV1, PodwayCandidateHandleV1, SelectorValidationErrorV1,
    ValidatedDirectoryWorkspaceV1, ValidatedWorktreeV1, WorkspaceIdentityStateV1,
    WorktreeMoveMetadataV1, WorktreeSelectorV1,
};
use podway_store::{
    DurableWorkspaceIdentityV1 as StoreWorkspaceIdentityV1,
    DurableWorktreeIdentityV1 as StoreWorktreeIdentityV1, StoreValueErrorV1,
    ValidatedWorkspaceRootV1, WorkspaceBindingV1,
    direct_store::{
        DirectReadFailureV1, DirectReadSnapshotV1, DirectStoreClassificationV1, DirectStoreErrorV1,
        DirectStoreKindInspectionV1, DirectStoreV1, DirectWorkspaceLayoutV1,
        classify_direct_store_v1, inspect_direct_store_workspace_kind_v1,
    },
};

/// Compare admitted workspace identities without opening a Store or choosing read precedence.
/// Ordinary resolution and token-backed reads call this at their distinct existing boundaries.
pub(crate) fn check_workspace_uuid_v1(
    expected: &WorkspaceId,
    actual: &WorkspaceId,
) -> Result<(), WorkspaceResolutionErrorV1> {
    if expected != actual {
        return Err(WorkspaceResolutionErrorV1::ExpectedWorkspaceUuidMismatch {
            expected: expected.clone(),
            actual: actual.clone(),
        });
    }
    Ok(())
}

/// The complete request identity assertions for maintenance admission.
pub fn workspace_identity_fences_v1<'a>(
    expected_workspace_id: Option<&'a WorkspaceId>,
    selector: &'a WorktreeSelectorV1,
) -> impl Iterator<Item = &'a WorkspaceId> {
    expected_workspace_id.into_iter().chain(
        selector
            .workspace_durable_identity()
            .map(|identity| identity.workspace_id()),
    )
}

/// Shared by human confirmation and invalid-current recovery admission.
pub fn workspace_request_is_fenced_v1(
    expected_workspace_id: Option<&WorkspaceId>,
    selector: &WorktreeSelectorV1,
) -> bool {
    workspace_identity_fences_v1(expected_workspace_id, selector)
        .next()
        .is_some()
}

/// Interpret a successful read-only probe without conflating classification
/// failure with the observed Maintenance classification. Callers own precedence.
pub(crate) fn invalid_config_store_error(
    classification: DirectStoreClassificationV1,
) -> Option<DirectStoreErrorV1> {
    match classification {
        DirectStoreClassificationV1::Newer { generation } => {
            Some(DirectStoreErrorV1::UnsupportedGeneration { generation })
        }
        DirectStoreClassificationV1::Maintenance => Some(DirectStoreErrorV1::Maintenance),
        _ => None,
    }
}

const STATE_DATABASE_FILE_NAME_V1: &str = "state.sqlite3";
const STORED_ROOT_DIAGNOSTIC_V1: &str = "store-validated workspace root";
const MAX_WORKSPACE_REMOVAL_ENTRIES_V1: usize = 100_000;
const MAX_WORKSPACE_REMOVAL_DEPTH_V1: usize = 128;

#[derive(Debug)]
pub enum WorkspaceRemovalFilesystemErrorV1 {
    UnsupportedPlatform,
    Path {
        operation: &'static str,
        source: io::Error,
    },
    UnsafePath,
    MarkerMissing,
    MarkerChanged,
    MaintenanceBusy,
    NotEmptyResidual,
}

impl fmt::Display for WorkspaceRemovalFilesystemErrorV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedPlatform => formatter.write_str("workspace removal requires Unix"),
            Self::Path { operation, source } => write!(formatter, "cannot {operation}: {source}"),
            Self::UnsafePath => formatter.write_str("workspace removal path is unsafe"),
            Self::MarkerMissing => formatter.write_str("workspace removal marker is missing"),
            Self::MarkerChanged => formatter.write_str("workspace removal marker changed"),
            Self::MaintenanceBusy => formatter.write_str("workspace maintenance exclusion is held"),
            Self::NotEmptyResidual => {
                formatter.write_str("Podway directory is not an empty removal residual")
            }
        }
    }
}

impl Error for WorkspaceRemovalFilesystemErrorV1 {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Path { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[cfg(unix)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RemovalObjectIdentityV1 {
    device: u64,
    inode: u64,
    owner_uid: u32,
}

#[cfg(unix)]
#[derive(Clone, Debug, Eq, PartialEq)]
struct RemovalPathComponentV1 {
    name: OsString,
    identity: RemovalObjectIdentityV1,
}

#[cfg(unix)]
impl RemovalObjectIdentityV1 {
    fn from_metadata(metadata: &Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            owner_uid: metadata.uid(),
        }
    }

    fn matches_stat(self, stat: &nix::sys::stat::FileStat) -> bool {
        self.device == stat.st_dev as u64
            && self.inode == stat.st_ino
            && self.owner_uid == stat.st_uid
    }
}

/// A `.podway` directory opened relative to one freshly validated Git worktree root.
pub struct ValidatedPodwayRemovalDirectoryV1 {
    #[cfg(unix)]
    root: File,
    #[cfg(unix)]
    podway: File,
    #[cfg(unix)]
    podway_identity: RemovalObjectIdentityV1,
    #[cfg(unix)]
    current_uid: u32,
}

/// Original residual anchors, captured without creating names or acquiring locks.
pub(crate) struct CapturedEmptyResidualV1 {
    #[cfg(unix)]
    root: File,
    #[cfg(unix)]
    podway: Option<File>,
    #[cfg(unix)]
    runtime: Option<File>,
    #[cfg(unix)]
    runtime_removed: std::cell::Cell<bool>,
    #[cfg(unix)]
    current_uid: u32,
    #[cfg(unix)]
    device: u64,
}

#[cfg(unix)]
struct EmptyResidualPlanV1 {
    children: Vec<(RemovalPathComponentV1, Self)>,
}

impl CapturedEmptyResidualV1 {
    pub(crate) fn capture(
        candidate: &ValidatedWorkspaceCandidateV1,
    ) -> Result<Self, WorkspaceRemovalFilesystemErrorV1> {
        #[cfg(unix)]
        {
            let root = open_removal_root_v1(candidate)?;
            let device = root
                .metadata()
                .map_err(|source| removal_path_error("inspect workspace root", source))?
                .dev();
            let current_uid = getuid().as_raw();
            let podway = open_residual_child_v1(&root, ".podway", current_uid, device)?;
            let runtime = podway
                .as_ref()
                .map(|directory| open_residual_child_v1(directory, "runtime", current_uid, device))
                .transpose()?
                .flatten();
            Ok(Self {
                root,
                podway,
                runtime,
                runtime_removed: std::cell::Cell::new(false),
                current_uid,
                device,
            })
        }
        #[cfg(not(unix))]
        {
            let _ = candidate;
            Err(WorkspaceRemovalFilesystemErrorV1::UnsupportedPlatform)
        }
    }

    pub(crate) fn confirm_absent(
        &self,
        candidate: &ValidatedWorkspaceCandidateV1,
    ) -> Result<(), WorkspaceRemovalFilesystemErrorV1> {
        #[cfg(unix)]
        {
            if !self.validate(candidate)? {
                return Ok(());
            }
            Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath)
        }
        #[cfg(not(unix))]
        {
            let _ = candidate;
            Err(WorkspaceRemovalFilesystemErrorV1::UnsupportedPlatform)
        }
    }

    /// Missing children remain strict while their parent survives. Only absence
    /// of the whole original namespace permits convergence without more effects.
    pub(crate) fn remove(
        &self,
        candidate: &ValidatedWorkspaceCandidateV1,
        deadline: std::time::Instant,
        revalidate_workspace: impl Fn() -> Result<(), WorkspaceRemovalFilesystemErrorV1>,
        observer: impl Fn(crate::direct_maintenance::DirectMaintenanceBoundaryV1),
    ) -> Result<bool, WorkspaceRemovalFilesystemErrorV1> {
        #[cfg(unix)]
        {
            use crate::direct_maintenance::DirectMaintenanceBoundaryV1 as B;
            let validate = || {
                revalidate_workspace()?;
                self.validate(candidate)
            };
            let result = (|| {
                if !validate()? {
                    return Ok(false);
                }
                let podway = self
                    .podway
                    .as_ref()
                    .ok_or(WorkspaceRemovalFilesystemErrorV1::UnsafePath)?;
                if let Some(runtime) = &self.runtime {
                    loop {
                        match runtime.try_lock() {
                            Ok(()) => break,
                            Err(std::fs::TryLockError::WouldBlock) => {
                                let remaining =
                                    deadline.saturating_duration_since(std::time::Instant::now());
                                if remaining.is_zero() {
                                    return Err(WorkspaceRemovalFilesystemErrorV1::MaintenanceBusy);
                                }
                                std::thread::sleep(
                                    remaining.min(std::time::Duration::from_micros(500)),
                                );
                            }
                            Err(std::fs::TryLockError::Error(source)) => {
                                return Err(removal_path_error(
                                    "lock empty runtime directory",
                                    source,
                                ));
                            }
                        }
                    }
                }
                if !validate()? {
                    return Ok(false);
                }
                let identity =
                    RemovalObjectIdentityV1::from_metadata(&podway.metadata().map_err(
                        |source| removal_path_error("inspect removal residual", source),
                    )?);
                let plan = inspect_empty_residual_plan_v1(
                    &self.root,
                    podway,
                    identity,
                    self.current_uid,
                    self.device,
                    &[],
                    &mut RemovalTraversalBudgetV1::new(),
                )?;
                observer(B::ResidualInspected);
                if !validate()? {
                    return Ok(false);
                }
                // Re-admit the recorded namespace before the first deletion.
                // This is one bounded pass, never a whole-tree scan per child.
                self.revalidate_plan(
                    podway,
                    identity,
                    &[],
                    &plan,
                    &mut RemovalTraversalBudgetV1::new(),
                )?;
                self.remove_plan(podway, identity, &[], &plan, &validate, &observer)?;
                observer(B::BeforeResidualDirectoryRemoval { depth: 0 });
                if !validate()? {
                    return Ok(false);
                }
                unlinkat(&self.root, ".podway", UnlinkatFlags::RemoveDir).map_err(|source| {
                    removal_path_error("remove .podway directory", source.into())
                })?;
                self.root
                    .sync_all()
                    .map_err(|source| removal_path_error("sync worktree root", source))?;
                Ok(true)
            })();
            match result {
                // This is a narrowly qualified native namespace-absence check,
                // not permission to skip a missing child or traverse a successor.
                Err(WorkspaceRemovalFilesystemErrorV1::Path { ref source, .. })
                    if source.kind() == io::ErrorKind::NotFound =>
                {
                    if !validate()? {
                        Ok(false)
                    } else {
                        result
                    }
                }
                _ => result,
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (candidate, deadline, revalidate_workspace, observer);
            Err(WorkspaceRemovalFilesystemErrorV1::UnsupportedPlatform)
        }
    }

    #[cfg(unix)]
    fn validate(
        &self,
        candidate: &ValidatedWorkspaceCandidateV1,
    ) -> Result<bool, WorkspaceRemovalFilesystemErrorV1> {
        validate_open_candidate_root_v1(candidate, &self.root)?;
        let current = residual_stat_v1(&self.root, ".podway")?;
        let Some(current) = current else {
            return Ok(false);
        };
        let original = self
            .podway
            .as_ref()
            .ok_or(WorkspaceRemovalFilesystemErrorV1::UnsafePath)?;
        if !RemovalObjectIdentityV1::from_metadata(
            &original.metadata().map_err(|source| {
                removal_path_error("inspect original .podway directory", source)
            })?,
        )
        .matches_stat(&current)
        {
            return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
        }
        validate_removal_directory(original, self.current_uid, self.device)?;
        let runtime = residual_stat_v1(original, "runtime")?;
        match (&self.runtime, runtime) {
            (None, None) => {}
            (Some(_), None) if self.runtime_removed.get() => {}
            (Some(original), Some(current))
                if RemovalObjectIdentityV1::from_metadata(&original.metadata().map_err(
                    |source| removal_path_error("inspect original runtime directory", source),
                )?)
                .matches_stat(&current) =>
            {
                validate_removal_directory(original, self.current_uid, self.device)?;
            }
            _ => return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath),
        }
        Ok(true)
    }

    #[cfg(unix)]
    fn revalidate_plan(
        &self,
        directory: &File,
        podway_identity: RemovalObjectIdentityV1,
        relative: &[RemovalPathComponentV1],
        plan: &EmptyResidualPlanV1,
        budget: &mut RemovalTraversalBudgetV1,
    ) -> Result<(), WorkspaceRemovalFilesystemErrorV1> {
        validate_removal_ancestry_v1(
            &self.root,
            directory,
            podway_identity,
            self.current_uid,
            self.device,
            relative,
        )?;
        let expected: std::collections::BTreeMap<_, _> = plan
            .children
            .iter()
            .map(|(component, _)| (component.name.as_os_str(), component.identity))
            .collect();
        let names = removal_directory_entries(directory, budget)?;
        for name in &names {
            let identity = expected
                .get(name.as_os_str())
                .ok_or(WorkspaceRemovalFilesystemErrorV1::NotEmptyResidual)?;
            let stat = residual_stat_v1(directory, name)?.ok_or_else(|| {
                removal_path_error(
                    "reinspect original removal residual",
                    io::Error::from(io::ErrorKind::NotFound),
                )
            })?;
            if !identity.matches_stat(&stat)
                || SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT != SFlag::S_IFDIR
            {
                return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
            }
        }
        if names.len() != expected.len() {
            return Err(removal_path_error(
                "reinspect original removal residual",
                io::Error::from(io::ErrorKind::NotFound),
            ));
        }
        for (component, child_plan) in &plan.children {
            let child =
                open_residual_child_v1(directory, &component.name, self.current_uid, self.device)?
                    .ok_or_else(|| {
                        removal_path_error(
                            "reopen original removal residual",
                            io::Error::from(io::ErrorKind::NotFound),
                        )
                    })?;
            let mut child_relative = relative.to_vec();
            child_relative.push(component.clone());
            self.revalidate_plan(&child, podway_identity, &child_relative, child_plan, budget)?;
        }
        Ok(())
    }

    #[cfg(unix)]
    fn remove_plan(
        &self,
        directory: &File,
        podway_identity: RemovalObjectIdentityV1,
        relative: &[RemovalPathComponentV1],
        plan: &EmptyResidualPlanV1,
        validate: &impl Fn() -> Result<bool, WorkspaceRemovalFilesystemErrorV1>,
        observer: &impl Fn(crate::direct_maintenance::DirectMaintenanceBoundaryV1),
    ) -> Result<(), WorkspaceRemovalFilesystemErrorV1> {
        use crate::direct_maintenance::DirectMaintenanceBoundaryV1 as B;
        if !validate()? {
            return Ok(());
        }
        validate_removal_ancestry_v1(
            &self.root,
            directory,
            podway_identity,
            self.current_uid,
            self.device,
            relative,
        )?;
        for (component, child_plan) in &plan.children {
            if !validate()? {
                return Ok(());
            }
            validate_removal_ancestry_v1(
                &self.root,
                directory,
                podway_identity,
                self.current_uid,
                self.device,
                relative,
            )?;
            let child = open_residual_child_v1(
                directory,
                component.name.as_os_str(),
                self.current_uid,
                self.device,
            )?
            .ok_or_else(|| {
                removal_path_error(
                    "open original removal residual",
                    io::Error::from(io::ErrorKind::NotFound),
                )
            })?;
            let mut child_relative = relative.to_vec();
            child_relative.push(component.clone());
            observer(B::ResidualChildOpened {
                depth: child_relative.len(),
            });
            self.remove_plan(
                &child,
                podway_identity,
                &child_relative,
                child_plan,
                validate,
                observer,
            )?;
            observer(B::BeforeResidualDirectoryRemoval {
                depth: child_relative.len(),
            });
            if !validate()? {
                return Ok(());
            }
            validate_removal_ancestry_v1(
                &self.root,
                &child,
                podway_identity,
                self.current_uid,
                self.device,
                &child_relative,
            )?;
            unlinkat(
                directory,
                component.name.as_os_str(),
                UnlinkatFlags::RemoveDir,
            )
            .map_err(|source| {
                removal_path_error("remove original empty residual", source.into())
            })?;
            if relative.is_empty() && component.name == "runtime" {
                self.runtime_removed.set(true);
            }
        }
        directory
            .sync_all()
            .map_err(|source| removal_path_error("sync removal residual", source))
    }
}

#[cfg(unix)]
fn residual_stat_v1(
    parent: &File,
    name: impl AsRef<std::ffi::OsStr>,
) -> Result<Option<nix::sys::stat::FileStat>, WorkspaceRemovalFilesystemErrorV1> {
    match nix::sys::stat::fstatat(parent, name.as_ref(), AtFlags::AT_SYMLINK_NOFOLLOW) {
        Ok(stat) => Ok(Some(stat)),
        Err(Errno::ENOENT) => Ok(None),
        Err(source) => Err(removal_path_error("inspect residual anchor", source.into())),
    }
}

#[cfg(unix)]
fn open_residual_child_v1(
    parent: &File,
    name: impl AsRef<std::ffi::OsStr>,
    uid: u32,
    device: u64,
) -> Result<Option<File>, WorkspaceRemovalFilesystemErrorV1> {
    let name = name.as_ref();
    let directory = match openat(
        parent,
        name,
        OFlag::O_CLOEXEC | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_RDONLY,
        Mode::empty(),
    ) {
        Ok(fd) => File::from(fd),
        Err(Errno::ENOENT) => return Ok(None),
        Err(Errno::ELOOP | Errno::ENOTDIR) => {
            return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
        }
        Err(source) => {
            return Err(removal_path_error(
                "open original residual directory",
                source.into(),
            ));
        }
    };
    validate_removal_directory(&directory, uid, device)?;
    Ok(Some(directory))
}

#[cfg(unix)]
fn inspect_empty_residual_plan_v1(
    root: &File,
    directory: &File,
    podway_identity: RemovalObjectIdentityV1,
    uid: u32,
    device: u64,
    relative: &[RemovalPathComponentV1],
    budget: &mut RemovalTraversalBudgetV1,
) -> Result<EmptyResidualPlanV1, WorkspaceRemovalFilesystemErrorV1> {
    if relative.len() > MAX_WORKSPACE_REMOVAL_DEPTH_V1 {
        return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
    }
    validate_removal_ancestry_v1(root, directory, podway_identity, uid, device, relative)?;
    let mut children = Vec::new();
    for name in removal_directory_entries(directory, budget)? {
        let stat = residual_stat_v1(directory, &name)?.ok_or_else(|| {
            removal_path_error(
                "inspect original removal residual",
                io::Error::from(io::ErrorKind::NotFound),
            )
        })?;
        if SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT != SFlag::S_IFDIR {
            return Err(WorkspaceRemovalFilesystemErrorV1::NotEmptyResidual);
        }
        let child = open_residual_child_v1(directory, &name, uid, device)?.ok_or_else(|| {
            removal_path_error(
                "open original removal residual",
                io::Error::from(io::ErrorKind::NotFound),
            )
        })?;
        let identity =
            RemovalObjectIdentityV1::from_metadata(&child.metadata().map_err(|source| {
                removal_path_error("inspect original removal residual", source)
            })?);
        if !identity.matches_stat(&stat) {
            return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
        }
        let component = RemovalPathComponentV1 { name, identity };
        let mut child_relative = relative.to_vec();
        child_relative.push(component.clone());
        let plan = inspect_empty_residual_plan_v1(
            root,
            &child,
            podway_identity,
            uid,
            device,
            &child_relative,
            budget,
        )?;
        children.push((component, plan));
    }
    Ok(EmptyResidualPlanV1 { children })
}

impl ValidatedPodwayRemovalDirectoryV1 {
    pub fn open(
        worktree: &ValidatedWorktreeV1,
    ) -> Result<Option<Self>, WorkspaceRemovalFilesystemErrorV1> {
        Self::open_candidate(&ValidatedWorkspaceCandidateV1::GitWorktree(Box::new(
            worktree.clone(),
        )))
    }

    pub fn open_candidate(
        candidate: &ValidatedWorkspaceCandidateV1,
    ) -> Result<Option<Self>, WorkspaceRemovalFilesystemErrorV1> {
        #[cfg(unix)]
        {
            let root = open_removal_root_v1(candidate)?;
            let podway = match openat(
                &root,
                ".podway",
                OFlag::O_CLOEXEC | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_RDONLY,
                Mode::empty(),
            ) {
                Ok(directory) => File::from(directory),
                Err(Errno::ENOENT) => return Ok(None),
                Err(Errno::ELOOP | Errno::ENOTDIR) => {
                    return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
                }
                Err(source) => {
                    return Err(removal_path_error("open .podway directory", source.into()));
                }
            };
            let root_metadata = root
                .metadata()
                .map_err(|source| removal_path_error("inspect workspace root", source))?;
            let podway_metadata = podway
                .metadata()
                .map_err(|source| removal_path_error("inspect .podway directory", source))?;
            let current_uid = getuid().as_raw();
            if !podway_metadata.is_dir()
                || podway_metadata.uid() != current_uid
                || podway_metadata.dev() != root_metadata.dev()
            {
                return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
            }
            Ok(Some(Self {
                root,
                podway_identity: RemovalObjectIdentityV1::from_metadata(&podway_metadata),
                podway,
                current_uid,
            }))
        }
        #[cfg(not(unix))]
        {
            let _ = candidate;
            Err(WorkspaceRemovalFilesystemErrorV1::UnsupportedPlatform)
        }
    }

    /// Returns true if `.podway/config.yaml` is a directory (never unlinked by `reset --all`).
    pub fn config_entry_is_directory(&self) -> Result<bool, WorkspaceRemovalFilesystemErrorV1> {
        #[cfg(unix)]
        {
            validate_removal_ancestry_v1(
                &self.root,
                &self.podway,
                self.podway_identity,
                self.current_uid,
                self.podway_identity.device,
                &[],
            )?;
            match nix::sys::stat::fstatat(&self.podway, "config.yaml", AtFlags::AT_SYMLINK_NOFOLLOW)
            {
                Ok(stat) => {
                    Ok((SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT) == SFlag::S_IFDIR)
                }
                Err(Errno::ENOENT) => Ok(false),
                Err(source) => Err(removal_path_error(
                    "inspect workspace configuration entry",
                    source.into(),
                )),
            }
        }
        #[cfg(not(unix))]
        {
            Err(WorkspaceRemovalFilesystemErrorV1::UnsupportedPlatform)
        }
    }

    /// Removes a corrupt `.podway/config.yaml` during explicitly authorized directory
    /// `reset --all` before writing the fresh default `podway.workspace/v4` config.
    pub fn remove_corrupt_config_file(&self) -> Result<(), WorkspaceRemovalFilesystemErrorV1> {
        #[cfg(unix)]
        {
            validate_removal_ancestry_v1(
                &self.root,
                &self.podway,
                self.podway_identity,
                self.current_uid,
                self.podway_identity.device,
                &[],
            )?;
            match unlinkat(&self.podway, "config.yaml", UnlinkatFlags::NoRemoveDir) {
                Ok(()) | Err(Errno::ENOENT) => {}
                Err(source) => {
                    return Err(removal_path_error(
                        "remove corrupt workspace configuration",
                        source.into(),
                    ));
                }
            }
            self.podway
                .sync_all()
                .map_err(|source| removal_path_error("sync .podway directory", source))
        }
        #[cfg(not(unix))]
        {
            Err(WorkspaceRemovalFilesystemErrorV1::UnsupportedPlatform)
        }
    }

    /// Direct maintenance retains its native exclusion files and typed markers.
    /// Only the top-level runtime entries are retained; matching nested names are removed.
    pub fn clear_direct_contents(
        &self,
        whole_podway: bool,
    ) -> Result<(), WorkspaceRemovalFilesystemErrorV1> {
        #[cfg(unix)]
        {
            let runtime = self
                .open_child_directory(&self.podway, "runtime")?
                .ok_or(WorkspaceRemovalFilesystemErrorV1::UnsafePath)?;
            let identity = RemovalObjectIdentityV1::from_metadata(
                &runtime
                    .metadata()
                    .map_err(|source| removal_path_error("inspect runtime directory", source))?,
            );
            let relative = [RemovalPathComponentV1 {
                name: OsString::from("runtime"),
                identity,
            }];
            let retained = remove_directory_contents_retaining_v1(
                &self.root,
                if whole_podway { &self.podway } else { &runtime },
                self.podway_identity,
                self.current_uid,
                self.podway_identity.device,
                if whole_podway { &[] } else { &relative },
                &mut RemovalTraversalBudgetV1::new(),
                &[
                    "maintenance.lock",
                    "maintenance-intent.lock",
                    "maintenance-intent.json",
                    "reset-all.marker",
                    "removal.marker",
                ],
            )?;
            if !retained {
                return Err(WorkspaceRemovalFilesystemErrorV1::MarkerMissing);
            }
            Ok(())
        }
        #[cfg(not(unix))]
        {
            let _ = whole_podway;
            Err(WorkspaceRemovalFilesystemErrorV1::UnsupportedPlatform)
        }
    }

    /// A legacy configuration marker is removed only by an explicit reset-all.
    pub fn remove_direct_legacy_configuration_marker(
        &self,
    ) -> Result<(), WorkspaceRemovalFilesystemErrorV1> {
        #[cfg(unix)]
        {
            validate_removal_ancestry_v1(
                &self.root,
                &self.podway,
                self.podway_identity,
                self.current_uid,
                self.podway_identity.device,
                &[],
            )?;
            match unlinkat(&self.podway, "mode-switch.json", UnlinkatFlags::NoRemoveDir) {
                Ok(()) | Err(Errno::ENOENT) => {}
                Err(source) => {
                    return Err(removal_path_error(
                        "remove legacy configuration marker",
                        source.into(),
                    ));
                }
            }
            self.podway
                .sync_all()
                .map_err(|source| removal_path_error("sync .podway directory", source))
        }
        #[cfg(not(unix))]
        {
            Err(WorkspaceRemovalFilesystemErrorV1::UnsupportedPlatform)
        }
    }

    /// Keep the operation marker until the intent and named locks are durably removed.
    /// A concurrently repopulated directory is retained and fails closed.
    pub fn finish_direct_removal(
        &self,
        before_last_marker: impl FnOnce() -> Result<(), WorkspaceRemovalFilesystemErrorV1>,
        after_first_marker: impl FnOnce(),
        after_last_marker: impl FnOnce(),
        after_runtime_directory: impl FnOnce(),
    ) -> Result<(), WorkspaceRemovalFilesystemErrorV1> {
        #[cfg(unix)]
        {
            let runtime = self
                .open_child_directory(&self.podway, "runtime")?
                .ok_or(WorkspaceRemovalFilesystemErrorV1::MarkerMissing)?;
            let identity = RemovalObjectIdentityV1::from_metadata(
                &runtime
                    .metadata()
                    .map_err(|source| removal_path_error("inspect runtime directory", source))?,
            );
            let relative = [RemovalPathComponentV1 {
                name: OsString::from("runtime"),
                identity,
            }];
            let allowed = [
                "maintenance.lock",
                "maintenance-intent.lock",
                "maintenance-intent.json",
                "removal.marker",
            ];
            for name in removal_directory_entries(&runtime, &mut RemovalTraversalBudgetV1::new())? {
                if !allowed
                    .iter()
                    .any(|allowed| name.as_bytes() == allowed.as_bytes())
                {
                    return Err(WorkspaceRemovalFilesystemErrorV1::NotEmptyResidual);
                }
            }
            before_last_marker()?;
            for name in [
                "maintenance-intent.lock",
                "maintenance.lock",
                "maintenance-intent.json",
            ] {
                validate_removal_ancestry_v1(
                    &self.root,
                    &runtime,
                    self.podway_identity,
                    self.current_uid,
                    self.podway_identity.device,
                    &relative,
                )?;
                unlinkat(&runtime, name, UnlinkatFlags::NoRemoveDir).map_err(|source| {
                    removal_path_error("remove retained direct maintenance file", source.into())
                })?;
            }
            runtime
                .sync_all()
                .map_err(|source| removal_path_error("sync runtime directory", source))?;
            after_first_marker();
            validate_removal_ancestry_v1(
                &self.root,
                &runtime,
                self.podway_identity,
                self.current_uid,
                self.podway_identity.device,
                &relative,
            )?;
            unlinkat(&runtime, "removal.marker", UnlinkatFlags::NoRemoveDir).map_err(|source| {
                removal_path_error("remove direct removal marker", source.into())
            })?;
            runtime
                .sync_all()
                .map_err(|source| removal_path_error("sync runtime directory", source))?;
            after_last_marker();
            validate_removal_ancestry_v1(
                &self.root,
                &runtime,
                self.podway_identity,
                self.current_uid,
                self.podway_identity.device,
                &relative,
            )?;
            unlinkat(&self.podway, "runtime", UnlinkatFlags::RemoveDir).map_err(|source| {
                removal_path_error("remove direct runtime directory", source.into())
            })?;
            self.podway
                .sync_all()
                .map_err(|source| removal_path_error("sync .podway directory", source))?;
            after_runtime_directory();
            self.remove_podway_directory()
        }
        #[cfg(not(unix))]
        {
            let _ = (
                before_last_marker,
                after_first_marker,
                after_last_marker,
                after_runtime_directory,
            );
            Err(WorkspaceRemovalFilesystemErrorV1::UnsupportedPlatform)
        }
    }

    pub fn remove_empty_residual(
        &self,
        deadline: std::time::Instant,
    ) -> Result<(), WorkspaceRemovalFilesystemErrorV1> {
        #[cfg(unix)]
        {
            let runtime = self.open_child_directory(&self.podway, "runtime")?;
            if let Some(runtime) = runtime.as_ref() {
                // Match Store's ExclusiveMaintenanceLeaseV1 admission budget and cadence.
                loop {
                    match runtime.try_lock() {
                        Ok(()) => break,
                        Err(std::fs::TryLockError::WouldBlock) => {
                            let remaining =
                                deadline.saturating_duration_since(std::time::Instant::now());
                            if remaining.is_zero() {
                                return Err(WorkspaceRemovalFilesystemErrorV1::MaintenanceBusy);
                            }
                            std::thread::sleep(
                                remaining.min(std::time::Duration::from_micros(500)),
                            );
                        }
                        Err(std::fs::TryLockError::Error(source)) => {
                            return Err(removal_path_error("lock empty runtime directory", source));
                        }
                    }
                }
                let identity =
                    RemovalObjectIdentityV1::from_metadata(&runtime.metadata().map_err(
                        |source| removal_path_error("inspect empty runtime directory", source),
                    )?);
                validate_removal_ancestry_v1(
                    &self.root,
                    runtime,
                    self.podway_identity,
                    self.current_uid,
                    self.podway_identity.device,
                    &[RemovalPathComponentV1 {
                        name: OsString::from("runtime"),
                        identity,
                    }],
                )?;
            }
            let mut inspection_budget = RemovalTraversalBudgetV1::new();
            if !inspect_empty_directories_v1(
                &self.podway,
                self.current_uid,
                self.podway_identity.device,
                0,
                &mut inspection_budget,
            )? {
                return Err(WorkspaceRemovalFilesystemErrorV1::NotEmptyResidual);
            }
            remove_empty_directories_v1(
                &self.root,
                &self.podway,
                self.podway_identity,
                self.current_uid,
                self.podway_identity.device,
                &[],
                &mut RemovalTraversalBudgetV1::new(),
            )?;
            self.remove_podway_directory()
        }
        #[cfg(not(unix))]
        {
            Err(WorkspaceRemovalFilesystemErrorV1::UnsupportedPlatform)
        }
    }

    #[cfg(unix)]
    fn open_child_directory(
        &self,
        parent: &File,
        name: &str,
    ) -> Result<Option<File>, WorkspaceRemovalFilesystemErrorV1> {
        let descriptor = match openat(
            parent,
            name,
            OFlag::O_CLOEXEC | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_RDONLY,
            Mode::empty(),
        ) {
            Ok(descriptor) => descriptor,
            Err(Errno::ENOENT) => return Ok(None),
            Err(Errno::ELOOP | Errno::ENOTDIR) => {
                return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
            }
            Err(source) => {
                return Err(removal_path_error(
                    "open Podway subdirectory",
                    source.into(),
                ));
            }
        };
        let directory = File::from(descriptor);
        validate_removal_directory(&directory, self.current_uid, self.podway_identity.device)?;
        Ok(Some(directory))
    }

    #[cfg(unix)]
    fn remove_podway_directory(&self) -> Result<(), WorkspaceRemovalFilesystemErrorV1> {
        let stat = nix::sys::stat::fstatat(&self.root, ".podway", AtFlags::AT_SYMLINK_NOFOLLOW)
            .map_err(|source| removal_path_error("reinspect .podway directory", source.into()))?;
        if !self.podway_identity.matches_stat(&stat) {
            return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
        }
        unlinkat(&self.root, ".podway", UnlinkatFlags::RemoveDir)
            .map_err(|source| removal_path_error("remove .podway directory", source.into()))?;
        self.root
            .sync_all()
            .map_err(|source| removal_path_error("sync worktree root", source))
    }
}

#[cfg(unix)]
fn validate_open_candidate_root_v1(
    candidate: &ValidatedWorkspaceCandidateV1,
    root: &File,
) -> Result<(), WorkspaceRemovalFilesystemErrorV1> {
    let resolver = NativeGitResolverV1::new();
    match candidate {
        ValidatedWorkspaceCandidateV1::GitWorktree(worktree) => resolver
            .validate_open_worktree_root(worktree, root)
            .map_err(|_| WorkspaceRemovalFilesystemErrorV1::UnsafePath),
        ValidatedWorkspaceCandidateV1::Directory(directory) => resolver
            .validate_open_directory_root(directory, root)
            .map_err(|_| WorkspaceRemovalFilesystemErrorV1::UnsafePath),
    }
}

#[cfg(unix)]
fn open_removal_root_v1(
    candidate: &ValidatedWorkspaceCandidateV1,
) -> Result<File, WorkspaceRemovalFilesystemErrorV1> {
    let root_bytes = candidate
        .root()
        .decode_path_bytes()
        .map_err(|_| WorkspaceRemovalFilesystemErrorV1::UnsafePath)?;
    let root_path = PathBuf::from(OsString::from_vec(root_bytes));
    let root = File::from(
        open(
            &root_path,
            OFlag::O_CLOEXEC | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_RDONLY,
            Mode::empty(),
        )
        .map_err(|source| removal_path_error("open workspace root", source.into()))?,
    );
    validate_open_candidate_root_v1(candidate, &root)?;
    Ok(root)
}

fn removal_path_error(
    operation: &'static str,
    source: io::Error,
) -> WorkspaceRemovalFilesystemErrorV1 {
    WorkspaceRemovalFilesystemErrorV1::Path { operation, source }
}

#[cfg(unix)]
fn validate_removal_directory(
    directory: &File,
    current_uid: u32,
    expected_device: u64,
) -> Result<(), WorkspaceRemovalFilesystemErrorV1> {
    let metadata = directory
        .metadata()
        .map_err(|source| removal_path_error("inspect Podway directory", source))?;
    if !metadata.is_dir() || metadata.uid() != current_uid || metadata.dev() != expected_device {
        return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
    }
    Ok(())
}

#[cfg(unix)]
fn removal_directory_entries(
    directory: &File,
    budget: &mut RemovalTraversalBudgetV1,
) -> Result<Vec<OsString>, WorkspaceRemovalFilesystemErrorV1> {
    let clone = directory
        .try_clone()
        .map_err(|source| removal_path_error("clone Podway directory descriptor", source))?;
    let owned: OwnedFd = clone.into();
    let mut directory = Dir::from_fd(owned)
        .map_err(|source| removal_path_error("read Podway directory", source.into()))?;
    let mut entries = Vec::new();
    for entry in directory.iter() {
        let entry =
            entry.map_err(|source| removal_path_error("read Podway directory", source.into()))?;
        let name = entry.file_name().to_bytes();
        if name == b"." || name == b".." {
            continue;
        }
        budget.consume()?;
        entries.push(OsString::from_vec(name.to_vec()));
    }
    Ok(entries)
}

#[cfg(unix)]
#[allow(clippy::too_many_arguments)]
fn remove_directory_contents_retaining_v1(
    root: &File,
    directory: &File,
    podway_identity: RemovalObjectIdentityV1,
    current_uid: u32,
    expected_device: u64,
    relative: &[RemovalPathComponentV1],
    budget: &mut RemovalTraversalBudgetV1,
    retained_runtime_files: &[&str],
) -> Result<bool, WorkspaceRemovalFilesystemErrorV1> {
    if relative.len() > MAX_WORKSPACE_REMOVAL_DEPTH_V1 {
        return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
    }
    validate_removal_ancestry_v1(
        root,
        directory,
        podway_identity,
        current_uid,
        expected_device,
        relative,
    )?;
    let mut retained_marker = false;
    for name in removal_directory_entries(directory, budget)? {
        let is_marker = relative.len() == 1
            && relative[0].name.as_bytes() == b"runtime"
            && retained_runtime_files
                .iter()
                .any(|retained| name.as_bytes() == retained.as_bytes());
        if is_marker {
            retained_marker = true;
            continue;
        }
        let stat =
            nix::sys::stat::fstatat(directory, name.as_os_str(), AtFlags::AT_SYMLINK_NOFOLLOW)
                .map_err(|source| removal_path_error("inspect Podway entry", source.into()))?;
        validate_removal_ancestry_v1(
            root,
            directory,
            podway_identity,
            current_uid,
            expected_device,
            relative,
        )?;
        let kind = SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT;
        if kind == SFlag::S_IFDIR {
            let child = File::from(
                openat(
                    directory,
                    name.as_os_str(),
                    OFlag::O_CLOEXEC | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_RDONLY,
                    Mode::empty(),
                )
                .map_err(|source| removal_path_error("open Podway subdirectory", source.into()))?,
            );
            validate_removal_directory(&child, current_uid, expected_device)?;
            let child_metadata = child
                .metadata()
                .map_err(|source| removal_path_error("inspect Podway subdirectory", source))?;
            let child_identity = RemovalObjectIdentityV1::from_metadata(&child_metadata);
            if !child_identity.matches_stat(&stat) {
                return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
            }
            let mut child_relative = relative.to_vec();
            child_relative.push(RemovalPathComponentV1 {
                name: name.clone(),
                identity: child_identity,
            });
            let child_retained = remove_directory_contents_retaining_v1(
                root,
                &child,
                podway_identity,
                current_uid,
                expected_device,
                &child_relative,
                budget,
                retained_runtime_files,
            )?;
            if child_retained {
                retained_marker = true;
            } else {
                validate_removal_ancestry_v1(
                    root,
                    directory,
                    podway_identity,
                    current_uid,
                    expected_device,
                    relative,
                )?;
                let current = nix::sys::stat::fstatat(
                    directory,
                    name.as_os_str(),
                    AtFlags::AT_SYMLINK_NOFOLLOW,
                )
                .map_err(|source| {
                    removal_path_error("reinspect Podway subdirectory", source.into())
                })?;
                if !child_identity.matches_stat(&current) {
                    return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
                }
                unlinkat(directory, name.as_os_str(), UnlinkatFlags::RemoveDir).map_err(
                    |source| removal_path_error("remove Podway subdirectory", source.into()),
                )?;
            }
        } else if kind == SFlag::S_IFREG || kind == SFlag::S_IFLNK {
            validate_removal_ancestry_v1(
                root,
                directory,
                podway_identity,
                current_uid,
                expected_device,
                relative,
            )?;
            unlinkat(directory, name.as_os_str(), UnlinkatFlags::NoRemoveDir)
                .map_err(|source| removal_path_error("remove Podway entry", source.into()))?;
        } else {
            return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
        }
    }
    directory
        .sync_all()
        .map_err(|source| removal_path_error("sync Podway directory", source))?;
    Ok(retained_marker)
}

#[cfg(unix)]
fn remove_empty_directories_v1(
    root: &File,
    directory: &File,
    podway_identity: RemovalObjectIdentityV1,
    current_uid: u32,
    expected_device: u64,
    relative: &[RemovalPathComponentV1],
    budget: &mut RemovalTraversalBudgetV1,
) -> Result<(), WorkspaceRemovalFilesystemErrorV1> {
    if relative.len() > MAX_WORKSPACE_REMOVAL_DEPTH_V1 {
        return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
    }
    validate_removal_ancestry_v1(
        root,
        directory,
        podway_identity,
        current_uid,
        expected_device,
        relative,
    )?;
    for name in removal_directory_entries(directory, budget)? {
        let stat =
            nix::sys::stat::fstatat(directory, name.as_os_str(), AtFlags::AT_SYMLINK_NOFOLLOW)
                .map_err(|source| removal_path_error("inspect removal residual", source.into()))?;
        let kind = SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT;
        if kind != SFlag::S_IFDIR {
            return Err(WorkspaceRemovalFilesystemErrorV1::NotEmptyResidual);
        }
        let child = File::from(
            openat(
                directory,
                name.as_os_str(),
                OFlag::O_CLOEXEC | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_RDONLY,
                Mode::empty(),
            )
            .map_err(|source| removal_path_error("open removal residual", source.into()))?,
        );
        validate_removal_directory(&child, current_uid, expected_device)?;
        let metadata = child
            .metadata()
            .map_err(|source| removal_path_error("inspect removal residual", source))?;
        let identity = RemovalObjectIdentityV1::from_metadata(&metadata);
        if !identity.matches_stat(&stat) {
            return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
        }
        let mut child_relative = relative.to_vec();
        child_relative.push(RemovalPathComponentV1 {
            name: name.clone(),
            identity,
        });
        remove_empty_directories_v1(
            root,
            &child,
            podway_identity,
            current_uid,
            expected_device,
            &child_relative,
            budget,
        )?;
        validate_removal_ancestry_v1(
            root,
            directory,
            podway_identity,
            current_uid,
            expected_device,
            relative,
        )?;
        let current =
            nix::sys::stat::fstatat(directory, name.as_os_str(), AtFlags::AT_SYMLINK_NOFOLLOW)
                .map_err(|source| {
                    removal_path_error("reinspect removal residual", source.into())
                })?;
        if !identity.matches_stat(&current) {
            return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
        }
        unlinkat(directory, name.as_os_str(), UnlinkatFlags::RemoveDir)
            .map_err(|source| removal_path_error("remove empty residual", source.into()))?;
    }
    directory
        .sync_all()
        .map_err(|source| removal_path_error("sync removal residual", source))?;
    Ok(())
}

#[cfg(unix)]
fn validate_removal_ancestry_v1(
    root: &File,
    directory: &File,
    podway_identity: RemovalObjectIdentityV1,
    current_uid: u32,
    expected_device: u64,
    relative: &[RemovalPathComponentV1],
) -> Result<(), WorkspaceRemovalFilesystemErrorV1> {
    let mut current = File::from(
        openat(
            root,
            ".podway",
            OFlag::O_CLOEXEC | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_RDONLY,
            Mode::empty(),
        )
        .map_err(|source| removal_path_error("reopen .podway directory", source.into()))?,
    );
    validate_removal_directory(&current, current_uid, expected_device)?;
    let metadata = current
        .metadata()
        .map_err(|source| removal_path_error("reinspect .podway directory", source))?;
    if RemovalObjectIdentityV1::from_metadata(&metadata) != podway_identity {
        return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
    }
    for component in relative {
        let stat = nix::sys::stat::fstatat(
            &current,
            component.name.as_os_str(),
            AtFlags::AT_SYMLINK_NOFOLLOW,
        )
        .map_err(|source| removal_path_error("reinspect Podway ancestry", source.into()))?;
        if !component.identity.matches_stat(&stat) {
            return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
        }
        current = File::from(
            openat(
                &current,
                component.name.as_os_str(),
                OFlag::O_CLOEXEC | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_RDONLY,
                Mode::empty(),
            )
            .map_err(|source| removal_path_error("reopen Podway ancestry", source.into()))?,
        );
        validate_removal_directory(&current, current_uid, expected_device)?;
        let reopened = current
            .metadata()
            .map_err(|source| removal_path_error("reinspect Podway ancestry", source))?;
        if RemovalObjectIdentityV1::from_metadata(&reopened) != component.identity {
            return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
        }
    }
    let expected = relative
        .last()
        .map(|component| component.identity)
        .unwrap_or(podway_identity);
    let actual = directory
        .metadata()
        .map_err(|source| removal_path_error("reinspect deletion directory", source))?;
    if RemovalObjectIdentityV1::from_metadata(&actual) != expected {
        return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
    }
    Ok(())
}

#[cfg(unix)]
fn inspect_empty_directories_v1(
    directory: &File,
    current_uid: u32,
    expected_device: u64,
    depth: usize,
    budget: &mut RemovalTraversalBudgetV1,
) -> Result<bool, WorkspaceRemovalFilesystemErrorV1> {
    if depth > MAX_WORKSPACE_REMOVAL_DEPTH_V1 {
        return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
    }
    for name in removal_directory_entries(directory, budget)? {
        let stat =
            nix::sys::stat::fstatat(directory, name.as_os_str(), AtFlags::AT_SYMLINK_NOFOLLOW)
                .map_err(|source| removal_path_error("inspect removal residual", source.into()))?;
        let kind = SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT;
        if kind != SFlag::S_IFDIR {
            return Ok(false);
        }
        let child = File::from(
            openat(
                directory,
                name.as_os_str(),
                OFlag::O_CLOEXEC | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_RDONLY,
                Mode::empty(),
            )
            .map_err(|source| removal_path_error("open removal residual", source.into()))?,
        );
        validate_removal_directory(&child, current_uid, expected_device)?;
        let metadata = child
            .metadata()
            .map_err(|source| removal_path_error("inspect removal residual", source))?;
        if !RemovalObjectIdentityV1::from_metadata(&metadata).matches_stat(&stat) {
            return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
        }
        if !inspect_empty_directories_v1(&child, current_uid, expected_device, depth + 1, budget)? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(unix)]
struct RemovalTraversalBudgetV1 {
    remaining: usize,
}

#[cfg(unix)]
impl RemovalTraversalBudgetV1 {
    const fn new() -> Self {
        Self {
            remaining: MAX_WORKSPACE_REMOVAL_ENTRIES_V1,
        }
    }

    fn consume(&mut self) -> Result<(), WorkspaceRemovalFilesystemErrorV1> {
        self.remaining = self
            .remaining
            .checked_sub(1)
            .ok_or(WorkspaceRemovalFilesystemErrorV1::UnsafePath)?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkspaceGitObservationV1 {
    Preliminary,
    BoundRevalidation,
    CandidateRevalidation,
}

/// Controls whether `check_git_directory_conflicts` inspects SQLite Store kind on
/// intermediate `.podway` candidates and/or `G/.podway`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GitConflictStoreInspectionV1 {
    /// Inspect both intermediate candidates (`P..G`) and `G/.podway` Stores (pre-lease paths).
    All,
    /// Ordinary existing-workspace resolution (`existing_store`): inspect intermediate
    /// candidates (`P..G`) Stores always, and inspect `G/.podway` Store only when
    /// `G/.podway/config.yaml` is absent or invalid (when `G/.podway/config.yaml` is valid
    /// `git_worktree`, the caller's own Store open verifies `workspace_kind` without a second
    /// SQLite open or exclusive lease).
    OrdinaryExisting,
    /// Pre-lease maintenance path (`reset`/`remove`): inspect intermediate candidates (`P..G`)
    /// Stores always, and inspect `G/.podway` Store pre-lease only when its lockfiles are absent
    /// (when both lockfiles already exist, `ExclusiveMaintenanceLeaseV1` acquires `.podway/runtime/`
    /// first without creating files, then inspects `G/.podway` Store kind under the exclusive lease).
    MaintenancePreLease,
    /// Inspect only intermediate candidates (`P..G`) Stores; skip `G/.podway` Store because
    /// the caller already holds `ExclusiveMaintenanceLeaseV1` on `G/.podway` (config and
    /// marker checks still run on `G/.podway`).
    IntermediateOnly,
    /// Never open any Store or take any maintenance lease (`integration show`,
    /// `precheck_direct_removal_v1`, `observe_maintenance_snapshot`).
    None,
}

/// Classification of `.podway/config.yaml` on a standalone directory workspace.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DirectoryConfigStateV1 {
    Absent,
    ValidDirectory(podway_config::WorkspaceConfigV1),
    WrongKindGitWorktree,
    Corrupt,
}

/// Specific standalone directory configuration failure for ADR-0047 Settlement D-01 guidance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectoryConfigInvalidReasonV1 {
    /// `v1`–`v3` or `v4` (`workspace_kind: git_worktree`) config at a non-Git directory root.
    WrongKindGitWorktree,
    /// Missing `.podway/config.yaml` with a valid current-generation directory Store.
    MissingWithStore,
    /// Missing `.podway/config.yaml` with residuals only on `reset --all`.
    MissingForReset,
    /// Missing or corrupt `.podway/config.yaml` paired with legacy, unreadable, or mismatched Store
    /// on `reset --all` (requires restoring a valid `v4` directory config before resetting).
    ConfigRequiredForReset,
    /// Corrupt or invalid YAML `.podway/config.yaml` on a standalone directory workspace.
    Corrupt,
}

/// A validated workspace candidate discovered before Store admission.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ValidatedWorkspaceCandidateV1 {
    GitWorktree(Box<ValidatedWorktreeV1>),
    Directory(Box<ValidatedDirectoryWorkspaceV1>),
}

impl ValidatedWorkspaceCandidateV1 {
    pub const fn workspace_kind(&self) -> WorkspaceKindV1 {
        match self {
            Self::GitWorktree(_) => WorkspaceKindV1::GitWorktree,
            Self::Directory(_) => WorkspaceKindV1::Directory,
        }
    }

    pub fn root(&self) -> &LosslessPathV1 {
        match self {
            Self::GitWorktree(worktree) => worktree.roots().worktree_root(),
            Self::Directory(directory) => directory.root(),
        }
    }

    pub fn containment(&self) -> &ContainmentMetadataV1 {
        match self {
            Self::GitWorktree(worktree) => worktree.containment(),
            Self::Directory(directory) => directory.containment(),
        }
    }

    pub fn as_git_worktree(&self) -> Option<&ValidatedWorktreeV1> {
        match self {
            Self::GitWorktree(worktree) => Some(worktree),
            Self::Directory(_) => None,
        }
    }

    pub fn as_directory(&self) -> Option<&ValidatedDirectoryWorkspaceV1> {
        match self {
            Self::GitWorktree(_) => None,
            Self::Directory(directory) => Some(directory),
        }
    }

    pub fn marker_root_identity(&self) -> serde_json::Value {
        match self {
            Self::GitWorktree(worktree) => serde_json::json!({
                "workspace_kind": "git_worktree",
                "root_path_bytes_base64url": worktree.roots().worktree_root().path_bytes_base64url().as_str(),
                "common_dir_identity": worktree.identity().common_directory_fingerprint(),
                "worktree_admin_identity": worktree.identity().worktree_administration_fingerprint(),
            }),
            Self::Directory(directory) => serde_json::json!({
                "workspace_kind": "directory",
                "root_path_bytes_base64url": directory.root().path_bytes_base64url().as_str(),
                "directory_root_identity": directory.directory_root_identity(),
            }),
        }
    }

    pub fn same_transient_object_evidence(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::GitWorktree(a), Self::GitWorktree(b)) => a.same_transient_object_evidence(b),
            (Self::Directory(a), Self::Directory(b)) => a.same_transient_object_evidence(b),
            _ => false,
        }
    }
}

/// Exact failures that prevent a workspace from receiving direct execution authority.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorkspaceResolutionErrorV1 {
    Selector {
        source: SelectorValidationErrorV1,
    },
    Git {
        observation: WorkspaceGitObservationV1,
        source: GitResolveErrorV1,
    },
    ExistingBindingMissing,
    WorkspaceConfigInvalid,
    DirectoryConfigInvalid(DirectoryConfigInvalidReasonV1),
    DirectoryConfigMissingOnInit,
    DirectoryNotInitialized,
    AncestorGitDirectoryConflict,
    SameRootGitDirectoryConflict,
    IntermediatePodwayUnreadable,
    DirectoryStoreIdentityMismatch,
    ConfirmedRemovalTargetChanged,
    BootstrapBindingAlreadyPresent,
    ExpectedWorkspaceUuidMismatch {
        expected: WorkspaceId,
        actual: WorkspaceId,
    },
    GitStoreFingerprintMismatch {
        stored: StoreWorktreeIdentityV1,
        observed_common_directory_fingerprint: podway_core::Sha256Digest,
        observed_worktree_administration_fingerprint: podway_core::Sha256Digest,
    },
    PreliminaryIdentityWasNotCandidate {
        state: WorkspaceIdentityStateV1,
    },
    RevalidatedIdentityStateMismatch {
        expected: WorkspaceIdentityStateV1,
        actual: WorkspaceIdentityStateV1,
    },
    RevalidatedStoreIdentityMismatch {
        expected: Box<StoreWorkspaceIdentityV1>,
        actual: Box<StoreWorkspaceIdentityV1>,
    },
    StoredRootPathInvalid {
        source: SelectorValidationErrorV1,
    },
    WorkspaceRootPathInvalid {
        source: SelectorValidationErrorV1,
    },
    RuntimeDirectoryPathInvalid {
        source: SelectorValidationErrorV1,
    },
    RuntimeDirectoryPathUnsupportedPlatform,
    RuntimeDatabasePathChangedDuringResolution,
    WorkspaceRootConversion {
        source: StoreValueErrorV1,
    },
}

impl fmt::Display for WorkspaceResolutionErrorV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Selector { .. } => formatter.write_str("workspace selector is invalid"),
            Self::Git { observation, .. } => {
                write!(formatter, "{observation} Git observation failed")
            }
            Self::WorkspaceConfigInvalid | Self::DirectoryConfigInvalid(_) => {
                formatter.write_str("workspace configuration is invalid")
            }
            Self::DirectoryConfigMissingOnInit => {
                formatter.write_str("standalone directory workspace is missing .podway/config.yaml")
            }
            Self::DirectoryNotInitialized => {
                formatter.write_str("standalone directory workspace is not initialized")
            }
            Self::AncestorGitDirectoryConflict => formatter.write_str(
                "standalone directory workspace conflicts with an enclosing ancestor Git repository",
            ),
            Self::SameRootGitDirectoryConflict => formatter.write_str(
                "workspace root contains both .git metadata and a standalone directory workspace",
            ),
            Self::IntermediatePodwayUnreadable => formatter.write_str(
                "intermediate subdirectory .podway entry could not be inspected",
            ),
            Self::DirectoryStoreIdentityMismatch => formatter.write_str(
                "standalone directory workspace identity conflicts with the stored root",
            ),
            Self::ConfirmedRemovalTargetChanged => formatter.write_str(
                "resolved workspace target changed after interactive removal confirmation",
            ),
            Self::ExistingBindingMissing => {
                formatter.write_str("workspace database is missing for existing resolution")
            }
            Self::BootstrapBindingAlreadyPresent => {
                formatter.write_str("workspace database already exists for bootstrap resolution")
            }
            Self::ExpectedWorkspaceUuidMismatch { .. } => {
                formatter.write_str("workspace UUID does not match the expected durable UUID")
            }
            Self::GitStoreFingerprintMismatch { .. } => formatter.write_str(
                "workspace database binding does not match the preliminary Git observation",
            ),
            Self::PreliminaryIdentityWasNotCandidate { .. } => formatter
                .write_str("preliminary observation did not produce a candidate identity"),
            Self::RevalidatedIdentityStateMismatch { .. } => {
                formatter.write_str("revalidated workspace identity has an unexpected binding state")
            }
            Self::RevalidatedStoreIdentityMismatch { .. } => {
                formatter.write_str("revalidated workspace identity disagrees with the durable binding")
            }
            Self::StoredRootPathInvalid { .. } => formatter
                .write_str("stored validated root cannot be used as a canonical native path"),
            Self::WorkspaceRootPathInvalid { .. } => {
                formatter.write_str("validated workspace root cannot be decoded as a native path")
            }
            Self::RuntimeDirectoryPathInvalid { .. } => formatter
                .write_str("validated runtime directory cannot be decoded as a native path"),
            Self::RuntimeDirectoryPathUnsupportedPlatform => {
                formatter.write_str("runtime database paths require Unix native path support")
            }
            Self::RuntimeDatabasePathChangedDuringResolution => {
                formatter.write_str("runtime database path changed during revalidation")
            }
            Self::WorkspaceRootConversion { .. } => formatter
                .write_str("validated workspace root cannot be converted for Store binding"),
        }
    }
}

impl Error for WorkspaceResolutionErrorV1 {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::WorkspaceRootConversion { source } => Some(source),
            Self::Selector { .. }
            | Self::Git { .. }
            | Self::StoredRootPathInvalid { .. }
            | Self::WorkspaceRootPathInvalid { .. }
            | Self::RuntimeDirectoryPathInvalid { .. }
            | Self::WorkspaceConfigInvalid
            | Self::DirectoryConfigInvalid(_)
            | Self::DirectoryConfigMissingOnInit
            | Self::DirectoryNotInitialized
            | Self::AncestorGitDirectoryConflict
            | Self::SameRootGitDirectoryConflict
            | Self::IntermediatePodwayUnreadable
            | Self::DirectoryStoreIdentityMismatch
            | Self::ConfirmedRemovalTargetChanged
            | Self::ExistingBindingMissing
            | Self::BootstrapBindingAlreadyPresent
            | Self::ExpectedWorkspaceUuidMismatch { .. }
            | Self::GitStoreFingerprintMismatch { .. }
            | Self::PreliminaryIdentityWasNotCandidate { .. }
            | Self::RevalidatedIdentityStateMismatch { .. }
            | Self::RevalidatedStoreIdentityMismatch { .. }
            | Self::RuntimeDirectoryPathUnsupportedPlatform
            | Self::RuntimeDatabasePathChangedDuringResolution => None,
        }
    }
}

impl fmt::Display for WorkspaceGitObservationV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Preliminary => formatter.write_str("preliminary"),
            Self::BoundRevalidation => formatter.write_str("bound revalidation"),
            Self::CandidateRevalidation => formatter.write_str("candidate revalidation"),
        }
    }
}

/// A fully validated workspace prepared for the caller's subsequent Store open or update.
///
/// Display text is never identity. Canonical path bytes feed the durable fingerprints, while
/// `database_path` is only the exact local SQLite location opened after resolution succeeds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedWorkspaceV1 {
    workspace: ValidatedWorkspaceCandidateV1,
    store_identity: StoreWorkspaceIdentityV1,
    workspace_root: ValidatedWorkspaceRootV1,
    database_path: PathBuf,
    move_metadata: WorktreeMoveMetadataV1,
    schema_generation: u32,
}

impl ResolvedWorkspaceV1 {
    fn new_git(
        worktree: ValidatedWorktreeV1,
        database_path: PathBuf,
        schema_generation: u32,
    ) -> Result<Self, WorkspaceResolutionErrorV1> {
        let store_identity =
            StoreWorkspaceIdentityV1::GitWorktree(store_identity_from_git(worktree.identity()));
        let workspace_root = store_root_from_worktree(&worktree)?;
        let move_metadata = worktree.move_metadata().clone();
        Ok(Self {
            workspace: ValidatedWorkspaceCandidateV1::GitWorktree(Box::new(worktree)),
            store_identity,
            workspace_root,
            database_path,
            move_metadata,
            schema_generation,
        })
    }

    fn new_directory(
        directory: ValidatedDirectoryWorkspaceV1,
        database_path: PathBuf,
        schema_generation: u32,
    ) -> Result<Self, WorkspaceResolutionErrorV1> {
        let store_identity = StoreWorkspaceIdentityV1::Directory {
            workspace_uuid: directory.identity().workspace_id().clone(),
            directory_root_identity: directory.directory_root_identity().clone(),
        };
        let workspace_root = store_root_from_directory(&directory)?;
        let move_metadata = WorktreeMoveMetadataV1::stationary(directory.root().clone());
        Ok(Self {
            workspace: ValidatedWorkspaceCandidateV1::Directory(Box::new(directory)),
            store_identity,
            workspace_root,
            database_path,
            move_metadata,
            schema_generation,
        })
    }

    pub const fn workspace_kind(&self) -> WorkspaceKindV1 {
        self.workspace.workspace_kind()
    }

    pub fn workspace(&self) -> &ValidatedWorkspaceCandidateV1 {
        &self.workspace
    }

    pub fn root(&self) -> &LosslessPathV1 {
        self.workspace.root()
    }

    pub fn root_display(&self) -> &str {
        self.workspace.root().display().as_str()
    }

    pub fn workspace_uuid(&self) -> &WorkspaceId {
        self.store_identity.workspace_uuid()
    }

    pub fn workspace_identity(&self) -> &StoreWorkspaceIdentityV1 {
        &self.store_identity
    }

    pub fn git_worktree(&self) -> Option<&ValidatedWorktreeV1> {
        self.workspace.as_git_worktree()
    }

    pub fn directory(&self) -> Option<&ValidatedDirectoryWorkspaceV1> {
        self.workspace.as_directory()
    }

    /// Returns the Git worktree for `git_worktree` resolutions.
    /// Kind-safe callers should use [`Self::workspace`], [`Self::root`], [`Self::git_worktree`], or [`Self::directory`].
    #[cfg(any(test, feature = "test-support"))]
    pub fn worktree(&self) -> &ValidatedWorktreeV1 {
        self.workspace
            .as_git_worktree()
            .expect("git_worktree requested on a directory workspace resolution")
    }

    /// Returns the Git worktree store identity for `git_worktree` resolutions.
    /// Kind-safe callers should use [`Self::workspace_identity`] or [`Self::workspace_uuid`].
    #[cfg(any(test, feature = "test-support"))]
    pub fn store_identity(&self) -> &StoreWorktreeIdentityV1 {
        self.store_identity
            .git_worktree()
            .expect("git_worktree store identity requested on a directory workspace resolution")
    }

    pub fn workspace_root(&self) -> &ValidatedWorkspaceRootV1 {
        &self.workspace_root
    }

    pub fn database_path(&self) -> &Path {
        &self.database_path
    }

    pub(crate) fn schema_generation(&self) -> u32 {
        self.schema_generation
    }

    pub fn move_metadata(&self) -> &WorktreeMoveMetadataV1 {
        &self.move_metadata
    }
}

type DirectStoreBoundaryObserverV1 =
    std::sync::Arc<dyn Fn(podway_store::direct_store::DirectTransactionBoundaryV1) + Send + Sync>;

/// Direct resolution never invokes the daemon-era migration or binding inspector.
pub struct DirectWorkspaceResolverV1<R> {
    git_resolver: R,
    manifest: podway_core::Sha256Digest,
    store_boundary_observer: Option<DirectStoreBoundaryObserverV1>,
    artifact_hash_observer: Option<crate::native_execution::NativeArtifactHashObserverV1>,
    execution_groups: bool,
}

#[derive(Debug)]
pub enum DirectWorkspaceResolutionErrorV1 {
    Resolution(WorkspaceResolutionErrorV1),
    Store(DirectStoreErrorV1),
}

impl fmt::Display for DirectWorkspaceResolutionErrorV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Resolution(error) => error.fmt(formatter),
            Self::Store(error) => error.fmt(formatter),
        }
    }
}

impl Error for DirectWorkspaceResolutionErrorV1 {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Resolution(error) => Some(error),
            Self::Store(error) => Some(error),
        }
    }
}

impl From<WorkspaceResolutionErrorV1> for DirectWorkspaceResolutionErrorV1 {
    fn from(error: WorkspaceResolutionErrorV1) -> Self {
        Self::Resolution(error)
    }
}

impl From<DirectStoreErrorV1> for DirectWorkspaceResolutionErrorV1 {
    fn from(error: DirectStoreErrorV1) -> Self {
        Self::Store(error)
    }
}

impl<R: GitResolverContractV1> DirectWorkspaceResolverV1<R> {
    pub fn new(git_resolver: R, manifest: podway_core::Sha256Digest) -> Self {
        Self {
            git_resolver,
            manifest,
            store_boundary_observer: None,
            artifact_hash_observer: None,
            execution_groups: true,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn for_v15_fixture(git_resolver: R, manifest: podway_core::Sha256Digest) -> Self {
        let mut resolver = Self::new(git_resolver, manifest);
        resolver.execution_groups = false;
        resolver
    }

    pub(crate) const fn uses_execution_groups(&self) -> bool {
        self.execution_groups
    }

    fn store_layout_for_root(
        &self,
        root: ValidatedWorkspaceRootV1,
    ) -> Result<DirectWorkspaceLayoutV1, DirectWorkspaceResolutionErrorV1> {
        #[cfg(any(test, feature = "test-support"))]
        if !self.execution_groups {
            return Ok(DirectWorkspaceLayoutV1::for_v15_fixture(root)?);
        }
        Ok(DirectWorkspaceLayoutV1::new(root)?)
    }

    fn store_layout(
        &self,
        worktree: &ValidatedWorktreeV1,
    ) -> Result<DirectWorkspaceLayoutV1, DirectWorkspaceResolutionErrorV1> {
        self.store_layout_for_root(store_root_from_worktree(worktree)?)
    }

    fn store_layout_for_directory(
        &self,
        directory: &ValidatedDirectoryWorkspaceV1,
    ) -> Result<DirectWorkspaceLayoutV1, DirectWorkspaceResolutionErrorV1> {
        self.store_layout_for_root(store_root_from_directory(directory)?)
    }

    pub(crate) fn initial_workspace_config(&self) -> &'static [u8] {
        #[cfg(any(test, feature = "test-support"))]
        if !self.execution_groups {
            return podway_config::V15_FIXTURE_WORKSPACE_CONFIG_YAML_V1;
        }
        podway_config::DEFAULT_WORKSPACE_CONFIG_YAML_V1
    }

    /// Always renders `podway.workspace/v4` through `podway_config::render_directory_workspace_config_yaml_v4`.
    pub(crate) fn initial_directory_workspace_config(
        &self,
    ) -> Result<Vec<u8>, WorkspaceResolutionErrorV1> {
        podway_config::render_directory_workspace_config_yaml_v4(
            &podway_config::WorkspaceConfigV1::default_directory_v4(),
        )
        .map_err(|_| {
            WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                DirectoryConfigInvalidReasonV1::Corrupt,
            )
        })
    }

    /// Explicit instrumentation of actual Store boundaries; no product flags.
    #[doc(hidden)]
    pub fn with_store_boundary_observer_v1(
        mut self,
        observer: impl Fn(podway_store::direct_store::DirectTransactionBoundaryV1)
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.store_boundary_observer = Some(std::sync::Arc::new(observer));
        self
    }

    fn observed_store(&self, store: DirectStoreV1) -> DirectStoreV1 {
        match &self.store_boundary_observer {
            Some(observer) => {
                let observer = std::sync::Arc::clone(observer);
                store.with_boundary_observer(move |boundary| observer(boundary))
            }
            None => store,
        }
    }

    /// Observes actual artifact streaming for native qualification; no product flags.
    #[doc(hidden)]
    pub fn with_artifact_hash_observer_v1(
        mut self,
        observer: impl Fn(&LosslessPathV1, u64) + Send + Sync + 'static,
    ) -> Self {
        self.artifact_hash_observer = Some(std::sync::Arc::new(observer));
        self
    }

    pub(crate) fn native_workspace(
        &self,
        resolved: ResolvedWorkspaceV1,
    ) -> crate::native_execution::NativeDirectWorkspaceV1 {
        crate::native_execution::NativeDirectWorkspaceV1::new(resolved)
            .with_hash_observer(self.artifact_hash_observer.clone())
    }

    fn resolve_preliminary(
        &self,
        selector: &WorktreeSelectorV1,
    ) -> Result<ValidatedWorktreeV1, WorkspaceResolutionErrorV1> {
        let candidate = preliminary_selector(selector)?;
        let mut retries = 7;
        loop {
            let source = match self.git_resolver.resolve(candidate.clone()) {
                Ok(worktree) => return Ok(worktree),
                Err(source) => source,
            };
            let transient = matches!(
                source,
                GitResolveErrorV1::Invariant {
                    problem: podway_git::GitInvariantViolationV1::MetadataChangedDuringResolution,
                } | GitResolveErrorV1::Representation {
                    problem:
                        podway_git::GitRepresentationProblemV1::UnsupportedRepositoryLayout
                        | podway_git::GitRepresentationProblemV1::WorkspaceLayoutComponentNotDirectory,
                }
            );
            if !transient || retries == 0 {
                return Err(WorkspaceResolutionErrorV1::Git {
                    observation: WorkspaceGitObservationV1::Preliminary,
                    source,
                });
            }
            // Removal and init can replace containment between stat and open.
            // Restart discovery; only a complete stable snapshot is authority.
            retries -= 1;
            std::thread::sleep(std::time::Duration::from_micros(500));
        }
    }

    fn resolve_directory_preliminary(
        &self,
        selector: &WorktreeSelectorV1,
    ) -> Result<ValidatedDirectoryWorkspaceV1, WorkspaceResolutionErrorV1> {
        let candidate = preliminary_selector(selector)?;
        let mut retries = 7;
        loop {
            let source = match self.git_resolver.resolve_directory(candidate.clone()) {
                Ok(directory) => return Ok(directory),
                Err(source) => source,
            };
            let transient = matches!(
                source,
                GitResolveErrorV1::Invariant {
                    problem: podway_git::GitInvariantViolationV1::MetadataChangedDuringResolution,
                } | GitResolveErrorV1::Representation {
                    problem:
                        podway_git::GitRepresentationProblemV1::UnsupportedRepositoryLayout
                        | podway_git::GitRepresentationProblemV1::WorkspaceLayoutComponentNotDirectory,
                }
            );
            if !transient || retries == 0 {
                return Err(WorkspaceResolutionErrorV1::Git {
                    observation: WorkspaceGitObservationV1::Preliminary,
                    source,
                });
            }
            retries -= 1;
            std::thread::sleep(std::time::Duration::from_micros(500));
        }
    }

    fn inspect_directory_podway_stable(
        &self,
        directory: &ValidatedDirectoryWorkspaceV1,
        deadline: std::time::Instant,
        map_transient_to_maintenance: bool,
        for_integration: bool,
    ) -> Result<Option<PodwayCandidateHandleV1>, DirectWorkspaceResolutionErrorV1> {
        let mut retries = 7;
        loop {
            let result = if for_integration {
                NativeGitResolverV1::new().inspect_directory_podway_for_integration(directory)
            } else {
                NativeGitResolverV1::new().inspect_directory_podway(directory)
            };
            match result {
                Ok(handle) => return Ok(handle),
                Err(source) => {
                    let transient = matches!(
                        source,
                        GitResolveErrorV1::Invariant {
                            problem:
                                podway_git::GitInvariantViolationV1::MetadataChangedDuringResolution,
                        } | GitResolveErrorV1::Representation {
                            problem:
                                podway_git::GitRepresentationProblemV1::UnsupportedRepositoryLayout
                                | podway_git::GitRepresentationProblemV1::WorkspaceLayoutComponentNotDirectory,
                        }
                    );
                    if transient && retries > 0 && std::time::Instant::now() < deadline {
                        retries -= 1;
                        std::thread::sleep(std::time::Duration::from_micros(500));
                        continue;
                    }
                    if matches!(
                        source,
                        GitResolveErrorV1::Invariant {
                            problem:
                                podway_git::GitInvariantViolationV1::MetadataChangedDuringResolution,
                        }
                    ) && map_transient_to_maintenance
                    {
                        return Err(DirectWorkspaceResolutionErrorV1::Store(
                            DirectStoreErrorV1::Maintenance,
                        ));
                    }
                    return Err(WorkspaceResolutionErrorV1::Git {
                        observation: WorkspaceGitObservationV1::Preliminary,
                        source,
                    }
                    .into());
                }
            }
        }
    }

    /// ADR-0047 exact-root discovery and Git-nesting conflict guard: before any file-creating lease, marker, SHM, or destructive
    /// effect on a Git-discovered worktree `G`, inspect intermediate `.podway` candidates along
    /// `P .. G` (excluding `G`) and `G/.podway` itself for any standalone `directory` workspace.
    fn check_git_directory_conflicts(
        &self,
        selector_path: &LosslessPathV1,
        worktree: &ValidatedWorktreeV1,
        deadline: std::time::Instant,
        store_inspection: GitConflictStoreInspectionV1,
    ) -> Result<(), DirectWorkspaceResolutionErrorV1> {
        self.check_git_directory_conflicts_inner(
            selector_path,
            worktree,
            deadline,
            store_inspection,
            false,
        )
    }

    fn check_git_directory_conflicts_inner(
        &self,
        selector_path: &LosslessPathV1,
        worktree: &ValidatedWorktreeV1,
        deadline: std::time::Instant,
        store_inspection: GitConflictStoreInspectionV1,
        for_integration: bool,
    ) -> Result<(), DirectWorkspaceResolutionErrorV1> {
        // Synthetic unit-test fixtures constructed via `ValidatedWorktreeV1::new` carry no
        // request-local descriptors; real native resolutions always carry native evidence.
        if !worktree.same_transient_object_evidence(worktree) {
            return Ok(());
        }
        let inspect_intermediate_store = matches!(
            store_inspection,
            GitConflictStoreInspectionV1::All
                | GitConflictStoreInspectionV1::OrdinaryExisting
                | GitConflictStoreInspectionV1::MaintenancePreLease
                | GitConflictStoreInspectionV1::IntermediateOnly
        );
        let inspect_root_store = matches!(store_inspection, GitConflictStoreInspectionV1::All);
        let inspect_root_store_when_not_valid_git = matches!(
            store_inspection,
            GitConflictStoreInspectionV1::OrdinaryExisting
        );
        let inspect_root_store_if_locks_absent = matches!(
            store_inspection,
            GitConflictStoreInspectionV1::MaintenancePreLease
        );
        let map_candidate_error = |source: GitResolveErrorV1| -> DirectWorkspaceResolutionErrorV1 {
            if store_inspection != GitConflictStoreInspectionV1::None
                && matches!(
                    source,
                    GitResolveErrorV1::Invariant {
                        problem:
                            podway_git::GitInvariantViolationV1::MetadataChangedDuringResolution
                    }
                )
            {
                return DirectWorkspaceResolutionErrorV1::Store(DirectStoreErrorV1::Maintenance);
            }
            WorkspaceResolutionErrorV1::Git {
                observation: WorkspaceGitObservationV1::Preliminary,
                source,
            }
            .into()
        };
        let mut retries = 7;
        let inspection = loop {
            let result = if for_integration {
                NativeGitResolverV1::new()
                    .inspect_worktree_podway_candidates_for_integration(selector_path, worktree)
            } else {
                NativeGitResolverV1::new()
                    .inspect_worktree_podway_candidates(selector_path, worktree)
            };
            match result {
                Ok(inspection) => break inspection,
                Err(source)
                    if matches!(
                        source,
                        GitResolveErrorV1::Invariant {
                            problem:
                                podway_git::GitInvariantViolationV1::MetadataChangedDuringResolution,
                        } | GitResolveErrorV1::Representation {
                            problem:
                                podway_git::GitRepresentationProblemV1::UnsupportedRepositoryLayout
                                | podway_git::GitRepresentationProblemV1::WorkspaceLayoutComponentNotDirectory,
                        }
                    ) && retries > 0
                        && std::time::Instant::now() < deadline =>
                {
                    retries -= 1;
                    std::thread::sleep(std::time::Duration::from_micros(500));
                }
                Err(source) => return Err(map_candidate_error(source)),
            }
        };
        for intermediate in inspection.intermediate_candidates() {
            if self.candidate_identifies_directory(
                intermediate,
                deadline,
                store_inspection,
                inspect_intermediate_store,
                false,
                false,
            )? {
                return Err(WorkspaceResolutionErrorV1::AncestorGitDirectoryConflict.into());
            }
        }
        if let Some(root_candidate) = inspection.worktree_root_candidate()
            && self.candidate_identifies_directory(
                root_candidate,
                deadline,
                store_inspection,
                inspect_root_store,
                inspect_root_store_when_not_valid_git,
                inspect_root_store_if_locks_absent,
            )?
        {
            return Err(WorkspaceResolutionErrorV1::SameRootGitDirectoryConflict.into());
        }
        for intermediate in inspection.intermediate_candidates() {
            intermediate
                .validate_unchanged()
                .map_err(map_candidate_error)?;
        }
        if let Some(root_candidate) = inspection.worktree_root_candidate() {
            root_candidate
                .validate_unchanged()
                .map_err(map_candidate_error)?;
        }
        Ok(())
    }

    fn candidate_identifies_directory(
        &self,
        candidate: &PodwayCandidateHandleV1,
        deadline: std::time::Instant,
        store_inspection: GitConflictStoreInspectionV1,
        inspect_store: bool,
        inspect_store_when_not_valid_git: bool,
        inspect_store_if_locks_absent: bool,
    ) -> Result<bool, DirectWorkspaceResolutionErrorV1> {
        let is_intermediate = !candidate.is_worktree_root();
        let map_git_error = |source: GitResolveErrorV1| -> DirectWorkspaceResolutionErrorV1 {
            if store_inspection != GitConflictStoreInspectionV1::None
                && matches!(
                    source,
                    GitResolveErrorV1::Invariant {
                        problem:
                            podway_git::GitInvariantViolationV1::MetadataChangedDuringResolution,
                    }
                )
            {
                return DirectWorkspaceResolutionErrorV1::Store(DirectStoreErrorV1::Maintenance);
            }
            if is_intermediate
                && matches!(
                    source,
                    GitResolveErrorV1::PermissionDenied { .. } | GitResolveErrorV1::Io { .. }
                )
            {
                return WorkspaceResolutionErrorV1::IntermediatePodwayUnreadable.into();
            }
            WorkspaceResolutionErrorV1::Git {
                observation: WorkspaceGitObservationV1::Preliminary,
                source,
            }
            .into()
        };

        // 1. Config inspection without a lease or Store open.
        let mut has_valid_git_config = false;
        match candidate.read_bounded_config(podway_config::MAX_WORKSPACE_CONFIG_BYTES_V1) {
            Ok(Some(config_file)) => {
                if let Ok(config) =
                    podway_config::parse_workspace_config_any_kind_v1(config_file.bytes())
                {
                    if config.resolved_workspace_kind() == WorkspaceKindV1::Directory {
                        return Ok(true);
                    }
                    has_valid_git_config = true;
                }
            }
            Ok(None) => {}
            Err(source) if is_intermediate => {
                return Err(map_git_error(source));
            }
            Err(_) => {}
        }

        // 2. Maintenance marker inspection without a lease or Store open.
        for file_name in [
            "removal.marker",
            "reset-all.marker",
            "maintenance-intent.json",
        ] {
            match candidate.read_bounded_runtime_file(file_name, 1_048_576) {
                Ok(Some(marker_file)) => {
                    if let Ok(value) =
                        serde_json::from_slice::<serde_json::Value>(marker_file.bytes())
                        && value
                            .get("root_identity")
                            .and_then(|root| root.get("workspace_kind"))
                            .and_then(serde_json::Value::as_str)
                            == Some("directory")
                    {
                        return Ok(true);
                    }
                }
                Ok(None) => {}
                Err(source)
                    if is_intermediate
                        && store_inspection != GitConflictStoreInspectionV1::None =>
                {
                    return Err(map_git_error(source));
                }
                Err(_) => {}
            }
        }

        // 3. Non-creating read-only Store kind inspection (`create = false`), skipped for
        // `integration show` which must never open SQLite and skipped on `G/.podway` for
        // ordinary existing Git commands when `G/.podway/config.yaml` is already valid Git config
        // and maintenance lockfiles are present.
        let should_consider_store =
            inspect_store || inspect_store_when_not_valid_git || inspect_store_if_locks_absent;
        if should_consider_store && candidate.runtime_directory().is_some() {
            match candidate.runtime_file_presence(STATE_DATABASE_FILE_NAME_V1) {
                Ok(LocalPathPresenceV1::Present) => {
                    let root = store_root_from_lossless_path(candidate.candidate_root())?;
                    let layout = self.store_layout_for_root(root)?;
                    let locks_present = layout.maintenance_lock().try_exists().unwrap_or(false)
                        && layout.intent_lock().try_exists().unwrap_or(false);
                    if inspect_store
                        || (inspect_store_when_not_valid_git
                            && (!has_valid_git_config || !locks_present))
                        || (inspect_store_if_locks_absent && !locks_present)
                    {
                        match inspect_direct_store_workspace_kind_v1(&layout, deadline) {
                            Ok(DirectStoreKindInspectionV1::Kind(WorkspaceKindV1::Directory)) => {
                                return Ok(true);
                            }
                            Ok(
                                DirectStoreKindInspectionV1::Kind(WorkspaceKindV1::GitWorktree)
                                | DirectStoreKindInspectionV1::Absent
                                | DirectStoreKindInspectionV1::Legacy { .. },
                            ) => {}
                            Ok(DirectStoreKindInspectionV1::Maintenance)
                                if is_intermediate && !has_valid_git_config =>
                            {
                                return Err(DirectStoreErrorV1::Maintenance.into());
                            }
                            Ok(DirectStoreKindInspectionV1::Newer { generation })
                                if is_intermediate && !has_valid_git_config =>
                            {
                                return Err(DirectStoreErrorV1::UnsupportedGeneration {
                                    generation,
                                }
                                .into());
                            }
                            Ok(DirectStoreKindInspectionV1::Unrecognized)
                                if is_intermediate && !has_valid_git_config =>
                            {
                                return Err(
                                    WorkspaceResolutionErrorV1::IntermediatePodwayUnreadable.into(),
                                );
                            }
                            Ok(_) => {}
                            Err(
                                error @ (DirectStoreErrorV1::Maintenance
                                | DirectStoreErrorV1::Busy
                                | DirectStoreErrorV1::ConnectionBusy
                                | DirectStoreErrorV1::ReadAdmissionBusy),
                            ) => {
                                return Err(error.into());
                            }
                            Err(_) if is_intermediate => {
                                return Err(
                                    WorkspaceResolutionErrorV1::IntermediatePodwayUnreadable.into(),
                                );
                            }
                            Err(_) => {}
                        }
                    }
                }
                Ok(LocalPathPresenceV1::Missing) => {}
                Err(source) if is_intermediate => {
                    return Err(map_git_error(source));
                }
                Err(_) => {}
            }
        }

        Ok(false)
    }

    fn store_for_candidate(
        &self,
        candidate: &ValidatedWorkspaceCandidateV1,
    ) -> Result<DirectStoreV1, DirectWorkspaceResolutionErrorV1> {
        let store = match candidate {
            ValidatedWorkspaceCandidateV1::GitWorktree(worktree) => {
                let layout = self.store_layout(worktree)?;
                DirectStoreV1::new(
                    layout,
                    self.manifest.clone(),
                    worktree.identity().common_directory_fingerprint().clone(),
                    worktree
                        .identity()
                        .worktree_administration_fingerprint()
                        .clone(),
                )
            }
            ValidatedWorkspaceCandidateV1::Directory(directory) => {
                let layout = self.store_layout_for_directory(directory)?;
                DirectStoreV1::new_directory(
                    layout,
                    self.manifest.clone(),
                    directory.directory_root_identity().clone(),
                )
            }
        };
        Ok(self.observed_store(store))
    }

    /// Resolve Git authority without inspecting SQLite or inventing a durable UUID.
    pub fn resolve_candidate(
        &self,
        selector: WorktreeSelectorV1,
    ) -> Result<(ValidatedWorktreeV1, DirectStoreV1), DirectWorkspaceResolutionErrorV1> {
        let worktree = self.resolve_preliminary(&selector)?;
        require_candidate_identity(&worktree)?;
        self.check_git_directory_conflicts(
            selector.path(),
            &worktree,
            std::time::Instant::now() + std::time::Duration::from_secs(5),
            GitConflictStoreInspectionV1::All,
        )?;
        let candidate = ValidatedWorkspaceCandidateV1::GitWorktree(Box::new(worktree.clone()));
        let store = self.store_for_candidate(&candidate)?;
        Ok((worktree, store))
    }

    /// Resolve a candidate for `workspace.init` with explicit target `workspace_kind`.
    /// Enforces ADR-0047 Settlement D-01 precedence: same-root and ancestor `.git` directory
    /// conflicts (`WORKSPACE_ID_CONFLICT`) take precedence over `WORKSPACE_INIT_CONFLICT`.
    pub(crate) fn resolve_workspace_candidate_for_init(
        &self,
        selector: WorktreeSelectorV1,
        workspace_kind: WorkspaceKindV1,
        deadline: std::time::Instant,
        store_inspection: GitConflictStoreInspectionV1,
    ) -> Result<(ValidatedWorkspaceCandidateV1, DirectStoreV1), DirectWorkspaceResolutionErrorV1>
    {
        match workspace_kind {
            WorkspaceKindV1::GitWorktree => {
                let worktree = self.resolve_preliminary(&selector)?;
                require_candidate_identity(&worktree)?;
                self.check_git_directory_conflicts(
                    selector.path(),
                    &worktree,
                    deadline,
                    store_inspection,
                )?;
                let candidate = ValidatedWorkspaceCandidateV1::GitWorktree(Box::new(worktree));
                let store = self.store_for_candidate(&candidate)?;
                Ok((candidate, store))
            }
            WorkspaceKindV1::Directory => match self.resolve_directory_preliminary(&selector) {
                Ok(directory) => {
                    require_directory_candidate_identity(&directory)?;
                    let candidate = ValidatedWorkspaceCandidateV1::Directory(Box::new(directory));
                    let store = self.store_for_candidate(&candidate)?;
                    Ok((candidate, store))
                }
                Err(WorkspaceResolutionErrorV1::Git {
                    source:
                        GitResolveErrorV1::Representation {
                            problem: GitRepresentationProblemV1::DirectoryInsideGitRepository,
                        },
                    ..
                }) => {
                    // Same-root or ancestor `.git` over an existing directory workspace
                    // takes precedence over `DirectoryInsideGitRepository` (`WORKSPACE_INIT_CONFLICT`).
                    if let Ok(worktree) = self.resolve_preliminary(&selector) {
                        require_candidate_identity(&worktree)?;
                        self.check_git_directory_conflicts(
                            selector.path(),
                            &worktree,
                            deadline,
                            store_inspection,
                        )?;
                    }
                    Err(WorkspaceResolutionErrorV1::Git {
                        observation: WorkspaceGitObservationV1::Preliminary,
                        source: GitResolveErrorV1::Representation {
                            problem: GitRepresentationProblemV1::DirectoryInsideGitRepository,
                        },
                    }
                    .into())
                }
                Err(error) => Err(error.into()),
            },
        }
    }

    /// Shared candidate resolution for maintenance (`reset`, `remove`, precheck, recovery observation).
    /// Checks native Git discovery first (with ancestor/same-root `.git` directory conflict guards),
    /// and admits exact-root `directory` only on a clean `NonGitRepository` result.
    pub(crate) fn resolve_workspace_candidate_existing(
        &self,
        selector: WorktreeSelectorV1,
        allow_absent_directory_podway: bool,
        deadline: std::time::Instant,
        store_inspection: GitConflictStoreInspectionV1,
    ) -> Result<(ValidatedWorkspaceCandidateV1, DirectStoreV1), DirectWorkspaceResolutionErrorV1>
    {
        match self.resolve_preliminary(&selector) {
            Ok(worktree) => {
                require_candidate_identity(&worktree)?;
                self.check_git_directory_conflicts(
                    selector.path(),
                    &worktree,
                    deadline,
                    store_inspection,
                )?;
                let candidate = ValidatedWorkspaceCandidateV1::GitWorktree(Box::new(worktree));
                let store = self.store_for_candidate(&candidate)?;
                Ok((candidate, store))
            }
            Err(WorkspaceResolutionErrorV1::Git {
                source: GitResolveErrorV1::NonGitRepository,
                ..
            }) => {
                let directory = self.resolve_directory_preliminary(&selector)?;
                require_directory_candidate_identity(&directory)?;
                let podway = self.inspect_directory_podway_stable(
                    &directory,
                    deadline,
                    store_inspection != GitConflictStoreInspectionV1::None,
                    false,
                )?;
                if podway.is_none() && !allow_absent_directory_podway {
                    return Err(WorkspaceResolutionErrorV1::Git {
                        observation: WorkspaceGitObservationV1::Preliminary,
                        source: GitResolveErrorV1::NonGitRepository,
                    }
                    .into());
                }
                let candidate = ValidatedWorkspaceCandidateV1::Directory(Box::new(directory));
                let store = self.store_for_candidate(&candidate)?;
                Ok((candidate, store))
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Resolve either a Git worktree or exact-root standalone directory for `integration show`
    /// without opening the Store or taking any maintenance lease.
    pub(crate) fn resolve_for_integration_show(
        &self,
        selector: WorktreeSelectorV1,
    ) -> Result<ValidatedWorkspaceCandidateV1, DirectWorkspaceResolutionErrorV1> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        match NativeGitResolverV1::new().resolve_git_only(selector.clone()) {
            Ok(worktree) => {
                // Config and readable marker checks only (`None`, `for_integration = true`):
                // never open SQLite and never fail on unreadable or non-directory `.podway/runtime`.
                self.check_git_directory_conflicts_inner(
                    selector.path(),
                    &worktree,
                    deadline,
                    GitConflictStoreInspectionV1::None,
                    true,
                )?;
                Ok(ValidatedWorkspaceCandidateV1::GitWorktree(Box::new(
                    worktree,
                )))
            }
            Err(GitResolveErrorV1::NonGitRepository) => {
                // Skip `.podway/runtime` containment checks so `integration show` on a standalone
                // directory workspace stays independent of unreadable or abnormal `.podway/runtime`.
                let candidate = preliminary_selector(&selector)?;
                let directory = NativeGitResolverV1::new()
                    .resolve_directory_without_containment(candidate)
                    .map_err(|source| WorkspaceResolutionErrorV1::Git {
                        observation: WorkspaceGitObservationV1::Preliminary,
                        source,
                    })?;
                require_directory_candidate_identity(&directory)?;
                let podway =
                    self.inspect_directory_podway_stable(&directory, deadline, false, true)?;
                let Some(podway) = podway else {
                    return Err(WorkspaceResolutionErrorV1::Git {
                        observation: WorkspaceGitObservationV1::Preliminary,
                        source: GitResolveErrorV1::NonGitRepository,
                    }
                    .into());
                };
                // Check active markers without opening SQLite or taking a lease (Standalone directory maintenance matrix: active maintenance marker precedes config),
                // only when `.podway/runtime` is an accessible directory.
                if podway.runtime_directory().is_some() {
                    let layout = self.store_layout_for_directory(&directory)?;
                    if podway_store::direct_store::observe_direct_maintenance_marker_state_v1(
                        &layout,
                    )?
                    .is_some()
                    {
                        return Err(DirectStoreErrorV1::Maintenance.into());
                    }
                }
                Ok(ValidatedWorkspaceCandidateV1::Directory(Box::new(
                    directory,
                )))
            }
            Err(source) => Err(WorkspaceResolutionErrorV1::Git {
                observation: WorkspaceGitObservationV1::Preliminary,
                source,
            }
            .into()),
        }
    }

    /// Inspects `.podway/config.yaml` on a validated standalone directory workspace without
    /// taking a lease or opening SQLite.
    pub(crate) fn inspect_directory_config_state(
        &self,
        directory: &ValidatedDirectoryWorkspaceV1,
    ) -> Result<DirectoryConfigStateV1, WorkspaceResolutionErrorV1> {
        let mut retries = 7;
        loop {
            let handle = match NativeGitResolverV1::new().inspect_directory_podway(directory) {
                Ok(Some(handle)) => handle,
                Ok(None) => return Ok(DirectoryConfigStateV1::Absent),
                Err(source)
                    if matches!(
                        source,
                        GitResolveErrorV1::Invariant {
                            problem:
                                podway_git::GitInvariantViolationV1::MetadataChangedDuringResolution,
                        }
                    ) && retries > 0 =>
                {
                    retries -= 1;
                    std::thread::sleep(std::time::Duration::from_micros(500));
                    continue;
                }
                Err(source) => {
                    return Err(WorkspaceResolutionErrorV1::Git {
                        observation: WorkspaceGitObservationV1::Preliminary,
                        source,
                    });
                }
            };
            let file = match handle
                .read_bounded_config(podway_config::MAX_WORKSPACE_CONFIG_BYTES_V1)
            {
                Ok(Some(file)) => file,
                Ok(None) => return Ok(DirectoryConfigStateV1::Absent),
                Err(
                    GitResolveErrorV1::Representation {
                        problem:
                            GitRepresentationProblemV1::LocalFileTooLarge
                            | GitRepresentationProblemV1::NonRegularArtifact,
                    }
                    | GitResolveErrorV1::SymlinkEscape { .. },
                ) => return Ok(DirectoryConfigStateV1::Corrupt),
                Err(source)
                    if matches!(
                        source,
                        GitResolveErrorV1::Invariant {
                            problem:
                                podway_git::GitInvariantViolationV1::MetadataChangedDuringResolution,
                        }
                    ) && retries > 0 =>
                {
                    retries -= 1;
                    std::thread::sleep(std::time::Duration::from_micros(500));
                    continue;
                }
                Err(source) => {
                    return Err(WorkspaceResolutionErrorV1::Git {
                        observation: WorkspaceGitObservationV1::Preliminary,
                        source,
                    });
                }
            };
            let state = match podway_config::parse_workspace_config_any_kind_v1(file.bytes()) {
                Ok(config)
                    if config.schema == podway_config::WORKSPACE_SCHEMA_V4
                        && config.resolved_workspace_kind() == WorkspaceKindV1::Directory =>
                {
                    DirectoryConfigStateV1::ValidDirectory(config)
                }
                Ok(config) if config.resolved_workspace_kind() == WorkspaceKindV1::GitWorktree => {
                    DirectoryConfigStateV1::WrongKindGitWorktree
                }
                Ok(_) | Err(_) => DirectoryConfigStateV1::Corrupt,
            };
            match handle.validate_unchanged() {
                Ok(()) => return Ok(state),
                Err(source)
                    if matches!(
                        source,
                        GitResolveErrorV1::Invariant {
                            problem:
                                podway_git::GitInvariantViolationV1::MetadataChangedDuringResolution,
                        }
                    ) && retries > 0 =>
                {
                    retries -= 1;
                    std::thread::sleep(std::time::Duration::from_micros(500));
                    continue;
                }
                Err(source) => {
                    return Err(WorkspaceResolutionErrorV1::Git {
                        observation: WorkspaceGitObservationV1::Preliminary,
                        source,
                    });
                }
            }
        }
    }

    /// Existing configuration is admitted before opening SQLite. Missing configuration retains
    /// default admission so fresh initialization and Store absence keep their existing behavior.
    pub fn validate_workspace_config(
        &self,
        worktree: &ValidatedWorktreeV1,
    ) -> Result<(), WorkspaceResolutionErrorV1> {
        let mut bytes = worktree
            .roots()
            .worktree_root()
            .decode_path_bytes()
            .map_err(|source| WorkspaceResolutionErrorV1::WorkspaceRootPathInvalid { source })?;
        if bytes != b"/" {
            bytes.push(b'/');
        }
        bytes.extend_from_slice(b".podway/config.yaml");
        let path = LosslessPathV1::from_raw_bytes(
            bytes.clone(),
            DiagnosticPathDisplayV1::new("worktree workspace configuration")
                .expect("fixed configuration diagnostic is valid"),
        )
        .map_err(|source| WorkspaceResolutionErrorV1::WorkspaceRootPathInvalid { source })?;
        #[cfg(unix)]
        if fs::symlink_metadata(PathBuf::from(OsString::from_vec(bytes)))
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        {
            return Ok(());
        }
        let source = NativeGitResolverV1::new()
            .read_bounded_local_file(
                worktree,
                &path,
                podway_config::MAX_WORKSPACE_CONFIG_BYTES_V1,
            )
            .map_err(|_| WorkspaceResolutionErrorV1::WorkspaceConfigInvalid)?;
        if source.canonical_path() != &path {
            return Err(WorkspaceResolutionErrorV1::WorkspaceConfigInvalid);
        }
        match podway_config::parse_workspace_config_v1(source.bytes()) {
            Ok(_) => Ok(()),
            Err(_) => {
                if let Ok(config) =
                    podway_config::parse_workspace_config_any_kind_v1(source.bytes())
                    && config.resolved_workspace_kind() == WorkspaceKindV1::Directory
                {
                    return Err(WorkspaceResolutionErrorV1::SameRootGitDirectoryConflict);
                }
                Err(WorkspaceResolutionErrorV1::WorkspaceConfigInvalid)
            }
        }
    }

    fn validate_directory_workspace_config(
        &self,
        directory: &ValidatedDirectoryWorkspaceV1,
    ) -> Result<(), WorkspaceResolutionErrorV1> {
        match self.inspect_directory_config_state(directory)? {
            DirectoryConfigStateV1::ValidDirectory(_) => Ok(()),
            DirectoryConfigStateV1::WrongKindGitWorktree => {
                Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                    DirectoryConfigInvalidReasonV1::WrongKindGitWorktree,
                ))
            }
            DirectoryConfigStateV1::Absent => {
                Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                    DirectoryConfigInvalidReasonV1::MissingWithStore,
                ))
            }
            DirectoryConfigStateV1::Corrupt => {
                Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                    DirectoryConfigInvalidReasonV1::Corrupt,
                ))
            }
        }
    }

    pub fn manifest(&self) -> &podway_core::Sha256Digest {
        &self.manifest
    }

    /// Revalidate a Git-only maintenance candidate after native lock acquisition.
    pub fn revalidate_candidate(
        &self,
        worktree: &ValidatedWorktreeV1,
    ) -> Result<(), WorkspaceResolutionErrorV1> {
        self.revalidate_workspace_candidate(&ValidatedWorkspaceCandidateV1::GitWorktree(Box::new(
            worktree.clone(),
        )))
    }

    /// Revalidate either a Git worktree or standalone directory candidate (TOCTOU precommit
    /// guard: re-verifies no enclosing or same-root `.git` appeared concurrently on directories).
    pub(crate) fn revalidate_workspace_candidate(
        &self,
        candidate: &ValidatedWorkspaceCandidateV1,
    ) -> Result<(), WorkspaceResolutionErrorV1> {
        match candidate {
            ValidatedWorkspaceCandidateV1::GitWorktree(worktree) => {
                let selector = WorktreeSelectorV1::new(
                    podway_git::WORKTREE_SELECTOR_VERSION_V1,
                    None,
                    worktree.roots().worktree_root().clone(),
                )
                .map_err(|source| WorkspaceResolutionErrorV1::Selector { source })?;
                let actual = self.git_resolver.resolve(selector).map_err(|source| {
                    WorkspaceResolutionErrorV1::Git {
                        observation: WorkspaceGitObservationV1::CandidateRevalidation,
                        source,
                    }
                })?;
                require_candidate_identity(&actual)?;
                if worktree.identity().common_directory_fingerprint()
                    != actual.identity().common_directory_fingerprint()
                    || worktree.identity().worktree_administration_fingerprint()
                        != actual.identity().worktree_administration_fingerprint()
                {
                    return Err(
                        WorkspaceResolutionErrorV1::RuntimeDatabasePathChangedDuringResolution,
                    );
                }
                require_same_transient_objects(
                    worktree,
                    &actual,
                    WorkspaceGitObservationV1::CandidateRevalidation,
                )?;
                require_stable_database_path(
                    &database_path_from_containment(worktree.containment())?,
                    actual.containment(),
                )?;
                Ok(())
            }
            ValidatedWorkspaceCandidateV1::Directory(directory) => {
                let selector = WorktreeSelectorV1::new_directory(
                    podway_git::WORKTREE_SELECTOR_VERSION_V1,
                    None,
                    directory.root().clone(),
                )
                .map_err(|source| WorkspaceResolutionErrorV1::Selector { source })?;
                let actual = match self.git_resolver.resolve_directory(selector) {
                    Ok(actual) => actual,
                    Err(GitResolveErrorV1::Representation {
                        problem: GitRepresentationProblemV1::DirectoryInsideGitRepository,
                    }) => {
                        return Err(self.classify_concurrent_git_conflict(directory.root()));
                    }
                    Err(source) => {
                        return Err(WorkspaceResolutionErrorV1::Git {
                            observation: WorkspaceGitObservationV1::CandidateRevalidation,
                            source,
                        });
                    }
                };
                require_directory_candidate_identity(&actual)?;
                if directory.directory_root_identity() != actual.directory_root_identity() {
                    return Err(
                        WorkspaceResolutionErrorV1::RuntimeDatabasePathChangedDuringResolution,
                    );
                }
                require_same_directory_transient_objects(
                    directory,
                    &actual,
                    WorkspaceGitObservationV1::CandidateRevalidation,
                )?;
                if let Err(error) = NativeGitResolverV1::new().verify_no_enclosing_git(&actual) {
                    return Err(match error {
                        GitResolveErrorV1::Representation {
                            problem: GitRepresentationProblemV1::DirectoryInsideGitRepository,
                        } => self.classify_concurrent_git_conflict(directory.root()),
                        source => WorkspaceResolutionErrorV1::Git {
                            observation: WorkspaceGitObservationV1::CandidateRevalidation,
                            source,
                        },
                    });
                }
                require_stable_database_path(
                    &database_path_from_containment(directory.containment())?,
                    actual.containment(),
                )?;
                Ok(())
            }
        }
    }

    fn classify_concurrent_git_conflict(
        &self,
        directory_root: &LosslessPathV1,
    ) -> WorkspaceResolutionErrorV1 {
        let Ok(selector) = WorktreeSelectorV1::new(
            podway_git::WORKTREE_SELECTOR_VERSION_V1,
            None,
            directory_root.clone(),
        ) else {
            return WorkspaceResolutionErrorV1::SameRootGitDirectoryConflict;
        };
        match NativeGitResolverV1::new().resolve_git_only(selector) {
            Ok(worktree) if worktree.roots().worktree_root() != directory_root => {
                WorkspaceResolutionErrorV1::AncestorGitDirectoryConflict
            }
            _ => WorkspaceResolutionErrorV1::SameRootGitDirectoryConflict,
        }
    }

    /// Lightweight read-only hint for error rendering (`WORKSPACE_ID_CONFLICT` guidance on moved/copied directory).
    pub(crate) fn selector_is_non_git_directory(&self, selector: &WorktreeSelectorV1) -> bool {
        matches!(
            self.resolve_preliminary(selector),
            Err(WorkspaceResolutionErrorV1::Git {
                source: GitResolveErrorV1::NonGitRepository,
                ..
            })
        )
    }

    pub fn resolve_existing(
        &self,
        selector: WorktreeSelectorV1,
        expected_workspace_id: Option<&WorkspaceId>,
        deadline: std::time::Instant,
    ) -> Result<(ResolvedWorkspaceV1, DirectStoreV1), DirectWorkspaceResolutionErrorV1> {
        let (resolved, store, _) =
            self.resolve_existing_with_binding(selector, expected_workspace_id, deadline)?;
        Ok((resolved, store))
    }

    pub fn resolve_existing_with_binding(
        &self,
        selector: WorktreeSelectorV1,
        expected_workspace_id: Option<&WorkspaceId>,
        deadline: std::time::Instant,
    ) -> Result<
        (ResolvedWorkspaceV1, DirectStoreV1, WorkspaceBindingV1),
        DirectWorkspaceResolutionErrorV1,
    > {
        self.resolve_existing_with_binding_inner(selector, expected_workspace_id, deadline, false)
    }

    /// Used by `init --workspace-kind directory --repair` to verify an existing `Current`
    /// directory Store binding before reconstructing a missing default `podway.workspace/v4`.
    pub(crate) fn resolve_existing_for_directory_repair(
        &self,
        selector: WorktreeSelectorV1,
        expected_workspace_id: Option<&WorkspaceId>,
        deadline: std::time::Instant,
    ) -> Result<
        (ResolvedWorkspaceV1, DirectStoreV1, WorkspaceBindingV1),
        DirectWorkspaceResolutionErrorV1,
    > {
        self.resolve_existing_with_binding_inner(selector, expected_workspace_id, deadline, true)
    }

    fn resolve_existing_with_binding_inner(
        &self,
        selector: WorktreeSelectorV1,
        expected_workspace_id: Option<&WorkspaceId>,
        deadline: std::time::Instant,
        allow_missing_directory_config: bool,
    ) -> Result<
        (ResolvedWorkspaceV1, DirectStoreV1, WorkspaceBindingV1),
        DirectWorkspaceResolutionErrorV1,
    > {
        let (preliminary, store, database_path) =
            self.existing_store(&selector, allow_missing_directory_config, deadline)?;
        let binding = store.read(deadline, |snapshot| Ok(snapshot.binding().clone()))?;
        let resolved = self.resolve_admitted_binding(
            &preliminary,
            &database_path,
            &selector,
            expected_workspace_id,
            &binding,
        )?;
        Ok((resolved, store, binding))
    }

    /// Compose resolver admission and one operation without exposing Store guards.
    pub(crate) fn resolve_existing_and_read<T, E>(
        &self,
        selector: WorktreeSelectorV1,
        expected_workspace_id: Option<&WorkspaceId>,
        deadline: std::time::Instant,
        operation: impl FnOnce(&ResolvedWorkspaceV1, &DirectReadSnapshotV1<'_>) -> Result<T, E>,
    ) -> Result<T, E>
    where
        E: From<DirectWorkspaceResolutionErrorV1> + From<DirectStoreErrorV1>,
    {
        let (preliminary, store, database_path) =
            self.existing_store(&selector, false, deadline)?;
        match store.read_admitting_typed(
            deadline,
            |binding| {
                self.resolve_admitted_binding(
                    &preliminary,
                    &database_path,
                    &selector,
                    expected_workspace_id,
                    binding,
                )
            },
            |resolved, snapshot| operation(&resolved, snapshot),
        ) {
            Ok(result) => result,
            Err(DirectReadFailureV1::Admission(error)) => {
                Err(DirectWorkspaceResolutionErrorV1::Store(error).into())
            }
            Err(DirectReadFailureV1::Resolver(error)) => Err(error.into()),
            Err(DirectReadFailureV1::Operation(error)) => Err(error.into()),
        }
    }

    fn existing_store(
        &self,
        selector: &WorktreeSelectorV1,
        allow_missing_directory_config: bool,
        deadline: std::time::Instant,
    ) -> Result<
        (ValidatedWorkspaceCandidateV1, DirectStoreV1, PathBuf),
        DirectWorkspaceResolutionErrorV1,
    > {
        match self.resolve_preliminary(selector) {
            Ok(preliminary) => {
                require_candidate_identity(&preliminary)?;
                self.check_git_directory_conflicts(
                    selector.path(),
                    &preliminary,
                    deadline,
                    GitConflictStoreInspectionV1::OrdinaryExisting,
                )?;
                let layout = self.store_layout(&preliminary)?;
                if let Err(error) = self.validate_workspace_config(&preliminary) {
                    // Removal can invalidate a config read while its marker still owns admission.
                    // Classify without opening SQLite; unmarked invalid config remains rejected.
                    if let Some(compatibility) = classify_direct_store_v1(&layout)
                        .ok()
                        .and_then(invalid_config_store_error)
                    {
                        return Err(compatibility.into());
                    }
                    return Err(error.into());
                }
                let database_path = database_path_from_containment(preliminary.containment())?;
                let candidate = ValidatedWorkspaceCandidateV1::GitWorktree(Box::new(preliminary));
                let store = self.store_for_candidate(&candidate)?;
                Ok((candidate, store, database_path))
            }
            Err(WorkspaceResolutionErrorV1::Git {
                source: GitResolveErrorV1::NonGitRepository,
                ..
            }) => {
                // Retain native deletion classification for a previously bound Git selector.
                if selector.durable_identity().is_some()
                    && matches!(
                        self.git_resolver.resolve(selector.clone()),
                        Err(GitResolveErrorV1::WorktreeDeleted)
                    )
                {
                    return Err(WorkspaceResolutionErrorV1::Git {
                        observation: WorkspaceGitObservationV1::Preliminary,
                        source: GitResolveErrorV1::WorktreeDeleted,
                    }
                    .into());
                }
                let directory = self.resolve_directory_preliminary(selector)?;
                require_directory_candidate_identity(&directory)?;
                let podway =
                    self.inspect_directory_podway_stable(&directory, deadline, true, false)?;
                if podway.is_none() {
                    return Err(WorkspaceResolutionErrorV1::Git {
                        observation: WorkspaceGitObservationV1::Preliminary,
                        source: GitResolveErrorV1::NonGitRepository,
                    }
                    .into());
                }
                let layout = self.store_layout_for_directory(&directory)?;
                let classification = classify_direct_store_v1(&layout)?;
                // Existing generation and marker refusals take precedence over every matrix cell.
                match classification {
                    DirectStoreClassificationV1::Newer { generation } => {
                        return Err(DirectStoreErrorV1::UnsupportedGeneration { generation }.into());
                    }
                    DirectStoreClassificationV1::Legacy { generation, marker } => {
                        return Err(DirectStoreErrorV1::Legacy { generation, marker }.into());
                    }
                    DirectStoreClassificationV1::Maintenance => {
                        return Err(DirectStoreErrorV1::Maintenance.into());
                    }
                    DirectStoreClassificationV1::Missing
                    | DirectStoreClassificationV1::Current
                    | DirectStoreClassificationV1::Unrecognized => {}
                }
                match self.inspect_directory_config_state(&directory)? {
                    DirectoryConfigStateV1::ValidDirectory(_) => {
                        if classification == DirectStoreClassificationV1::Missing {
                            return Err(WorkspaceResolutionErrorV1::DirectoryNotInitialized.into());
                        }
                    }
                    DirectoryConfigStateV1::WrongKindGitWorktree => {
                        return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                            DirectoryConfigInvalidReasonV1::WrongKindGitWorktree,
                        )
                        .into());
                    }
                    DirectoryConfigStateV1::Corrupt => {
                        return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                            DirectoryConfigInvalidReasonV1::Corrupt,
                        )
                        .into());
                    }
                    DirectoryConfigStateV1::Absent => {
                        if classification == DirectStoreClassificationV1::Missing {
                            return Err(WorkspaceResolutionErrorV1::DirectoryNotInitialized.into());
                        }
                        if classification == DirectStoreClassificationV1::Unrecognized {
                            return Err(DirectStoreErrorV1::Unreadable.into());
                        }
                        if classification == DirectStoreClassificationV1::Current {
                            match inspect_direct_store_workspace_kind_v1(&layout, deadline) {
                                Ok(DirectStoreKindInspectionV1::Kind(
                                    WorkspaceKindV1::GitWorktree,
                                )) => {
                                    return Err(DirectStoreErrorV1::KindConflict {
                                        expected: WorkspaceKindV1::Directory,
                                        actual: WorkspaceKindV1::GitWorktree,
                                    }
                                    .into());
                                }
                                Ok(DirectStoreKindInspectionV1::Kind(
                                    WorkspaceKindV1::Directory,
                                )) => {}
                                Ok(DirectStoreKindInspectionV1::Maintenance) => {
                                    return Err(DirectStoreErrorV1::Maintenance.into());
                                }
                                Ok(DirectStoreKindInspectionV1::Absent) => {
                                    return Err(
                                        WorkspaceResolutionErrorV1::DirectoryNotInitialized.into(),
                                    );
                                }
                                Ok(DirectStoreKindInspectionV1::Legacy { generation, marker }) => {
                                    return Err(
                                        DirectStoreErrorV1::Legacy { generation, marker }.into()
                                    );
                                }
                                Ok(DirectStoreKindInspectionV1::Newer { generation }) => {
                                    return Err(DirectStoreErrorV1::UnsupportedGeneration {
                                        generation,
                                    }
                                    .into());
                                }
                                Ok(DirectStoreKindInspectionV1::Unrecognized) => {
                                    return Err(DirectStoreErrorV1::Unreadable.into());
                                }
                                Err(error) => return Err(error.into()),
                            }
                        }
                        if !(allow_missing_directory_config
                            && classification == DirectStoreClassificationV1::Current)
                        {
                            return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                                DirectoryConfigInvalidReasonV1::MissingWithStore,
                            )
                            .into());
                        }
                    }
                }
                let database_path = database_path_from_containment(directory.containment())?;
                let candidate = ValidatedWorkspaceCandidateV1::Directory(Box::new(directory));
                let store = self.store_for_candidate(&candidate)?;
                Ok((candidate, store, database_path))
            }
            Err(mut error) => {
                if selector.durable_identity().is_some()
                    && matches!(
                        self.git_resolver.resolve(selector.clone()),
                        Err(GitResolveErrorV1::WorktreeDeleted)
                    )
                {
                    error = WorkspaceResolutionErrorV1::Git {
                        observation: WorkspaceGitObservationV1::Preliminary,
                        source: GitResolveErrorV1::WorktreeDeleted,
                    };
                }
                Err(error.into())
            }
        }
    }

    fn resolve_admitted_binding(
        &self,
        preliminary: &ValidatedWorkspaceCandidateV1,
        database_path: &Path,
        selector: &WorktreeSelectorV1,
        expected_workspace_id: Option<&WorkspaceId>,
        binding: &WorkspaceBindingV1,
    ) -> Result<ResolvedWorkspaceV1, DirectWorkspaceResolutionErrorV1> {
        for expected in workspace_identity_fences_v1(expected_workspace_id, selector) {
            check_workspace_uuid_v1(expected, binding.workspace_uuid())?;
        }
        match (preliminary, binding.workspace_identity()) {
            (
                ValidatedWorkspaceCandidateV1::GitWorktree(worktree),
                StoreWorkspaceIdentityV1::GitWorktree(_),
            ) => {
                let revalidated = self.revalidate_worktree(worktree, binding, selector)?;
                let path = require_stable_database_path(database_path, revalidated.containment())?;
                Ok(ResolvedWorkspaceV1::new_git(
                    revalidated,
                    path,
                    binding.schema_version(),
                )?)
            }
            (
                ValidatedWorkspaceCandidateV1::Directory(directory),
                StoreWorkspaceIdentityV1::Directory { .. },
            ) => {
                let revalidated = self.revalidate_directory(directory, binding, selector)?;
                let path = require_stable_database_path(database_path, revalidated.containment())?;
                Ok(ResolvedWorkspaceV1::new_directory(
                    revalidated,
                    path,
                    binding.schema_version(),
                )?)
            }
            _ => Err(DirectStoreErrorV1::KindConflict {
                expected: preliminary.workspace_kind(),
                actual: binding.workspace_kind(),
            }
            .into()),
        }
    }

    /// The caller supplies its transaction's validated binding. No nested Store open occurs.
    pub fn revalidate(
        &self,
        resolved: &ResolvedWorkspaceV1,
        binding: &WorkspaceBindingV1,
    ) -> Result<(), WorkspaceResolutionErrorV1> {
        if resolved.workspace_identity() != binding.workspace_identity() {
            return Err(
                WorkspaceResolutionErrorV1::RevalidatedStoreIdentityMismatch {
                    expected: Box::new(resolved.workspace_identity().clone()),
                    actual: Box::new(binding.workspace_identity().clone()),
                },
            );
        }
        match resolved.workspace() {
            ValidatedWorkspaceCandidateV1::GitWorktree(worktree) => {
                let selector = WorktreeSelectorV1::new(
                    podway_git::WORKTREE_SELECTOR_VERSION_V1,
                    Some(worktree.identity().clone()),
                    worktree.roots().worktree_root().clone(),
                )
                .map_err(|source| WorkspaceResolutionErrorV1::Selector { source })?;
                let revalidated = self.revalidate_worktree(worktree, binding, &selector)?;
                require_stable_database_path(resolved.database_path(), revalidated.containment())?;
                self.validate_workspace_config(&revalidated)?;
                Ok(())
            }
            ValidatedWorkspaceCandidateV1::Directory(directory) => {
                let selector = WorktreeSelectorV1::new_directory(
                    podway_git::WORKTREE_SELECTOR_VERSION_V1,
                    Some(directory.identity().clone()),
                    directory.root().clone(),
                )
                .map_err(|source| WorkspaceResolutionErrorV1::Selector { source })?;
                let revalidated = self.revalidate_directory(directory, binding, &selector)?;
                if let Err(error) = NativeGitResolverV1::new().verify_no_enclosing_git(&revalidated)
                {
                    return Err(match error {
                        GitResolveErrorV1::Representation {
                            problem: GitRepresentationProblemV1::DirectoryInsideGitRepository,
                        } => self.classify_concurrent_git_conflict(directory.root()),
                        source => WorkspaceResolutionErrorV1::Git {
                            observation: WorkspaceGitObservationV1::BoundRevalidation,
                            source,
                        },
                    });
                }
                require_stable_database_path(resolved.database_path(), revalidated.containment())?;
                self.validate_directory_workspace_config(&revalidated)?;
                Ok(())
            }
        }
    }

    /// Transaction-time revalidation for `init --workspace-kind directory --repair` before layout
    /// reconstruction: verifies identity, enclosing-Git absence, database path stability, and
    /// refuses wrong-kind or corrupt configs while allowing absent or valid `v4` configs.
    pub(crate) fn revalidate_for_directory_repair(
        &self,
        resolved: &ResolvedWorkspaceV1,
        binding: &WorkspaceBindingV1,
    ) -> Result<ValidatedDirectoryWorkspaceV1, WorkspaceResolutionErrorV1> {
        if resolved.workspace_identity() != binding.workspace_identity() {
            return Err(
                WorkspaceResolutionErrorV1::RevalidatedStoreIdentityMismatch {
                    expected: Box::new(resolved.workspace_identity().clone()),
                    actual: Box::new(binding.workspace_identity().clone()),
                },
            );
        }
        let Some(directory) = resolved.directory() else {
            return Err(
                WorkspaceResolutionErrorV1::RevalidatedStoreIdentityMismatch {
                    expected: Box::new(resolved.workspace_identity().clone()),
                    actual: Box::new(binding.workspace_identity().clone()),
                },
            );
        };
        let selector = WorktreeSelectorV1::new_directory(
            podway_git::WORKTREE_SELECTOR_VERSION_V1,
            Some(directory.identity().clone()),
            directory.root().clone(),
        )
        .map_err(|source| WorkspaceResolutionErrorV1::Selector { source })?;
        let revalidated = self.revalidate_directory(directory, binding, &selector)?;
        if let Err(error) = NativeGitResolverV1::new().verify_no_enclosing_git(&revalidated) {
            return Err(match error {
                GitResolveErrorV1::Representation {
                    problem: GitRepresentationProblemV1::DirectoryInsideGitRepository,
                } => self.classify_concurrent_git_conflict(directory.root()),
                source => WorkspaceResolutionErrorV1::Git {
                    observation: WorkspaceGitObservationV1::BoundRevalidation,
                    source,
                },
            });
        }
        require_stable_database_path(resolved.database_path(), revalidated.containment())?;
        match self.inspect_directory_config_state(&revalidated)? {
            DirectoryConfigStateV1::Absent | DirectoryConfigStateV1::ValidDirectory(_) => {
                Ok(revalidated)
            }
            DirectoryConfigStateV1::WrongKindGitWorktree => {
                Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                    DirectoryConfigInvalidReasonV1::WrongKindGitWorktree,
                ))
            }
            DirectoryConfigStateV1::Corrupt => {
                Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                    DirectoryConfigInvalidReasonV1::Corrupt,
                ))
            }
        }
    }

    fn revalidate_worktree(
        &self,
        preliminary: &ValidatedWorktreeV1,
        binding: &WorkspaceBindingV1,
        selector: &WorktreeSelectorV1,
    ) -> Result<ValidatedWorktreeV1, WorkspaceResolutionErrorV1> {
        require_matching_git_fingerprints(preliminary, binding)?;
        let selector = WorktreeSelectorV1::new(
            selector.version(),
            Some(bound_git_identity(preliminary, binding)?),
            selector.path().clone(),
        )
        .map_err(|source| WorkspaceResolutionErrorV1::Selector { source })?;
        let revalidated = self.git_resolver.resolve(selector).map_err(|source| {
            WorkspaceResolutionErrorV1::Git {
                observation: WorkspaceGitObservationV1::BoundRevalidation,
                source,
            }
        })?;
        require_revalidated_identity(
            &revalidated,
            WorkspaceIdentityStateV1::Bound,
            binding.workspace_identity(),
        )?;
        require_same_transient_objects(
            preliminary,
            &revalidated,
            WorkspaceGitObservationV1::BoundRevalidation,
        )?;
        Ok(revalidated)
    }

    fn revalidate_directory(
        &self,
        preliminary: &ValidatedDirectoryWorkspaceV1,
        binding: &WorkspaceBindingV1,
        selector: &WorktreeSelectorV1,
    ) -> Result<ValidatedDirectoryWorkspaceV1, WorkspaceResolutionErrorV1> {
        let Some(stored_root_fp) = binding.directory_root_identity() else {
            return Err(WorkspaceResolutionErrorV1::DirectoryStoreIdentityMismatch);
        };
        let current_root = store_root_from_directory(preliminary)?;
        if preliminary.directory_root_identity() != stored_root_fp
            || binding.last_validated_root() != &current_root
        {
            return Err(WorkspaceResolutionErrorV1::DirectoryStoreIdentityMismatch);
        }
        let prior_root = LosslessPathV1::from_raw_bytes(
            binding.last_validated_root().unix_bytes(),
            DiagnosticPathDisplayV1::new(STORED_ROOT_DIAGNOSTIC_V1)
                .expect("fixed stored-root diagnostic is valid"),
        )
        .map_err(|source| WorkspaceResolutionErrorV1::StoredRootPathInvalid { source })?;
        let bound_identity = DurableDirectoryIdentityV1::new(
            binding.workspace_uuid().clone(),
            stored_root_fp.clone(),
            prior_root,
        );
        let bound_selector = WorktreeSelectorV1::new_directory(
            selector.version(),
            Some(bound_identity),
            selector.path().clone(),
        )
        .map_err(|source| WorkspaceResolutionErrorV1::Selector { source })?;
        let revalidated = match self.git_resolver.resolve_directory(bound_selector) {
            Ok(revalidated) => revalidated,
            Err(GitResolveErrorV1::Representation {
                problem: GitRepresentationProblemV1::DirectoryInsideGitRepository,
            }) => {
                return Err(self.classify_concurrent_git_conflict(preliminary.root()));
            }
            Err(source) => {
                return Err(WorkspaceResolutionErrorV1::Git {
                    observation: WorkspaceGitObservationV1::BoundRevalidation,
                    source,
                });
            }
        };
        let actual_state = revalidated.identity().state();
        if actual_state != &WorkspaceIdentityStateV1::Bound {
            return Err(
                WorkspaceResolutionErrorV1::RevalidatedIdentityStateMismatch {
                    expected: WorkspaceIdentityStateV1::Bound,
                    actual: actual_state.clone(),
                },
            );
        }
        let actual_identity = StoreWorkspaceIdentityV1::Directory {
            workspace_uuid: revalidated.identity().workspace_id().clone(),
            directory_root_identity: revalidated.directory_root_identity().clone(),
        };
        if &actual_identity != binding.workspace_identity() {
            return Err(
                WorkspaceResolutionErrorV1::RevalidatedStoreIdentityMismatch {
                    expected: Box::new(binding.workspace_identity().clone()),
                    actual: Box::new(actual_identity),
                },
            );
        }
        require_same_directory_transient_objects(
            preliminary,
            &revalidated,
            WorkspaceGitObservationV1::BoundRevalidation,
        )?;
        Ok(revalidated)
    }
}

fn preliminary_selector(
    selector: &WorktreeSelectorV1,
) -> Result<WorktreeSelectorV1, WorkspaceResolutionErrorV1> {
    WorktreeSelectorV1::new(selector.version(), None, selector.path().clone())
        .map_err(|source| WorkspaceResolutionErrorV1::Selector { source })
}

fn require_candidate_identity(
    worktree: &ValidatedWorktreeV1,
) -> Result<(), WorkspaceResolutionErrorV1> {
    if worktree.identity().state() != &WorkspaceIdentityStateV1::Candidate {
        return Err(
            WorkspaceResolutionErrorV1::PreliminaryIdentityWasNotCandidate {
                state: worktree.identity().state().clone(),
            },
        );
    }
    Ok(())
}

fn require_directory_candidate_identity(
    directory: &ValidatedDirectoryWorkspaceV1,
) -> Result<(), WorkspaceResolutionErrorV1> {
    if directory.identity().state() != &WorkspaceIdentityStateV1::Candidate {
        return Err(
            WorkspaceResolutionErrorV1::PreliminaryIdentityWasNotCandidate {
                state: directory.identity().state().clone(),
            },
        );
    }
    Ok(())
}

fn require_matching_git_fingerprints(
    preliminary: &ValidatedWorktreeV1,
    binding: &WorkspaceBindingV1,
) -> Result<(), WorkspaceResolutionErrorV1> {
    let Some(stored) = binding.git_identity() else {
        return Err(WorkspaceResolutionErrorV1::SameRootGitDirectoryConflict);
    };
    if preliminary.identity().common_directory_fingerprint() != stored.common_dir_identity()
        || preliminary.identity().worktree_administration_fingerprint()
            != stored.worktree_admin_identity()
    {
        return Err(WorkspaceResolutionErrorV1::GitStoreFingerprintMismatch {
            stored: stored.clone(),
            observed_common_directory_fingerprint: preliminary
                .identity()
                .common_directory_fingerprint()
                .clone(),
            observed_worktree_administration_fingerprint: preliminary
                .identity()
                .worktree_administration_fingerprint()
                .clone(),
        });
    }
    Ok(())
}

fn bound_git_identity(
    preliminary: &ValidatedWorktreeV1,
    binding: &WorkspaceBindingV1,
) -> Result<GitWorktreeIdentityV1, WorkspaceResolutionErrorV1> {
    let prior_root = LosslessPathV1::from_raw_bytes(
        binding.last_validated_root().unix_bytes(),
        DiagnosticPathDisplayV1::new(STORED_ROOT_DIAGNOSTIC_V1)
            .expect("fixed stored-root diagnostic is valid"),
    )
    .map_err(|source| WorkspaceResolutionErrorV1::StoredRootPathInvalid { source })?;
    let root_directory_fingerprint = preliminary
        .identity()
        .root_directory_fingerprint()
        .expect("validated worktrees always include a root directory fingerprint")
        .clone();

    Ok(GitWorktreeIdentityV1::new_with_root_directory_fingerprint(
        binding.workspace_uuid().clone(),
        preliminary
            .identity()
            .common_directory_fingerprint()
            .clone(),
        preliminary
            .identity()
            .worktree_administration_fingerprint()
            .clone(),
        root_directory_fingerprint,
        prior_root,
    ))
}

fn require_revalidated_identity(
    revalidated: &ValidatedWorktreeV1,
    expected_state: WorkspaceIdentityStateV1,
    expected_store_identity: &StoreWorkspaceIdentityV1,
) -> Result<(), WorkspaceResolutionErrorV1> {
    let actual_state = revalidated.identity().state();
    if actual_state != &expected_state {
        return Err(
            WorkspaceResolutionErrorV1::RevalidatedIdentityStateMismatch {
                expected: expected_state,
                actual: actual_state.clone(),
            },
        );
    }

    let actual_store_identity =
        StoreWorkspaceIdentityV1::GitWorktree(store_identity_from_git(revalidated.identity()));
    if &actual_store_identity != expected_store_identity {
        return Err(
            WorkspaceResolutionErrorV1::RevalidatedStoreIdentityMismatch {
                expected: Box::new(expected_store_identity.clone()),
                actual: Box::new(actual_store_identity),
            },
        );
    }
    Ok(())
}

fn require_same_transient_objects(
    preliminary: &ValidatedWorktreeV1,
    revalidated: &ValidatedWorktreeV1,
    observation: WorkspaceGitObservationV1,
) -> Result<(), WorkspaceResolutionErrorV1> {
    if preliminary.same_transient_object_evidence(revalidated) {
        return Ok(());
    }
    Err(WorkspaceResolutionErrorV1::Git {
        observation,
        source: GitResolveErrorV1::Invariant {
            problem: GitInvariantViolationV1::MetadataChangedDuringResolution,
        },
    })
}

fn require_same_directory_transient_objects(
    preliminary: &ValidatedDirectoryWorkspaceV1,
    revalidated: &ValidatedDirectoryWorkspaceV1,
    observation: WorkspaceGitObservationV1,
) -> Result<(), WorkspaceResolutionErrorV1> {
    if preliminary.same_transient_object_evidence(revalidated) {
        return Ok(());
    }
    Err(WorkspaceResolutionErrorV1::Git {
        observation,
        source: GitResolveErrorV1::Invariant {
            problem: GitInvariantViolationV1::MetadataChangedDuringResolution,
        },
    })
}

fn store_identity_from_git(identity: &GitWorktreeIdentityV1) -> StoreWorktreeIdentityV1 {
    StoreWorktreeIdentityV1::new(
        identity.common_directory_fingerprint().clone(),
        identity.workspace_id().clone(),
        identity.worktree_administration_fingerprint().clone(),
    )
}

fn store_root_from_lossless_path(
    path: &LosslessPathV1,
) -> Result<ValidatedWorkspaceRootV1, WorkspaceResolutionErrorV1> {
    let bytes = path
        .decode_path_bytes()
        .map_err(|source| WorkspaceResolutionErrorV1::WorkspaceRootPathInvalid { source })?;
    validated_store_root_from_unix_bytes(bytes)
        .map_err(|source| WorkspaceResolutionErrorV1::WorkspaceRootConversion { source })
}

fn store_root_from_worktree(
    worktree: &ValidatedWorktreeV1,
) -> Result<ValidatedWorkspaceRootV1, WorkspaceResolutionErrorV1> {
    store_root_from_lossless_path(worktree.roots().worktree_root())
}

fn store_root_from_directory(
    directory: &ValidatedDirectoryWorkspaceV1,
) -> Result<ValidatedWorkspaceRootV1, WorkspaceResolutionErrorV1> {
    store_root_from_lossless_path(directory.root())
}

fn database_path_from_containment(
    containment: &ContainmentMetadataV1,
) -> Result<PathBuf, WorkspaceResolutionErrorV1> {
    let runtime_bytes = containment
        .runtime_directory()
        .decode_path_bytes()
        .map_err(|source| WorkspaceResolutionErrorV1::RuntimeDirectoryPathInvalid { source })?;
    database_path_from_unix_bytes(runtime_bytes)
}

fn require_stable_database_path(
    preliminary_database_path: &Path,
    revalidated_containment: &ContainmentMetadataV1,
) -> Result<PathBuf, WorkspaceResolutionErrorV1> {
    let revalidated_database_path = database_path_from_containment(revalidated_containment)?;
    if preliminary_database_path != revalidated_database_path {
        return Err(WorkspaceResolutionErrorV1::RuntimeDatabasePathChangedDuringResolution);
    }
    Ok(revalidated_database_path)
}

#[cfg(unix)]
fn validated_store_root_from_unix_bytes(
    bytes: Vec<u8>,
) -> Result<ValidatedWorkspaceRootV1, StoreValueErrorV1> {
    ValidatedWorkspaceRootV1::from_unix_bytes(bytes)
}

#[cfg(not(unix))]
fn validated_store_root_from_unix_bytes(
    _bytes: Vec<u8>,
) -> Result<ValidatedWorkspaceRootV1, StoreValueErrorV1> {
    Err(StoreValueErrorV1::UnsupportedWorkspaceRootPlatform)
}

#[cfg(unix)]
fn database_path_from_unix_bytes(bytes: Vec<u8>) -> Result<PathBuf, WorkspaceResolutionErrorV1> {
    let mut database_path = PathBuf::from(OsString::from_vec(bytes));
    database_path.push(STATE_DATABASE_FILE_NAME_V1);
    Ok(database_path)
}

#[cfg(not(unix))]
fn database_path_from_unix_bytes(_bytes: Vec<u8>) -> Result<PathBuf, WorkspaceResolutionErrorV1> {
    Err(WorkspaceResolutionErrorV1::RuntimeDirectoryPathUnsupportedPlatform)
}

#[cfg(all(test, unix))]
mod tests {
    use std::{
        fs,
        sync::atomic::{AtomicU64, Ordering},
    };

    use super::{
        RemovalObjectIdentityV1, RemovalPathComponentV1, RemovalTraversalBudgetV1,
        inspect_empty_directories_v1, remove_directory_contents_retaining_v1,
    };

    static RUNTIME_TEST_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    fn runtime_directory() -> (std::path::PathBuf, fs::File) {
        use std::os::unix::fs::PermissionsExt;
        let sequence = RUNTIME_TEST_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "podway-removal-unit-{}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let directory = fs::File::open(&path).unwrap();
        (path, directory)
    }

    #[test]
    fn nonempty_removal_residual_is_detected_without_partial_deletion() {
        use std::os::unix::fs::MetadataExt;

        let (path, runtime) = runtime_directory();
        let first = path.join("first-empty");
        let second = path.join("second-nonempty");
        fs::create_dir(&first).unwrap();
        fs::create_dir(&second).unwrap();
        fs::write(second.join("retained"), "ambiguous").unwrap();
        let metadata = runtime.metadata().unwrap();
        let empty = inspect_empty_directories_v1(
            &runtime,
            nix::unistd::getuid().as_raw(),
            metadata.dev(),
            0,
            &mut RemovalTraversalBudgetV1::new(),
        )
        .unwrap();
        assert!(!empty);
        assert!(
            first.is_dir(),
            "inspection must not delete earlier empty siblings"
        );
        assert!(second.join("retained").is_file());
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn residual_plan_preserves_native_refusal_and_traversal_bounds() {
        use super::{
            WorkspaceRemovalFilesystemErrorV1 as E, inspect_empty_residual_plan_v1,
            validate_removal_directory,
        };
        use std::os::unix::fs::MetadataExt;

        let (path, root) = runtime_directory();
        let podway = path.join(".podway");
        fs::create_dir(&podway).unwrap();
        let directory = fs::File::open(&podway).unwrap();
        let metadata = directory.metadata().unwrap();
        let identity = RemovalObjectIdentityV1::from_metadata(&metadata);
        let uid = metadata.uid();
        let device = metadata.dev();
        assert!(matches!(
            validate_removal_directory(&directory, uid + 1, device),
            Err(E::UnsafePath)
        ));
        assert!(matches!(
            validate_removal_directory(&directory, uid, device + 1),
            Err(E::UnsafePath)
        ));
        let inspect = |budget: &mut RemovalTraversalBudgetV1| {
            inspect_empty_residual_plan_v1(&root, &directory, identity, uid, device, &[], budget)
        };
        let mut deepest = podway.clone();
        for _ in 0..super::MAX_WORKSPACE_REMOVAL_DEPTH_V1 {
            deepest.push("d");
            fs::create_dir(&deepest).unwrap();
        }
        assert!(inspect(&mut RemovalTraversalBudgetV1::new()).is_ok());
        deepest.push("over-depth");
        fs::create_dir(&deepest).unwrap();
        assert!(matches!(
            inspect(&mut RemovalTraversalBudgetV1::new()),
            Err(E::UnsafePath)
        ));
        fs::remove_dir_all(podway.join("d")).unwrap();
        fs::create_dir(podway.join("child")).unwrap();
        assert!(matches!(
            inspect(&mut RemovalTraversalBudgetV1 { remaining: 0 }),
            Err(E::UnsafePath)
        ));
        assert!(inspect(&mut RemovalTraversalBudgetV1 { remaining: 1 }).is_ok());
        fs::write(podway.join("unknown"), b"retained").unwrap();
        assert!(matches!(
            inspect(&mut RemovalTraversalBudgetV1::new()),
            Err(E::NotEmptyResidual)
        ));
        fs::remove_file(podway.join("unknown")).unwrap();
        std::os::unix::fs::symlink(podway.join("child"), podway.join("link")).unwrap();
        assert!(matches!(
            inspect(&mut RemovalTraversalBudgetV1::new()),
            Err(E::NotEmptyResidual)
        ));
        assert!(podway.join("child").is_dir());
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn renamed_removal_subdirectory_is_rejected_before_deleting_outside_podway() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let sequence = RUNTIME_TEST_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root_path = std::env::temp_dir().join(format!(
            "podway-removal-ancestry-unit-{}-{sequence}",
            std::process::id()
        ));
        let podway_path = root_path.join(".podway");
        let child_path = podway_path.join("child");
        fs::create_dir_all(&child_path).unwrap();
        fs::set_permissions(&podway_path, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&child_path, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(child_path.join("retained"), b"outside boundary").unwrap();

        let root = fs::File::open(&root_path).unwrap();
        let podway = fs::File::open(&podway_path).unwrap();
        let child = fs::File::open(&child_path).unwrap();
        let podway_identity = RemovalObjectIdentityV1::from_metadata(&podway.metadata().unwrap());
        let child_identity = RemovalObjectIdentityV1::from_metadata(&child.metadata().unwrap());
        let moved_path = root_path.join("moved-outside-podway");
        fs::rename(&child_path, &moved_path).unwrap();

        let result = remove_directory_contents_retaining_v1(
            &root,
            &child,
            podway_identity,
            nix::unistd::getuid().as_raw(),
            podway.metadata().unwrap().dev(),
            &[RemovalPathComponentV1 {
                name: "child".into(),
                identity: child_identity,
            }],
            &mut RemovalTraversalBudgetV1::new(),
            &[],
        );
        assert!(result.is_err());
        assert!(moved_path.join("retained").is_file());
        fs::remove_dir_all(root_path).unwrap();
    }
}
