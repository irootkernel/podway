# System Architecture

## Context

Podway runs one command in the invoking process. The single `podway` binary
composes the CLI, Direct Engine and workspace-local Store. It exits after
returning one result; it has no resident process, socket, service or account
state. [ADR-0038](../architecture-decision-records/0038-remove-the-daemon.md)
owns the daemon-free direct model and supersedes the daemon writer model;
[ADR-0047](../architecture-decision-records/0047-standalone-directory-workspaces.md)
extends the owning workspace boundary from non-bare Git worktrees alone
(`git_worktree`, default) to also allow explicitly opted-in exact-root
standalone non-Git directory workspaces (`directory`).

```text
Human, script, or AI agent
          |
          v
       podway CLI
          |
          v
       Direct Engine
        /    |     \
  Config   Core   Native Git and workspace filesystem boundaries
          |
          v
     Direct SQLite Store
          |
          v
  owning workspace/.podway/runtime/
  (non-bare Git worktree by default, or opted-in directory workspace)
```

Independent invocations share only their target workspace's filesystem locks and
SQLite state. SQLite serializes mutations within a workspace. There is no durable
admission, FIFO scheduler, detached job or global workspace catalog.

## Component responsibilities

### `podway` CLI

The CLI MUST parse command grammar, select the target workspace (`--workspace`
or compatibility alias `--worktree`), decode bounded
inputs, construct typed Direct Engine requests and render validated public JSON
or human text. It supplies the command deadline, caller-owned idempotency key and
required workspace, session, attempt and item fences. Automatic fence reads remain
separate observations; transaction-time validation decides whether they are current.

The CLI MUST NOT access Store internals, mutate Git or execute Procedure work.
Static help, version, completion, preset and Procedure authoring commands may run
without workspace state. Stateful commands resolve either a valid non-bare Git
worktree or an explicitly opted-in exact-root standalone directory workspace
([ADR-0047](../architecture-decision-records/0047-standalone-directory-workspaces.md)).
The [CLI specification](../specs/interfaces/cli-specification.md) owns the exact
command list, input rules and retired-command guidance.

Implementation responsibilities live in private `command` modules: `grammar`
owns Clap and classification, `authoring` owns local Procedure/preset handlers,
`procedure_files` owns descriptor-relative reads and atomic replacement, `start`
owns interviews and independent fresh-source previews, and `render` owns output.
The entry module retains dispatch, bounded stdin, flag/shape validation, shared
failures/results, worktree targeting and local clock generation. File descriptors,
leaf names and modes stay private to file handling; authoring borrows bytes.

`command/preflight.rs` is the sole fence-facts replacement boundary for READS.
It owns missing-fact gating, fill-only-missing behavior and prepared-state
rejection, and obtains its facts from the Engine-owned typed preflight-facts
operation: the CLI passes one fresh request identity with the original
selector, fences, observation and deadline, and receives typed owned facts or
the same rendered failure the status read produced. No public status envelope
is fetched, built or parsed on this path; the retained status parser serves
only the later interactive-start consumer. It mutably borrows the original Direct
`Invocation`, retaining its deadline and requested-command error attribution;
`Command::needs_preflight` stays in grammar because flag validation also uses
it. Shared error attribution remains with entry coordination.

`Invocation` owns an opaque, non-cloneable Engine `DirectInvocationContextV1`.
CLI passes it to context-aware Engine facades without seeing Store types or stamps.
Preflight and mutation still allocate independent request IDs and share only the original
absolute deadline and observation. The context holds at most one immutable graph
hint, with no connection, transaction, native lease or descriptor. A new preflight
clears it first; an eligible mutation clears any remainder on every return.
Read-only and dry-run requests preserve a pending hint without using it. Plain
start, stdin-owned commands and interactive post-decision status do not produce
one; the interactive observations and prompts retain their existing order.

CLI ordering remains bounded stdin decoding/application, flag/shape validation,
target/confirmation and fence parsing, invocation construction, optional fence
preflight, optional terminal-start reset preview and policy resolution, typed
command construction, key validation, execution and conditional interactive
fallback. Offline fresh-start preview returns before invocation construction.
Prepared-state preflight checks caller key requirements and any explicit session
revision before returning `SESSION_NOT_RUNNING`; it never manufactures an attempt
or goal fence. Optional retention cannot pre-empt those existing input/key errors.

Keep four observations distinct: fence preflight; dynamic completion's separate
best-effort 500 ms query; offline fresh-start preview versus stateful replacement
or reset preview; and the later interactive status read only after plain start
returns `SESSION_START_DECISION_REQUIRED`. Plain start still executes first,
retaining exact replay and the same key/deadline on an interview retry. Missing
workspace UUID alone never triggers fence lookup; stdin-owned record,
criterion-assessment batch, and delegation identity remains independent. READS
replaces only the first observation.

### Pure domain engine

`podway-core` owns immutable domain values, invariants, item satisfaction,
conditions, graph movement and state transitions. It receives validated state,
commands, IDs and times as explicit values and returns domain changes or a
structured domain error. It has no SQLite, native Git, filesystem, process or
service dependency. Recorded conditions evaluate bounded current values; they
perform no external lookup or execution.

### Scoped model values

Core's `execution_groups` module owns immutable successor authoring values,
activation, provenance, assessment and scope records, and pure session lifecycle transitions.
It reuses typed item, guard, goal and delegation declaration contracts. Config's dedicated `execution_groups` API
owns closed-reference and port admission, graph invariants, exact interface
comparison, canonical definition identities and source/format/graph projections.
It shares bounded graph algorithms and common item, metadata and predicate helpers.
The [model contract](../specs/domain/execution-groups.md) defines the admitted
Procedure v3 and Execution Group v1 documents.

