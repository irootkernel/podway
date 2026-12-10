# CLI Specification

`podway` is the only supported user and automation executable. Each runtime invocation
resolves the owning workspace (a non-bare Git worktree by default, or an explicitly opted-in
exact-root standalone non-Git directory workspace under
[ADR-0047](../../architecture-decision-records/0047-standalone-directory-workspaces.md))
and executes through the typed `podway-engine`
Direct API in that process; static commands run locally without a Store. Mutations commit synchronously; reads observe one
committed snapshot without writing. There is no resident process, socket, service,
queue, runtime mode, or user-global Podway runtime state. The accepted
[integration-settings contract](../operations/integration-settings.md) permits
only an explicit read-only user-settings query; it does not make ordinary Direct
commands depend on HOME. Workspace v3/v4 parsing and an explicit Engine read seam
and `integration show dolgorae` are implemented. This config-only query
works before init in a Git worktree (even without `.podway/config.yaml`) and in
a standalone directory workspace when a valid `podway.workspace/v4` config
exists; it opens no Store or maintenance lease and reads no workspace or
session identity.

Human error rendering may include the exact Procedure path supplied to `start`
and a visible truncation summary after a bounded diagnostic window. JSON mode
emits the machine response only; clients never parse human guidance.

For `LEGACY_RUNTIME_STATE_UNSUPPORTED`, human stderr appends these hints after
the error and recovery reason:

1. The stored Store generation, when known.
2. The writer to use to keep history. For generation 16, finish or abandon the
   session with its original Podway writer from v0.2.18 through v0.2.19. For
   generation 15, finish or abandon the session with its original Podway writer
   from v0.2.13 through v0.2.17. For generations 1–13, use the
   v0.2.12-or-earlier release that created the Store. For other or unknown
   generations, use the release that created the Store.
3. For generations 15 and 16 only, `--contract-generation 2 --json observe` on a
   verified binary from the corresponding writer series (`v0.2.15–v0.2.17` for
   Store 15; `v0.2.19` for Store 16) may name the original writer
   release in `WORKSPACE_CONTRACT_MISMATCH`. Use retained provenance when the
   writer release is unknown.
4. A warning that `reset --all` destroys current and retained history and
   requires explicit authorization.

Both contract generations retain the same JSON error and recovery recipe.

## Integration permission query

`podway integration show dolgorae` reports effective permission and the winning
`project`, `user` or `default` source for either a Git worktree or an exact-root
standalone directory workspace (`podway.workspace/v4`). It accepts `--workspace`,
`--worktree`, `--timeout`, `--json`, `--quiet`, `--no-color` and
`--contract-generation 1|2`. It rejects idempotency keys, every
workspace/session/revision/attempt/item/goal fence and destructive flags as
`REQUEST_INVALID`; it takes no stdin document. Unknown names/options and
unsupported generations fail before configuration access. Git/workspace
discovery precedes project validation, which precedes HOME selection and user
validation; an invalid user document fails even with a project override. See
[settings](../operations/integration-settings.md) for bounded input semantics.

Permission does not establish connection readiness or execution. A cooperating
external adapter must adopt this query before new assignments. Disabling permission
preserves accepted work, result reconciliation, receipts and explicit completion.
For a same-manifest Store, these ordinary commands remain independent of absent
or poisoned HOME and either valid project toggle. A previous undeclared writer
still refuses normal reads, fresh writes and retained original-request replay;
the config-only query succeeds independently with valid inputs. It neither opens
that Store nor grants compatibility to another route.

## Command groups

- Local inspection: `help`, `version`, `completions`, and `preset list|show|explain`.
- Procedure authoring: `procedure validate|show|format|vet|graph|preview|lint|check|scaffold`.
- Integration permission: `integration show dolgorae` (Git/config only).
- Workspace: `init`, `doctor`, `workspace show|repair|remove`, and `reset --all`.
- Session reads: `status`, `next`, `observe`, `context show`, `evidence read`,
  `delegation package|receipt`, `archive list|show`, and `outcome lookup`.
- Scoped execution: `group activate|return|replan|list|show|prior-work` and
  `history dag|attempts|blockers|item|goal-revisions`.
- Session mutations: `start`, `begin`, `complete`, `skip`, `retry`, `block`,
  `unblock`, `cancel`, `disposition handed-off|not-required`, `reset`, `archive`,
  `archive purge`, `decide`, `rework`,
  `goal define|revise|assess-criterion|assess-criteria --stdin`,
  `delegation accept --stdin`, `check|uncheck|set|add|remove|attach|clear`, and
  `record --stdin`.

The [command catalog](../../../assets/specifications/command-catalog.yaml),
[route contract](../../../contracts/command-routes.json), and CLI clap grammar
own exact routes, result families, and options. `podway -h` and `podway --help`
are aliases for the overview from `podway help`; they do not enable subcommand
help flags. JSON help retains command identity `help`. Help topic words are
joined with single spaces in the JSON `topic` field, which is null when no
topic is supplied.

## Grammar and global options

Angle brackets denote required values; brackets denote optional syntax. Global
options may surround the command, but their identities and confirmation flags are
accepted only by applicable routes. Non-applicable or duplicate stdin identity
fields return `REQUEST_INVALID`. The workspace request options — `--workspace`,
`--worktree`, `--timeout`, `--idempotency-key`, `--if-workspace-uuid`, `--if-session-id`,
`--if-session-revision`, `--if-attempt`, `--if-item-revision`,
`--if-goal-revision`, `--if-cursor`, `--with-observation` and `--yes` — apply to workspace routes only: the local
families `help`, `version`, `completions`, `preset` and `procedure` run
in-process, open no workspace, and reject every one of them with exit-2
`REQUEST_INVALID` naming each supplied option. Passing both `--workspace` and
`--worktree` on any command fails closed with exit-2 `REQUEST_INVALID` before
touching the filesystem. Local commands also accept
`--contract-generation`: every command accepts that global option, its value is
validated after parsing and before local execution or reading stdin, and an
invalid value fails with exit-2 `REQUEST_INVALID` attributed to the parsed
route while retired syntax keeps `COMMAND_RETIRED` precedence.

