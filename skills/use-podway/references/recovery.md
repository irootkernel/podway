# Mutation and State Recovery

Use after stale preconditions, an uncertain result, maintenance conflict or an
unreadable Store. Require `podway.error/v2`; branch on code, retryability and exit
class: 1 domain, 2 usage, 4 conflict, 5 workspace, 6 internal. Success exits 0.
Message text is not an API.

## Validate recovery guidance

RecoveryRecipe v2 and v3 (`podway.recovery-recipe/v3` inside
`podway.workspace-maintenance-details/v2` for standalone directory `workspace.init`
resumes) have exactly `action`, `command`, `argv`, `reason` and
`requires_explicit_authorization`. Validate command/argv against the exact
schema; preserve the owning workspace and fill only declared placeholders from
supported facts. Recipes omit host paths: whenever invoking a recipe against a
standalone directory workspace from another working directory, prepend the exact
absolute `--workspace <absolute-root>` (and `--if-workspace-uuid <uuid>` where
applicable). Running a path-free directory `init` recipe without `--workspace`
fails closed with `REQUEST_INVALID` before filesystem access. Reject extra
fields, unsupported commands and weakened fences.

Apply the shared [command execution](../SKILL.md#command-execution) rules to a
validated recipe, preserving its concrete key and every fence.

- Read-only recipes use `session.observe`, `outcome.lookup`, `workspace.doctor`
  or `version`, with `requires_explicit_authorization=false`.
- Initialization resumes use `workspace.init`; destructive recipes use
  `workspace.reset_all` or `workspace.remove`. Both kinds require
  `requires_explicit_authorization=true` and applicable user intent.

A recipe never grants permission. Retain an established exact operation grant;
do not expand its deletion boundary or switch targets.

## Stale request

Preserve the rejected request/key, re-observe and compare workspace, session,
scoped attempt, selected group, goal and item identities/revisions. If current
state already achieved the intended effect, do not repeat it. Otherwise derive a new request from current
state with all applicable fences. A changed canonical request needs a new key;
an identical recovery replay keeps its original key and fences.

`EVIDENCE_REFERENCE_STALE`, `GOAL_REVISION_STALE`, `SESSION_REVISION_CONFLICT`,
`ITEM_REVISION_CONFLICT`, `GROUP_SELECTION_STALE` and `ATTEMPT_NOT_CURRENT`
are retryable exit-4 conflicts. `DIGEST_CONFIRMATION_REQUIRED` is a non-retryable exit-2 error. Do
not remove a precondition to bypass any conflict. After any conflict or
contention (`WORKSPACE_BUSY`), reconcile the original request/writer as
applicable and obtain a **fresh `observe`** before deriving any new mutation;
never derive a retry from a historical or pre-conflict observation.

## Unknown mutation outcome

`MUTATION_OUTCOME_UNKNOWN` means COMMIT I/O prevented a definite commit verdict.
Termination or lost stdout may also leave a caller without a response; it does
not establish continued execution.

1. Retain the original key, canonical request with resolved fences (and exact
   stdin bytes/entry order plus `--with-observation` mode when applicable),
   exact worktree and known UUID. Arguments that previously autofilled fences may
   reconstruct a different request on a later invocation.
2. Run `podway --contract-generation 2 --workspace <absolute-root> --json outcome
   lookup --idempotency-key <original-key>` and require
   `podway.outcome-lookup-result/v1`.
3. If `found`, compare the retained successful outcome with the request and intended
   effect. It proves historical success, not current readiness. Exact replay returns
   the complete original envelope, request ID and any historical `result.observation`
   recorded at commit time without allocating another `workspace_sequence`.
   **Never** consume a replayed or looked-up `result.observation` to derive a new
   mutation; always run a fresh `observe` after `outcome lookup` or replay before
   constructing the next mutation.
4. If not found, reconcile current state before considering replay. Workspace
   outcomes retain at most 100 entries or 30 days. Session outcomes survive archive
   and archive purge; session reset, reset-all and workspace removal end retention.
   A miss outside retention does not disprove an earlier effect.
5. Replay only the identical reconstructible request/key within existing authority.
   If that cannot be established, report the recovery gap before another mutation.
   Re-observe before deriving any new request. Preserve the original attempt,
   selection, revisions and group document/basis bytes on exact replay.
   When a command does not support `--with-observation`, returns a compatible
   unwrapped result, or leaves observation facts incomplete, fall back to a fresh
   `observe`.

Only validated successful effects retain outcomes atomically. Rejections retain
none. `IDEMPOTENCY_KEY_REUSED` (exit `2`) means another canonical request—including
a different `--with-observation` mode—owns the key. Inspect the stored outcome
and retain the original stdin order for recovery.

## Workspace and maintenance

- Use the validated read-only recipe first. Invalid Store/writer-contract diagnosis
  uses `podway --json version --identity`, which does not open the rejected Store.
  `doctor` and `workspace show` apply only when admission permits them.
- `WORKSPACE_BUSY` means an admission wait expired. `WORKSPACE_MAINTENANCE` means
  unavailable maintenance admission or an observed marker, possibly before timeout.
  Inspect `details.boundary`: `maintenance_lock`, `connection_gate`,
  `sqlite_read_admission`, `sqlite_write_lock`, `intent_marker`, `reset_marker`, `removal_marker`
  or `predecessor_migration`. Each boundary tries once even after the original
  budget expires; prompts do not renew it. Neither error authorizes deletion.
- Preserve unsupported state byte-for-byte. For a supported destructive discard,
  follow [reset-all](lifecycle.md#reinitialize-runtime-state): confirm the exact
  root and that no other Podway writer still uses it; retiring one needs its owner's
  separate authority. Obtain explicit intent for the unfenced request with a new
  key. UUID-fenced reset refuses writer, schema or binding mismatch, corrupt or
  unsupported older state. Restore access first for inaccessible state under
  separate access-repair authority. To preserve history after a binding mismatch,
  use the original worktree or its original location instead of discarding. I/O,
  permission and contention failures are not discard authority. A newer unsupported
  Store remains refused. Never edit databases, markers or filesystem identity.
- On a writer or schema mismatch, follow [Older writers](#older-writers).
  Use the separately authorized reset-all path only for an explicit discard of
  the identified older runtime. Use isolated worktrees for development with
  changed contract bytes.
- Initialization resumes keep the original key, `--workspace-kind` and
  `--repair` policy (prepending `--workspace <absolute-root>` for directory
  workspaces). Foreign writer/root markers and predecessor intents require
  supported read-only writer diagnosis. Resume only with the original writer and
  owning workspace.
- For `WORKSPACE_ID_CONFLICT`, distinguish kind conflicts from moved/copied
  binding mismatches:
  - If a `.git` entry appeared inside or above an existing standalone directory
    workspace (same-root or ancestor `.git` conflict), **never** run
    `reset --all` or `workspace remove`, and **never** delete `.git` without
    explicit user confirmation. Report the conflict and ask the user how to
    proceed: if `.git` is unintended, the user can remove it so the standalone
    directory workspace is outside Git again; if `.git` is intended, keep `.git`
    and obtain separate explicit direction before removing or migrating
    `.podway`.
  - If a non-Git directory has `podway.workspace/v4` (`workspace_kind:
    directory`) config — or is missing `.podway/config.yaml` — alongside a
    `git_worktree` Store, Engine refuses both `reset --all` and
    `workspace remove` with `WORKSPACE_ID_CONFLICT` while the mismatch remains.
    Restoring `.git` alone does **not** clear the conflict when
    `.podway/config.yaml` still declares `workspace_kind: directory` (a `.git`
    root with `directory` config hits same-root `WORKSPACE_ID_CONFLICT`).
    Report the conflict rather than attempting `reset --all` or
    `workspace remove`, and follow only an Engine-supported path under explicit
    user direction:
    - To preserve history as the original Git worktree, restore **both** `.git`
      metadata **and** a `git_worktree` (or `v1`–`v3`) `.podway/config.yaml`
      (if `.podway/config.yaml` is missing while a `git_worktree` Store exists,
      restoring `.git` suffices because `config.yaml` is optional for Git
      worktrees).
    - To discard `.podway/` via Podway without restoring `.git`, restore a
      `git_worktree` (or `v1`–`v3`) `.podway/config.yaml` first so interactive
      unfenced human-terminal `workspace remove` (with `--force` if a prepared
      or running session exists) is permitted.
    - Or remove `.podway/` manually outside Podway only with explicit user
      approval.
  - If a standalone directory workspace was moved or copied (`mv`/`cp`), move
    rebind is not supported in v1; move the directory back to its original path
    to preserve history, or confirm an unfenced `reset --all` / interactive
    human-terminal `workspace remove` under explicit discard authorization.
- For `WORKSPACE_CONFIG_INVALID` on a non-Git directory whose
  `.podway/config.yaml` declares `git_worktree` (or `v1`–`v3`), Engine refuses
  `reset --all` and UUID-fenced `workspace remove`. Report the config mismatch
  and do not run `reset --all`:
  - To preserve history, separate the original workspace kind:
    - Only when the workspace originally had a **`directory` Store** (a
      standalone directory workspace whose `config.yaml` was overwritten with
      `git_worktree` or `v1`–`v3`), restore a valid `podway.workspace/v4` config
      with `workspace_kind: directory` to preserve runtime state.
    - When the workspace originally had a **`git_worktree` Store** (a Git
      worktree whose `.git` metadata is missing), do **not** edit `config.yaml`
      to `workspace_kind: directory` (switching it turns the error into
      `WORKSPACE_ID_CONFLICT` and blocks even interactive `workspace remove`);
      keep `config.yaml` unchanged and restore `.git` (or use a valid Git
      worktree) to preserve history.
  - To discard `.podway/` under explicit user authorization, separate Store
    presence:
    - Interactive unfenced human-terminal `workspace remove` (with `--force` if
      a prepared or running session exists) works **only when a
      current-generation Store (or supported maintenance marker) is present**.
    - When **no Store or supported maintenance marker exists** (for example,
      copied source containing only `.podway/config.yaml`), interactive
      `workspace remove` refuses the non-empty `.podway/` directory with
      `WORKSPACE_PATH_UNSAFE`; remove `.podway/` manually outside Podway only
      with explicit user approval.
- Store-backed lock contention supplies observe after the owner finishes. Store-less
  final-removal/residual contention supplies version identity and an exact retry.
  A repopulated-parent error does not prove invalid state: preserve the new contents
  and inspect the writer before considering any newly authorized removal.
- Init/reset/removal retain descriptor-safe operation markers. Ordinary reads do
  not resume a marked workspace. Follow only the matching canonical operation,
  original key, applicable UUID/root/fences and exact recovery recipe. A new key or
  deletion of `maintenance-intent.json`, `reset-all.marker` or `removal.marker`
  bypasses supported recovery.

## Older writers

The v18 writer has no declared predecessor. It refuses legacy v1–v17 Stores
before SQLite recovery or SHM creation, and refuses same-filename prior-schema
maintenance markers (`reset-marker/v1`, `removal-marker/v2`, and
`maintenance-intent-marker/v1`) before acquiring a maintenance lease with
`WORKSPACE_MAINTENANCE` and `diagnose_writer`. Preserve them byte-for-byte. Continue
older work with the original writer and its exact release-tagged skill
and contract. Match `actual_contract_manifest_digest` when that mismatch detail
is available, and require the original binary's `version --json --identity`
manifest digest to agree. Inspect writer and schema diagnostics through their
closed detail schemas. On legacy refusal the candidate may have a generation
classification without the original manifest. Identify the writer from retained
provenance without opening the Store through a speculative binary.

| Classified Store generation | Writer for keeping history |
| --- | --- |
| 16 | Finish or abandon the session with the original Podway writer, `v0.2.18` through `v0.2.19`. |
| 15 | Finish or abandon the session with the original Podway writer, `v0.2.13` through `v0.2.17`. |
| 1–13 | Use the Podway `v0.2.12`-or-earlier release that created the Store. |
| Other or unknown | Use the Podway release that created the Store. |

For Store 16, a verified `v0.2.19` binary that supports Store 16 may name the
original writer release in `WORKSPACE_CONTRACT_MISMATCH` from
`--contract-generation 2 --json observe`. For Store 15, a verified
`v0.2.15`–`v0.2.17` binary that supports Store 15 may name the original writer
release in `WORKSPACE_CONTRACT_MISMATCH` from
`--contract-generation 2 --json observe`. Use retained provenance when the
writer release is unknown.

`reset --all` destroys current and retained history and requires explicit
authorization.

Current selectors 1 and 2 both use the successor model. They cannot enable
v2 authoring, old routes, old-Store migration or downgrade. Releases `v0.2.13`
and `v0.2.14` have no `--contract-generation` flag and use observation v5.
`v0.2.15`–`v0.2.17` can serve observation v6 with generation 2. These are
historical writer contracts. Matching source support does not authorize swapping
an installed CLI, updating installed skills or replacing managed Procedures.

### Released writer manifests

The table below maps a `WORKSPACE_CONTRACT_MISMATCH` error's
`actual_contract_manifest_digest` (the stored writer digest) to its release:

| Release | Contract-manifest digest |
| --- | --- |
| `v0.2.13` | `sha256:dc47bcc5449f7c2e60c920c5b820eb793405b5f2d2f573346ee326f90264d2aa` |
| `v0.2.14` | `sha256:c699977dd232891041f4063d66295b94004702875855baace876f8a7e0c6391d` |
| `v0.2.15` | `sha256:293cfcf7bcaebb55b55b9e7cabb5842df228dbd9afacea5d1ae78474c25ae01b` |
| `v0.2.16` | `sha256:57cb8463f0f24033f9bd0437ed1943e77b21b754a888e654bd847bec13f4b91d` |
| `v0.2.17` | `sha256:f5e56e344a79022766fb69af7991c60d57e7793495b2599c1c3d3ef296309100` |
| `v0.2.18` | `sha256:689a35e3bb5c4551d40d8c57dd723cca4a8b5657e15af08181b6f971551d2e4d` |
| `v0.2.19` | `sha256:5adf1b330eadafaf6f5e72f3741d0289c76a6d1753fb39a88ee0fd3ccae0c5ea` |
| `v0.2.20` | `sha256:313a71b0c85195731a364ec61b7ebc2477d6a6568a439cc8391633e979d22804` |

Identify any other digest with that binary's `podway version --json --identity`
`contract_manifest_digest`. The table maps releases only; it is not authority
to switch writers or reset state.

Repair, reset and removal always need applicable lifecycle intent. If diagnosis
cannot establish a safe operation, report the error, exact worktree, observations
and smallest supported recovery action while preserving existing state.
