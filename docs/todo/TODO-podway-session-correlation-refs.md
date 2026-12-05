# Podway Session Correlation Refs

## 1. Status and authority

- Document state: `Adopted`
- Dossier type: epic execution design
- Owning epic: [XREFS](../roadmap/README.md#xrefs-session-correlation-refs)
- Planning release target: none assigned
- Repository scope: Podway only
- Delivery boundary: adopted design; product execution requires its separately approved workflow
- Architectural prerequisite: ADR-0046, reserved and unwritten. XREFS-001 authors it. No later XREFS Task starts before it is Accepted.
- Shared interface authority: Gul repository (`irootkernel/gul`), `docs/aquarium-interfaces/README.md`, "Aquarium interface set v1", commit `a53dd0f35e14e687559f7a7f0cc8e32e719ea712`

The [roadmap](../roadmap/README.md) alone owns task identity, ordering,
dependencies and status. This dossier owns the decision-complete plan for
XREFS. It grants no implementation, test run, commit, release, installation,
runtime activation or external-repository change. Accepted ADRs, canonical
assets and current specifications remain authoritative until the named Tasks
change them.

The scope comes from the owner's decisions of 2026-11-29 on the Aquarium
cockpit direction. The decision record is Appendix A of the cited interface
set. D10, D11, D13, D17 and D25 shape this plan, and D18 approves the
recommendations Podway made during that review. Under D38 each cockpit Epic has
its own dossier: [PANEL](../roadmap/README.md#panel-cockpit-read-profile)
completed first, retiring its dossier to
[ADR-0045](../architecture-decision-records/0045-declare-the-cockpit-read-profile.md)
and the [observer consumer contract](../specs/interfaces/observer-consumer-contract.md).

This dossier cites the shared interface text and does not copy it. XREFS-001
reads the cited revision before writing ADR-0046. If that text conflicts with a
decision below, the Task updates this dossier before any implementation starts.

## 2. Verified context and evidence

Other Aquarium tools record which Podway session and attempt their work
belongs to. Podway in turn records, on a session, the task, epic, root-session
and commit anchors its caller knew at `start`. Gul reads those refs as a
read-only observer and links the records.

Facts verified in source and specifications on 2026-11-29 at commit `6dbcb5cc`:

- Every runtime command shares the closed `podway.output/v4` and
  `podway.error/v2` envelopes.
  [ADR-0039](../architecture-decision-records/0039-opt-in-contract-generations.md)
  fixes both envelopes for all contract generations and rejects new envelopes.
- The only product environment read is `HOME`, for `integration show` alone
  (`crates/podway-engine/src/direct_api.rs`). The Engine and Store read no other
  environment value.
- Podway reads no Git commit. Its Git fingerprints digest canonical paths for
  workspace identity under
  [ADR-0036](../architecture-decision-records/0036-use-canonical-git-paths-for-workspace-identity.md).
- Exact replay returns the original success with its complete Output v4
  envelope. See
  [transactions and idempotency](../specs/storage/transactions-concurrency-and-idempotency.md).
- The CLI `start` verb dispatches to the routes `session.start` and
  `session.start_replace` (`crates/podway-cli/src/command/grammar.rs`).
- A Store is readable only by the binary whose manifest digest matches its
  writer contract, and the digest includes the product version. See
  [workspace and writer identity](../specs/storage/sqlite-model.md#workspace-and-writer-identity).
- Store generation 16 declares no predecessor, and generations 1 through 15
  are refused. See the
  [SQLite model](../specs/storage/sqlite-model.md).

## 3. Goals, non-goals, and scope

Goal: record bounded correlation refs on a session at `start` and return them
through a new closed read.

Non-goals:

- Any change to the Output v4 or Error v2 envelope identifiers or top-level
  fields, to an existing result family, to the selections of an existing
  command or code, or to the default generation. The enrolled Output v4 schema
  gains only the additive result branch that section 5 assigns.
- Refs on any route other than `start`, refs on attempts or mutations, filtering
  by ref, resolving or validating a foreign ref, or computing the
  `aq:git:repo` and `aq:git:worktree` project refs. Callers pass those refs
  explicitly when they want them recorded.
- Reading HEAD. A commit links to a session only through a caller-supplied
  `aq:git:commit:<sha>` ref.
- A writer predecessor or cross-release read compatibility. Exact-manifest
  refusal stays; [DF-057](../deferred-feedback/README.md) records the deferred
  read-compatibility class.
- Changes to Gul, Dolgorae, the Aquarium plugin or any other repository.

## 4. Accepted design decisions and interfaces

### 4.1 Context ref grammar, bounds and merge

A context ref is an attribution hint, never authority. Podway checks only the
grammar, charset and bounds of the shared interface set and never resolves a
ref.

- A session records at most 16 refs. Each ref is at most 256 bytes. The
  serialized `AQUARIUM_CONTEXT` value is at most 4 KiB.
- Explicit refs come first in argv order, then ambient refs in their given
  order. Duplicates are removed, keeping the first occurrence.
- A malformed explicit ref, or more than 16 explicit refs, fails closed with
  exit-2 `REQUEST_INVALID` before workspace access.
- An `AQUARIUM_CONTEXT` value that does not parse, or whose `v` is not `1`, is
  ignored as a whole. Each ambient ref that fails the grammar or a bound is
  dropped individually, and so are ambient refs beyond the sixteenth slot.
- In every ambient case the command proceeds and reports exactly one
  diagnostic. ADR-0046 chooses the channel for each output mode from the two
  the interface set permits: stderr or a structured `warnings[]` entry.
- Refs never enter canonical request identity, an idempotency key, a Procedure,
  session, receipt or record digest, the operational journal, a mutation
  template, a recovery recipe, guidance text or a delegation package. This
  holds for explicit and ambient refs alike, as the interface set states for
  Podway. ADR-0046 records the exclusion.

Podway declares these native ref forms for other tools to record:
`aq:podway:session:<uuid>`, `aq:podway:attempt:<uuid>` and
`aq:podway:group-execution:<uuid>`. All three are worktree-local; an observer
keys them by workspace UUID.

`podway-core` owns the pure ref value type and its bounds. `podway-protocol`
owns bounded decoding of the ambient document. `podway-cli` alone reads the
environment and passes resolved refs through the typed Direct request. The
Engine and Store stay environment-independent.

### 4.2 Recording on start

`start` is the only recording route. It accepts a repeatable
`--context-ref <REF>`. Every other route rejects the option with
`REQUEST_INVALID`. The CLI reads `AQUARIUM_CONTEXT` only on a `start` that can
create a session; a dry run reads and records nothing.

The refs are stored with the session in the same transaction that creates it and
are immutable afterwards. Because refs are outside request identity, an exact
retry with different refs replays the original success and leaves the first
recorded refs in place. The start result family is unchanged.

### 4.3 Store generation 17

Recording refs changes the enrolled Store DDL, so XREFS-003 introduces Store
generation 17 with its own canonical DDL asset. Refs live in session-scoped rows
outside every record digest. They survive archival and are removed with their
session by session reset, archive purge, runtime reset and workspace removal.

Generation 17 declares no predecessor. A generation 16 Store is refused before
SQLite admission, recovery or shared-memory creation, as generations 1 through
15 are today, and its session is settled with its original writer. XREFS-003
extends the legacy refusal guidance and the release upgrade scenario to
generation 16 and adds an authentic frozen generation 16 fixture. Only a release
may declare a predecessor; XREFS adds none.

### 4.4 Session context read

A new read route `session.context`, invoked as
`context show [--session <UUID> [--archived]]`, returns the closed family
`podway.session-context-result/v1` in both contract generations. Without
`--session` it reads the current session. The result carries the workspace UUID,
the session UUID and location, the session's own `aq:podway:session` ref and the
recorded `context_refs` in stored order. It is write-free, takes the ordinary
optional workspace and session fences and is remote-eligible. XREFS-005 adds it
to the read-profile declaration that
[PANEL](../roadmap/README.md#panel-cockpit-read-profile) delivers. Its presence
in the read-profile handshake is the capability signal for `--context-ref`: an
older binary rejects the option as a usage error, so a caller checks the
handshake before passing refs.

## 5. Failure handling and compatibility boundaries

- Every Task that changes a canonical asset changes the contract manifest
  digest. Stores written by the previous release are then refused, as for every
  release today. XREFS adds no predecessor and no migration.
- Released closed families never change. The new shape is a new family,
  `podway.session-context-result/v1`. Its schema is registered before it is
  served.
- The Output v4 envelope keeps its identifier, its top-level fields and every
  existing result branch. XREFS-001 adds to the enrolled Output v4 schema only
  the result branch that admits the new family for `context show`. ADR-0046
  records the addition, and complete new and existing envelopes validate
  against the enrolled schema.
- The start result keeps its family and its current bytes.
- Reads stay write-free. No Task adds a read side effect, a background process, a
  network call or a user-global file.
- The context read is bounded by the existing 1,048,576-byte output ceiling and
  fails closed when a result would exceed it.
- An ambient value can never fail a command or change a request's identity.
- The legacy and writer-mismatch refusals keep their codes, exits and
  retryability. Generation 16 joins the refused legacy generations only when
  generation 17 ships.
- Stop and report instead of improvising when the cited interface revision
  contradicts sections 4.1 through 4.4, when a design would require a second
  envelope or a new contract generation, or when a ref would have to enter any
  identity or digest.

## 6. Roadmap ownership, dependencies, and traceability

XREFS depends on completed
[PANEL](../roadmap/README.md#panel-cockpit-read-profile) because its read joins
the read-profile declaration. Its Tasks run in numeric order.

| Task | Owns |
|---|---|
| `XREFS-001` | ADR-0046; requirement text; registered schema for the session context read, with its Output v4 result branch; ref grammar and bounds bound to the cited interface revision |
| `XREFS-002` | Section 4.1 value type, bounded decoding and merge, with no persistence |
| `XREFS-003` | Section 4.3 |
| `XREFS-004` | Section 4.2 |
| `XREFS-005` | Section 4.4, read-profile enrollment and skill guidance |
| `XREFS-006` | Integrated qualification and closeout preparation |

External prerequisites are owned elsewhere and are not Podway Tasks: the cited
interface set in the Gul repository; Gul's reading and linking of recorded
refs; `AQUARIUM_CONTEXT` propagation by launchers; and `--context-ref` use by
Aquarium skills. XREFS's Tasks need only the cited interface revision and
completed PANEL.

XREFS's closeout retires this dossier after every reference has a durable
owner.

### Review items for first Tasks

An independent review of the registration raised these items. The owning Task
settles each one and updates this dossier before implementation. IDs are the
review's own.

| Review ID | Item | Owning Task | Open Master question |
|---|---|---|---|
| R5-05 (R4-03) | Stored `context_refs` can hold a foreign ref that contains a host-only handle, for example `aq:haepari:lock-request:<request-id>`. The "identifiers: safe to display" class of the observer sensitivity table must not cover them. The native result keeps exact refs; ADR-0046 and the observer specification classify `context_refs` as foreign refs whose handle-bearing forms an observer withholds from its remote projection, proven with a mixed-ref fixture. | `XREFS-001`, served by `XREFS-005` | None |
| R5-09 | If the ambient diagnostic on `start` used `warnings[]`, exact replay would return the first envelope and drop or repeat the warning. ADR-0046 chooses the channel for `start` with this in view; stderr avoids the conflict. XREFS-004 tests both retry directions, unchanged replay bytes and exactly one diagnostic. | `XREFS-001`, tested by `XREFS-004` | None |
| R5-10 | The CLI `start` verb reaches both `session.start` and `session.start_replace`, so "start is the only route" does not say whether a replacement records refs. ADR-0046 states the rule for every successful session-creating branch: plain start, replacement with preserve or delete, and auto-archive. Refs go only on the new session, and an archived predecessor keeps its own. | `XREFS-001`, served by `XREFS-004` | None |
| R5-11 (R2-17) | No registered delivery owns the Aquarium skills that pass explicit `--context-ref`: the capability check against the handshake, bounded refs and old-binary behavior. That caller work is outside Podway and gates only that path. XREFS-005 owns the capability signal and Podway's runtime skill guidance. | External; `XREFS-005` for the producer side | Who owns skill-side explicit refs: the Aquarium plugin, or a Gul deferred entry until Gul's correlation Epics. Gul E30-T1 settles it. |

## 7. Verification and release acceptance

Each Task defines its focused regression tests before implementation and passes
`make test` before review. In addition:

- XREFS-001 passes `make contract-manifest` review and
  `tools/verify_contracts.py` with the new family enrolled.
- XREFS-002 proves the bounds, merge order, de-duplication, fail-closed explicit
  refs and dropped ambient refs.
- XREFS-003 proves byte-identical refusal of a generation 16 Store with no SHM,
  and retention and removal of refs across archive, purge, reset and removal.
- XREFS-004 proves that refs change no request identity, that replay keeps the
  first refs, and that no journal row, template, recipe, guidance or delegation
  package contains a ref.
- XREFS-006 repeats the release upgrade scenario with the generation 16 fixture.

Development completion establishes no release. Release, installation, consumer
activation and any target release need separate owner authorization.

## 8. References

- [ADR-0036: Use Canonical Git Paths for Workspace Identity](../architecture-decision-records/0036-use-canonical-git-paths-for-workspace-identity.md)
- [ADR-0039: Opt-in Contract Generations](../architecture-decision-records/0039-opt-in-contract-generations.md)
- [ADR-0041: User Integration Settings](../architecture-decision-records/0041-user-integration-settings.md)
- [CLI Specification](../specs/interfaces/cli-specification.md)
- [JSON Contract](../specs/interfaces/json-contract.md)
- [Errors and Exit Codes](../specs/interfaces/errors-and-exit-codes.md)
- [SQLite Model](../specs/storage/sqlite-model.md)
- [Transactions, Concurrency, and Idempotency](../specs/storage/transactions-concurrency-and-idempotency.md)
- [Security and Trust](../specs/operations/security-and-trust.md)
- [Release Upgrade QA](../implementation-tips/release-upgrade-qa.md)
- Gul repository (`irootkernel/gul`), `docs/aquarium-interfaces/README.md`, "Aquarium interface set v1", commit `a53dd0f35e14e687559f7a7f0cc8e32e719ea712`