| Global option | Meaning and applicability |
|---|---|
| `--json` | Emit one machine JSON response |
| `--workspace <PATH>` | Select an explicit workspace (Git worktree or standalone directory); mutually exclusive with `--worktree` |
| `--worktree <PATH>` | Compatibility alias for `--workspace` on existing routes; rejected on `init --workspace-kind directory` and mutually exclusive with `--workspace` |
| `--timeout <DURATION>` | Combined direct lock-wait budget described below |
| `--no-color`, `--quiet` | Human rendering controls; quiet never enables prompts |
| `--contract-generation <1\|2>` | Selects the closed contract generation for one invocation; accepted by every route, including the local families |
| `--idempotency-key <KEY>` | Caller-owned mutation key or `outcome lookup` key |
| `--if-workspace-uuid <UUID>` | Expected workspace generation on supported runtime routes |
| `--if-session-id <UUID>` | Expected selected session on applicable reads (current session by default, or the selected archived session on archived reads such as `archive show` and `context show --archived`) and current session on transitions; on plain `start` it pairs with `--if-session-revision` |
| `--if-session-revision <N>` | Session transition/record-many/archive-purge revision; not a single-item fence |
| `--if-attempt <UUID>` | Current action/decision/evidence identity; not start/begin/disposition/reset |
| `--if-item-revision <N>` | Single-item mutation revision; not another route's fence |
| `--if-goal-revision <N>` | Positive goal revision on decide, goal revise, or assess-criterion; rejected on stdin-fenced `goal assess-criteria --stdin` |
| `--if-cursor <JSON>` | Exact scoped cursor on supported argv mutations. Supply the workspace UUID and omit the individual session, attempt and goal fences represented by the cursor. |
| `--with-observation` | Return commit-bound `podway.mutation-observation-result/v2` with embedded `podway.observation-result/v8` on plain `start`, `begin`, `record --stdin`, `complete`, `decide`, and `goal assess-criteria --stdin`; rejected on `--dry-run`, `--on-existing`, and all other routes |
| `--yes` | Explicit destructive confirmation; rejected on ordinary non-destructive commands |

