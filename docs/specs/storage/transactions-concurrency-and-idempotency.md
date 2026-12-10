# Transactions, Concurrency, and Idempotency

## Concurrency model

Every command runs in its invoking process. `podway-engine` prepares and executes
commands; `podway-store` arbitrates process concurrency through native maintenance
leases and SQLite. There is no admission queue, durable job, scheduler, or FIFO
fairness guarantee. At most one SQLite writer commits in a worktree at a time.

Three identities have different meanings:

1. The committed workspace sequence orders successful mutation outcomes. It is
   allocated inside the success transaction, never at submission.
2. The session revision fences cursor and session changes.
3. The item revision fences a particular item on a particular attempt.

A read observes committed state. No acknowledged mutation remains pending.

## Preparation outside the state transaction

Procedure parsing, semantic validation and canonicalization, artifact hashing,
and graph-dependent preparation run without holding the write transaction.
Preparation is side-effect-free. Start commits the canonical Procedure snapshot
with the prepared session; the explicit `begin` operation later enters the graph.
A custom Procedure start requires its canonical digest confirmation.

The Engine revalidates the relevant session, attempt, goal and item identities,
Procedure digest, graph preparation and artifact metadata at the transaction
boundary. A changed workspace sequence alone is not a caller conflict. The Store
reuses an unchanged prepared graph or loads transaction-current state, then the
Engine evaluates the command's own fences and start policy against that state.
Unrelated item commits preserve valid item fences; a stale fence reports the
current revision. A plain start that loses a race reports the current session's
start decision instead of an internal error. Changed artifact or Procedure inputs
still fail closed, and native resolution failures retain their typed errors.
Preparation does not reserve a queue position or promise an eventual execution.
An exact successful start replay can recover its original pinned
source digest from the stored outcome; it does not require the original file to
remain available.

## Successful execution transaction

The ordinary mutation path is:

```text
classify Store without writes
prepare side-effect-free inputs
acquire shared maintenance lease and validate current paths/inodes
validate writer, schema and Git binding in a read-only snapshot
BEGIN IMMEDIATE within the invocation deadline
  validate writer, schema, binding and file identities again
  resolve the canonical request identity
  lookup idempotency key
  if success exists:
    reject a different digest, otherwise return the exact stored success
  validate command fences and prepared inputs
  read the injected clock once
  apply the pure domain transition
  persist only changed relational state
  allocate the committed workspace sequence
  persist canonical success, journal and retention pruning
  persist any supported moved-root rebind
COMMIT
print the validated success envelope
```

State, `mutation_outcomes`, sequence, journal, pruning and root rebind are one
atomic `BEGIN IMMEDIATE` transaction. Persisting a successor must be bounded to
changed rows, while preserving complete domain validation. New-session creation
and destructive maintenance have the separately guarded publication protocols
in [Recovery](recovery-retention-and-maintenance.md).

Post-commit checkpointing is best effort and does not change a committed result.
A passive checkpoint never waits. An oversized WAL gets a bounded truncation
attempt only after the passive result reports every frame copied; a pinned older
reader otherwise would make repeated truncation waits contend with writers.

An existing matching outcome is returned before the transition callback or
clock runs. It preserves the original `request_id`, timestamps, workspace
sequence, result and complete `podway.output/v4` envelope. Replaying a committed
request uses its original fences and key; replacing them changes the canonical
request. The caller's expected workspace UUID is still checked against the
actual Store before replay, so a wrong workspace cannot recover another Store's
success.

### Execution-group candidate persistence

