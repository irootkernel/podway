# Podway Session Correlation Refs

## 1. Status and authority

- Document state: `Adopted`
- Dossier type: epic execution design
- Owning epic: [XREFS](../roadmap/README.md#xrefs-session-correlation-refs)
- Planning release target: none assigned
- Repository scope: Podway only
- Delivery boundary: adopted design; product execution requires its separately approved workflow
- Architectural prerequisite: [ADR-0046](../architecture-decision-records/0046-record-session-correlation-refs.md), Accepted in XREFS-001.
- Shared interface authority: Gul repository (`irootkernel/gul`), `docs/aquarium-interfaces/README.md`, "Aquarium interface set v1", Rev 1.5.0 (D51, R1-26), commit `2f75708eacd933c62acf1fbc62af95309bfbb529`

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
verified the cited revision before accepting ADR-0046 and reconciled the
details below.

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
- An `AQUARIUM_CONTEXT` value that exceeds 4,096 raw bytes, fails UTF-8 or JSON
  parsing (including nesting deeper than 64 or values the JSON parser cannot
  represent), is not a top-level JSON object, does not set `v` to the exact integer
  `1`, or omits `refs` or sets `refs` to `null` or a non-array value is ignored
  as a whole. Unknown top-level keys are ignored. Within a valid `refs` array,
  non-string entries, entries failing the grammar or 256-byte bound and unique
  ambient entries beyond the sixteenth slot are dropped individually.
- In every ambient case the command proceeds and reports exactly one
  fixed Podway-owned diagnostic line on `stderr`, never in `warnings[]`, in
  both human and JSON modes (including under `--quiet`) without echoing ref
  values, ambient bytes or raw parser text, as settled by
  [ADR-0046](../architecture-decision-records/0046-record-session-correlation-refs.md).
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
`REQUEST_INVALID`. `podway-cli` reads `AQUARIUM_CONTEXT` once per non-dry-run
`start` after explicit `--context-ref` validation succeeds and before workspace
dispatch (including on exact replay, refused starts and interactive
continuations); `start --dry-run` validates explicit `--context-ref` values
fail-closed before workspace access and neither reads `AQUARIUM_CONTEXT` nor
records refs.

The refs are stored with the session in the same transaction that creates it and
are immutable afterwards. Because refs are outside request identity, an exact
retry with different refs replays the original success and leaves the first
recorded refs in place. The start result family is unchanged.

### 4.3 Store generation 17

Recording refs changes the enrolled Store DDL, so XREFS-003 introduces Store
generation 17 with its own canonical DDL asset. Refs live in session-scoped rows
outside every record digest. They survive archival and are removed with their
session by replacement deletion (`start --on-existing delete`), session reset,
archive purge, runtime reset and workspace removal.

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
| R5-05 (R4-03) | Settled in [ADR-0046](../architecture-decision-records/0046-record-session-correlation-refs.md): native `podway.session-context-result/v1` returns exact stored refs, and observers classify `context_refs` outside safe display identifiers and withhold handle-bearing foreign refs (for example `aq:haepari:lock-request:<request-id>`) from remote projections, proven with a mixed-ref fixture in XREFS-005. | Settled in `XREFS-001`; served by `XREFS-005` | None |
| R5-09 | Settled in [ADR-0046](../architecture-decision-records/0046-record-session-correlation-refs.md): the ambient diagnostic channel on `start` is `stderr` (never `warnings[]`) in both human and JSON modes, preserving byte-identical exact replay in both retry directions. XREFS-004 tests both retry directions, unchanged replay bytes and exactly one diagnostic. | Settled in `XREFS-001`; tested by `XREFS-004` | None |
| R5-10 | Settled in [ADR-0046](../architecture-decision-records/0046-record-session-correlation-refs.md): every successful session-creating `start` branch (plain `session.start`, disposed-terminal auto-archive, `session.start_replace` with `--on-existing preserve\|delete` and interactive replacement resolutions including interactive dispose-and-archive of an undisposed terminal session) records merged refs on the new session only, leaving any archived predecessor's refs intact. `start --dry-run` validates explicit refs fail-closed and reads or records no ambient value. | Settled in `XREFS-001`; served by `XREFS-004` | None |
| R5-11 (R2-17) | Producer capability signal settled in [ADR-0046](../architecture-decision-records/0046-record-session-correlation-refs.md): `(route: "session.context", command: "context show")` in `version --json --read-schemas` (enrolled by `XREFS-005`). Caller-side skill updates remain outside Podway. | External; `XREFS-005` for the producer side | Who owns skill-side explicit refs: the Aquarium plugin, or a Gul deferred entry until Gul's correlation Epics. Gul E30-T1 settles it. |

## 7. Verification and release acceptance

Each Task defines its focused regression tests before implementation and passes
`make test` before review. In addition:

- XREFS-001 passes `make contract-manifest` review and
  `tools/verify_contracts.py` with the new family enrolled.
- XREFS-002 proves the bounds, merge order, de-duplication, fail-closed explicit
  refs and dropped ambient refs.
- XREFS-003 proves byte-identical refusal of a generation 16 Store with no SHM,
  and retention and removal of refs across archive, replacement deletion, purge,
  reset and removal.
- XREFS-004 proves start-only rejection, dry-run explicit validation without an
  ambient read, atomic new-session-only recording on every session-creating
  branch with archived predecessor refs intact, that refs change no request
  identity, that replay keeps the first refs, and that no journal row, template,
  recipe, guidance or delegation package contains a ref.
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
- Gul repository (`irootkernel/gul`), `docs/aquarium-interfaces/README.md`, "Aquarium interface set v1", Rev 1.5.0 (D51, R1-26), commit `2f75708eacd933c62acf1fbc62af95309bfbb529`