| Route grammar | Command-specific constraints |
|---|---|
| `help [<TOPIC>...]` | One or more topic words: overview, a guide, a dotted route identifier, executable command words, a command-group word, or a retired family; the overview prints the complete topic index and unknown topics return exit-2 `REQUEST_INVALID` naming `podway help`; `-h`/`--help` alias only the top-level overview |
| `version [--identity\|--read-schemas]` | `--identity` and `--read-schemas` each require `--json` and are mutually exclusive |
| `completions <bash\|zsh\|fish>` | Emits the selected shell script; dynamic candidates use bounded read-only queries |
| `preset list`, `preset show <NAME>`, `preset explain <NAME>` | Offline built-in catalog |
| `procedure validate\|lint\|check <FILE> [--warnings-as-errors]` | Authoring diagnostics and warning policy |
| `procedure show <FILE> [--canonical]` | Source or canonical data |
| `procedure format <FILE> [--check\|--write]` | Check and write conflict; omission renders only |
| `procedure vet\|preview <FILE>` | Read-only semantic budget checks or preview. Preview accepts files under the current directory and reports the path relative to that directory. |
| `procedure graph <FILE> --format <json\|mermaid\|puml\|dot>` | Required projection format |
| `procedure scaffold [--template minimal]` | `minimal` emits the canonical Procedure v3 base `custom-procedure-v3` with its own admitted digest. |
| `init [--workspace-kind <git_worktree\|directory>] [--repair]`, `doctor [--deep]`, `workspace show\|repair` | Local initialization, diagnosis, or explicit repair. `--workspace-kind` defaults to `git_worktree` and is rejected on all other routes (`REQUEST_INVALID`). `--workspace-kind directory` requires an explicit `--workspace <PATH>` pointing to an existing real non-symlink directory outside Git (never `/`), rejects `--worktree` and implicit `cwd` before filesystem access, writes `podway.workspace/v4` (`workspace_kind: directory`), and creates no `.podway/.gitignore`. `init --workspace-kind directory --workspace <PATH> --repair` reconstructs missing `.podway/procedures/` or a missing default `v4` config on a binding-matched `Current` Store without overwriting custom `v4` config. Git `init` writes `podway.workspace/v1` omitting `default_preset` (retained as ignored/reserved in existing files). `workspace show` reports additive `workspace_kind` and kind-specific identity fingerprints. Doctor uses the retained generic result object. |
| `workspace remove [--force] [--yes]` | Confirmed complete `.podway` removal and workspace fencing below |
| `start (--preset <NAME>\|--procedure <FILE>) --task <TITLE>` | A contained absolute Procedure path is normalized to a worktree-relative path before request identity is computed. Optional file-only digest, policy, reason/actor/summary, paired session fences, repeatable `--context-ref <REF>` correlation refs, and dry-run controls below. |
| `begin [--goal <TEXT> --criterion <ID=STATEMENT>...] [--actor <TEXT>]` | Goal and criteria require each other; actor requires goal |
| `status [--compact\|--verbose [--history-before <N>]]` | Compact conflicts with verbose/history; history requires verbose and a positive trace sequence |
| `next`, `observe` | `--verbose` is rejected; no read barrier or job wait |
| `context show [--session <UUID> [--archived]]` | Write-free session correlation ref read (`session.context`, `podway.session-context-result/v1`) in both contract generations; without `--session` reads current session (`SESSION_NOT_FOUND` if absent), `--session` without `--archived` requires the current session (`SESSION_ID_MISMATCH` otherwise), `--archived` requires `--session` (`REQUEST_INVALID` without it; `SESSION_ARCHIVE_NOT_FOUND` if missing or not archived); accepts optional `--if-workspace-uuid` and `--if-session-id` (which fences the selected session, checked before archived lookup as in `archive show`, returning `SESSION_ID_MISMATCH` on mismatch), rejects `--context-ref`, and never reads `AQUARIUM_CONTEXT` |
| `evidence read --source <NODE> --item <ITEM> [--page-token <TOKEN>]` | Current declared evidence only |
| `delegation package` | Current delegated action package |
| `delegation accept --stdin` | Closed complete acceptance document supplies its own identities |
| `delegation receipt --session <UUID> --attempt <UUID>` | Exact receipt and its applicability across current and retained executions |
| `group activate --stdin`, `group replan --stdin` | Closed, scoped requests supply every fence and the idempotency key |
| `group return` | Move from the selected group's terminal action to the declared base successor |
| `group list\|show\|prior-work`, `history dag\|attempts\|blockers\|item\|goal-revisions` | Exact session and optional `--archived`; without `--archived` the session must be current, and with it the session must be archived. An unknown session or one outside the selected location, including a session archived since it was observed, returns `SESSION_ID_MISMATCH` with null `actual_session_id` and no state change. Bounded pages use the continuation returned by the same query |
| `history dag\|attempts --definition-digest <DIGEST>` | Omit `--group-execution` for a base definition. A retained group definition requires its execution UUID from `group list`. |
| `complete`, `skip [--reason <TEXT>]`, `retry --reason <TEXT>` | Complete/skip act on actions; retry repeats the active action or decision |
| `block --reason <TEXT>`, `unblock (<BLOCKER>\|--all)`, `cancel --reason <TEXT>` | Exactly one unblock selector |
| `decide --option <ID> --reason <TEXT> [--actor <TEXT>]` | Goal fence also applies to goal-assessment decisions |
| `rework --to <NODE> --reason <TEXT> [--actor <TEXT>]` | Declared manual rework |
| `goal define --goal <TEXT> --criterion <ID=STATEMENT>... [--actor <TEXT>]` | One or more criteria |
| `goal revise --goal <TEXT> --criterion <ID=STATEMENT>... --rework-to <NODE> --reason <TEXT> --basis-description <TEXT> --basis-digest <SHA256> --feedback <TEXT> [--actor <TEXT>] [--reactivate]` | Current goal fence, working-copy basis and explicit reactivation when required |
| `goal assess-criterion <ID> --status <satisfied\|unsatisfied\|not_applicable> --reason <TEXT> [--evidence <NODE>...] [--item <ITEM>...] [--actor <TEXT>]` | Typed applicability/assessment rules |
| `goal assess-criteria --stdin` | Complete closed atomic batch of 1 to 16 criterion assessments; document supplies its own fences and idempotency key |
| `disposition handed-off --summary <TEXT> --reference <TEXT> [--actor <TEXT>]` | Current terminal revision |
| `disposition not-required --reason <TEXT> [--actor <TEXT>]` | Current terminal revision |
| `reset [--dry-run]` or `reset --yes --progress-summary <TEXT>` | Session eligibility or confirmed force path; dry-run rejects progress summary |
| `reset --all --yes [--force]` | Runtime replacement; rejects dry-run/progress summary; force is accepted only with all and is unnecessary |
| `archive`, `archive list` | Retain current disposed terminal session or list inactive summaries |
| `archive show --session-id <UUID> [--verbose [--history-before <N>]]` | Exact inactive read; history requires verbose |
| `archive purge --session-id <UUID> --if-session-revision <N> --yes` | Confirmed inactive deletion |
| `check\|uncheck\|clear <ITEM>` | Typed single-item operation |
| `set <ITEM> (<VALUE>\|--stdin)` | Exactly one text input form |
| `add <ITEM> <VALUE>`, `remove <ITEM> <VALUE> [--ignore-missing]` | List mutations |
| `attach <ITEM> <PATH> [--media-type <TYPE>]` | Local artifact preparation |
| `attach <ITEM> --reference <REF> --digest <SHA256> --size <BYTES> --media-type <TYPE>` | Complete caller-supplied reference metadata; excludes local path |
| `record --stdin` | Complete closed atomic multi-item document; no check-result single-item alias |
| `outcome lookup --idempotency-key <KEY>` | Read-only retained successful outcome |

The canonical command name in JSON uses dotted routes (for example
`session.observe`, `goal.assess_criterion`, `goal.assess_criteria`, `item.record_many`) even when CLI words
use spaces or hyphens. State-aware `start` resolves to `session.start_replace`.
The hidden `__complete [KIND]` route supports completion scripts; it is a bounded
best-effort query and emits no candidates on failure.

Help-topic completion is offline. The generated bash, zsh and fish scripts
derive contextual command words, groups, dotted routes, overview, guides and
flag-selected topics from the same command tree and topic definitions as help
resolution. Global option values are not topic words. Retired families remain
available as help topics without becoming executable-command suggestions, and
hidden commands remain excluded. Use `help --` before topic words containing
flags, for example `podway help -- reset --all`.

Route help appends applicable global options to its usage lines. Local routes
show rendering controls and contract generation without worktree request options.
Workspace mutations explain that automation supplies a caller-owned idempotency
key; interactive key generation remains available. `start` and `reset` dry runs
are read-only and reject keys. Atomic `record --stdin` (`item.record_many`),
`goal assess-criteria --stdin` (`goal.assess_criteria`), and
`delegation accept --stdin` (`delegation.accept`) share one stdin-fenced
mutation classification: their stdin JSON documents own the idempotency key and
fences, automatic CLI preflight never runs, and passing `--idempotency-key` or
any `--if-*` flag on argv fails with `REQUEST_INVALID`. By contrast, `set <ITEM>
--stdin` (`item.set`) reads only raw item text from stdin and uses normal argv
fences and CLI preflight, while read-only `outcome lookup` requires the original
key on the CLI.