The [generation 18 Store](sqlite-model.md#execution-group-candidate-store) loads
and writes retained execution rows inside a caller-owned SQLite transaction.
Session correlation refs are inserted immutably in the session-creation
transaction outside every record digest, survive session archival, and cascade
with their owning session on replacement deletion, session reset, archive purge,
runtime reset, and workspace removal. Under
[ADR-0046](../../architecture-decision-records/0046-record-session-correlation-refs.md)
(D11), explicit and ambient correlation refs are strictly outside canonical
`start` request identity and idempotency keys: exact replay of `session.start`
or `session.start_replace` with different refs returns the original committed
success envelope byte-identically without `IDEMPOTENCY_KEY_REUSED` and leaves
the first recorded session refs unchanged.
Definitions and goal-revision records accept exact duplicates. A conflict in an
existing immutable identity, retained closure, or revision fails the state write.
A committed session revision cannot be replaced by a shorter stale trace.
A later write preserves a closed attempt's final payload. Its validity may
change from valid to stale when the Core invalidates the attempt.
The Direct Engine issues scoped mutations against a bound workspace. Activation prepares the
canonical group document and checks compatible ports against the immutable
base before opening the writer. The Store revalidates its identity in
an IMMEDIATE transaction and resolves exact session-scoped replay before live
mutation fences. Cursor and selection changes require the current session
revision, applicable goal revision, exact scoped attempt and selected
activation. A base review keeps its Base scope and still fences the selected
group. Activation also checks the exact design item-set digest, latest
predecessor and caller-supplied retained work references.
Caller workspace mismatch and a missing requested session have their own
identity failures. Persisted binding and child-record failures retain their
storage classifications. Cursor failures distinguish the scoped attempt,
applicable goal revision, selected activation and session revision.
For a session already marked archived, the Store refuses a fresh
cursor, activation or item mutation after resolving original-key replay.
The private fixture archive helper checks the expected session revision and
freezes the existing session rows without a mutation outcome. Public archive
records its success through the ordinary outcome transaction.

A single item write fences the workspace, selected activation, exact scoped
session and attempt, and that item's revision. Independently prepared writes
to distinct items can both succeed across a session revision change. A second
write with the same old slot revision returns an item revision conflict.
Record-many additionally fences the session revision, checks duplicate IDs
before slot revisions, and validates every slot before publishing any change.
A changed batch advances the
session revision once and updates only the differing slots. One stale item
rejects the whole batch with an item revision conflict after the session fence
passes. Recording the same value or clearing an empty slot
preserves its retained data and acceptance. An entirely unchanged request still
commits one `changed=false` success and workspace sequence.

Replan verifies the current ordinary Decision, its declared option and the
current recorded values of the required selected evidence references. The
request carries reason, working-copy basis and feedback. Core derives guard
matches from recorded item values. The completed Decision retains the exact
source attempts, item revisions and value digests. The same operation closes
the selection with feedback, preserves a completed group's terminal record
or abandons a running group, and opens a fresh base anchor attempt.
Every accepted Decision also retains the source attempt selected for each
declared evidence reference, independent of which option guards applied.
Cold replay derives and compares those source identities in their original
declaration order.

The Engine prepares the successor in memory, then measures current counters
and guidance, the complete success envelope and its
worst-case original-outcome lookup wrapper. An oversized projection leaves
state and outcomes untouched. Replan's current counters cover the base after
selection closes. Accepted transitions write the closed and new
attempts, group state, sequence, success response and journal in one transaction.
The scoped runtime uses the Direct Store's exact replay, canonical success,
outcome retention and commit primitives. The test path binds its owning root
and workspace UUID independently of production maintenance and Git admission.

Current reads load the workspace sequence and state from one read transaction.
Evidence lookup and delegation package preparation use the current fenced
attempt and its declared source references. Acceptance recomputes the package
binding in the writer from the current scope, admitted definition, goal and
selected values. Actual item changes and initial goal definition clear the live
acceptance on that attempt. A new execution of the same definition requires
its own binding. A new request for an already accepted current action is
rejected. Exact replay returns the original acceptance success.

Candidate history queries select one exact current or archived session in a
read transaction. History continuations bind the session revision and a
session-local digest computed from the checksums verified during that same
admission. Reinstallation with different retained content makes old
continuations stale even when the session UUID, first attempt ID and revision
are reused. History reads leave current evidence and mutation state unchanged.
Historical graphs, trace attempts, scoped blockers and item reads use the same
admission and bind their narrower definition, attempt or value identity.
Prior-work history uses that snapshot to project the admitted activation
assertions and their exact source links. It grants no current gate eligibility
to the cited attempts or values.
The read transaction ends after acquiring stored state. An artifact page
then observes availability without changing SQLite or making that value
eligible for the current attempt.

Explicit candidate fixture deletion rechecks the workspace binding, exact
session, location and revision in the write transaction. Archive and
current-session removal require terminal state. The archived purge keeps
session outcomes. Current-session reset removes only outcomes for that
session and preserves the workspace ledger sequence and journal. Whole
fixture reset replaces the workspace binding and clears prior state and
ledger in the same transaction.

Workspace-bound original-key lookup returns the retained session-scoped
success independently of the live cursor. Exact replay returns the original
response, including its original observation and sequence where recorded.
After reconnect or cursor advance, a fresh operation uses the live observation
and its applicable fences. Reads and replays do not create attempts or advance
decision-entry counts.

The [candidate process qualification](../../implementation-tips/testing.md#execution-group-process-qualification)
uses the same transaction to observe actual writer contention, interrupt
tentative writes before COMMIT and interrupt delivery after confirmed COMMIT.
Fresh processes validate the retained cursor, attempts, selection and ledger
before retry or original-outcome recovery.

### Settings and replay qualification

Integration permission is outside canonical request, Procedure/session and
receipt identity. With a matching writer manifest, absent/poisoned HOME or a
valid project permission change does not block ordinary reads, fresh writes,
original-request replay, outcome recovery or completion of accepted work. An
undeclared previous manifest is refused before outcome lookup/replay admission;
a retained successful key cannot bypass writer compatibility.

Retain the original serialized request and fences. Qualification checks exact
persisted canonical success bytes and the complete response nested in outcome
lookup, plus unchanged logical state and sequence on replay. Compare the public
response's stable fields separately from per-invocation outer correlation/time
and stdout serialization. Do not substitute whole printed-envelope byte equality
or exit-zero checks for the owning stored-success contract.

## Rejections and no-ops

A malformed request, stale fence, domain rejection, failed prepared-input check,
or pre-COMMIT infrastructure failure rolls back. It records no successful
outcome, allocates no committed sequence and leaves no partial item, session,
receipt or journal change. No failed job or persistent rejected-request receipt
exists. A rejected request may be reconsidered later, but had no prior effect.

A semantic no-op succeeds with `changed=false`; item and session revisions remain
unchanged. It still commits one successful outcome and workspace sequence, so
replay returns the identical response without another effect.

## Cursor concurrency

Complete, skip, retry, block, unblock, decide, rework and cancel use the command's
session-revision and active-attempt fences. A caller cannot adapt a request meant
for one placement to another placement after contention. Goal-sensitive commands
also validate the expected goal revision. A cursor observed before the active
attempt began omits that attempt and carries an older session revision; it fails
the session-revision fence with retryable `SESSION_REVISION_CONFLICT`, like any
other stale cursor. A cursor observed before the first goal was defined carries a
null goal revision and an older session revision; it fails the same way. Omitting
the active attempt or the defined goal revision at the current session revision
remains a malformed request. Refresh observation and choose a new
request only after reconciling the original key when its outcome is uncertain.

## Item concurrency

Ordinary item commands validate active attempt and expected item revision.
Different item updates may succeed across intervening session-revision changes;
a stale update to the same item fails with `ITEM_REVISION_CONFLICT`.

```text
attempt A active; x=revision0; y=revision0
set x expecting0 -> x=revision1 and session revision advances
set y expecting0 -> y=revision1 and session revision advances
set x expecting0 -> ITEM_REVISION_CONFLICT, no effect
```

### Atomic multi-item concurrency

`item.record_many` fences the observed session revision and active attempt, and
its 1 to 128 unique operations each fence their item revision. The Engine
normalizes operations into item-ID order. All types, constraints, prepared
artifacts and revisions must validate against one current state. One invalid
operation leaves every target unchanged.

The changed rows, item-ID-ordered result, success outcome and journal commit
together. Typed in-process calls and JSON stdin both enforce the named aggregate
input bound of 1,048,576 bytes; avoiding IPC does not bypass that budget. A
post-state/pre-outcome failure rolls the transaction back. An exact retry returns
one stored success.

## Supervised delegation

Typed acceptance extraction occurs at the existing Protocol admission boundary.
CLI retains one immutable original JSON Value; Direct Engine uses that original
for canonical identity and exact replay before obtaining borrowed typed fields
after caller fences, lifecycle and native revalidation. Store independently
admits receipt shape, persisted fields and binding facts. Sharing Core Role,
round and after-accept predicates does not merge those trust boundaries or alter
which error wins.

Acceptance verifies declaration, current package binding, trusted expected
package digest, current item-state digest, supplied execution facts and ordinary
action gates before storing one immutable attempt receipt. Engine supplies the
package projection and trusted digest; it neither invokes an executor nor judges
external semantic truth. Completion verifies that receipt inside the same
transaction that advances the cursor and stores success.

A receipt is current only for its workspace, session, attempt, placement,
Procedure and declaration binding. Actual item changes, including optional items
or edits later reverted, stale the accepted item-state digest. Blocker-only and
session-revision-only changes do not. Missing or stale receipts leave the cursor
and outcome unchanged. See [Supervised Delegation](../interfaces/supervised-delegation.md).

## Artifact completion race

For attach, record, complete and decide, resolve and hash local artifacts before
writer admission. Capture each file's device/inode identity, size and nanosecond
modification/change times before streaming, and require the same stamp afterward.
A change while hashing returns `ARTIFACT_CHANGED`.

Inside the write transaction, read no artifact bytes. Reobserve each prepared
stamp through the same no-follow descriptor chain and validate the active attempt,
item revisions, recorded size/digest, required-artifact set and workspace/Git
identity against preparation. A mismatch returns `ARTIFACT_CHANGED` without
an effect. Caller fences retain their ordinary typed rejection ordering. Consume
captured preparation failures only after authoritative successful-outcome replay
and caller fences, so an exact replay does not depend on today's file.

Engine's pure required-artifact projection supplies item, revision, attempt and
recorded metadata to both native phases. Native file/stamp admission remains an
independent filesystem boundary. The test-only lower native read observer proves
all four routes perform real preparation reads before writer admission, while a
separate process can commit; it detects any read through that abstraction from
`BeforeBegin` through completion/replay. It does not intercept arbitrary OS reads
or other threads. Native writer tests separately reject required-set, revision
and attempt drift before stamp use, including rollback of fixture graph writes.

The filesystem may change afterward; Podway is not a security boundary against
same-user processes and retains metadata rather than artifact bytes. The separate
deep Doctor check retains its exclusive integrity-lease verification.

## Session reset, archive and replacement

Session reset and start replacement are ordinary single-transaction mutations,
with explicit lifecycle eligibility and required confirmation. They atomically
remove or archive the old current state and create the prepared successor when
requested. No queue barrier is needed. Workspace-scoped outcomes survive session
reset. Session-scoped outcomes are removed by reset of that session or worktree
reset; they survive archive and archive purge. Archive rows cannot be restored
or mutated. See [Retention](recovery-retention-and-maintenance.md#retention-policy).

## Read consistency

A normal read uses one deferred SQLite WAL transaction and returns a coherent
committed snapshot with its committed workspace sequence. It performs no row,
root-binding, migration, marker or WAL/SHM writes, and never drains queued work.
Normal reads do not resume interrupted maintenance. Maintenance exclusion can
require bounded lock waiting; cold hot-WAL/no-SHM reads use an exclusive native
lease and a heap WAL index to preserve write-free reads. There are no
`--after-job` or `--wait-for-idle` read modifiers.

## Exact-once effect, not exactly-once output

The guarantee is one logical effect per retained idempotency key and canonical
request. Printing stdout is outside the SQLite transaction; a process can die
after commit and before output. Automation must retain a caller-owned
`--idempotency-key`; a generated key is unavailable after such a crash.

`podway outcome lookup --idempotency-key <key>` is read-only. It returns the exact
stored success or `found=false`, never replays a request. Not-found proves no
retained committed effect in that observed snapshot within the retention
boundary. It does not prove that a pruned older outcome never existed or prevent
another caller from subsequently committing. Session reset and worktree reset
end the applicable retention boundary.

Under [ADR-0043](../../architecture-decision-records/0043-atomic-assessment-and-commit-bound-observations.md),
`goal.assess_criteria` (`podway goal assess-criteria --stdin`) executes as one
atomic SQLite write transaction on the active `goal_assessment` attempt: its
canonical request identity (`canonical_goal_assess_criteria_identity_v1`)
preserves submitted `assessments` array order, so retrying the same idempotency
key with the exact submitted order returns the exact original stored
`podway.criterion-assessment-many-result/v1` envelope without re-executing the
mutation, whereas reusing that key with a reordered `assessments` array or
different fence/actor/entry payload fails closed with `IDEMPOTENCY_KEY_REUSED`.
Any validation failure rolls back all criterion result and citation rows with
zero partial state or outcome row.

Core owns the combined four-citation validation result at the existing semantic
entry stage. Batch per-array resource checks still precede live fences, while
combined count, status, duplicate and reason validation follows them. Raw batch
entries remain prepared outside the transaction. Single assessment captures its
count result before status/duplicate/citation cloning outside the writer, then
consumes it only after retained replay and live fences. Shared diagnostic
ownership changes no rollback, outcome, canonical request or replay boundary.

The scoped runtime retains commit-bound observations and outcome lookup headroom.
Its current wrapper includes observation v8 and follows the
[scoped Direct contract](../interfaces/json-contract.md#scoped-direct-execution).
For the prior writer, `AGENT-001` registered the opt-in `--with-observation` request identity,
digest, and lookup-headroom contracts in `podway-protocol`
(`canonical_direct_slice_mutation_identity_with_observation_v1`,
`canonical_direct_start_identity_with_observation_v1`,
`canonical_procedure_v2_command_identity_with_observation_v1`, and
`validate_direct_outcome_lookup_headroom_v1`), and `AGENT-005` activates
runtime CLI, Engine, and Store execution for `--with-observation` across the 6
supported routes (non-dry-run plain `session.start`, `session.begin`,
`item.record_many`, `session.complete`, `session.decide`, and
`goal.assess_criteria`). Default
mutations (`return_observation == false`) preserve their existing canonical
request preimages and digests byte-for-byte. For opt-in
`--with-observation` mutations (`return_observation == true`) on the 6 supported
routes, the canonical identity JSON object includes top-level
`"return_observation": true`, so reusing the same idempotency key across
default and `--with-observation` modes fails closed with
`IDEMPOTENCY_KEY_REUSED` in both directions (on `session.start`, filesystem
Procedure source preparation runs before entering the writer and retains its
`Result`, while authoritative replay and mode-conflict resolution extract the
original digest from the stored outcome before consuming or propagating a
retained preparation error). During runtime execution, the post-mutation
`podway.observation-result/v6` projection and
`validate_direct_outcome_lookup_headroom_v1` check run inside the same write
transaction before archiving a disposed terminal predecessor, creating or
replacing the session graph, or storing the complete `OutputEnvelopeV4`; any headroom or
projection failure rolls back both the mutation and observation, and
`outcome.lookup` returns the exact stored envelope. Stored outcomes and exact
idempotent replays preserve the observation from that mutation's commit point
rather than recomputing live workspace state,
and only a successful, known first submission without hidden retries may
replace the next observe on the normal path. After retry, `outcome.lookup`,
lost output, contention requiring refresh, or uncertain submission history,
callers observe before choosing a new mutation; a returned observation
describes state as of commit and does not guarantee freshness against later
writers, so fences remain mandatory.

`MUTATION_OUTCOME_UNKNOWN` is limited to an I/O error returned by the public
mutation's COMMIT. Reconcile the exact key through outcome lookup before retry.
Pre-COMMIT failures have no effect; a checkpoint attempted after COMMIT cannot
turn an acknowledged success into failure or unknown outcome.

## Crash outcomes

| Boundary | Durable state and recovery |
|---|---|
| Before COMMIT, including preparation or changed-row writes | No success outcome; SQLite rolls back; retry with the same request can execute |
| After COMMIT, before stdout | State and complete success retained; lookup or exact retry returns original success |
| Public COMMIT returns an I/O error | Outcome may be unknown; read-only lookup reconciles the caller's exact key |
| Interrupted init/reset-all/removal | Durable maintenance identity refuses ordinary commands; only its supported matching recovery proceeds |

## Busy and lock behavior

`--timeout` supplies one absolute deadline for maintenance, process-local
connection exclusion and SQLite admission waits; the default is five seconds.
Preflight, preparation and human confirmation consume this same budget. Each
boundary makes one non-blocking attempt even with no remaining budget. Only
retries and sleeps check the deadline; callbacks, doctor, bootstrap and COMMIT
continue after successful acquisition. SQLite contention uses short bounded
waits with jitter. `WORKSPACE_BUSY` identifies `connection_gate`,
`sqlite_read_admission` or `sqlite_write_lock`; reads never report a writer lock.
Maintenance lease contention or a published marker returns
`WORKSPACE_MAINTENANCE`. Failed admission leaves no partial state or outcome. Contention is an
ordinary consequence of independent processes and does not establish a disk
fault or an internal daemon defect. There is no automatic replay after an
ambiguous COMMIT.

### Request-owned prepared value reuse

A prepared graph ordinarily belongs to one request and its Store/root/writer
identity. An opaque Engine invocation context may retain at most one immutable
Store-prepared graph from successful full Standard preflight for one later
eligible mutation in the same CLI invocation. Retention uses only the already
qualified generation, binding, admitted graph, committed sequence and Store-owned
root/manifest. It adds no SQL, decoding or validation stage and holds no live
guard. Missing retention metadata leaves successful facts unchanged. The context
is populated only after the preflight read's final witness succeeds; a new
preflight clears previous state, and an eligible mutation clears any unconsumed
hint on every exit. Dry-run and read-only calls neither consume nor produce hints.

The mutation consumes the hint only inside its existing qualified preparation
read. Store compares root, manifest digest, generation, workspace UUID, committed
sequence, session ID and revision, workspace revision, Procedure snapshot
identifier and digest. A complete match permits graph-body reuse with a new
preparation-stage stamp. Any optional comparison mismatch or read/decode failure
discards the hint once and runs ordinary cold preparation in the same snapshot.
Mandatory admission, file witnesses and cold-path failures retain their existing
errors and order; no authoritative failure is caught or retried by hint handling.
Stateless callers retain cold preparation. No lease spans mutation artifact work,
prompts or the competing-writer gap.

Matching stamps do not prove unchanged row bytes following out-of-protocol
database modification, which is an [explicit limitation](../operations/security-and-trust.md#explicit-limitations).
Matching-hint reuse may defer detection until a later cold read or integrity
check. File witnesses establish object identity, not unchanged row content.
Writer replay, identity refusal and reload remain unchanged and use the value
stamped at preparation, preserving the preparation-to-writer identity window.
Receipt readiness keeps its independent acquisition.

When another compatible writer advances the sequence, transaction admission
reloads the current cursor, revisions, attempt metadata, blockers, evidence and
goals. It may reuse immutable parsed Procedure data only for the same session,
snapshot identifier and digest. It may reuse a decoded item value only when its
item identity, type, revision and presence match the current row. Compatible
writers keep creation metadata immutable and advance the item revision on every
value or update-time change; those unchanged slot timestamps belong to the same
revision. Changed or new rows are decoded again; normal cold reads and integrity
checks decode persistent values. The cache does not become durable authority.

Item values are immutable and shared between typed state copies, so transitions
do not copy completed-attempt payload bytes. They reuse the parsed memory
declarations belonging to the immutable Procedure snapshot. A successful value
admission is reusable only for the exact immutable value and item declaration.
Cold reads decode slot values in their metadata query; a stale prepared graph reloads only values
whose authoritative slot stamps changed. Reset, archive and replacement use
the transaction's already selected current graph; they keep revision checks and
avoid a second full reload under the writer lock.