### Execution-group transactions

The CLI selects the scoped runtime for both presentation generations. The Direct
Engine executes activation, return, replan, scoped reads and mutations against
Store generation 18. The Store admits and reconstructs retained state and
commits each mutation with its exact success envelope in the existing outcome
ledger. [ADR-0044](../architecture-decision-records/0044-versioned-execution-groups.md)
owns this cutover. The [Store layout](../specs/storage/sqlite-model.md) and
[transaction behavior](../specs/storage/transactions-concurrency-and-idempotency.md#execution-group-candidate-persistence)
define the persistence boundary.

### Direct Engine

`podway-engine` composes configuration, core, protocol, Store, Git and presets.
It owns read projections, Procedure and artifact preparation, canonical request
identity, typed command execution, public failure rendering and filesystem
maintenance. `direct_api.rs` is the shared in-process boundary; the CLI does not
construct an IPC request as an intermediate representation.

Expensive preparation occurs outside the mutation transaction. Native worktree,
artifact, Procedure and prepared-state identities are revalidated before commit.
On the 6 opt-in `--with-observation` mutation routes, Engine projects the
post-mutation `podway.observation-result/v8` snapshot from the uncommitted
successor graph and verifies both complete `OutputEnvelopeV4` admission and
worst-case `outcome.lookup` headroom inside the same write transaction before
archiving a disposed predecessor or persisting state changes. A validated
success envelope is persisted with the domain effect. Engine
maintenance resumes exact persisted intent through the owning Store lease.

The Engine workspace resolver owns the complete explicit-UUID and selector-derived
identity fence set. Maintenance guards, invalid-current recovery and CLI
confirmation consume that same set. Store owns the typed classification of
invalid current state; Engine combines it with request authority and independent
generation admission.

[Integrated maintenance qualification](../implementation-tips/testing.md#maint-integrated-qualification)
binds these Engine/Store/CLI responsibilities to existing native owners and the
[complete historical feedback](../implementation-tips/testing.md#maint-source-feedback-and-revisit-conditions).
It introduces no new hosting, lock, migration or marker protocol.

### Procedure and configuration loader

`podway-config` parses bounded YAML/JSON, rejects invalid structure and semantics,
resolves safe local Procedure files and computes canonical immutable snapshots.
`podway-presets` embeds the canonical YAML under `assets/presets/`.
A running session uses its persisted snapshot. Loading a Procedure never loads
remote includes, executable plugins or configured commands.

### Integration settings boundary

[ADR-0041](../architecture-decision-records/0041-user-integration-settings.md) and
[ADR-0042](../architecture-decision-records/0042-separate-user-settings-namespace.md)
permit a narrow read-only user-settings exception. The
[settings specification](../specs/operations/integration-settings.md) owns the
behavior. Config parsing, pure resolution and the explicit Engine read seam are
implemented, including the explicit `integration.show` CLI/JSON query. Metadata
verification is implemented only in repository tooling, outside the product
process and its Direct dependencies. It runs three explicit public metadata
commands against pinned executables with a shared deadline and offline schemas.
Config owns bounded documents and pure optional-boolean resolution. Engine owns
the native Git/config-only read and typed failures, separate from Store-backed
workspace resolution. Protocol owns result/error validation; CLI owns grammar,
rendering, help and completion. Core and Store acquire no settings or home lookup.
Ordinary Direct commands never consult user settings or probe Dolgorae.
With a matching writer, permission changes preserve accepted receipts, original
outcome replay/recovery and explicit completion. An undeclared previous writer
continues to refuse normal Store routes before replay; only the Git/config-only
query bypasses that admission. Native qualification combines source separation,
blocked runtime paths and byte/native-witness preservation, without claiming a
kernel file-access trace.

### Store

`podway-store` owns current Store initialization, coherent read snapshots,
private transactions, worktree binding, writer-contract identity, relational
Procedure state, atomic success outcomes and bounded journal retention.
SQLite relational state is authoritative; there is no event-sourced rebuild.

Ordinary opens hold a native shared maintenance lease. A cold read without the
required WAL/SHM state instead holds exclusive exclusion and uses an immutable
main file or heap WAL snapshot so reading creates no sidecars. Doctor and
maintenance use exclusive exclusion. The Store has a bounded process-local
connection gate to keep a read-only connection from inheriting another connection's
writable SHM mapping; this creates no persistent or per-user state.

### Shared item names and delegation bounds

Core's `ItemTypeV1::wire_name` owns the seven public item discriminators consumed
by Config's delegation evidence and Engine's read projections. Core also owns
the shared work-package, receipt and public package/receipt result byte bounds.
Store re-exports its existing receipt-limit name; Protocol and Engine import the
same values. Layer-specific input, projection and observation budgets remain at
their existing boundaries. Schema and DDL literals remain canonical assets;
executable checks bind them to these unchanged Rust bounds.

Config retains the existing package admission reserves and actual-byte backstop.
Its source-bound proof exercises the largest admitted goal and criterion values
with six-byte JSON escaping, maximum identifier/role sizes, selected and full
source-item metadata, and maximum unsigned revision and size fields. Source
constructors check private bounds directly rather than expanding Core's API for
budgeting. These ownership changes preserve canonical package bytes and digests.

### Supervised delegation

An explicitly authored action placement may require delegation under
[ADR-0035](../architecture-decision-records/0035-host-neutral-supervised-delegation.md).
It retains the ordinary single cursor and active attempt. Config constructs an
immutable work package; Engine exposes bounded package and receipt reads and
accepts a structurally valid receipt through the direct transaction boundary.
The Store atomically persists the immutable receipt, accepted item-state digest
and successful mutation outcome. Completion rechecks ordinary gates and receipt
currency in its own state transaction.

Config's `ParsedProcedureV2::placement_is_delegated` owns parsed placement
classification for authoring budgets, delegated-ID facts and Engine projections.
Store instead consumes `GraphNodeSnapshotV2::has_delegation` from independently
admitted persisted state. It never searches serialized placement text or depends
on Config. A Direct decision option named `delegation` remains Direct and does
not acquire a receipt history window.

Protocol's `DelegationAcceptanceInputV1` owns exactly the original admitted CLI
JSON Value. Its typed fields borrow that value; CLI extracts document-owned
fences without another parse or competing canonical payload. Direct Engine keeps
the original Value for request identity and replay, then obtains a validated
borrowed `DelegationAcceptanceFieldsV1` only after its existing replay, fence,
lifecycle and native revalidation stages. Store independently validates the
closed receipt shape, persisted values and input-to-receipt bindings. It reuses
Core's Role constructor, named round bounds and after-accept disposition
predicate without merging source, protocol and persistence admission.

The external integration owns dispatch, feedback, executor identity, acceptance,
worker settlement and uncertain external effects. A host label or matching digest
grants no approval or permission. Direct Procedures require no adapter or receipt.
See the [interface contract](../specs/interfaces/supervised-delegation.md) and
[implementation guidance](../implementation-tips/supervised-delegation.md).

### Git worktree and standalone directory resolver

`podway-git` owns both read-only native Git discovery and standalone directory
workspace resolution under
[ADR-0047](../architecture-decision-records/0047-standalone-directory-workspaces.md)
without invoking `git` or depending on `podway-config` or `podway-store`. For
Git workspaces it discovers main and linked worktrees, rejects bare (including
symlinked bare markers) or corrupted/uncertain layouts, resolves lossless
canonical Git paths, and supplies native replacement-race evidence. For
standalone directory workspaces (admitted only on a clean `NonGitRepository`
outcome) it validates exact roots without upward walking, refuses `/` and
symlink target leaves, enumerates and safely reads intermediate `.podway`
candidates with `O_NOFOLLOW` bounds for ancestor-`.git` conflict classification,
computes role-tagged `directory-root` fingerprints, initializes `.podway/`
layouts without `.podway/.gitignore`, and re-checks enclosing `.git` before
writes. Engine validates the resolved evidence against the discriminated Store
binding (`workspace_kind`, Git or `directory_root_fingerprint`). The resolver
exposes no Git mutation API. The [filesystem model](git-worktree-and-filesystem.md)
owns move, copy, path and maintenance boundaries.

## Data ownership

| Data | Owner | Location |
|---|---|---|
| Workspace config and custom Procedures | User/project | `.podway/config.yaml`, `.podway/procedures/` |
| Current and archived sessions, snapshots and receipts | Workspace | `.podway/runtime/state.sqlite3` |
| Successful mutation outcomes and operational journal | Workspace | same database |
| Maintenance locks and recoverable operation markers | Workspace | `.podway/runtime/` |
| Artifact bytes and external executor effects | External owner | original path or external system |

The accepted user-settings location is `$HOME/.config/podway/config.yaml`,
separate from the worktree configuration and runtime namespace. Only the
explicit settings query reads it; workspace init and removal never own it.
Podway does not use `~/.podway` as a user-global root, including when HOME itself
is a Git worktree with ordinary project configuration there. Legacy installed
services require separate retirement by their original owner; the direct binary has no service
manager or account cleanup path.

## Trust boundaries

The CLI, binary, local worktree and caller assertions operate within the same OS
user's authority. Descriptor-safe paths, filesystem permissions, worktree binding,
writer identity and fences prevent accidental misrouting and unsupported writes.
They do not authenticate assertions or defend against malicious same-user code.
See [Security and Trust](../specs/operations/security-and-trust.md).

### Document admission reuse

Store outcome reads retain the original canonical response string and share one
operation-local parsed value through canonical, response-identity and success
checks. Core's pure `verify_canonical_json_value_v1` compares the value's canonical
encoding with the original bytes; the value alone cannot prove canonical input.
The wrapper keeps empty input, byte bound, syntax, depth and exact-byte comparison
in that order. Store depth starts at zero and allows 64: parseable depth overflow
wins over noncanonical whitespace, while parser recursion refusal remains invalid
canonical JSON. Bounded SQL row decoding, sequence, timestamp and scope/session
checks precede wrapper admission; response UUID, request and Store success checks
follow it. An oversized SQL response still fails String decoding as SQLite NULL,
before the later unreadable-state mappings.

The parsed value is private to that admission operation; the canonical wrapper
retains only its original string for exact replay. Fresh writes keep independent
success admission. Store's success identity/shape check is distinct from complete
Protocol output admission, and Engine postcommit decoding remains independent.
Replay returns those retained bytes without reserialization.

Protocol moves owned result and warning trees into `OutputEnvelopeV4` and borrows
existing values for result and nested-package validation. Serialized-size checks
reuse `serialized_json_len_v1` without retaining output buffers. Independent
checks keep their order: generic documents use discriminator, whole-document
depth at zero, size, selected schema and recovery correlation; registered results
use schema registration, map depth at one, selected schema and correlations;
delegation documents use selected schema, size and document correlations.
Envelope construction still runs complete output admission.

Config's `ParsedProcedureV2::delegated_placements` owns delegated action IDs in
authored graph order for graph and preview authoring. Admission collects them
after parsing and before semantic validation; preview retains them outside
success-only details through semantic, vet and projection failures. CLI preview
uses those facts without parsing the source again. Malformed source retains no
facts and keeps the plain preview fallback; diagnostics, details gating and
YAML/JSON equivalence remain unchanged.

The [canonicalization asset](../../assets/specifications/canonicalization-v1.json),
Core (`canonicalize_json_v1` and `verify_canonical_json_v1`), Protocol build
support and `tools/contract_manifest.py` all admit signed and unsigned 64-bit
integers in `[-9223372036854775808, 18446744073709551615]`, preserve JSON
booleans, and keep per-field schema integer bounds separate.

## Mutation path

```text
CLI parses bounded input, selects worktree and supplies fences/key/deadline
  -> Engine classifies Store, resolves identity and prepares outside transaction
  -> Store qualifies writer/schema/binding without a writable foreign open
  -> maintenance lease, process connection gate and SQLite BEGIN IMMEDIATE with one wait deadline
  -> same-key lookup returns original success or rejects a changed request
  -> required identities and prepared state are revalidated
  -> core computes transition; Engine constructs validated output/v4
  -> Store commits domain state, success outcome, sequence, journal and pruning
  -> CLI returns the committed response
```

Each acquisition is attempted once even after the wait budget is exhausted;
only retries and sleeps are deadline-bound. Preflight, preparation and human
confirmation consume the original budget. Successful acquisition allows the
operation to finish; reads distinguish connection-gate and SQLite read admission
from SQLite writer contention.

A rejection records no outcome. Only COMMIT I/O ambiguity maps to
`MUTATION_OUTCOME_UNKNOWN`; response loss is reconciled with `outcome lookup` and
an exact retry. Reset-all and removal are marker-governed maintenance protocols,
not ordinary single-transaction mutations.

### Typed mutation callback failures

Store's `mutate_resolving_identity_typed` is the single ordinary mutation
transaction implementation. `mutate_typed` supplies fixed identity; existing
Store-only methods delegate to that same runner. Identity and execution
callbacks return their caller's error type. `DirectMutationFailureV1` keeps
callback errors separate from Store qualification, transaction and persistence
failures; Engine maps either branch without placeholder Store errors or outer
error slots. Bootstrap keeps its distinct private-publication protocol.

The nine typed Engine callback sites are:

| Module | Callbacks |
| --- | --- |
| `direct_execution` | `execute_cursor_v1`, `begin_session_v1` |
| `direct_items` | `record_many_v1`, `execute_item_v1` |
| `direct_delegation` | `accept_delegation_v1` |
| `direct_procedure` | `execute_procedure_v1` |
| `direct_sessions` | `execute_session_v1` |
| `direct_start` | `start_session_v1` |
| `direct_workspace` | `existing_mutation` |

Outcome lookup still precedes identity resolution, which precedes resolved-key
and digest checks. Exact replay runs identity resolution but bypasses execution,
clock and IDs. Start recovers the original pinned digest on replay; failed fresh
source preparation is consumed only when no retained outcome exists. Callback
failure drops the transaction without a success outcome. Only the existing
COMMIT I/O classification yields an unknown mutation outcome.

Equivalent session/attempt fences and graph success construction share
`direct_mutation` helpers across cursor, begin, item, batch, procedure and
acceptance commands. Single-item commands retain item-local revision checks;
prepared, goal, reset/archive/purge, source-backed start and workspace bootstrap
keep their distinct validation and envelope ordering.

Mutation binding and graph preparation remain separate even without hashing:
the admitted UUID is needed for canonical request identity, and graph facts are
needed for artifact preparation before the writer. Existing key, encoded-size,
count, uniqueness and canonical-JSON checks retain their command-specific order.
Begin constructs goal values before graph preparation. Captured single-item pure
preparation and Procedure assessment/artifact failures remain deferred until their
original writer fences and native revalidation permit consumption.
Reset/archive revalidate native identity before prepared selection. Source-backed
start and attachment hashing keep their position before graph preparation; no
per-artifact native check is removed or moved into an earlier admission stage.

### Bounded criterion citations

Core `goal_record_v2::validate_criterion_citation_count_v2` owns the four-citation
bound result and its existing domain diagnostic. Both immutable result
construction and deferred batch-entry conversion consume it. Engine's single
assessment preparation calls that same result before status parsing, duplicate
scanning and citation cloning, using a saturating combined length. Preparation
remains outside the writer; captured failure consumption still follows retained
success replay and live fences.

Batch per-array decoding and typed resource admission remain distinct from the
combined semantic bound: each list admits at most four entries before live
fences, while a bounded combined list can still exceed four and is rejected by
Core's existing post-fence batch-entry conversion. Raw batch preparation remains
outside the writer. Status, duplicate, reason, applicability and citation-target
checks keep their command-specific order and public error mapping.

### Required artifacts and native stamps

Engine `execution::required_local_artifact_facts_v2` owns the pure projection of
required local item IDs, recorded artifact metadata, slot revisions and active
attempt IDs. It validates snapshot/item alignment and derives facts from the same
admitted slots. The existing tuple projection for deep Doctor consumes those
facts. Native preparation hashes their files outside the writer and retains
request-local descriptor stamps; native verification compares the complete
current fact set and reobserves stamps inside the existing transaction. Pure
projection failures retain preparation error mapping; filesystem and changed
facts retain their native boundary mappings. Caller fences and exact replay
still precede consumption of captured preparation failures.

Git's nondefault `test-support` feature supplies a scoped, current-thread observer
at `OpenedArtifact::read`, immediately after the actual descriptor file read.
Engine tests exercise attach, record, complete and decide, with positive read
counts during preparation and no reads from `BeforeBegin` through completion or
replay. This conservatively includes the pre-BEGIN gap as well as the admitted
writer. A separate process commits during actual preparation reads. The hook
covers this native read abstraction, not arbitrary OS I/O or other threads, and
is absent from ordinary product builds. See the [regression owners](../implementation-tips/testing.md#typed-source-feedback-and-revisit-conditions).

### Pure graph state and persisted admission

Core owns [graph/session transitions](../../crates/podway-core/src/graph_v2.rs),
[workflow memory](../../crates/podway-core/src/workflow_v2.rs), and
[goal state](../../crates/podway-core/src/goal_state_v2.rs). Time and identifiers
remain explicit inputs. Store reexports these same values while retaining native
row decoding, independent persisted validation, successor admission and
changed-row writes; it has no second domain transition implementation.

`ProcedureRuntimeV2` owns exact canonical bytes, digest, bounded graph metadata
and the retained workflow-declaration result. `ProcedureSnapshotV2` adds the
stored snapshot ID, source label and creation time. Config's validated-source
adapter (`ValidatedProcedureV2::runtime_v2`) and Store's independently
shape-admitted snapshot adapter construct the same Core runtime value. The
Engine retains the validated source until the existing late snapshot boundary;
bounded canonical preparation, supplied IDs/time and source diagnostics keep
their ordering.

Both adapters bind identity through `CanonicalProcedureDocumentV2`. Runtime
construction reuses its decoded document for memory declarations and associates
placements by their admitted index. Node accessors share action topology, skip
policy and delegation presence without demanding the whole workflow model.
Malformed declarations remain retained failures, rather than earlier aggregate
rejections; delegation presence is not declaration validation. Goal
interpretation stays independent and on demand. Historical runtime defaults
never regenerate stored canonical bytes or rotate their digest.

Store retains canonical/digest/schema admission on loading, relational row
verification, and a separate shape check before inserting a newly supplied Core
aggregate. That INSERT check still parses the supplied canonical bytes; a pure
constructor cannot bypass persisted admission. It does not admit a retained
derived-model error earlier or alter successor writes. No schema assets or SQL
enter Core.

Snapshot construction can succeed with a retained declaration error. Convenience
`prepared` construction demands the model, while explicit empty-workflow
Prepared construction can defer it until `begin`; a stale revision still wins
there. Cold Store reconstruction independently rejects malformed declarations
as unreadable persisted state. `ProcedureStateErrorV2` carries the pure
structural reason; Store/Engine conversions preserve the existing public error
categories, details and exit status.

In particular, `GraphMutationErrorV2::InvalidState` remains `INTERNAL_ERROR`
(exit 6, nonretryable, internal diagnostic details), while
`DomainError::InvalidState` remains `REQUEST_INVALID` (exit 2). Corrupt persisted
canonical/schema/digest or relational state remains Store-owned and maps to
`WORKSPACE_STATE_UNREADABLE` (exit 5, nonretryable, workspace recovery details).
Source admission retains Config diagnostics and `PROCEDURE_INVALID`.

### Unpublished batch draft

`WorkflowMemoryStateV2::mutate_active_items_v2` sorts the batch and applies every
item through one pure `UnpublishedAttemptDraftV2`. The draft is an in-memory
value: it owns no connection, transaction, or Store error, and its rules remain
separable from storage and error mapping. Single-item calls and nested item
calls use that same primitive. The outer `GraphSessionStateV2` wrapper still
builds one graph successor after the memory draft succeeds.

Input bounds, item-ID ordering, duplicate detection, and fences stay first.
Each sorted operation then keeps its item revision, timestamp, value, and
attempt-content checks. An earlier sorted item that crosses the attempt-content
ceiling is rejected even when a later item would shrink the final total. One
memory value is published only after every item succeeds, through the existing
changed-row persistence and atomic success outcome. Failure discards the draft
and records no outcome.

A changed item advances its own revision. A changed batch advances the session
and workspace revision once. A successful all-item no-op leaves item, session,
and domain revisions unchanged, still commits its success outcome, and advances
the committed workspace sequence. Recorded payloads stay immutable shared
values, and the snapshot keeps its parsed memory model.

## Read path

A read classifies and qualifies the Store, takes one committed read snapshot and
projects bounded state without changing bindings, outcomes, journal or sidecars.
It reports committed sequence/revisions rather than queue activity. A read is not
a reservation: a later writer may commit before the caller's next request.
Doctor performs explicit integrity and graph/outcome checks under exclusion;
ordinary opens do not run those expensive scans.

Binding admission and the first operation share one qualified Store snapshot for
Direct read commands, typed preflight facts, outcome lookup, workspace show and
session reset dry-run. Engine's internal `resolve_existing_and_read` composes
Store's `read_admitting_typed`; CLI sees no Store connection, snapshot or lease.
Preliminary native discovery and config checks still precede Store admission.
The transaction is established during binding qualification, before the supplied
and durable-selector UUID checks and resolver-stage bound Git revalidation.
Engine `workspace::check_workspace_uuid_v1` owns the pure UUID comparison and
typed mismatch construction for both ordinary resolution and token-backed reads.
Evidence continuation reads still defer the supplied UUID until after the view
and page-token binding checks. The helper opens no Store and does not select
validation order. Both native revalidations remain at their logical
stages, including the operation's existing `revalidate` before clock/view work.

Store owns an initial file witness and a binding-completion witness before the
resolver callback. A resolver callback error returns immediately, without a new
operation witness overriding it. Successful resolution proceeds through an
operation-entry witness, the typed operation result and the final file witness;
that final witness takes priority over a carried operation error. Typed
`DirectReadFailureV1` stages preserve resolver qualification/binding errors as
workspace resolution failures, while operation witness errors retain the
operation's Store wrapper. Callback errors are never Store-normalized or retried.
Schema/writer/binding qualification and write-free missing-SHM/hot-WAL handling
remain Store-owned.

Outcome lookup decodes the retained outcome without loading a graph; workspace
show uses the binding without adding graph admission. Archive-list keeps archived
rows summary-only while retaining eager current-session admission.

Ordinary Store `read` runs its final witness after a successful outer callback;
an outer callback error returns before that witness. Engine carries operation
errors as inner results so their final witness still runs. Exclusive maintenance
reads instead check the final witness even after an outer callback error; read
composition does not merge those distinct failure transports.

The transaction, process-local connection gate and native read lease now span
resolver-stage bound Git revalidation as well as the operation. A cold snapshot
holds exclusive exclusion throughout that span. A warm reader keeps its earlier
coherent snapshot if another process commits meanwhile. This composition removes
the internal binding-to-operation acquisition gap; it does not reserve state for
a later request. Every guard ends before the Engine call returns, with the
original absolute admission deadline and completion-after-acquisition semantics.
Mutation binding and graph preparation remain separate, with no read lease over
artifact preparation. Doctor retains its separate exclusive verifier and
fallback protocols; start previews and interactive observations remain distinct.

### Invocation-local prepared graph reuse

Full typed preflight still performs graph/receipt/disposition admission, Standard
projection/schema validation and envelope-equivalent checks before returning
facts. Store qualification retains the generation it already validated in private
read-admission metadata; the current view carries that metadata alongside its
existing binding, admitted graph and committed sequence. Engine returns the facts
and owned view through the composed read. Only after its final file witness and
guard release does Store's infallible `into_prepared_graph` conversion assemble a
hint carrying that preflight read's stamps. No second graph load, SQL, decode or
validator runs for retention. Missing metadata produces facts without a hint.
Archived views and exclusive-read/verifier views do not supply invocation
retention metadata.

The six preflight-reachable preparation consumers are cursor, begin, other
Procedure commands, single item, reset/archive and non-dry-run start. Each keeps
its binding/preparation split and preceding input, key, source and artifact
checks. The hint is taken only inside the existing preparation read, after its
mandatory qualification and initial file witness. Store compares root, manifest,
qualified generation, workspace UUID, committed sequence, session ID/revision,
workspace revision and Procedure snapshot ID/digest. A complete match shares only
the immutable graph body and produces a preparation-stage stamped value. A
mismatch or optional comparison read/decode failure discards the hint and runs
the ordinary graph-load -> generation -> sequence cold path once inside the same
read. Qualification, native/binding checks, final witnesses and cold failures
remain authoritative; optional comparison cannot introduce an earlier refusal.

Only this preparation-stage value reaches artifact consumers and the unchanged
writer `use_prepared_graph` check. Replay still precedes prepared selection;
writer stamp changes retain reload or identity refusal at their original boundary.
No guard spans artifact work or the competing-writer gap. Record-many, delegation
acceptance and stateless Engine callers keep cold preparation; receipt readiness
and integrity verification remain independent. Plain start also prepares cold
when no preflight occurred; purge gains no graph preparation. Matching stamps may
defer detection of unstamped out-of-protocol row changes, as specified by the
[prepared-value contract](../specs/storage/transactions-concurrency-and-idempotency.md#request-owned-prepared-value-reuse).
A compatible replacement completed before preparation is admitted at that current
read and discards the old hint; identity changes after preparation retain the
writer's original refusal window. Writer sequence/session changes instead reload
current state before caller fences. Bootstrap, exclusive maintenance, deep doctor,
source preparation and independent start/reset/interactive observations keep
their own acquisition boundaries. Broadening reuse beyond these bounded conditions,
or relaxing mandatory validation or refusal behavior, requires Master's explicit
decision. Matching stamps are not a claim of arbitrary unstamped-corruption
detection, including accidental out-of-protocol modification.

### Request-scoped read composition

This section describes the predecessor projection. The [automation client
contract](../specs/interfaces/automation-client-contract.md) owns the current
Procedure v3 observation families v7 and v8.

`ReadScope` borrows the coherent view the caller already owns, either
`DirectWorkspaceViewV1` or an existing `GraphWorkspaceViewV2`. It does not clone
`GraphSessionStateV2`. Public wrappers remain. Nested consumers of the same
request reuse the scope.

Declaration parsing and validation stay lazy. The first use that needs
declarations parses and validates the Config-owned `ValidatedProcedureV2` once,
at the admission point that use already had. A branch that returns before
declarations are required still returns before validation.

The scope covers seven Direct entries: `project_direct_status_v1`;
`project_direct_next_v1` with running and prepared next;
`project_direct_observation_v1` and its nested next;
`project_direct_archive_show_v1` with nested status and archive-show;
`project_direct_evidence_v1` on branches that need Procedure declarations;
`project_direct_receipt_v1`; and `project_direct_delegation_package_v1` for
work-package construction and package-result projection. Archive-show and
prepared or running nested projections share that one scope. The private child
module `v2_read_service/observation.rs` owns observation assembly, lifecycle
templates and observation byte-window helpers, plus the shared Direct
observation finisher (`finalize_direct_observation_in`) and in-transaction
successor observation context (`SuccessorObservationContextV1` and
`project_successor_observation_v1`). The observation projection takes the
invocation's contract generation and selects the v5 or v6 result family
(ADR-0039); the selection is presentation-only and changes no stored identity.
For in-transaction successor projection, `SuccessorObservationContextV1` binds
the transaction's worktree identity, the caller-supplied post-transition
`GraphSessionStateV2`, point-query delegation receipt readiness evaluated
against that successor (`DirectTransactionV1::delegation_receipts_for_graph`),
and the transaction's next workspace sequence, with
`current_terminal_disposition: false`, without opening a second database
connection or reading stale pre-replace rows.

Reuse follows the current request's snapshot, session, Procedure snapshot
identifier, and stored digest. Core keeps the immutable `SnapshotMemoryModelV2`
distinct from Config's authoring representation.
The read scope does not attach the Config-owned Procedure to
`ProcedureSnapshotV2` or the session cache, and `from_snapshot` returns the
retained memory model without reparsing it.

Schema selection remains a separate owner from the borrow. Canonical projection
and output validation, lazy schema compilation, and response admission stay in
place. Counters, ordering, exact totals, truncation flags, page-token identity,
evidence freshness, delegation readiness, and byte budgets stay in place.
Terminal observation guidance remains null.

Projection computation inside one admitted projection is single-owner. The
current projection derives the selected evidence readback once and stores it;
next, readback and delegation work-package consumers reuse that selection for
the same admitted snapshot, preserving each consumer's reachable error
precedence and consistency guards; mappings that existed only in the removed
recomputation are gone. Observation builds guidance without materializing
evidence preview text it would immediately remove, while still evaluating the
same explicit-selector, remaining-preview-slot, preview-existence and
truncation gates for exactly the original items at their original logical
stage. Preview ownership is split: the plan decides preview presence, size and
truncation, while the readback path owns the explicit-selector and
remaining-slot gate and consumes the preview slot; the payload stage then
renders only admitted text, so discarded display payloads are never built. The
fallible truncation-time checks are retained exactly: when a plan truncates,
resolved source-snapshot presence, the active consumer and page-token
constructibility still run under their original gates and consumer-attempt
binding; only the payload/map construction and the final infallible encode
are bound to publication.

Serialized length accounting is exact and incremental. A Protocol-owned
counting helper (`serialized_json_len_v1`) returns checked serde JSON lengths
without retaining output buffers; observation member/window/template budgets
(`serialized_bytes_v1`, `serialized_object_bytes_v1`), status item-value and
blocker windows (`CurrentProjection::item_values`,
`CurrentProjection::blocker_window`), preflight envelope-equivalent byte
accounting (`envelope_equivalent_status_bytes_v1`), and observation lists and
history windows all measure candidates through that helper without allocating
temporary byte vectors, preserving each site's entry overhead, separator rules
and failure fallback. A full history window only asks whether another filtered
source entry exists; that lookahead entry is never rendered, so a failing render
there remains a truncation fact rather than a surfaced error. The
indivisible-value evidence charge is a separate conservative worst-case policy,
distinct from the exact serde length owner.

Display construction is bounded by admission. Status values format each value
only at its display-consideration point and stop at the first rejected
candidate while still reporting exact logical totals and truncation. Text
evidence pages end on Unicode scalar boundaries, allocate only the returned
page, and reuse the caller's logical size of the same admitted value instead
of recounting it. The stale-attempt summary counts every slot with a recorded
value and formats only the first three of those valued slots; empty slots
contribute neither an item nor a count.

Store admission, the per-item source-slot, revision and digest checks, and the
Standard preflight projection/schema/envelope-equivalent failures remain
independently owned trust boundaries; projection reuse merges none of them,
and archive-list keeps its summary-only exception for archived rows.

### Staged snapshot state reuse

Admitted graph state is staged once per coherent read snapshot and reused
inside it. This snapshot-local carrier is distinct from the invocation-local
prepared graph described above; it holds no cross-request admission authority.
The Store graph loader admits terminal dispositions within its
loader stage, before receipt acquisition and the cursor check, and returns
them with the admitted graph as `AdmittedGraphStateV2`. `DirectReadSnapshotV1`
holds that admission in a private one-shot carrier for the snapshot's
lifetime: `view` takes any staged admission, and a `view` inside an active
loan body panics on the carrier's borrow instead of silently admitting
again; outside a loan, a later `view` on the same snapshot admits again
from that snapshot. `view` and `archived_view` consume the retained
dispositions at their original stage, keeping the graph -> receipts ->
dispositions -> sequence order. The public loan `with_admitted_current_graph`
admits first without holding a borrow across the admission I/O and then lends
the admitted graph under a shared borrow. Its re-entrancy contract is exact:
calling `view` on the same snapshot from inside the loan body is a
programming error and panics on the staged carrier's borrow, while a nested
`with_admitted_current_graph` re-lends the same admitted graph.

The integrity verifier seeds the carrier only when it constructs the read
snapshot and only after every verifier check has passed; the seeded admission
is consumed after verification completes, so a later projection never stands
in for an earlier integrity check. Snapshots returned by
`read_under_exclusive_lease` are never seeded: the doctor fallback read and
`workspace.remove` keep their own authoritative acquisition. A reset dry run
admits the graph once through the loan and keeps its order — graph admission,
including the missing-graph outcome, then first fences, clock, view and fence
recheck. Deep doctor rehashes its artifacts from the loan after the verifier
checks and before the clock and view. The seeded current admission stays
alive through the verifier's archived and outcome loops, so the doctor,
deep or non-deep, holds the current graph plus one archived graph at that
point.

Mixed workflow-memory reconstruction shares one attempt index per
reconstruction. Inside `load_workflow_memory_v2`, a reconstruction-local index
of borrowed cached attempts is built before slot-owner discovery and shared
by reference with discovery and the per-attempt reconstruction loop. The
index is id-keyed; attempts are never matched by position, because matching
prefix identity is not established before admission. Building the index
validates no later row, clones no attempt body and issues no SQL. The
item-level lookups, the 128 owner/item-pair changed-chunk bound, the TooBig
fallback, pointer reuse and the whole-unchanged prepared fast path keep their
own owners and bounds.

Delegation receipt readiness derives from the admission the same read
snapshot already holds. `receipt_snapshot_connection_v1` selects its
acquisition through `DelegationReadinessAcquisitionV1`. Read views use
`AdmittedWindow`: readiness is derived from the receipt window admitted in
the same snapshot, absence is proven only from a complete window, and the
accounted point query runs only when the active attempt holds no admitted
receipt and the window is truncated. The prepared-Arc write path `DirectTransactionV1::delegation_receipts`
selects `PointQuery`. The write-time guard in
`replace_direct_graph_session_transaction_v2` calls the readiness function
directly and keeps the same point-query acquisition. The prepared-stamp check
does not cover attempt and receipt row identity, so derived absence would
report a silent `ReceiptMissing` where the snapshot-coherence refusal is
required.

Read-path window derivation is equivalent to point-query acquisition:
receipts attach only to the attempt active at acceptance, attempts append in
trace order, and the loader's cursor check binds the persisted active cursor
to the trace's active attempt, so the active attempt's receipt is always the
newest receipt-bearing row and an out-of-window active receipt is unreachable
on the read path. `attempt_id` is the receipts key, so the window and a point
query address the same row, and a complete window is a sufficient, not a
necessary, proof of absence.

Some acquisitions stay deliberately separate because the staged carrier binds
only to read snapshots. The write-side disposition reloads inside one write
transaction (`DirectTransactionV1::terminal_dispositions` and
`record_terminal_disposition_transaction_v2`), `archive_current_session_transaction_v2`
observing an earlier prepared read, the receipt/view cross-check against
`read_receipt_connection_v1`, `verify_receipts_connection_v1` and the
early-empty delegation predicate each keep their own acquisition.

### Procedure identity boundaries

Sharing `ValidatedProcedureV2` shares computation. Revalidation can materialize
defaults, so the wrapper's canonical bytes and digest can differ from the stored
snapshot. The boundaries below keep their own sources.

| Boundary | Preserved source |
|---|---|
| Stored ordinary read identity | Status, next, observation, and archive use `state.snapshot().digest()` and the original stored canonical bytes. |
| Validated-wrapper package identity | Delegation work-package construction uses `ValidatedProcedureV2::digest()` as `procedure_digest`. |
| Package result mismatch rejection | Package-result admission compares that package `procedure_digest` with `state.snapshot().digest()` and rejects a mismatch. Workspace, session, attempt, placement, and package-digest checks remain. A constructed package is not yet an admitted public response. |
| Execution digest and bytes mismatch refusal | `rehydrate_procedure_v2_execution_v1` rejects a wrapper digest or canonical bytes that differ from the stored snapshot. This execution path sits outside the seven Direct read entries. |

Historical snapshots that ordinary reads already accept stay acceptable there.
Package-result admission and execution rehydration keep their mismatch refusals.

## Dependency direction

The eight-crate adjacency is owned by
[`contracts/cargo-adjacency.json`](../../contracts/cargo-adjacency.json).
Core has no infrastructure dependency; config, protocol, Store and Git depend on
core; presets depend on core/config; Engine composes those six crates; CLI invokes
Engine and uses core/config/protocol/presets for presentation and authoring.
CLI has no production Store or Git edge. Cycles and reverse edges are prohibited.

## Performance and scale envelope

[ADR-0024](../architecture-decision-records/0024-bounded-evidence-scale-and-paged-read-back.md)
and [ADR-0037](../architecture-decision-records/0037-bound-procedure-graphs-at-1024-nodes.md)
preserve these limits. Text lengths count Unicode scalar values:

- one current session and one active attempt per workspace;
- at most 1,024 node definitions and graph placements;
- at most 128 items per definition and attempt;
- 1 MiB direct input and output budgets, independent of IPC;
- text: 4,000 scalars by default, 65,536 hard maximum;
- list: 1,000 entries, 8,192 scalars per entry and 1,000,000 total scalars;
- check result: 32 KiB canonical JSON per item;
- recorded text/list content: at most 16,777,216 scalars per attempt.

Evidence readback uses bounded pages: at most 256 KiB encoded page data within a
320 KiB response. Progression views carry identities, digests, sizes and bounded
previews. Windowed collections report exact totals and truncation state.
Artifact hashing streams bytes. Changed-row persistence and lazy schema validation
bound per-invocation work; historical feasibility measurements do not qualify a
new candidate. The [performance qualification protocol](../implementation-tips/direct-cli-performance-qualification.md)
owns fixture matching, measurement and baseline limits.