`observe` combines the current cursor, progression guidance and active item
facts. Generation 2 adds mutation templates. Standard `status` and `next`
return the same v7 observation for either selector. Compact status reports
bounded identity and revision metadata. Verbose status adds bounded trace
history to the v7 observation.

For a check result, prefer an observed `stdin_template`, preserving its fences;
fill `input_basis: {descriptor, digest}`, `executor: {name, version}`, operation
identity/digest, outcome, summary and output digest from performed work. The caller
hashes retained exact check-output bytes; Podway neither executes nor attests the
operation. See the [previous-writer walkthrough](../../examples/v2-workflow.md#keep-counters-distinct)
for distinct counter producers and the complete nested input.

## Worktree selection and deadlines

`--workspace <path>` (or compatibility alias `--worktree <path>`) selects an
explicit Git worktree or exact-root standalone directory workspace; supplying
both fails closed with exit-2 `REQUEST_INVALID` before filesystem access.
Omission discovers a Git worktree from the current directory (or exact-root
initialized standalone directory when the current directory itself is that
root; Podway never walks upward to discover standalone directories). Before
calling `fs::canonicalize`, the CLI inspects the raw leaf path (stripping
trailing `/` and `/.` segments) with `symlink_metadata`: a symlink leaf target
fails closed with `WORKSPACE_PATH_UNSAFE` for `init --workspace-kind directory`
and standalone directory resolution while preserving OS ancestor symlinks (such
as macOS `/tmp -> /private/tmp` and `/var -> /private/var`) and existing Git
worktree symlink-alias behavior. Missing leaf paths under OS ancestor symlinks
canonicalize their deepest existing ancestor so typos report missing-path
guidance rather than symlink-target guidance. When operating on a standalone
directory workspace from another working directory, callers must pass the exact
absolute `--workspace <path>`, and add `--if-workspace-uuid <uuid>` on routes
that accept workspace-UUID fences (or preserve `context.workspace_uuid` in
scoped `--stdin` documents; `init`, `doctor`, `workspace show`,
`workspace repair`, and `integration show` do not accept
`--if-workspace-uuid`). Automation
should supply the explicit path and observed workspace UUID. Workspace binding
uses canonical paths (`common_dir_identity`/`worktree_admin_identity` for Git
worktrees, role-tagged `directory_root_identity` for standalone directories),
not replaceable filesystem object identity. A matching numeric revision does
not substitute for workspace, session, or attempt identity.

`--timeout <duration>` uses an unsigned integer followed by `ms`, `s`, or `m`,
with a maximum of 3,600,000 ms. The default is 5,000 ms; `0ms` is a valid
immediate deadline. One absolute invocation deadline bounds maintenance leases,
the process-local connection gate, and SQLite read admission or write-lock waits.
Each boundary makes one non-blocking attempt even if the budget is exhausted.
Only retries and sleeps are deadline-bound. Elapsed preflight, preparation and
human confirmation consume the remaining wait budget; no later step receives a
fresh budget. Acquired locks allow the operation to finish past the deadline.
This is not a hard timer for stdin, human confirmation, preparation, execution,
filesystem cleanup, or response rendering.
Lock expiry returns `WORKSPACE_MAINTENANCE` or `WORKSPACE_BUSY` with no partial
mutation or retained rejection. Busy details distinguish `connection_gate`,
`sqlite_read_admission`, and `sqlite_write_lock`; a read never reports a write lock.
Reads have no queue or completion barrier.

## Retired surface

The [retired-command table](../../../assets/specifications/retired-commands-v1.json)
is executable authority. `daemon *`, `terminate`, `runtime reset *`,
`job list|status|wait|cancel|lookup`, and `workspace mode *`, together with
`--mode`, `--dev`, `--socket`, `--detach`, `--wait-for-idle`, and `--after-job`,
return `COMMAND_RETIRED` before workspace resolution, stdin consumption, or Store
access. `job.lookup` names `outcome.lookup` as its replacement; other null
replacements mean no replacement exists. Ordinary unknown syntax remains a usage
failure. Literal values after `--` or in value positions are not retired syntax.
Retirement classification stops at ordinary unknown syntax; a retired flag
appearing later remains part of that usage failure.
The `job *` table entry supplies `help job` guidance; unknown job children remain
usage failures. Family help topics are `daemon`, `job`, `runtime`,
`runtime.reset`, and `workspace.mode`.

## Workspace lifecycle

`workspace remove [--force] [--if-workspace-uuid <uuid>] [--yes]` uses the shared
workspace resolver, removes the complete `.podway` tree, and preserves the Git
worktree or standalone directory files outside `.podway` (human output renders
`"The Git worktree was preserved"` for `git_worktree` and `"The directory
workspace files outside .podway were preserved"` for `directory`, reports
`"Podway workspace state is already absent from <root>; nothing was removed."`
when `already_absent` is `true` and `podway_directory_removed` is `false`, and
reports removal of the leftover `.podway` directory when `already_absent` and
`podway_directory_removed` are both `true`). On an
explicit `--workspace`/`--worktree` path outside Git where `.podway/` is
already absent, confirmed removal converges with `already_absent: true`,
`workspace_uuid: null`, and `podway_directory_removed: false` without writing;
implicit non-Git `cwd` fails closed with exit-5 `NOT_A_GIT_WORKTREE`. If an
ancestor `.git` appears after `.podway/` was deleted, a retried
`workspace remove` resolves to the ancestor Git root `G` (protected by UUID
fence when `G` has a valid Store), so callers must verify that the returned
`worktree_root` matches their intended target. Unfenced
human TTY use must confirm the exact resolved absolute root, including when
`--yes` is supplied; interactive removal pins the confirmed canonical root and
`workspace_kind` through execution and refuses with exit-5 `WORKSPACE_ID_CONFLICT`
before deletion (checked before lease acquisition and re-verified under the
exclusive lease) if the resolved root or kind changes after confirmation. A
UUID-fenced TTY request may use `--yes` instead of that prompt. JSON and non-TTY
use require `--yes`, the workspace UUID fence, and an idempotency key. JSON use
also requires `--force`. Human removal may omit `--force` when no prepared or
running session exists; a recovery recipe preserves the original force policy
rather than changing the canonical request.

Before an interactive removal prompt, Engine performs a bounded native-file
compatibility precheck. Known unsupported newer state refuses before prompting,
including when configuration is invalid. This observation opens no SQLite
connection, creates no SHM or maintenance marker, and acquires no lease. It does
not grant removal authority: after confirmation, normal admission and exclusive
maintenance checks run again under the original invocation deadline. Marker-backed
exact retries and command-specific invalid-current recovery retain their policies.

The displayed root escapes control characters for terminal safety. Confirmation
still compares the original resolved path exactly; an escaped display spelling is
not an alias. Non-UTF-8 paths and paths containing LF or ending in CR cannot
round-trip through the terminal line protocol and refuse interactive removal.
A separately authorized
`--yes --if-workspace-uuid <uuid>` request is available only with a trustworthy UUID
and supported-generation, writer and recovery admission. No lossy path,
normalization or alternate confirmation syntax grants authority.

If this execution rejects unforced removal because a prepared or running session
requires force, human output explains that separately authorized removal needs a
new `workspace remove --force` request and normal confirmation. The hint does not
retry, edit a published request or change machine error fields, codes or exits.

`reset --all --yes --idempotency-key <key>` replaces runtime state with a fresh
Store while preserving Procedure sources and configuration unrelated to retired
legacy mode; legacy-mode configuration/markers are intentionally retired.
`--force` is optional for reset-all. The writer refuses Store generations 1–17
and daemon-era markers without conversion or deletion. Explicit reset-all is
the supported destructive recovery. A Store newer than this binary supports is
refused even for reset and removal; use a Podway that supports it. A recipe alone
grants no reset authority.

Normal opens refuse unknown writer-contract digests. A declared direct
predecessor may migrate under exclusive maintenance; the v0.2.13 cutover declares
none. Development uses scratch worktrees whose writer identity matches the binary.
Reset and removal publish recovery markers. An exact retry retains the original
key, canonical request, and applicable workspace fence; reads never resume them.
A pending removal resumes through its exact marker-backed request. Complete
removal destroys its outcome Store; an already-absent result confirms convergence,
not replay of the original response. Inspect the selected worktree read-only
after lost removal output. Podway does not control historical installed services.

[Integrated maintenance qualification](../../implementation-tips/testing.md#maint-integrated-qualification)
uses real native terminal confirmation, compatibility and force-guidance owners,
plus matching-writer read/replay/continuation in isolated explicit worktrees.
It preserves the existing machine envelope and deletion authority.

## Procedure commands

Procedure authoring accepts Procedure v3 bases and Execution Group v1 definitions.
Session preparation accepts a base. Validation and authoring use the same
successor parser, semantic validator, canonicalizer, and bounded source reader.
`format --write` is the only authoring
operation that modifies a file; it validates and renders fully before an atomic
same-directory replacement. Other procedure commands are read-only. Unsupported
schemas report `PROCEDURE_SCHEMA_UNSUPPORTED` or `PROCEDURE_INVALID` as appropriate.

`SOURCE_PROJECTION_BUDGET_EXCEEDED` distinguishes two measured documents. Complete
canonical JSON admits at most 1,048,576 Unicode scalar values and 1,048,576 UTF-8
encoded bytes; either excess is rejected. Emitted canonical authoring text admits
at most 1,048,576 Unicode scalar values, without an additional authoring-text byte
limit from this check. Equality passes the respective measurement; independent
input and output envelope budgets still apply. An emission overflow retains the
existing diagnostic and leaves the original file unchanged under `format --write`.

Procedure inspection and authoring output preserves optional `required_when` and
option `guards` structurally. Validation rejects unknown operators, wrong literal
types, conditional chains, invalid controller order, unselected or optional guard
sources, and out-of-bound predicate arrays before start.

`lint` reports bounded advisories on a validated base or group. `check` combines
formatting and lint findings. With warnings alone, both return `valid: true`.
`--warnings-as-errors` changes the exit status to 1 and keeps warning severity
and the source digest. `preview` reports lint separately from admission and
retains the start recipe for an admissible base.

Built-in catalog commands expose `analysis-v3`, `bug-fix-v3`, `small-change-v3`,
and `sw-dev-v3`. The closed scoped preset result exposes the pinned base and
default group identities for `show` and `explain`.
`start` accepts one preset or one safe worktree-local Procedure
path, an optional expected Procedure digest for file sources, a nonempty task
title, and the documented existing-session policy and dry-run controls. Start creates a
prepared session and never accepts or creates initial goal state.
An invalid custom definition returns a typed source failure with diagnostics.

`begin` accepts optional initial goal inputs and actor attribution, fences the
prepared session, and atomically creates the first running attempt. Goal input is
allowed only when the validated Procedure enables goal tracking and retains the
existing goal and criterion bounds.

## Evidence reads

`evidence read --source <graph-node-id> --item <item-id> [--page-token <token>]` returns one bounded page of an item selected by a currently resolved, declared evidence reference of the current consumer attempt. It is a query: it creates no durable job, no session revision, and no state change, and it cannot browse arbitrary attempts or stale history.

Optional `--if-workspace-uuid`, `--if-session-id`, and `--if-attempt` fences are checked against the same coherent snapshot used for the read. `--if-attempt` identifies the consumer attempt; a changed consumer returns `ATTEMPT_NOT_CURRENT`, including on the first page without a continuation token.

A read without a token starts at the beginning of the value. A response carries the complete-value digest, the total logical size, the page, a `truncated` flag, and a nullable continuation token. Text offsets and sizes count Unicode scalar values, list offsets and sizes count entries, and scalar item types return one terminal page. Under [ADR-0048](../../architecture-decision-records/0048-scoped-evidence-read-continuation-tokens.md), the token has the form `sha256:<64 hex binding>:<16 hex offset>`; callers pass it back unchanged and treat it as opaque, and it is not an authentication or authorization credential. A token whose binding no longer matches current state, including one from another session or selection, fails with retryable exit-4 `HISTORY_PAGE_TOKEN_STALE`: re-observe and restart from the first page. A malformed token, or one whose offset is at or past the end of the value, fails with exit-2 `REQUEST_INVALID`.

## Delegation commands

`delegation package` reads the current delegated attempt's immutable work package
and digest. `delegation receipt --session <uuid> --attempt <uuid>` reads one exact
immutable receipt from the current or retained session; it does not accept
session precondition flags. Both commands are read-only.

`delegation accept --stdin` reads one closed acceptance document of at most
32 KiB and commits acceptance synchronously with its success outcome. The
document's `context` supplies the workspace UUID, scoped cursor and idempotency
key. Automatic CLI preflight never runs. Command-line `--idempotency-key` or
`--if-*` flags cannot override it and are rejected as `REQUEST_INVALID`. `session_revision` and `rounds_used` require unsigned
integer JSON literals; a zero-fraction float such as `1.0` is rejected even
though JSON Schema's `integer` type admits it. Record final action evidence and
settle the worker before acceptance. Acceptance does not complete the action:
the caller must run `complete` while the receipt remains current. Recover a lost
response with `outcome lookup` using the same idempotency key before exact replay.

## Mutation rules

Automation must retain an explicit idempotency key and the complete resolved
request, including original identity and revision fences. The CLI may fill omitted
fences from a fresh direct observation; automation should supply observed fences
to prevent that preflight from changing the intended target. Stdin-fenced JSON
mutations (`record --stdin`, `goal assess-criteria --stdin`, and
`delegation accept --stdin`) never run automatic CLI preflight or replace
document-owned fences, whereas `set <ITEM> --stdin` reads only item text from
stdin and retains ordinary argv fence validation and CLI preflight. Interactive human
mutations may generate a key and print it to stderr; automation mutations require
a caller-owned key. The same closed transition evaluator serves both paths.

An ordinary Store mutation records its validated success envelope atomically with
state. Filesystem reset/removal use their separate marker-backed protocol.
Rejected mutations roll back and record no outcome. Replay checks the workspace
UUID and writer contract before consulting the stored key, then returns the
original success for an identical canonical request. It does not refresh fences,
read changed Procedure/artifact sources, or apply another effect. Another request
using that key fails with `IDEMPOTENCY_KEY_REUSED`.

`outcome lookup --idempotency-key <key>` is read-only. It returns the complete
retained success or `found=false`; it never submits a mutation. A miss proves no
record only within the retention boundary. Session outcomes survive archival and
archive purge until that session is reset, runtime is reset, or the workspace is
removed. Workspace outcomes retain at most 100 entries or 30 days, with pruning on successful writes.
After lost stdout or uncertain COMMIT I/O, look up the original key before exact
replay of a retained Store mutation. `MUTATION_OUTCOME_UNKNOWN` is emitted only
for uncertain COMMIT I/O; an external process kill or lost stdout is a caller-side uncertainty, not a job state.

A `found=false` response does not prove that an external effect never happened
and does not authorize repeating external work. Retain the original key, semantic
values, options and resolved fences; changing a fence or using a fresh key creates
a new mutation. Workspace/writer identity classification still precedes replay.
Completed workspace removal destroys the Store and converges on absence instead
of replaying the original response.

`retry` remains on the active action or decision node. `block` and `unblock`
apply to either active node type. `rework --to <node>` requires a declared,
visited target in the current scope. Cursor changes follow declared effects.

Decision guidance retains authored options. `allowed_option_ids` lists
eligible ordinary choices and `replan_option_ids` lists separately
eligible explicit replans. Guarded decisions also expose
`option_guard_statuses` with the bounded state of each predicate and its
scoped source when available. An unavailable ordinary guard returns
`OPTION_GUARD_UNSATISFIED`. An undeclared option returns
`OPTION_NOT_ALLOWED`. A replan option sent through ordinary `decide` returns
`ROUTE_NOT_ALLOWED` with the `group replan --stdin` route and input schema.
Use a current observation to obtain its fences. Refusals commit no state.


Prepared sessions expose no cursor-bearing mutations. `disposition handed-off`
requires summary and reference, while `disposition not-required` requires a
reason. Each form accepts optional actor attribution and exact terminal-session
fences. These values are caller assertions; the CLI does not inspect Git or
validate external handoff semantics.

Begin and both disposition forms can fill omitted fences through fresh CLI
status preflight. Automation should retain the observed template's workspace UUID,
session ID and revision to preserve its intended target; these remain optional
CLI flags and neither operation accepts an attempt fence. The initial begin goal
and criteria are optional together, while `begin --actor` requires `--goal`.
`handed-off` describes an actual external result; its reference identifies that
result, not an instruction for Podway to execute. `not-required` states why no
handoff is owed. Podway does not execute or attest either assertion.

`--actor` is optional correlation metadata of 1..256 Unicode scalars, not
identity authentication. It is supported on begin (with goal), decide, rework,
goal define/revise/assess-criterion and both dispositions. On start it requires
`--on-existing preserve`; plain start and deletion reject it.

`goal assess-criterion --evidence` and `--item` are optional and repeatable, with
at most four citations combined and no duplicates within either kind. Evidence
must name a declared, resolved source still valid for the current decision
attempt, as exposed by `guidance.references[]`; an item citation must name a
recorded item of that decision attempt. Unrecorded items and undeclared, skipped
or stale sources are ineligible. `not_applicable` accepts no citations. Keep
the observed session, attempt and goal fences.
Citations are optional for satisfied and unsatisfied results; a citation-free result is a caller assertion that Podway records but does not substantiate, so cite resolved evidence for every non-retirement status.

Clearing an optional cited item leaves the recorded assessment without that
current citation. While the item is unset, the decision has no assessed outcome
and does not offer a decide or assessment template. A caller that forces
`decide` in this state receives exit 2 with `REQUEST_INVALID`, and the request
retains no outcome. Restore the cited item to make it available again, or use
`retry` to open a fresh decision attempt and record a new assessment.

`reset` without `--yes` deletes only a prepared session or a completed or
cancelled session with a disposition for its current revision. `reset --dry-run`
reports the same current eligibility without mutation. Force reset uses `--yes`
and requires `--progress-summary` for a running or undisposed terminal session.
`start` first observes the current lifecycle. Human TTY mode offers continue or
delete for prepared state; continue, preserve as superseded, or delete for
running state; and continue, handed-off, or not-required for an undisposed
terminal state. Enter or EOF continues without creating a session. JSON, quiet,
non-TTY, and policy invocations never prompt. Automation uses
`--on-existing preserve|delete`; preserve requires `--supersede-reason` and may
include `--actor`, while deleting a running session requires
`--progress-summary` and `--yes`. Missing policy returns
`SESSION_START_DECISION_REQUIRED` with no mutation.
Plain `start` also accepts the paired optional `--if-session-id` and
`--if-session-revision` session fences: supply both or neither, and `--if-attempt`
stays rejected. The Engine verifies the pair inside the start transaction after
the idempotency lookup, so an exact retry replays its original success even after
the original session was archived or replaced, and a fresh mismatch returns
`SESSION_ID_MISMATCH` or `SESSION_REVISION_CONFLICT` with no effect. A fenced
start never prompts and never enters the start interview; omitted fences are not
auto-filled for plain start.
An interactive continue result performs a fresh committed-snapshot read and renders
current guidance after stating that no session was created. Prepared and running
sessions use `session.next`; completed and cancelled sessions use the terminal-safe
`session.observe` route.

Observation replacement templates named `session.start_replace` offer preset
(`--preset`) and file (`--procedure` with a supplied `--expect-procedure-digest`)
variants of the same action. Preserve their declared command, policy, required
authorization and supplied fences; do not treat them as two distinct actions.
The optional digest flag in CLI grammar stays optional. Disposed-terminal
auto-archive templates named `session.start` retain that separate command.

Plain `start` archives a completed or cancelled current session whose disposition
is current, then creates the new prepared session. That automatic path rejects
`--on-existing`, supersede, actor, and progress-summary fields instead of silently
discarding them. Preserving a running session
atomically cancels it, records `superseded` with the new session ID, archives it,
and creates the prepared successor. Recording a disposition during terminal
start resolution, archiving, and successor creation are also atomic. `archive` explicitly
retains an eligible terminal session as inactive. `archive list` returns the exact
total, a newest-first window of at most 256 summaries, truncation, and the oldest
summary when called without paging flags. `archive list --limit <N>` or
`archive list --page-token <TOKEN>` selects a bounded page in both contract
generations. The limit accepts 1 through 64 and defaults to 32 when only a
token is supplied. Use the returned token to continue within the first page's
archive sequence ceiling. Paged human output includes a continuation hint when
another page exists. `archive show --session-id <uuid>` returns one immutable status
projection plus its terminal disposition and accepts the normal verbose history controls. `archive purge`
requires the inactive session ID, `--if-session-revision`, and `--yes` and deletes
only that retained session. Purge is a fenced synchronous control-plane deletion with a
workspace-scoped success outcome. If its response is lost, look up the original key before exact
replay. `archive list` can additionally confirm absence, but absence alone does
not identify which caller completed deletion.
No archive command restores or mutates inactive state.

Plain `start --dry-run` without an existing-session policy or session fences
remains a local Procedure preview. A Procedure-file preview reads beneath the
selected path, so a selector that names a regular file or a missing path refuses
as workspace resolution does on other routes: exit-5 `WORKSPACE_PATH_UNSAFE`
with not-a-directory guidance, or exit-5 `WORKSPACE_STATE_UNREADABLE` with
missing-path recovery. A policy or fenced dry run reads the selected
Store and returns the observed session identity, revision, lifecycle, and
proposed action without mutation; a fenced dry run verifies the fences read-only
and reports the same refusals.

`start` is the only route that accepts repeatable `--context-ref <REF>` (under
[ADR-0046](../../architecture-decision-records/0046-record-session-correlation-refs.md));
every other route rejects `--context-ref` with exit-2 `REQUEST_INVALID`.
Explicit `--context-ref` values are validated fail-closed before workspace
access or reading `AQUARIUM_CONTEXT`, including on plain, fenced, and policy
`start --dry-run` (at most 16 explicit flags counted before deduplication, each
matching `aq:<tool>:<kind>:<native-id>` within 256 bytes, never echoing raw
values on failure). `start --dry-run` never reads `AQUARIUM_CONTEXT` and records
nothing. Non-dry-run `start` reads `AQUARIUM_CONTEXT` once after explicit-ref
validation succeeds and before workspace dispatch, merges valid ambient refs
fail-open after explicit refs with first-occurrence deduplication up to 16
entries, and atomically records the merged refs on the newly created session
only across plain `session.start`, disposed-terminal auto-archive, explicit
`--on-existing preserve|delete`, and interactive replacement resolutions
(including interactive dispose-and-archive of an undisposed terminal session),
leaving any archived predecessor's refs intact. Refs never enter canonical
request identity, idempotency, digests, the operational journal, templates,
recovery recipes, guidance text, or delegation packages; exact replay with
different explicit or ambient refs returns the original committed response
byte-identically and leaves the first recorded refs unchanged.

`record --stdin` is the only multi-item mutation grammar. It reads at most 1 MiB
of closed `podway.scoped-item-record-many-input/v1` JSON. The document supplies
`context` with `workspace_uuid`, `idempotency_key` and the exact scoped
`cursor`. That cursor binds the session revision, full active attempt, goal
revision and selected execution. Each of the 1..128 unique item operations
supplies its expected item revision. The Engine canonicalizes operations by item ID and
records or clears the complete set atomically without advancing the cursor.
Under the shared stdin-fenced classification, automatic CLI preflight never
replaces document fences and passing `--idempotency-key` or any `--if-*` flag on
argv fails with `REQUEST_INVALID`.
The same 1,048,576-byte aggregate ceiling covers the canonical complete input,
including fences and key, for typed Direct API callers as for stdin callers;
per-item limits do not replace it. Oversize input returns `REQUEST_TOO_LARGE`
before canonicalization, preparation, or mutation.

A `check_result` record uses this same stdin grammar and has no single-item CLI
alias. Observation may provide one copyable closed stdin template for the first
unsatisfied check-result item, but the caller must replace its result and
idempotency placeholders after performing the external check. Podway does not
invoke the operation named by the declaration. Human output calls the value a
recorded or structurally bound external check result and never describes it as
verified, trusted, attested, or secure evidence.

[ADR-0043](../../architecture-decision-records/0043-atomic-assessment-and-commit-bound-observations.md)
introduced the batch and observation boundary. Current scoped inputs and the v2
wrapper follow the [scoped Direct contract](json-contract.md#scoped-direct-execution).
For the prior writer, the ADR defines `goal assess-criteria --stdin` (`goal.assess_criteria`, activated in
`AGENT-003`) and `--with-observation` (activated in `AGENT-005`).
`decode_criterion_assessment_many_input_v1`
enforces the 1,048,576-byte direct input ceiling, 64-level JSON nesting depth,
canonical JSON integers, closed fields, non-null defaults (`evidence: []`,
`items: []`), `1..=16` entries, per-entry resource bounds (`reason <= 2000`
scalars, `evidence <= 4`, `items <= 4`), and whole-request duplicate
`criterion_id` rejection before workspace or Store access while preserving raw
entry order and semantic fields (`status`, `reason`, homogeneous `mode`,
combined citation limits, and citable source resolution) for post-fence
evaluation in `AGENT-003`. Opt-in `--with-observation` applies only to
non-dry-run plain `session.start` (including disposed-terminal auto-archive
start), `session.begin`, `item.record_many` (`record --stdin`),
`session.complete` (`complete`), `session.decide` (`decide`), and
`goal.assess_criteria` (`goal assess-criteria --stdin`), returning
`podway.mutation-observation-result/v1` with an embedded
`podway.observation-result/v6` in both contract generations (`AGENT-005`).

## Output and exits

Successful versioned JSON output uses `podway.output/v4`; failures use `podway.error/v2`.
`version --json` retains its compact `name` and `v`-prefixed `version` summary;
`version --json --identity` uses output v4 and `podway.version-result/v2` with
`podway.contract-manifest/v2`, no IPC identity, and the same version prefix.
`version --json --read-schemas` returns the
[cockpit read profile](json-contract.md#cockpit-read-results). `--read-schemas`
requires `--json` and conflicts with `--identity`. Both probes run from a neutral
directory outside a Git worktree and reject worktree, request, fence, observation
and `--yes` options before opening Git or the Store.
Machine clients consume schema IDs, command names, stable fields, and error codes,
never text. Text mode is advisory rendering of the same result. Exit status follows
the canonical [exit-code table](errors-and-exit-codes.md#exit-codes).

Human `podway status` and `podway next` summarize lifecycle, active attempt,
readiness, missing required items, open blocker count, available operations
and goal outcome with its revision when those fields are present. Use
`--json` for the complete result of either command. Use
`podway status --verbose` for the full human dump with retained attempts.

Except for the failure-rendering escape boundary below, versioned JSON emits
exactly one bounded newline-terminated object on stdout.
Outside recognized value positions, usage failures honor a standalone `--json`
anywhere before the `--` delimiter, including after unknown syntax. Local internal
failures and local results that exceed the output budget return a validated error
envelope with a diagnostic UUID. If the clock cannot supply a valid timestamp or
the rebuilt error envelope cannot be validated, rendering falls back to a stderr
diagnostic and exit 6 without aborting.
For a typed missing-required-argument parse failure, the message names the first
missing option or positional in grammar declaration order, using only a label
regenerated from the trusted grammar. An unknown argument names the resolved
command route and its help command. A typed invalid value or value validation
failure names the corresponding trusted grammar label. Unrecognized or
unavailable typed context and other syntax errors retain
`invalid command syntax`. Raw parser output and argument values never enter
this diagnostic. Route attribution, retirement
precedence, JSON selection and `REQUEST_INVALID` code, details, exit and
retryability remain unchanged.
Diagnostics go to the structured envelope in JSON mode and stderr only where the
command contract explicitly has no JSON response, except for the single bounded
fixed Podway-owned ambient `AQUARIUM_CONTEXT` diagnostic line on non-dry-run
`start` under
[ADR-0046](../../architecture-decision-records/0046-record-session-correlation-refs.md),
which writes to stderr in both human and JSON modes (including under `--quiet`,
never in `warnings[]` and never echoing ref values, ambient bytes, or raw parser
text) so exact replay stdout stays byte-identical in both retry directions. The
write is best-effort: a failed `stderr` write changes neither the result, the
exit status, nor the recorded refs.
