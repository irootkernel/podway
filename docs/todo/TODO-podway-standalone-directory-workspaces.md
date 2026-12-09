# Podway Standalone Directory Workspaces

## 1. Status and authority

- Document state: `Adopted`
- Dossier type: epic execution design
- Owning epic: [DIRWS](../roadmap/README.md#dirws-standalone-directory-workspaces)
- Planning release target: none assigned
- Repository scope: Podway only
- Delivery boundary: adopted design; product execution requires its separately approved workflow
- Architectural prerequisite: [ADR-0047](../architecture-decision-records/0047-standalone-directory-workspaces.md) (`Accepted` by Master's delegated DIRWS Execution Envelope at `2026-12-08T15:00:53+09:00`).
  - ADR relationship: ADR-0047 partially supersedes [ADR-0001](../architecture-decision-records/0001-current-task-session-focus.md) and [ADR-0004](../architecture-decision-records/0004-worktree-local-state.md) (relaxing the Git-worktree-only workspace prerequisite to include explicitly opted-in standalone directories) and extends [ADR-0036](../architecture-decision-records/0036-use-canonical-git-paths-for-workspace-identity.md) (canonical-path identity) and [ADR-0041](../architecture-decision-records/0041-user-integration-settings.md) (workspace-scoped integration settings).
- Upstream sequencing prerequisite: completed [XREFS](../roadmap/README.md#xrefs-session-correlation-refs) (ADR-0046 and Store generation 17).

The [roadmap](../roadmap/README.md) alone owns task identity, ordering,
dependencies and status. This dossier owns the decision-complete plan for
DIRWS. It grants no implementation, test run, commit, release, installation,
runtime activation or external-repository change. Accepted ADRs, canonical
assets and current specifications remain authoritative until the named Tasks
change them.

The scope comes from the owner's design decisions of 2026-12-07 to allow
explicitly opted-in standalone non-Git directory workspaces for workflows that
span scattered local repositories or remote SSH hosts (for example, a
caller-owned directory such as `~/.aquarium/initiative_podways/<INITIATIVE_ID>/`)
without adding a global registry, user-global runtime state or network access
to Podway.

## 2. Verified context and evidence

Podway currently binds every runtime workspace to a valid non-bare Git worktree
so that discovery, durable identity, containment and lifecycle cleanup need no
global database. That assumption breaks down when an overarching task spans
independent repositories that share no common Git ancestor or include remote
SSH work; initializing a parent `.git` above existing repositories creates
nested-repository hazards.

Facts verified in source, contracts and specifications on 2026-12-07 at commit
`76153811`:

- Workspace resolution requires a valid non-bare Git worktree through
  `podway-git` ([resolver contract](../../contracts/interfaces/git-resolver-v1.json),
  `crates/podway-git/src/resolver.rs`, `crates/podway-git/src/native.rs`),
  refusing non-Git paths with `NOT_A_GIT_WORKTREE` and bare repositories with
  `BARE_GIT_REPOSITORY`. Bare-repository classification currently inspects
  `HEAD`, `objects` and `refs` without rejecting symlinked bare markers.
- Durable workspace identity under
  [ADR-0036](../architecture-decision-records/0036-use-canonical-git-paths-for-workspace-identity.md)
  uses role-tagged SHA-256 hashes of lossless canonical paths
  (`common_dir_identity`, `worktree_admin_identity`) plus `last_validated_root`.
  `crates/podway-git/src/resolver.rs` already computes a role-tagged
  `root_fingerprint` and request-local object evidence (`st_dev`, `st_ino`,
  object type, birth time) for replacement detection.
- Workspace configuration currently admits closed `podway.workspace/v1`, `v2`
  and `v3` ([workspace v3 schema](../../assets/schemas/workspace-v3.schema.json),
  `crates/podway-config/src/lib.rs`). None declares a workspace kind; `v3` still
  accepts and ignores the reserved `default_preset` key.
- The current enrolled Store DDL (updated by [XREFS-003](../roadmap/README.md#xrefs-session-correlation-refs)) is generation 17
  ([`sqlite-v17.sql`](../../assets/specifications/sqlite-v17.sql)) under
  [ADR-0046](../architecture-decision-records/0046-record-session-correlation-refs.md)
  with `successor_session_context_refs`.
  `workspace_state` currently stores non-null `git_common_fingerprint`,
  `git_worktree_fingerprint` and `last_validated_root`.
- The maintenance marker schemas (`workspace-reset-marker/v1`,
  `workspace-removal-marker/v2`, `workspace-maintenance-intent-marker/v1`)
  require `root_identity.common_dir_identity` and
  `root_identity.worktree_admin_identity`, and `podway-engine` constructs those
  markers (`direct_maintenance.rs`, `direct_workspace.rs`). Current legacy
  marker detection checks retired filenames (`reset.marker`, etc.), not older
  schema versions inside current filenames.
- Existing error detail schemas (updated by XREFS-003) pin Store generation bounds:
  `legacy-runtime-state-unsupported-details-v3.schema.json` caps
  `store_schema_version` at `maximum: 16`, and
  `workspace-schema-unsupported-details-v3.schema.json` fixes
  `supported_store_schema_version: 17` and `store_schema_version >= 18`.
  `recovery-recipe-v2.schema.json` closes `workspace.init` `resume_maintenance`
  `argv` to 5 or 6 fixed items without `--workspace-kind`, and `reason` is
  bounded to 256 characters.
- Crate dependency adjacency ([`cargo-adjacency.json`](../../contracts/cargo-adjacency.json))
  restricts `podway-git`, `podway-config`, `podway-store` and `podway-protocol`
  to depend only on `podway-core`; `podway-engine` composes them.
- In `podway-cli`:
  - `crates/podway-cli/src/command/grammar.rs` defines global `--worktree <PATH>`,
    `init [--repair]` and `workspace show|repair|remove`. Static commands
    (`help`, `version`, `completions`, `preset`, `procedure`) reject workspace
    request options with exit-2 `REQUEST_INVALID`.
  - `cli.worktree` is currently read at multiple call sites (`command.rs`,
    `start.rs`, etc.).
  - `workspace_target` (`crates/podway-cli/src/command.rs`) calls
    `fs::canonicalize` before calling `podway-git`, which would dereference a
    symlink target leaf unless checked before canonicalization.
  - `workspace_removal_target` (`crates/podway-cli/src/command.rs`) performs
    its own `.git` walk and returns `REQUEST_INVALID` when `.git` is absent, and
    `render.rs` emits `"The Git worktree was preserved"`.
- In `podway-engine`:
  - `direct_workspace.rs` skips layout initialization during `init --repair` when
    Store classification is already `Current`.
  - `direct_maintenance.rs` writes default `podway.workspace/v1` config during
    `reset --all` when `config.yaml` is missing.
  - `direct_error.rs` emits `WORKSPACE_CONFIG_INVALID` guidance directing the
    caller to run `podway reset --all`.
  - `workspace.show` emits an unversioned object (`initialized`,
    `schema_generation`, `contract_manifest_digest`, `stored_root`,
    `root_rebind_required`, `git_common_fingerprint`,
    `git_worktree_fingerprint`).
  - `integration show dolgorae` (`integration_settings.rs`) resolves a
    validated workspace root and its `.podway/config.yaml` before reading
    `$HOME/.config/podway/config.yaml`.
- The `Output v4` workspace header
  ([`v2-result-components-v4.schema.json`](../../assets/schemas/v2-result-components-v4.schema.json))
  contains only `uuid`, `root` and `latest_workspace_sequence` and carries no
  Git-specific fields.
  [`read-profile-v1.json`](../../assets/specifications/read-profile-v1.json)
  uses `target` values `"worktree"` and `"none"`, lists `workspace.show` and
  `workspace.doctor` under `legacy_local_reads`, and publishes the static
  108-code observer error-action table.

## 3. Goals, non-goals, and scope

Goal: allow users and local orchestrators to opt into an explicitly addressed
standalone non-Git directory workspace (`workspace_kind: directory`) with the
same local Direct Engine semantics, descriptor-anchored containment, fenced
transactions, idempotency, maintenance recovery and integration-settings query
as Git worktrees.

Non-goals:

- Silent fallback to a non-Git directory on plain `podway init` or implicit
  workspace discovery.
- Any Podway-owned directory convention (such as `~/.aquarium/...` or
  `~/.podway/...`), user-global workspace registry, workspace discovery/listing
  command or global cleanup daemon. Callers own directory placement, naming and
  lifecycle outside `.podway/`.
- Upward parent directory walking for `directory` workspaces, or initializing a
  `directory` workspace inside any enclosing bare or non-bare Git repository or
  worktree.
- Automatic or `workspace repair` root rebinding after a `directory` workspace
  is moved or renamed (`mv`). Moved `directory` workspaces fail closed in this
  Epic, matching moved main Git worktrees under ADR-0036.
- Multi-workspace transactions, cross-repository Store reads, remote SSH
  execution, network access, or relaxing local Procedure/Artifact containment
  and symlink prohibitions.
- Any change to `podway.output/v4` or `podway.error/v2` top-level envelopes,
  to the `read-profile-v1.json` `"worktree"` / `"none"` target enum, or to
  external repositories (Aquarium, Gul, Dolgorae).
- A Store writer predecessor or automatic in-place SQLite migration from
  generation 17. Long-running initiatives avoid mid-initiative Podway upgrades
  where practical and rely on caller-authored handoff artifacts (recorded with
  the original writer before upgrading) plus fresh sessions when any upgrade
  that changes the contract manifest, including every release, is required.

## 4. Accepted design decisions and interfaces

### 4.1 Opt-in workspace kind, explicit target rule and CLI grammar

`podway-core` introduces a pure `WorkspaceKindV1` value with two closed wire
variants: `"git_worktree"` and `"directory"`.

- **Global target flag and single normalization**: introduce global
  `--workspace <PATH>` on all workspace-targeted routes (`init`, `doctor`,
  `workspace`, `integration show`, session/group/history/delegation/evidence/
  context/archive/outcome routes, and `reset`). Keep `--worktree <PATH>` as a
  backward-compatible alias on existing routes. `podway-cli` normalizes
  `--workspace` and `--worktree` into a single resolved target selector
  immediately after argument parsing (eliminating per-route `cli.worktree`
  reads). Passing both `--workspace` and `--worktree` fails closed with exit-2
  `REQUEST_INVALID` before filesystem access. Static local families (`help`,
  `version`, `completions`, `preset`, `procedure`) reject `--workspace`
  identically to `--worktree`.
- **Pre-canonicalization symlink-leaf inspection**: before `podway-cli` calls
  `fs::canonicalize` on a supplied path, it inspects the raw leaf path (handling
  trailing `/` and `/.` segments) with `symlink_metadata`. When the leaf itself
  is a symlink, `directory` resolution and `init --workspace-kind directory`
  fail closed (`WORKSPACE_PATH_UNSAFE`) while preserving OS ancestor
  canonicalization (such as macOS `/var -> /private/var` and `/tmp ->
  /private/tmp`) and preserving existing Git worktree symlink-alias behavior.
- **Explicit opt-in initialization**: extend `podway init` (`workspace.init`)
  with `--workspace-kind <git_worktree|directory>`, defaulting to
  `git_worktree`. Every other route rejects `--workspace-kind` as
  `REQUEST_INVALID`.
- **Mandatory explicit path for directory opt-in**:
  `podway init --workspace-kind directory` MUST receive an explicit
  `--workspace <PATH>`. Omitting `--workspace` (relying on `cwd`) or passing
  `--worktree <PATH>` with `--workspace-kind directory` fails closed with
  exit-2 `REQUEST_INVALID` before touching the filesystem.
- **Pre-existing target directory**: `<PATH>` must already exist as a real
  directory. Podway never creates parent or root directories outside `.podway/`.
- **Default Git preservation**: plain `podway init` and
  `podway init --workspace-kind git_worktree` preserve current behavior,
  requiring a valid non-bare Git worktree via `--workspace`, `--worktree` or
  `cwd`, and rejecting non-Git directories with `NOT_A_GIT_WORKTREE`.
- **Repair initialization**:
  `podway init --workspace-kind directory --workspace <PATH> --repair` repairs
  missing `.podway/procedures/` or missing/deleted default `.podway/config.yaml`
  when an existing Store binding proves `workspace_kind == directory` and
  matches `directory_root_identity` (invoking layout repair even when Store
  classification is `Current`). It must not overwrite valid custom
  `podway.workspace/v4` (`workspace_kind: directory`) config or adopt a
  conflicting identity.
- **Canonical request identity and interrupted init recovery**:
  `WorkspaceInitV1` includes `workspace_kind` so exact-key replay cannot cross
  between `git_worktree` and `directory` initializations. `direct_api.rs`
  candidate matching for interrupted `init` intent markers checks both
  `workspace_kind` and `repair`. Because an idempotency key may be up to 256
  bytes (too large to preserve reliably in a 256-character `reason`) and
  `errors-and-exit-codes.md` requires an executable `resume_maintenance` /
  `workspace.init` recipe carrying the original key for same-writer
  interrupted `init` intent markers, DIRWS-001 enrolls closed
  `podway.recovery-recipe/v3` and `podway.workspace-maintenance-details/v2`
  (admitted via `oneOf` in `error-v2.schema.json`, preserving Error v2
  top-level fields and all 108 error codes). The new `workspace.init`
  `resume_maintenance` branch admits the 7- or 8-item path-free `argv`:
  `podway --json init --workspace-kind directory [--repair] --idempotency-key <original-key>`.
  Running that recipe without `--workspace` fails with `REQUEST_INVALID`
  before filesystem access, preventing accidental wrong-cwd execution.

### 4.2 Exact-root discovery, Git-nesting prohibition and containment

- **Configuration schema v4**: register closed `podway.workspace/v4`
  (`assets/schemas/workspace-v4.schema.json`), which requires `schema:
  "podway.workspace/v4"` and `workspace_kind: "git_worktree" | "directory"`,
  carries forward `procedure_paths`, `ui` and `integrations.dolgorae` from
  `podway.workspace/v3`, and omits the inert/reserved `default_preset` and
  retired `job_queue` fields.
  - `podway.workspace/v1`, `v2` and `v3` remain valid exclusively for
    `git_worktree` workspaces. Plain Git `init` continues writing
    `podway.workspace/v1` when no config exists.
  - `init --workspace-kind directory` writes `podway.workspace/v4` with
    `workspace_kind: directory` when `.podway/config.yaml` is absent, and
    validates and preserves a pre-existing valid `podway.workspace/v4`
    (`workspace_kind: directory`) config. A pre-existing `v1`, `v2`, `v3` or
    `v4` (`workspace_kind: git_worktree`) config fails closed.
- **Strict definition of "outside Git"**:
  Only a clean `NonGitRepository` outcome from native read-only Git discovery
  admits exact-root `directory` inspection. Corrupted, malformed, unreadable or
  permission-denied `.git` metadata fails closed immediately rather than falling
  through to `directory` mode. Native bare-repository detection is also
  hardened to reject symlinked bare markers (`HEAD`, `objects`, `refs`).
- **Existing-workspace resolution order** for selector path `P` (from
  `--workspace`, `--worktree` or `cwd`):
  1. Run native read-only Git containment discovery from `P`.
     - Bare Git repository (including symlinked bare markers): refuse with
       `BARE_GIT_REPOSITORY`.
     - Corrupted/unreadable `.git` or discovery error other than
       `NonGitRepository`: fail closed with the native Git/path error.
     - Valid non-bare Git worktree rooted at `G`:
       - **Ancestor-`.git` / nested-directory conflict guard**: if `G != P`,
         `podway-git` enumerates and safely reads (nofollow, bounded) any
         intermediate `.podway` candidates from `P` up to (but not including)
         `G`, and `podway-engine` classifies them before any maintenance lease
         that can create files and before any marker, SHM or destructive
         effect. Config and markers are inspected without a lease; any
         existing Store's `workspace_kind` is checked through a non-creating
         read-only path (`create = false`). If any intermediate `.podway`
         identifies a `directory` workspace (config, marker or Store), refuse
         ALL commands (including `reset --all` and `workspace remove`) with a
         distinct typed kind-conflict error excluded from
         `is_invalid_current_state()` so a newly created ancestor `.git` (such
         as `git init ~`) can never redirect commands onto `G`.
       - **Same-root `.git` conflict guard**: whether `G == P` or `P` is a subdirectory beneath `G`, if `G/.podway`'s config/markers
         (inspected without a lease) or an existing Store's `workspace_kind`
         (inspected through a non-creating read-only path, `create = false`)
         shows `workspace_kind == directory`, refuse Store/maintenance commands,
         `init`/`init --repair`, `reset --all`, fenced and unfenced
         `workspace remove`, and `integration show` (when config or markers
         exist) before any file-creating lease, marker, SHM or destructive
         effect using that same distinct typed kind-conflict error excluded from
         `is_invalid_current_state()`, with guidance advising the operator to
         remove the unintended `.git` rather than running `reset --all`.
       - Otherwise resolve as `git_worktree` rooted at `G`.
  2. When native Git discovery cleanly returns `NonGitRepository`:
     - **Exact-root only (no upward walk)**: inspect `P` itself and never walk
       parent directories.
     - Reject filesystem root `/` and reject a symlink target leaf (checked
       pre-canonicalization).
     - Validate `P/.podway` as a real directory (`O_DIRECTORY | O_NOFOLLOW`)
       when present.
     - Apply the **directory maintenance & config matrix** below.
- **Directory config × Store × command matrix** (when `P` is cleanly
  `NonGitRepository` and a valid exact root):

| `.podway/config.yaml` state | `.podway/runtime/` state | Ordinary reads/writes & `integration show` | `init --workspace-kind directory --workspace P` | `init --workspace-kind directory --workspace P --repair` | `reset --all --workspace P` | `workspace remove --workspace P` |
|---|---|---|---|---|---|---|
| Absent | Absent (no `.podway/`) | Refuse (`NOT_A_GIT_WORKTREE`) | Create `v4` (`directory`) + Store 18 | Refuse (`WORKSPACE_NOT_INITIALIZED`) | Refuse (`NOT_A_GIT_WORKTREE`; never creates a directory workspace from a bare dir) | For explicit `--workspace P` passing normal confirmation, return `already_absent: true`, `workspace_uuid: null`, `podway_directory_removed: false` with no writes (idempotent convergence, not proof a workspace existed or that this key removed it; implicit non-Git `cwd` stays refused) |
| Absent or valid `v4` (`directory`) | Absent, or `procedures/` / lock files only (no Store, no marker) | `integration show` allowed if valid `v4`; other commands refuse (`WORKSPACE_NOT_INITIALIZED`) | Allowed; preserve existing `procedures/` and valid `v4` config, create Store 18 | Refuse (`WORKSPACE_NOT_INITIALIZED`) | Allowed only when valid `v4` (`directory`) exists (writes/preserves `v4`, no `.gitignore`, creates Store 18); refuse when config absent | Clean empty directory-only residuals per existing convergence contract; refuse non-empty unrecognized `.podway/` content |
| Corrupt / invalid YAML | No Store, no marker | Refuse (`WORKSPACE_CONFIG_INVALID`) | Refuse (`WORKSPACE_CONFIG_INVALID` with config-repair guidance) | Refuse (`WORKSPACE_CONFIG_INVALID`) | Refuse (`WORKSPACE_CONFIG_INVALID`) | Refuse (existing contract rejects corrupt config without Store) |
| Valid `v4` (`directory`) | Current Store 18 (`directory`) | Admit as `directory` | `WORKSPACE_ALREADY_INITIALIZED` (except exact-key replay) | Idempotent layout repair (preserve custom `v4` config) | Allowed; preserves `v4`, no `.gitignore`, fresh Store 18 | Allowed; deletes `.podway/` only |
| Absent or corrupt | Current Store 18 (`directory`) | Refuse (`WORKSPACE_CONFIG_INVALID` with repair guidance, not destructive reset) | Refuse (`WORKSPACE_CONFIG_INVALID` / `WORKSPACE_INIT_CONFLICT`) | When config is absent, reconstruct default `v4` (`directory`) and missing layout after verifying Store binding matches `directory_root_identity`; when config is corrupt, refuse (`WORKSPACE_CONFIG_INVALID`) and guide manual repair so custom `procedure_paths`/`integrations` are never overwritten | Allowed (explicit `--workspace P`); writes default `v4` (`directory`), no `.gitignore` | Allowed; deletes `.podway/` only |
| Valid `v4` (`directory`) | Legacy Store (generations 1–17) | Refuse (`LEGACY_RUNTIME_STATE_UNSUPPORTED`, no SHM) | Refuse (`LEGACY_RUNTIME_STATE_UNSUPPORTED`) | Refuse (`LEGACY_RUNTIME_STATE_UNSUPPORTED`) | Allowed with unfenced confirmation; writes/preserves `v4`, no `.gitignore`, fresh Store 18 | Refuse per existing legacy contract |
| Valid `v4` (`directory`) | Invalid current-gen Store (writer mismatch, binding/move/copy conflict, or unreadable/corrupt) | Refuse with existing Store error (`WORKSPACE_CONTRACT_MISMATCH` / `WORKSPACE_ID_CONFLICT` / `WORKSPACE_STATE_UNREADABLE`) | Refuse with existing Store error | Refuse with existing Store error | Allowed with unfenced confirmation; writes/preserves `v4`, no `.gitignore`, fresh Store 18 | Allowed with unfenced interactive confirmation per existing contract |
| Valid `v4` (`directory`) | Newer-generation Store (`>= 19`) | Refuse (`WORKSPACE_SCHEMA_UNSUPPORTED`, no SHM) | Refuse (`WORKSPACE_SCHEMA_UNSUPPORTED`) | Refuse (`WORKSPACE_SCHEMA_UNSUPPORTED`) | Refuse (`WORKSPACE_SCHEMA_UNSUPPORTED`) | Refuse (`WORKSPACE_SCHEMA_UNSUPPORTED`) |
| Valid `v4` (`directory`), absent or corrupt | Active kind-tagged `directory` maintenance marker (`init`/`reset`/`remove`) | Refuse (`WORKSPACE_MAINTENANCE`; marker precedes config) | Resume exact-key `directory` `init` intent marker when config is absent or valid `v4` (if config is corrupt, require restoring config first); otherwise `WORKSPACE_MAINTENANCE` | Resume exact-key `directory` `init --repair` intent marker when config is absent or valid `v4` (if corrupt, restore config first); otherwise `WORKSPACE_MAINTENANCE` | Resume exact-key `directory` reset marker (even if config absent/corrupt); otherwise `WORKSPACE_MAINTENANCE` | Resume exact-key `directory` removal marker (even if config absent/corrupt); otherwise `WORKSPACE_MAINTENANCE` |
| `v1`/`v2`/`v3` or `v4` (`git_worktree`) | Any | Refuse (`WORKSPACE_CONFIG_INVALID`) | Refuse (`WORKSPACE_CONFIG_INVALID`) | Refuse (`WORKSPACE_CONFIG_INVALID`) | Always refuse (never retype Git-kind state into `directory` via reset) | Unfenced interactive confirmation only (deleting `.podway/` only); fenced remove fails closed |

Existing generation and marker refusals take precedence over every cell. Any
unlisted combination fails closed; restoring a valid `podway.workspace/v4`
(`directory`) config is the supported way back into the matrix.

- **Git-nesting prohibition on directory init & precommit re-check**:
  `init --workspace-kind directory --workspace <PATH>` fails closed if `<PATH>`
  is a Git worktree, lies inside any enclosing bare or non-bare Git repository
  or worktree (including symlinked bare markers), is `/`, is missing, is not a
  directory, or has a symlink target leaf. Before every write/commit boundary
  on a `directory` workspace, re-verify that no enclosing or same-root `.git`
  appeared concurrently.
- **Layout and containment**:
  - A `directory` workspace layout creates `.podway/`, `.podway/procedures/`,
    `.podway/runtime/` (`0700`) and `.podway/config.yaml` (`v4`,
    `workspace_kind: directory`). It does NOT create or require
    `.podway/.gitignore`, and leaves any existing `.podway/.gitignore` untouched.
  - Descriptor-anchored containment, nofollow symlink rejection on `.podway/`,
    local Procedure paths (relative or lexical in-root absolute), streaming
    local artifact hashing and request-local object-evidence replacement checks
    apply identically to `directory` roots.
- **Crate ownership (`cargo-adjacency.json`)**: `podway-git` remains
  independent of `podway-config` and `podway-store`. `podway-git` owns native
  read-only directory validation, enclosing-Git checks, safe nofollow
  enumeration and bounded reads of intermediate `.podway` candidates,
  role-tagged root fingerprinting, descriptor-anchored bounded reads of
  `.podway/config.yaml` and layout initialization. `podway-engine` parses and
  validates workspace config through `podway-config` and evaluates kind
  conflicts across config, markers and non-creating Store reads before any
  file-creating maintenance lease or Store mutation.

### 4.3 Durable directory identity, Store generation 18 and maintenance markers

- **Durable identity**: for `workspace_kind = directory`, durable identity is
  `(workspace_uuid, workspace_kind = directory, directory_root_identity)` plus
  `last_validated_root`. `directory_root_identity` is the role-tagged SHA-256
  hash of lossless canonical root path bytes using domain tag `directory-root`
  (distinct from Git's `common`, `worktree-administration` and `worktree-root`
  tags). Request-local object evidence (`st_dev`, `st_ino`, object type, birth
  time) remains non-persistent race detection, matching ADR-0036.
- **Store generation 18**: DIRWS-003 introduces enrolled
  `assets/specifications/sqlite-v18.sql` on top of XREFS-003's generation 17
  DDL (preserving `successor_session_context_refs` and all generation 16/17 tables) AND
  updates `podway-engine`'s existing Git-worktree Store/marker builders in the
  same Task so `make test` remains green at every Task boundary.
  `workspace_state` gains:
  - `workspace_kind TEXT NOT NULL CHECK (workspace_kind IN ('git_worktree', 'directory'))`
  - nullable `git_common_fingerprint TEXT`, `git_worktree_fingerprint TEXT` and
    `directory_root_fingerprint TEXT`
  - a table-level `CHECK` constraint requiring exact discriminated-union
    exclusivity: `git_worktree` rows have non-null Git fingerprints and null
    `directory_root_fingerprint`; `directory` rows have null Git fingerprints
    and non-null `directory_root_fingerprint`.
- **No predecessor declaration & error-detail successor schemas**:
  - Generation 18 declares no predecessor. Generations 1 through 17 are refused
    before SQLite admission, recovery or SHM creation (byte-identical refusal).
  - Because `legacy-runtime-state-unsupported-details-v3` caps legacy versions
    at 16 and `workspace-schema-unsupported-details-v3` pins supported
    generation 17 (newer `>= 18`), DIRWS-001 enrolls and DIRWS-003 wires
    closed `v4` successor detail schemas for Store generation 18
    (`store_schema_version <= 17` for legacy refusal;
    `supported_store_schema_version = 18` and `store_schema_version >= 19` for
    newer-generation refusal).
  - Because generation 17 (XREFS) may not ship as an independent published
    release before DIRWS, DIRWS-003 freezes an authentic **generation-17
    development fixture** (plus an interrupted generation-17 marker fixture)
    from the completed XREFS commit before switching to generation 18, while
    DIRWS-006 runs the release upgrade QA scenario against the actual previous
    published release (currently `v0.2.19` / generation 16, or whichever
    published release precedes DIRWS at execution time).
- **Kind-tagged maintenance markers & same-filename prior-schema refusal**:
  - Introduce closed `podway.workspace-reset-marker/v2`,
    `podway.workspace-removal-marker/v3` and
    `podway.workspace-maintenance-intent-marker/v2` schemas whose
    `root_identity` is a discriminated union keyed by `workspace_kind`:
    - `git_worktree`: `root_path_bytes_base64url`, `common_dir_identity`,
      `worktree_admin_identity`;
    - `directory`: `root_path_bytes_base64url`, `directory_root_identity`.
  - Distinguish **same-filename prior-schema markers** (`reset-marker/v1`,
    `removal-marker/v2`, `maintenance-intent-marker/v1` stored inside current
    marker filenames) from retired daemon-era marker filenames: classify them
    BEFORE taking any maintenance lease (creating no lockfile or SHM) and
    return `WORKSPACE_MAINTENANCE` with `diagnose_writer` guidance directing
    the operator to finish or inspect with the original writer.
- **Copy, move and retroactive `.git` conflicts**:
  - Copying `.podway/` to another path mismatches `directory_root_identity` and
    fails closed with `WORKSPACE_ID_CONFLICT`.
  - Moving or renaming a `directory` workspace (`mv`) also changes
    `directory_root_identity` and fails closed with `WORKSPACE_ID_CONFLICT`
    (matching moved main Git worktrees). No move-rebind flag is added in v1.
  - Creating `.git` inside an existing `directory` workspace root (or in an
    ancestor directory) triggers the kind-conflict guard in section 4.2,
    refusing ordinary commands, `reset --all` and `workspace remove` before
    any file-creating lease, marker, SHM or destructive effect (via a distinct
    typed error excluded from `is_invalid_current_state()`) with guidance to
    remove the unintended `.git`.

### 4.4 Workspace inspection, integration settings and cross-project workflows

- **`workspace show` (settled)**: remains under `legacy_local_reads` with
  additive fields rather than introducing a new closed result schema. Adds
  `"workspace_kind": "git_worktree" | "directory"` to its JSON result and human
  summary. For `git_worktree`, it preserves `git_common_fingerprint`,
  `git_worktree_fingerprint`, `stored_root` and `root_rebind_required`. For
  `directory`, it emits `directory_root_fingerprint`, `stored_root` and
  `"root_rebind_required": false`, omitting Git-only fingerprint fields.
- **`workspace repair`, `doctor`, `reset --all` and `workspace remove`**:
  - On an unmoved valid `directory` workspace, `workspace repair` succeeds
    idempotently (matching an unmoved main Git worktree); on a moved or copied
    `directory` workspace it fails closed with `WORKSPACE_ID_CONFLICT` before
    mutation.
  - `doctor [--deep]`, `reset --all` and `workspace remove` apply the same
    exclusive maintenance leases, marker recovery and human confirmation rules.
    `podway-cli`'s `workspace_removal_target` is replaced by the shared
    workspace resolver so `workspace remove` works on `directory` workspaces,
    requires exact resolved root confirmation, deletes only `.podway/` while
    preserving all unrelated directory files, and renders kind-appropriate
    confirmation text (`"The Git worktree was preserved"` for `git_worktree`;
    `"The directory workspace files outside .podway were preserved"` for
    `directory`). ADR-0047 explicitly records that `--workspace`/`--worktree`
    `workspace remove` on an absent `.podway/` outside Git now converges with
    `already_absent: true` (no writes) instead of the previous CLI
    `REQUEST_INVALID` refusal, while implicit non-Git `cwd` remains refused.
    If an ancestor `.git` is created after `.podway/` was already deleted,
    a retried `workspace remove` resolves to the ancestor Git root `G`
    (protected by UUID fence when `G` has a valid Store); callers verify the
    returned `worktree_root` matches their intended target.
- **`integration show dolgorae`**: resolves either a `git_worktree` or an
  exact-root `directory` workspace and evaluates its `.podway/config.yaml`
  (`v4` `integrations.dolgorae.enabled`) over `$HOME/.config/podway/config.yaml`
  without opening the Store or taking a maintenance lease.
- **Cross-project and remote initiative pattern (caller-owned)**:
  - A caller creates an independent directory outside any Git worktree (for
    example `~/.aquarium/initiative_podways/<INITIATIVE_ID>/`, configurable
    if `$HOME` or `~/.aquarium` is a Git worktree), materializes any custom
    Procedure YAML as real files under `<dir>/.podway/procedures/`, and runs
    `podway init --workspace-kind directory --workspace <dir>`.
  - Target repositories remain independent local Git worktrees (with their own
    Podway sessions) or remote SSH hosts. Because
    [ADR-0046](../architecture-decision-records/0046-record-session-correlation-refs.md#recording-across-start-branches-r5-10)
    records refs immutably at `start` only, **each child sub-project session
    records the overarching initiative session's `aq:podway:session:<root-uuid>`
    (and optional caller-supplied external `root-session` / epic refs) when the
    child session starts**. The overarching initiative session records
    participating sub-project workspace/session UUIDs and distributed/remote
    outputs via action items, external `reference` artifacts, structurally
    bound `check_result` values, and optional local summary artifacts under
    `<dir>`.
  - **Mid-initiative upgrade discipline**: callers avoid upgrading Podway
    binaries mid-initiative where practical because every release changes the
    contract manifest digest (`DF-057`). When any upgrade that changes the
    contract manifest (including every release) is unavoidable, the caller
    records an explicit handoff document **before** upgrading while the
    original writer can still read the Store, and then either starts a fresh
    session in a new initiative directory under the new writer or runs a
    separately authorized unfenced `reset --all` in the same directory
    (consistent with Podway's no-predecessor Store contract; Podway performs
    no automatic in-place Store migration).
  - **Cross-cwd invocation discipline**: templates and recovery recipes keep
    host paths out of `argv` (preserving `errors-and-exit-codes.md`). ADR-0047,
    CLI help and `skills/use-podway/` explicitly instruct callers and agents to
    always prepend the exact absolute `--workspace <PATH>` (and
    `--if-workspace-uuid <UUID>`) when operating on a `directory` workspace
    from another working directory (such as a sub-project Git worktree).
- **Observer, capability detection and read-profile compatibility**:
  - `podway.output/v4`, `podway.error/v2`, and the `workspace` envelope header
    (`uuid`, `root`, `latest_workspace_sequence`) are unchanged.
  - `read-profile-v1.json` keeps `target` values `"worktree"` (representing
    workspace-targeted reads) and `"none"` and preserves the existing 108-code
    static error-action catalog so Gul Interface Set v1 Rev 1.5.0 observers
    calling `--worktree <absolute-root>` remain compatible.
  - **Official capability signal**: orchestrators and observers (Aquarium, Gul)
    detect standalone directory workspace support via
    `podway version --json --identity` using the pinned
    `contract_manifest_digest` or the first released Podway version that ships
    DIRWS, rather than probing error codes or adding a breaking field to
    `read-profile-v1.json`.

## 5. Failure handling and compatibility boundaries

- Every Task that updates a canonical asset changes `contract_manifest_digest`;
  Stores written by earlier releases are refused under exact-manifest
  enforcement. DIRWS adds no writer predecessor and no automatic migration.
- Released closed config schemas (`podway.workspace/v1`–`v3`) and existing
  result schemas never mutate in place. New configuration, marker, recovery
  recipe and Store 18 error-detail structures use new versioned closed schemas
  (`podway.workspace/v4`, `workspace-reset-marker/v2`,
  `workspace-removal-marker/v3`, `workspace-maintenance-intent-marker/v2`,
  `podway.recovery-recipe/v3`, `podway.workspace-maintenance-details/v2`, and
  successor `legacy-runtime-state-unsupported-details` /
  `workspace-schema-unsupported-details` schemas).
- Existing error codes in `assets/specifications/error-codes.json` are reused
  so the 108-code observer error-action table stays stable; ADR-0047 pins both
  the exact refusal code and kind-aware guidance text for every directory
  failure path (non-workspace root, enclosing Git repo, ancestor `.git`
  conflict, same-root `.git` conflict, symlink leaf, filesystem root `/`,
  config kind conflict, same-filename prior-schema marker and Store identity
  conflict).
- All existing Git worktree commands, upward Git discovery, default `podway
  init` (writing `v1` and requiring Git), static-command option rejections,
  write-free reads, 1 MiB input/output bounds and no-network / no-HOME-runtime
  invariants remain intact.
- Stop and report instead of improvising if an implementation choice would
  conflict with XREFS's generation 17 Store layout, alter `Output v4` or
  `Error v2` top-level fields, change `read-profile-v1.json`'s `target` enum,
  break `contracts/cargo-adjacency.json`, or relax symlink or containment
  protections.

## 6. Roadmap ownership, dependencies, and traceability

DIRWS depends on completed
[XREFS](../roadmap/README.md#xrefs-session-correlation-refs) because its Store
generation 18 DDL builds on XREFS-003's generation 17 schema. Its Tasks run in
numeric order, and every Task must keep `make test` green.

| Task | Owns |
|---|---|
| `DIRWS-001` | ADR-0047 (partially superseding ADR-0001/0004, extending ADR-0036/0041); `AGENTS.md`, terminology and requirement text; closed schemas (`workspace-v4`, kind-tagged maintenance markers v2/v3, `recovery-recipe/v3`, `workspace-maintenance-details/v2`, Store 18 successor error-detail schemas); resolver/command contract updates; official capability signal; error-code and guidance table (no directory runtime served yet) |
| `DIRWS-002` | Pure `WorkspaceKindV1` in `podway-core`, closed `podway.workspace/v4` parsing in `podway-config` (immediately rejecting `workspace_kind: directory` at a Git root), and native exact-root directory resolver, strict `NonGitRepository` gate, symlinked-bare refusal, safe nofollow enumeration and bounded reads of intermediate `.podway` candidates, `/` and symlink-leaf refusal, and directory layout initializer (no `.podway/.gitignore`) in `podway-git` (section 4.2) |
| `DIRWS-003` | Enrolled `sqlite-v18.sql` DDL, discriminated `workspace_state` binding, distinct typed kind-conflict error excluded from `is_invalid_current_state()`, non-creating read-only Store kind inspection (`create = false`) running before writer-digest and binding admission, kind-tagged maintenance markers (`v2`/`v3`), Engine Git-path Store 18 & marker transition (keeping `make test` green), pre-lease refusal of generations 1–17 and same-filename prior-schema markers with no SHM/lockfile write, frozen generation 17 dev & interrupted-marker fixtures, and `docs/specs/storage/sqlite-model.md` (section 4.3) |
| `DIRWS-004` | Full `podway-engine` `directory` workspace wiring: `init`/`init --repair` (including `Current`-Store `v4` reconstruction and pre-populated `procedures/` / lock-file admission), `workspace show`/`repair`/`remove` (including explicit-path absent-`.podway` convergence), `doctor`, `reset --all` (`v4`, no `.gitignore`), complete config × Store maintenance matrix, same-root and intermediate-`.podway` ancestor `.git` conflict classification (before any file-creating lease/marker/SHM), precommit ancestor `.git` re-check, interrupted `directory init` `recovery-recipe/v3` (`resume_maintenance`) recovery, ordinary session/group/history/context execution, `integration show dolgorae`, and `git-worktree-and-filesystem.md` / `recovery-retention-and-maintenance.md` (sections 4.2–4.4) |
| `DIRWS-005` | CLI single post-parse `--workspace` / `--worktree` normalization, pre-canonicalization symlink-leaf check, `init --workspace-kind`, replacing `workspace_removal_target` with the shared resolver and kind-aware removal text, updating `crates/podway-cli/src/command/render.rs` so `WORKSPACE_ID_CONFLICT` human hints distinguish kind conflicts (without suggesting `reset --all`) from binding mismatches, help, shell completions, `README.md`, `cli-specification.md`, `json-contract.md`, `errors-and-exit-codes.md`, `integration-settings.md`, `observer-consumer-contract.md`, `automation-client-contract.md` (`AUT-HOME-004`), `domain/domain-model.md`, and `skills/use-podway/` + `skills/create-podway-procedure/` updates (sections 4.1, 4.4, 5) |
| `DIRWS-006` | Integrated qualification (`make test`), isolated end-to-end cross-project initiative qualification (child-to-parent XREFS direction, cross-cwd execution, archived value readback, full child-worktree immutability, full CLI `init`→`archive`→`reset`→`remove`→retry flow), generation 17 dev fixture check + work-unit release upgrade QA against the actual previous published release (`v0.2.19`), watchlist settlement, durable owner promotion, and preparation for post-commit whole-Epic validation (`aquarium-validation-v2`) and final Epic closeout |

External orchestration conventions (such as Aquarium choosing
`~/.aquarium/initiative_podways/<INITIATIVE_ID>/`, materializing Procedures,
passing `--workspace`, recording `XREFS` refs from child sessions to the parent
initiative session, handling mid-initiative handoff documents across upgrades,
or Gul registering standalone directory roots for observation) live outside
Podway and are not DIRWS Tasks.

DIRWS's closeout retires this dossier after every lasting decision,
specification, architecture rule and regression owner has a durable home.

### First-Task settlement items

`DIRWS-001` settled both items below in [ADR-0047](../architecture-decision-records/0047-standalone-directory-workspaces.md) ahead of `DIRWS-002`.

| Item ID | Item | Status and settlement | Owning Task |
|---|---|---|---|
| D-01 | Pin the exact refusal error-code AND guidance-text table using existing catalog codes for every directory failure path: missing/non-workspace root, enclosing Git repository on `init --workspace-kind directory`, ancestor `.git` over a `directory` workspace, same-root `.git` conflict (advising `.git` removal rather than `reset --all`), filesystem root `/` or symlink target leaf, `v1`–`v3` or `git_worktree` config at a non-Git root, missing/corrupt config with valid `directory` Store, same-filename prior-schema marker, and moved/copied directory Store binding. | Settled in [ADR-0047 Settlement D-01](../architecture-decision-records/0047-standalone-directory-workspaces.md#settlement-d-01-directory-refusal-error-codes-and-kind-aware-guidance): pins existing 108-code catalog entries (`REQUEST_INVALID`, `NOT_A_GIT_WORKTREE`, `BARE_GIT_REPOSITORY`, `WORKSPACE_NOT_INITIALIZED`, `WORKSPACE_INIT_CONFLICT`, `WORKSPACE_ID_CONFLICT`, `WORKSPACE_PATH_UNSAFE`, `WORKSPACE_CONFIG_INVALID`, `WORKSPACE_CONTRACT_MISMATCH`, `WORKSPACE_MAINTENANCE`, `WORKSPACE_STATE_UNREADABLE`, `LEGACY_RUNTIME_STATE_UNSUPPORTED`, `WORKSPACE_SCHEMA_UNSUPPORTED`) with exact exit/retryability and kind-aware guidance for every directory failure path (keeping `details: {}` on `integration.show`). | `DIRWS-001`, verified in `DIRWS-002`–`DIRWS-005` |
| D-02 | Pin the exact canonical `WorkspaceInitV1` wire representation for `workspace_kind` so `init` exact-key replay and interrupted `init` intent matching stay unambiguous between `git_worktree` and `directory` under Store generation 18. | Settled in [ADR-0047 Settlement D-02](../architecture-decision-records/0047-standalone-directory-workspaces.md#settlement-d-02-canonical-workspaceinitv1-wire-representation): `WorkspaceInitV1` (`#[serde(deny_unknown_fields)]`) serializes both `repair: bool` and explicit `workspace_kind` (`"git_worktree"` or `"directory"`) in `canonical_direct_slice_mutation_identity_v1` payload (`{"repair": <bool>, "workspace_kind": "git_worktree"}` or `{"repair": <bool>, "workspace_kind": "directory"}`) for all four candidate states under Store generation 18. | `DIRWS-001`, implemented in `DIRWS-003`–`DIRWS-004` |

## 7. Verification and release acceptance

Each Task defines its focused regression tests before implementation and passes
`make test` before review. In addition:

- `DIRWS-001` passes `make contract-manifest`, `tools/verify_contracts.py` and
  `tools/verify_docs.py` with the new closed config, marker, recovery-recipe
  v3, maintenance-details v2 and Store 18 error-detail schemas enrolled and
  existing Git behavior unchanged.
- `DIRWS-002` proves exact-root-only discovery (no upward walk), strict
  `NonGitRepository`-only admission (corrupted/unreadable `.git` fails closed),
  enclosing bare (including symlinked bare markers) and non-bare Git refusal,
  safe nofollow enumeration and bounded reads of intermediate `.podway`
  candidates, `/` and symlink-leaf refusal, symlink/replacement race rejection
  beneath a `directory` root, absence of `.podway/.gitignore` creation, and
  `v1`–`v4` config admission including Git-root refusal of
  `workspace_kind: directory`.
- `DIRWS-003` proves SQLite `CHECK` enforcement of discriminated identity
  columns, green `make test` across all existing Git paths under Store 18 and
  marker v2/v3, distinct typed kind-conflict error exclusion from
  `is_invalid_current_state()`, non-creating read-only Store kind inspection
  (`create = false`), byte-identical pre-lease refusal of generations 1–17
  (including the frozen generation 17 dev fixture) with no SHM, pre-lease
  refusal of same-filename prior-schema markers (`WORKSPACE_MAINTENANCE` +
  `diagnose_writer`, no lockfile written, using the frozen interrupted
  generation 17 marker fixture), and interrupted `reset --all` /
  `workspace remove` recovery with kind-tagged markers.
- `DIRWS-004` proves full Direct Engine lifecycle (`init` including
  pre-populated `procedures/` and post-lock-file crash recovery,
  `init --repair` including missing-config `v4` reconstruction on `Current`
  Store, `start`, `begin`, `record`, `group`, `goal`, `complete`, `archive`,
  `context show`, `doctor`, `workspace show`, `workspace repair`,
  `reset --all` writing `v4` without `.gitignore` across legacy/invalid-current
  Stores, `workspace remove` + explicit-path absent-`.podway` convergence and
  post-removal ancestor-`.git` UUID-fence protection, `integration show
  dolgorae`) on a `directory` workspace, interrupted `directory init`
  `recovery-recipe/v3` (`resume_maintenance` preserving the original
  idempotency key) recovery, kind-conflict refusal of unfenced `reset`/`remove`
  when `config.yaml` is deleted and `.git` is created at the same root or an
  ancestor root, precommit ancestor-`.git` race rejection, and fail-closed
  refusal on copied and moved (`mv`) directories.
- `DIRWS-005` proves CLI single-normalized `--workspace` / `--worktree` mutual
  exclusion across all command groups, mandatory `--workspace` on
  `init --workspace-kind directory`, pre-canonicalization symlink-leaf e2e
  refusal (`link`, `link/`, `link/.`), full CLI `init`→`archive`→`reset --all`→
  `workspace remove`→`workspace remove` retry e2e (including kind-aware removal
  text), cross-cwd invocation from a sub-project Git worktree, static-route
  rejections, bash/zsh/fish completions, and `tools/verify_docs.py` plus
  `tools/verify_docs.py self-test`.
- `DIRWS-006` executes an isolated end-to-end cross-project initiative scenario
  (standalone directory workspace with materialized custom Procedure, child Git
  worktree sessions recording the parent `aq:podway:session:<root-uuid>` ref at
  child `start`, parent session recording child workspace/session UUIDs via
  items, external `reference` and `check_result`, and cross-cwd execution),
  verifies the frozen generation 17 dev fixture, runs work-unit release upgrade
  QA against the actual previous published release (`v0.2.19`), consolidates
  watchlist and permanent documentation, and prepares for post-commit
  whole-Epic validation (`aquarium-validation-v2`) and final Epic closeout.

Development completion establishes no release. Release, installation, consumer
activation and any target release require separate owner authorization.

## 8. References

- [ADR-0001: Focus on the Current Task Session](../architecture-decision-records/0001-current-task-session-focus.md)
- [ADR-0004: Store Task State Inside the Worktree](../architecture-decision-records/0004-worktree-local-state.md)
- [ADR-0036: Use Canonical Git Paths for Workspace Identity](../architecture-decision-records/0036-use-canonical-git-paths-for-workspace-identity.md)
- [ADR-0038: Remove the Daemon and Commit Mutations In-Process](../architecture-decision-records/0038-remove-the-daemon.md)
- [ADR-0039: Opt-in Contract Generations](../architecture-decision-records/0039-opt-in-contract-generations.md)
- [ADR-0041: User Integration Settings](../architecture-decision-records/0041-user-integration-settings.md)
- [ADR-0045: Declare the Cockpit Read Profile](../architecture-decision-records/0045-declare-the-cockpit-read-profile.md)
- [Git Worktree and Filesystem Model](../architecture/git-worktree-and-filesystem.md)
- [CLI Specification](../specs/interfaces/cli-specification.md)
- [JSON Contract](../specs/interfaces/json-contract.md)
- [Observer Consumer Contract](../specs/interfaces/observer-consumer-contract.md)
- [Errors and Exit Codes](../specs/interfaces/errors-and-exit-codes.md)
- [SQLite Model](../specs/storage/sqlite-model.md)
- [Transactions, Concurrency, and Idempotency](../specs/storage/transactions-concurrency-and-idempotency.md)
- [Recovery, Retention, and Maintenance](../specs/storage/recovery-retention-and-maintenance.md)
- [Integration Settings](../specs/operations/integration-settings.md)
- [Security and Trust](../specs/operations/security-and-trust.md)
- [Release Upgrade QA](../implementation-tips/release-upgrade-qa.md)
- [ADR-0046: Record Session Correlation Refs](../architecture-decision-records/0046-record-session-correlation-refs.md)
