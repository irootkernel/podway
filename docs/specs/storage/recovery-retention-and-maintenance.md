# Recovery, Retention, and Maintenance

## Recovery philosophy

Podway manages disposable task state in the owning Git worktree. SQLite rollback
and retained success outcomes recover ordinary command interruption; native
maintenance markers recover multi-step filesystem operations. There is no
resident process, global registry, restart scanner, scheduler or durable job.
Podway does not provide a backup, export, restore or forensic recovery product.

Unreadable, foreign-writer, newer or legacy state fails closed. A recovery recipe
is advice, not permission: destructive reset or removal still requires explicit
authority and confirmation. Podway never discards or converts such state during
an ordinary read or mutation.

[Integrated maintenance qualification](../../implementation-tips/testing.md#maint-integrated-qualification)
and the [historical feedback owners](../../implementation-tips/testing.md#maint-source-feedback-and-revisit-conditions)
map these existing boundaries to native regression owners. Qualification preserves
current admission and recovery authority; it does not itself retire the adopted
design or complete the Epic.

## Daemon restart

This heading preserves historical roadmap links. Daemon restart and running-job
requeue belonged to the superseded daemon architecture. Current commands have no
restart recovery service. [ADR-0038](../../architecture-decision-records/0038-remove-the-daemon.md)
owns the cutover, and the sections below describe the replacement behavior.

## Ordinary command interruption

Before COMMIT, a failed or killed mutation has no successful outcome and its
SQLite writes roll back. After COMMIT, state and the full canonical success are
retained together even if stdout was lost. Read-only
`podway outcome lookup --idempotency-key <original-key>` or an exact request retry
returns the original success without another transition or clock read.

Automation retains its original caller-owned key and request fences. Not-found
is scoped to one observed committed snapshot and the retention boundary; it
cannot establish that a pruned older success never existed.
`MUTATION_OUTCOME_UNKNOWN` is limited to a public COMMIT I/O error. Lookup
reconciles that uncertainty; there is no queued/running/admission status to poll.

## Maintenance locks and markers

Runtime coordination is local to `.podway/runtime/`:

- The runtime directory inode: exclusively locked by maintenance before named
  locks may be created, and retained through final removal even after those
  names are unlinked. Empty-residual removal obeys the same directory exclusion.
- `maintenance.lock`: shared for ordinary opens, exclusive for destructive
  maintenance, creation, doctor and declared predecessor migration.
- `maintenance-intent.lock`: exclusive entrants take it before draining shared
  leases, preventing an endless stream of new readers from starving maintenance.
- `maintenance-intent.json`: durable operation identity during publication and
  reset cleanup, distinct from the native intent lock. Removal deletes this intent
  before its final operation marker, which then retains the exact-retry identity.
- `reset-all.marker` and `removal.marker`: the corresponding operation's
  resumable phase and identity.

Maintenance-lock contention uses read-only `session.observe` after the owner
finishes when a Store is present. Store-less contention during final removal or
empty-residual cleanup instead
emits `version --identity`, which works without a Store; wait for the owner and
retry the original request with its key and fences. If removal finds its parent
directory repopulated, it refuses cleanup and directs the caller to preserve the
current contents and inspect the writer and workspace before any new request.

Lock holders revalidate directory, lock and database path/inode identity after
acquisition and before effects; a replaced or unlinked anchor is not authority.
Marker publication is atomic and no-clobber. Replacement/removal requires the
exact previous marker document. Marker identities bind the original key,
canonical request digest, response request ID, writer contract, canonical root
and Git identities, time, command and applicable workspace UUID.

Engine keeps fresh marker fields, phase changes and lone-removal-to-intent
conversion with their respective callers. Each validates its closed schema before
one private encoding/construction helper canonicalizes the validated value,
admits the bounded document and invokes Store's marker identity constructor.
Fresh schema failure retains InvalidInput; restoration/phase validation and
encoding failures retain Unreadable, with Store identity errors unchanged. Lone
removal restoration preserves the validated original members, changing only the
schema and removing phase; it never reconstructs identities, digest, response or
time. The helper adds no recovery authority or marker protocol.

Reset and removal markers also retain a closed `request` object containing the
original asserted `workspace_uuid` (nullable) and semantic `force` value. Reset's
top-level `workspace_uuid` identifies the new generation; it is not the original
request fence. Expected and selector-derived UUID assertions normalize to one
request fence and must agree when both are supplied. The canonical digest binds
that fence and force value; continuation recipes reconstruct those parameters
without adding or dropping a fence or changing removal force. Typed removal
requests without the UUID fence or force required by the JSON CLI retain typed
exact retry and receive a human-terminal removal recipe with the original key
and flags. An unfenced recipe omits `--json` and `--yes`, requiring exact-path
confirmation. It does not add force or a UUID assertion.

Engine's workspace admission owns that complete fence set, reused by valid-state
comparison, invalid-current recovery and CLI confirmation. Store classifies
writer, schema, binding and unreadable-current-state failures; that classification
alone grants no recovery authority. Confirmed unfenced recovery still requires
supported generation and stable filesystem witnesses. I/O, contention, changed
witnesses and foreign markers remain excluded.

The error boundary follows the observed marker kind: an intent-only window
reports `intent_marker`, independently of the requested command. Interrupted
initialization gives its original-key `init` recipe, preserving `--repair`; for
standalone directory workspaces (`workspace_kind: directory`), interrupted `init`,
`reset --all`, and `workspace remove` emit `podway.workspace-maintenance-details/v2`
with `podway.recovery-recipe/v3` (`resume_maintenance`, with a 7- or 8-item
path-free `--workspace-kind directory [--repair] --idempotency-key <key>` argv
for `init` and a `--workspace <PATH>` target reminder). Current generation-18
maintenance markers (`workspace-maintenance-intent-marker/v2`,
`workspace-reset-marker/v2`, and `workspace-removal-marker/v3`) replace the
Git-only `root_identity` object with a closed `workspace_kind`-discriminated
`root_identity` union. Pre-lease prior-schema marker detection inside
`ExclusiveMaintenanceLeaseV1::acquire` retries transient concurrent directory
mutation within the caller's wait deadline before returning `WORKSPACE_MAINTENANCE`
and re-checks under the exclusive runtime directory lock before creating any
lockfile. A foreign writer or root remains `WORKSPACE_MAINTENANCE`; its
nonrecursive `version --json --identity` recipe identifies the current writer and
directs recovery to the owning writer and worktree. A prior-schema maintenance
marker (`workspace-maintenance-intent-marker/v1`, `workspace-reset-marker/v1`,
`workspace-removal-marker/v2`) receives that `diagnose_writer` diagnosis using
`podway.workspace-maintenance-details/v2` before any lease acquisition because
this writer declares no production predecessor; any declared predecessor-migration
intent uses `WriterIdentity` (`podway.workspace-maintenance-details/v1`). Neither
case authorizes the current writer to adopt or remove the marker.

An exact supported retry resumes its own published operation. Another request,
key, digest, writer, root, Git identity or UUID cannot adopt it. Ordinary commands
and reads return `WORKSPACE_MAINTENANCE` instead of finishing cleanup. Reads never
remove markers. Native lock contention is bounded by the original invocation
deadline, with one immediate acquisition attempt even if the budget is exhausted.
Acquired locks permit maintenance to finish past that deadline. Connection-gate,
SQLite read-admission and writer contention return `WORKSPACE_BUSY` with their
distinct boundaries. Neither error authorizes
manual marker deletion or editing a database.

A cold hot-WAL/no-SHM read also temporarily drains managed readers under an
exclusive lease to build a write-free heap WAL index. It is not destructive
maintenance and publishes no operation marker. Non-creating read-only Store kind
inspection (`inspect_direct_store_workspace_kind_v1`) enforces the same canonical
`lease -> connection_gate` order and runs `heap_snapshot` only under an exclusive
native lease or non-creating runtime-directory exclusive guard (retrying under
exclusive exclusion on `SQLITE_READONLY_RECOVERY` rather than opening a heap
snapshot under a shared lease). See [SQLite Model](sqlite-model.md).

## Invalid configuration and compatibility

The Engine resolver owns the shared interpretation of a successful read-only
Store classification when workspace configuration is invalid. A known newer
Store takes precedence over the configuration error, as does a successful
maintenance classification. Current state leaves the configuration error in place.

Initialization classifies before checking configuration and propagates a
classification failure. Existing-workspace resolution probes after a
configuration error and retains that original error if classification fails.
In particular, `Ok(Maintenance)` selects the maintenance error;
`Err(DirectStoreErrorV1::Maintenance)` remains a failed probe and does not replace
the existing-resolution configuration error. The probe opens no SQLite
connection and creates no SHM, native lease or operation marker. Reset and
removal retain their separate generation, confirmation and request admission.

Discard advice applies only after supported-generation admission, original
request authority and stable filesystem witnesses. A checksum-valid committed
WAL page-one image without a trustworthy SQLite header, or a valid unresolved
stream beyond the bounded scan, remains refused with or without maintenance
markers. Preserve that state. Store-independent `version --identity` diagnoses
the writer; it establishes neither a supported generation nor a trustworthy
workspace UUID or deletion authority. No deletion, marker-edit or recursive
cleanup recipe is provided for indeterminate state.

## Initialization and writer migration

Init validates Git and path containment, takes an exclusive lease and publishes
its durable intent. It creates a complete private generation, records the
successful init result, checkpoints and syncs it, then publishes without
clobbering another generation. Recovery recognizes only the matching private or
published generation and original outcome; it removes intent after verification.

A writer mismatch is diagnosed without writing. A future release declaring a
predecessor must migrate it under an exclusive lease with matching durable
recovery authority. Before reporting completion, it checkpoints the successor's
schema, writer identity and generation into the main file and syncs it under the
same exclusive lease and database inode witness. The current production registry is empty: Engine refuses
other writer digests, and only the Store framework is exercised with isolated
test declarations. This is not an active public migration route and does not
authorize daemon-era conversion, feature-work declarations or read-side migration.

## Destructive reset-all protocol

`podway --json reset --all --yes --idempotency-key <caller-owned-key>` explicitly
replaces current runtime state. It requires no `--force`, makes no backup, and
performs no task-state conversion. A newer unsupported Store is refused.

1. Resolve the exact Git worktree and validate safe contained filesystem state.
2. Acquire and revalidate exclusive intent/maintenance leases and reject a
   competing removal or mismatched published operation.
3. For a valid current Store, validate any expected workspace UUID before effects
   or recognize the same already-committed reset. An unfenced confirmed request
   can recover current-generation writer, schema or binding admission failures,
   including malformed or unreadable rows and pages encountered during qualification
   or the maintenance read of current state and outcomes,
   without adopting its old UUID or using unvalidated old outcomes as recovery
   authority. Fenced requests
   preserve the original admission failure. Unsupported legacy state supplies no
   inferred current-workspace identity for a fenced reset.
4. Publish durable intent and the reset phase marker with the target UUID and
   original response identity. Persist them before destructive work.
5. Clear authorized runtime contents while preserving recovery anchors; retire
   legacy configuration markers and ensure the supported workspace layout.
6. Publish the complete new Store and its workspace-scoped reset success, or
   verify that exact already-published generation and result during recovery.
7. Remove the phase marker, then the durable intent after success is verified.

A crash after phase-marker removal still leaves intent and the new success for
exact retry. Reset preserves tracked Procedure files, `.podway/.gitignore` (on Git
worktrees; standalone directories omit `.podway/.gitignore`), configuration
unrelated to legacy mode, and Git worktree/index/ref state. On standalone directory
workspaces, `reset --all` honors the
[Standalone directory maintenance matrix](#standalone-directory-maintenance-matrix): valid
`v4` directory config is preserved; absent or corrupt config paired with a valid
admitted `Current` generation-18 `directory` Store is replaced with freshly
rendered `podway.workspace/v4` (via `render_directory_workspace_config_yaml_v4`);
absent/corrupt config paired with `Missing`, `Legacy`, `Unrecognized`, or
invalid/wrong-kind Store state (as well as `v1`–`v3`/`v4(git_worktree)` config)
fails closed so legacy or Git-kind state is never retyped into `directory`;
and same-root or ancestor `.git` conflicts are refused with `WORKSPACE_ID_CONFLICT`
before any file-creating lease, marker, or SHM, with an additional TOCTOU ancestor `.git`
re-check right before committing Store or marker mutations. All current and
inactive runtime sessions, attempts and old outcomes are discarded. It creates a
new workspace UUID rather than adopting unsupported old state. Recovery of invalid
current state retains all path, descriptor, exclusive lease and exact-marker
checks, including database inode revalidation when admission fails. Contention,
I/O failures, changed ancestry and foreign maintenance markers do not qualify as
invalid-state recovery authority.

## Standalone directory maintenance matrix

For a clean `NonGitRepository` selector path `P` (exact root, not `/`, not a
symlink target leaf, and with `P/.podway` validated via `O_DIRECTORY | O_NOFOLLOW`
when present), standalone directory operations follow this complete config × Store
× command matrix. The ordinary reads-and-writes column excludes
`integration show`: that Store-free query requires a valid
`podway.workspace/v4` (`directory`) config but opens no SQLite, so a legacy,
invalid current-generation or newer-generation Store does not refuse it (see
[integration settings](../operations/integration-settings.md#public-query)).

| `.podway/config.yaml` state | `.podway/runtime/` state | Ordinary reads and writes | `init --workspace-kind directory --workspace P` | `init --workspace-kind directory --workspace P --repair` | `reset --all --workspace P` | `workspace remove --workspace P` |
|---|---|---|---|---|---|---|
| Absent | Absent (no `.podway/`) | Refuse (`NOT_A_GIT_WORKTREE`) | Create `v4` (`directory`) + Store 18 | Refuse (`WORKSPACE_NOT_INITIALIZED`) | Refuse (`NOT_A_GIT_WORKTREE`; never creates a directory workspace from a bare dir) | For explicit `--workspace P` passing normal confirmation, return `already_absent: true`, `workspace_uuid: null`, `podway_directory_removed: false` with no writes (idempotent convergence, not proof a workspace existed or that this key removed it; implicit non-Git `cwd` stays refused) |
| Absent or valid `v4` (`directory`) | Absent, or `procedures/` / lock files only (no Store, no marker) | Refuse (`WORKSPACE_NOT_INITIALIZED`) | Allowed; preserve existing `procedures/` and valid `v4` config, create Store 18 | Refuse (`WORKSPACE_NOT_INITIALIZED`) | Allowed only when valid `v4` (`directory`) exists (writes/preserves `v4`, no `.gitignore`, creates Store 18); refuse when config absent | Clean empty directory-only residuals per existing convergence contract; refuse non-empty unrecognized `.podway/` content |
| Corrupt / invalid YAML | No Store, no marker | Refuse (`WORKSPACE_CONFIG_INVALID`) | Refuse (`WORKSPACE_CONFIG_INVALID` with config-repair guidance) | Refuse (`WORKSPACE_CONFIG_INVALID`) | Refuse (`WORKSPACE_CONFIG_INVALID`) | Refuse (existing contract rejects corrupt config without Store) |
| Valid `v4` (`directory`) | Current Store 18 (`directory`) | Admit as `directory` | `WORKSPACE_ALREADY_INITIALIZED` (except exact-key replay) | Idempotent layout repair (preserve custom `v4` config) | Allowed; preserves `v4`, no `.gitignore`, fresh Store 18 | Allowed; deletes `.podway/` only |
| Absent or corrupt | Current Store 18 (`directory`) | Refuse (`WORKSPACE_CONFIG_INVALID` with repair guidance, not destructive reset) | Refuse (`WORKSPACE_CONFIG_INVALID` / `WORKSPACE_INIT_CONFLICT`) | When config is absent, reconstruct default `v4` (`directory`) and missing layout after verifying Store binding matches `directory_root_identity`; when config is corrupt, refuse (`WORKSPACE_CONFIG_INVALID`) and guide manual repair so custom `procedure_paths`/`integrations` are never overwritten | Allowed (explicit `--workspace P`); writes default `v4` (`directory`), no `.gitignore` | Allowed; deletes `.podway/` only |
| Valid `v4` (`directory`) | Legacy Store (generations 1–17) | Refuse (`LEGACY_RUNTIME_STATE_UNSUPPORTED`, no SHM) | Refuse (`LEGACY_RUNTIME_STATE_UNSUPPORTED`) | Refuse (`LEGACY_RUNTIME_STATE_UNSUPPORTED`) | Allowed with unfenced confirmation; writes/preserves `v4`, no `.gitignore`, fresh Store 18 | Refuse per existing legacy contract |
| Valid `v4` (`directory`) | Invalid current-gen Store (writer mismatch, binding/move/copy conflict, or unreadable/corrupt) | Refuse with existing Store error (`WORKSPACE_CONTRACT_MISMATCH` / `WORKSPACE_ID_CONFLICT` / `WORKSPACE_STATE_UNREADABLE`) | Refuse with existing Store error | Refuse with existing Store error | Allowed with unfenced confirmation; writes/preserves `v4`, no `.gitignore`, fresh Store 18 | Allowed with unfenced interactive confirmation per existing contract |
| Valid `v4` (`directory`) | Newer-generation Store (`>= 19`) | Refuse (`WORKSPACE_SCHEMA_UNSUPPORTED`, no SHM) | Refuse (`WORKSPACE_SCHEMA_UNSUPPORTED`) | Refuse (`WORKSPACE_SCHEMA_UNSUPPORTED`) | Refuse (`WORKSPACE_SCHEMA_UNSUPPORTED`) | Refuse (`WORKSPACE_SCHEMA_UNSUPPORTED`) |
| Valid `v4` (`directory`), absent or corrupt | Active kind-tagged `directory` maintenance marker (`init`/`reset`/`remove`) | Refuse (`WORKSPACE_MAINTENANCE`; marker precedes config) | Resume exact-key `directory` `init` intent marker when config is absent or valid `v4` (if config is corrupt, require restoring config first); otherwise `WORKSPACE_MAINTENANCE` | Resume exact-key `directory` `init --repair` intent marker when config is absent or valid `v4` (if corrupt, restore config first); otherwise `WORKSPACE_MAINTENANCE` | Resume exact-key `directory` reset marker (even if config absent/corrupt); otherwise `WORKSPACE_MAINTENANCE` | Resume exact-key `directory` removal marker (even if config absent/corrupt); otherwise `WORKSPACE_MAINTENANCE` |
| `v1`/`v2`/`v3` or `v4` (`git_worktree`) | Any | Refuse (`WORKSPACE_CONFIG_INVALID`) | Refuse (`WORKSPACE_CONFIG_INVALID`) | Refuse (`WORKSPACE_CONFIG_INVALID`) | Always refuse (never retype Git-kind state into `directory` via reset) | With a Store, unfenced interactive confirmation only (deleting `.podway/` only); without a Store or marker, the Store-less residual rule refuses the config file as non-empty unrecognized `.podway/` content (`WORKSPACE_PATH_UNSAFE`) before any deletion; fenced remove fails closed |

Existing Store-generation and maintenance-marker refusals take precedence over
every cell. Unlisted combinations fail closed; restoring a valid
`podway.workspace/v4` (`directory`) config is the supported path back into the
matrix. Same-root and ancestor `.git` conflicts are governed by
[ADR-0047](../../architecture-decision-records/0047-standalone-directory-workspaces.md#exact-root-discovery-git-nesting-prohibition-and-containment)
and always take precedence before any file-creating lease, marker, or SHM.

## Workspace removal

Explicit removal binds the same root, durable workspace identity (`git_worktree`
or `directory`), writer, key and workspace fences under exclusive maintenance
authority. On standalone directory workspaces, removal deletes only `.podway/`
while preserving all unrelated directory files; with an explicit target path
(CLI `--workspace`/`--worktree` or the Direct Engine boundary) on a non-Git
directory with no `.podway/`, removal converges idempotently with
`already_absent=true`, `workspace_uuid=null`, `podway_directory_removed=false`
and zero filesystem writes, whereas an implicit non-Git working directory remains
refused with `NOT_A_GIT_WORKTREE`. Same-root and ancestor `.git` conflicts refuse
both fenced and unfenced removal with `WORKSPACE_ID_CONFLICT` before any
file-creating lease, marker, or SHM. A prepared or
running session requires the explicit force policy in addition to removal
confirmation. Runtime and configuration deletion proceed through the recorded
phases; the full response is prepared before namespace deletion destroys
retention.
An unfenced confirmed removal can discard invalid current-generation state,
including copied or rebound runtime, under the same safety checks. It does not
adopt the invalid Store's UUID, graph or outcomes; fenced requests refuse it.
A present invalid Store that is removed reports `already_absent=false` and
`podway_directory_removed=true`, with `workspace_uuid=null` when its prior identity
could not be validated. A later request after complete removal reports
`already_absent=true`; absence is independent of whether a UUID was readable.
The non-interactive CLI still requires its explicit UUID fence; unfenced CLI
removal uses the interactive exact-path confirmation.

Interactive removal first observes compatibility through Engine's bounded,
read-only native generation check. It does not validate workspace configuration,
open SQLite, create sidecars or markers, or acquire maintenance authority. A known
newer generation refuses before the prompt even with invalid configuration;
a matching maintenance marker remains eligible for its normal exact retry.
Confirmation does not retain this observation as admission: normal checks run
again afterward and under the exclusive lease, using the same invocation deadline.

Control characters in the displayed root are escaped, while confirmation retains
the original exact path. Escaped aliases never confirm removal. Non-UTF-8 paths
or paths containing LF or ending in CR refuse the interactive line protocol. The
non-interactive path requires a separately authorized UUID-fenced, explicitly
confirmed request with a trustworthy UUID and supported-generation, writer and
recovery admission. Human force guidance comes from the same execution's typed
active-session
refusal and requires a new authorized request with normal confirmation. It never
changes an original request, grants force, or changes machine error semantics.

Descriptor-relative traversal rejects symlinks, mounts, changed ancestry,
foreign ownership and unknown residual contents. Removal clears the intent and
named locks before its final operation marker. The live runtime directory lease
excludes init, reset, duplicate removal and empty-residual contenders across both
marker-unlink windows. A crash can leave only the matching removal marker; an
exact validated retry restores its intent under the directory lease and converges
through the remaining suffix without changing the original response or clock.
Ordinary reads fail closed until the last marker is gone; exclusive entrants
still respect the retained directory lease. A fresh runtime published after the old runtime directory is removed is
preserved; old-parent cleanup can fail closed if that parent is repopulated.
Creation uses held parent descriptors and retries disappearing directories within
its original wait budget. Cold classification refuses changed directory witnesses
before admitting initialization; the caller can retry the same request after
removal finishes. An old UUID cannot authorize deletion of the fresh workspace. A
fully removed workspace has no outcome Store; a later already-absent removal is
idempotent convergence, not retained original-result lookup. An empty residual
may be removed only after descriptor validation, never by broad recursive
cleanup based on path text alone.

Store-less residual removal captures the original worktree root, `.podway` and
runtime presence before consuming preflight observations; capture failures retain
normal command-specific preflight precedence. It acquires exclusion only on the
original runtime directory when present, within the original invocation deadline.
Empty inspection records bounded original directory names and identities. A
single bounded verification pass compares that recorded namespace before the
first deletion; observed additions or changed identities refuse with no deletion.
Verification never opens an unplanned entry, and cleanup never traverses a newly
added entry or adopts a replacement parent/runtime. These checks do not promise
an atomic snapshot against all intervening filesystem mutations; later native
identity checks and atomic empty-directory unlink still fail closed on observed
changes without deleting new contents.
Before effects and absence decisions, fresh canonical Git candidate validation
and retained-root descriptor validation both remain required. Changed ancestry,
new runtime, unknown contents, symlinks, foreign ownership and device changes
refuse cleanup. A missing child in a surviving parent remains a refusal when its
unlink cannot be distinguished from a move. Two removers can converge after
native revalidation confirms the whole original `.podway` namespace absent under
the same Git/root identity, without reopening a successor or deleting more data.
`already_absent` remains true with null UUID because there was no Store;
`podway_directory_removed` is true only when that invocation unlinked the parent,
and false when another remover completed it. Shared strict marker-driven cleanup
and its original recovery authority are unchanged.

## Legacy state and installed writers

Classification detects Store generations 1–17 and retired `reset.marker`,
`workspace-removal.marker`, `development-v2.marker` and `.podway/mode-switch.json`
without writes, migration or SHM creation. It returns
`LEGACY_RUNTIME_STATE_UNSUPPORTED` and an explicitly authorized reset recipe with
a fresh caller-owned key. Settle work with its compatible writer before an
upgrade or reset. Where a legacy daemon or Aquarium writer is installed, retire
it under its original controller and separate authority before installation or
reset. An old open handle can keep writing unlinked files after deletion.
Follow the complete [upgrade prerequisite](../operations/release-and-packaging.md#upgrade).
The upgrade QA uses frozen daemon-era fixtures and released direct-writer
fixtures to measure refusal and reset in isolated worktrees.

## Moved worktrees

Identity is worktree-local and based on canonical Git common/administration paths
under [ADR-0036](../../architecture-decision-records/0036-use-canonical-git-paths-for-workspace-identity.md).
A linked-worktree root move can preserve those identities; reads report the new
root without persisting it, and a successful mutation or workspace repair rebinds
it transactionally. Moving a main/common Git root, changing UUID or copying
state with different canonical identities fails closed. No registry rediscovery,
global UUID-uniqueness check or queued-work drain exists.
Confirmed unfenced reset or interactive removal can discard that invalid current
runtime at the selected canonical worktree; reset creates a fresh identity.

## Newer Store generations

Every workspace Store admission, including init, doctor, reset and removal,
refuses a newer committed main-file or WAL generation before acquiring native
leases or creating SHM. This refusal also takes precedence over maintenance or
legacy marker names and invalid workspace configuration. Existing bytes and
file identities remain unchanged; no new lock or marker is created.
`WORKSPACE_SCHEMA_UNSUPPORTED` reports the actual and supported generations and
guidance to use a Podway version that supports the newer Store. It provides no
doctor/reset recipe: this older binary cannot recover or discard that generation.
Marker diagnosis remains available when the bounded generation inspection is
inconclusive. It does not authorize deletion: reset and removal independently
inspect generation before acquiring a lease, again under the exclusive lease,
and at runtime destruction. A checksum-valid committed newer WAL prefix refuses
even with an oversized tail or a missing main file. An unresolved valid stream
beyond the scan budget, or an unreadable committed page-one generation, refuses
destructive maintenance even when a marker exists. An invalid WAL header or tail
cannot authorize later frames; supported main-file recovery retains exact-marker
checks. These probes create no SQLite sidecars and revalidate file identities.

A maintenance lock or marker protocol change requires a Store generation bump
so an older destructive writer refuses it. The existing protocol is unchanged
by invalid-current recovery and newer-generation guidance.

## Worktree deletion and corrupt state

Deleting a worktree deletes its task state; Podway stores no copy elsewhere.
Safe path resolution or inode revalidation refuses a vanished or replaced root.
Corrupt SQLite, schema objects, writer identity, Procedure snapshots, graph
invariants, receipts or outcomes fail closed through the canonical workspace
errors. Doctor may diagnose supported readable state but does not automatically
repair it. Destructive reset remains a separately authorized owner decision.

## Retention policy

- The current terminal session remains until explicit reset, archive or eligible
  replacement. Its snapshot, attempts, items, trace, workflow memory and goals
  remain together.
- Archive preserves complete immutable inactive state and frees the current
  slot. Preserving running work atomically cancels/archives it with superseded
  disposition and successor identity. Archive never evicts older sessions.
- Inactive sessions remain until confirmed purge or worktree reset, cannot be
  restored or mutated, and use the bounded archive-slot identity space.
- Session-scoped success outcomes remain until reset of that session or worktree
  reset. They survive archive purge and have no cascading archive foreign key.
- Workspace-scoped outcomes retain at most 100 entries and no entries older than
  30 days, pruned during successful mutations. Session reset preserves them.
- The journal keeps at most the newest 10,000 rows with a seven-day age limit,
  except that the newest 200 rows are always retained. Successful mutations prune
  it atomically. Normal summaries contain no item values or artifact paths.

The [candidate history qualification](../../implementation-tips/testing.md#candidate-history-retention-qualification)
uses ordinary successful Engine writes to prune the operational journal while
preserving the original session outcomes and the retained execution graph.
Owned fixtures exercise archive purge and current-session reset. The
whole-worktree fixture action replaces logical SQLite runtime state and its
workspace binding. The [production reset-all protocol](#destructive-reset-all-protocol)
owns physical runtime replacement, durable markers and recovery. Production
Store coverage also exercises the age and count limits for workspace-scoped
outcomes.

There is no job retention policy, legacy terminal-receipt decoder or separate
account-runtime retirement record in the current product. Changes to bounded
retention require adopted contract work, not unbounded configuration.

## Doctor checks

`podway doctor` holds an exclusive native lease and verifies supported Store
binding, schema-object and writer identities, `quick_check`, foreign keys, current
and archived graph reconstruction, retained outcomes and public status
projection. `--deep` additionally revalidates current required local artifacts;
otherwise that check is skipped. Checks are returned in the bounded result object of the
`workspace.doctor` command inside `podway.output/v4`; this command has no separate
named result-schema family.

Readable binding can support an unhealthy integrity report without reconstructing
invalid domain state. Unsupported writer/generation or unreadable admission may
instead return the canonical error envelope. Doctor creates no runtime migration,
row update, marker completion or automatic reset. It checks no daemon, socket,
registry, account mode or service installation. Supported repair and destructive
recovery remain explicit commands under their own authority.

## No backup or export requirement

No session export/import, global backup, event replay or post-mortem archive is
required. Users record durable outcomes in their project systems. Immutable
inactive sessions are local runtime retention, not an evidence archive or a
restorable execution product.
