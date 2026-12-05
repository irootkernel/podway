# Podway Cockpit Read Profile

## 1. Status and authority

- Document state: `Adopted`
- Dossier type: epic execution design
- Owning epic: [PANEL](../roadmap/README.md#panel-cockpit-read-profile)
- Planning release target: none assigned
- Repository scope: Podway only
- Delivery boundary: adopted design; product execution requires its separately approved workflow
- Architectural prerequisite: [ADR-0045](../architecture-decision-records/0045-declare-the-cockpit-read-profile.md) records the delegated acceptance under the PANEL Execution Envelope.
- Shared interface authority: Gul (`irootkernel/gul`), `docs/aquarium-interfaces/README.md`, Aquarium Interface Set v1, Rev 1.5.0 (D51), commit `2f75708eacd933c62acf1fbc62af95309bfbb529`

The [roadmap](../roadmap/README.md) alone owns task identity, ordering,
dependencies and status. This dossier owns the decision-complete plan for
PANEL. It grants no implementation, test run, commit, release, installation,
runtime activation or external-repository change. Accepted ADRs, canonical
assets and current specifications remain authoritative until the named Tasks
change them.

The scope comes from the owner's decisions of 2026-11-29 on the Aquarium
cockpit direction. The decision record is Appendix A of the cited interface
set. D7, D8, D16, D17 and D23 shape this plan, and D18 approves the
recommendations Podway made during that review. D23 and D51 permit an exact-pin
interim registered read set and retain the operator-adopted digest pin with
PANEL's handshake. Under D38 each cockpit
Epic has its own dossier:
[XREFS](../roadmap/README.md#xrefs-session-correlation-refs) follows the
[session correlation refs dossier](TODO-podway-session-correlation-refs.md).

ADR-0045 records the Podway mapping and cutover rules for the cited revision.

## 2. Verified context and evidence

Gul becomes the single Aquarium frontend. It reads Podway through the public
CLI JSON contract as a same-user local process and never mutates Podway state.
Podway keeps its daemon-free model, its worktree-local authority and its
no-network invariant.

Facts verified in source and specifications on 2026-11-29 at commit `6dbcb5cc`:

- Every runtime command shares the closed `podway.output/v4` and
  `podway.error/v2` envelopes.
  [ADR-0039](../architecture-decision-records/0039-opt-in-contract-generations.md)
  fixes both envelopes for all contract generations and rejects new envelopes.
- Normal reads use one deferred WAL snapshot and write nothing. A cold read with
  hot WAL and no SHM takes an exclusive native lease, and a pinned reader defers
  WAL truncation. See
  [read consistency](../specs/storage/transactions-concurrency-and-idempotency.md#read-consistency).
- The envelope's `workspace.latest_workspace_sequence` advances on every retained
  success and is unchanged by reads and exact replay. See the
  [JSON contract](../specs/interfaces/json-contract.md#external-check-result-recording).
  A runtime reset creates a new workspace UUID. See the
  [reset-all protocol](../specs/storage/recovery-retention-and-maintenance.md#destructive-reset-all-protocol).
- Lock waits default to 5,000 ms. Expiry returns retryable `WORKSPACE_BUSY` or
  `WORKSPACE_MAINTENANCE` with no state effect. See
  [worktree selection and deadlines](../specs/interfaces/cli-specification.md#worktree-selection-and-deadlines).
- `archive list` returns the exact count, a newest-first window of at most 256
  summaries, truncation and the oldest summary, with no continuation. The Store
  orders that window by `archived_at_ms` and then `session_id`
  (`crates/podway-store/src/successor_store/lifecycle.rs`). Inactive retention is
  unbounded under
  [ADR-0034](../architecture-decision-records/0034-unbounded-inactive-session-retention.md).
- `version --json` emits the closed two-key summary `{name, version}`.
  `version --json --identity` emits `podway.version-result/v2` with the contract
  manifest digest. Local commands reject `--worktree`.
- The command catalog already binds several closed result families to one
  command where a flag or state selects the variant, for example `status`.
- A Store is readable only by the binary whose manifest digest matches its
  writer contract, and the digest includes the product version. See
  [workspace and writer identity](../specs/storage/sqlite-model.md#workspace-and-writer-identity).
- No polling, event or notification contract exists today.

The retired Web operations console candidate proposed a foreground Podway Web
host. Gul now hosts the human console, so Podway needs no listener and no
decision reconciling its no-network invariant. The views that candidate listed
carry over to Gul without mutation controls: worktree inventory; session and
graph detail; trace, decisions, rework, goal, blockers and item metadata;
retained sessions; and honest missing, busy, legacy and incompatible states.
The candidate owned no deferred-feedback entry.

## 3. Goals, non-goals, and scope

Goals:

1. Declare Podway's native envelopes and the mapping an observer uses to read
   them, without changing any released family.
2. Give an observer a target-less handshake that names the remote-eligible
   reads, their closed result families per contract generation, the exact
   contract manifest digest and a static per-code error table.
3. Page `archive list` beyond 256 entries through a new closed family.
4. Publish the obligations of a polling read-only observer and the sensitivity
   of every field it may receive.

Non-goals:

- Any change to the Output v4 or Error v2 envelope identifiers or top-level
  fields, to an existing result family, to the selections of an existing
  command or code, or to the default generation. The enrolled Output v4 schema
  gains only the additive result branches that section 5 assigns.
- A daemon, listener, event stream, global workspace registry or worktree
  listing command. Gul enumerates the worktrees of its registered repositories
  with Git and probes each one.
- Any mutation, recovery, reset or removal reachable from an observer.
- A writer predecessor or cross-release read compatibility. Exact-manifest
  refusal stays; [DF-057](../deferred-feedback/README.md) records the deferred
  read-compatibility class.
- Correlation refs, which belong to XREFS.
- Changes to Gul, Dolgorae, the Aquarium plugin or any other repository.

## 4. Accepted design decisions and interfaces

### 4.1 Declared envelopes and registered mapping

Podway keeps `podway.output/v4` and `podway.error/v2` unchanged. An observer maps
them onto the shared read profile as follows.

| Profile concept | Podway source |
|---|---|
| Document schema | `result.schema` |
| Generation time | `generated_at` |
| Change marker | the pair `workspace.uuid` and `workspace.latest_workspace_sequence` |
| Data | `result` |
| Paging | `result.next_page_token`, with `total` and `truncated` where the family has them |
| Error code and retry | Native `code` and `exit_code` with the published static `retryable` and `action_class` |

An observer never forwards `message`, recovery recipes or `workspace.root`
across its remote boundary. From `details` it reads only the typed fields that
the observer specification in section 4.4 allowlists, such as
`actual_product_version`. ADR-0045 records this mapping and the observer
boundary. The existing contract-generation mechanism remains
Podway's only versioning mechanism for result families.

### 4.2 Read-profile handshake

A new target-less local read serves the handshake:
`podway version --json --read-schemas`. It emits Output v4 with the new closed
family `podway.read-profile-result/v1`. `--read-schemas` requires `--json` and
conflicts with `--identity`. `version --json` keeps its bytes.
`version --json --identity` keeps its family, fields and formatting. Its
`build_identity` tracks the new `contract_manifest_digest` through the existing
hash preimage, which includes `product`, `source_commit`, `version`, `target`
and `profile`.

The result carries:

- `product`, `version`, `contract_manifest_schema` and
  `contract_manifest_digest`, with the same values as the identity result;
- `envelopes`: the success and error envelope identifiers;
- `default_contract_generation`;
- `read_schemas`: one entry per `(route, command)` pair. `command` holds the CLI
  words, `target` is `worktree` or `none`, and `remote` reports eligibility.
  Each `variants` entry has `schema` and `selector_value`, with the latter set
  to integer `1` or `2` for the `contract_generation` selector, or `null` when
  both generations share the same result. `local_effects` declares lock use.
- `errors`: one entry per catalogued code with `exit_code`, `retryable` and an
  `action_class` from the interface set's vocabulary.

Only `WORKSPACE_BUSY` and `WORKSPACE_MAINTENANCE` take class `retry`. Revision,
attempt, selection and stale-token conflicts take class `refresh` and are never
resent unchanged. `MUTATION_OUTCOME_UNKNOWN` takes class `reconcile`.

Under R5-01 the published table sets `retryable: true` for the two `retry`
codes. The other 106 rows have `retryable: false`, including the fifteen with
native `retryable: true`. Gul uses the static table for same-request backoff.
`HISTORY_PAGE_TOKEN_STALE` keeps native exit code `4` and `retryable: true`.
Its published row uses exit code `4`, class `refresh` and `retryable: false`.

Snapshot reads declare `local_effects: ["lock"]` for the bounded native lease.
`integration show dolgorae` is a worktree-targeted Git/config read with
`local_effects: []`. Target-less reads also use `[]`. `doctor` and `workspace
show` are recorded in `legacy_local_reads` because they lack `result.schema`.
The non-enveloped CLI utilities and mutation dry-run previews are outside the
profile. ADR-0045 lists the 14 remote-eligible pairs, including the three
`status` selectors and the `archive list --limit` selector. Full
recorded item values and file-path inputs stay local.

The [canonical declaration](../../assets/specifications/read-profile-v1.json)
owns the read rows and each code's `action_class`. The contract manifest enrolls it.
`tools/verify_contracts.py` checks it against the command catalog, the
contract-generation declaration and the error catalog, so the handshake cannot
drift from the served contract.

Under R5-06 Gul runs `["version", "--json", "--identity"]` before
`["version", "--json", "--read-schemas"]`, using the registered absolute
binary path, `target: "none"` and a fixed neutral non-repository working
directory. The handshake uses `result.schema: "podway.read-profile-result/v1"`.
Both probes agree on `result.product`, `result.version`,
`result.contract_manifest_schema` and `result.contract_manifest_digest`, and
the digest also matches the operator-adopted pin. The handshake declares
`result.envelopes`, `result.default_contract_generation`, `result.read_schemas`
and `result.errors`. The interim read set applies only to the recognized
pre-PANEL `v0.2.19` digest matching the pin
(`sha256:5adf1b330eadafaf6f5e72f3741d0289c76a6d1753fb39a88ee0fd3ccae0c5ea`).
An unrecognized identity requires a complete, valid handshake and digest
parity. Development builds carrying Cargo version `0.2.19` with a new digest
fail closed as `incompatible` against the interim pin. Missing required reads
or a malformed handshake also fail closed as `incompatible`.

### 4.3 Paged archive list

`archive list --limit <N>` and `archive list --page-token <TOKEN>` select the new
closed family `podway.session-archive-list-result/v3`. A call with neither flag
keeps `podway.session-archive-list-result/v2` and its bytes. The declaration
uses `archive list --limit` as one row with `--page-token` as its continuation
selector.

- `--limit` accepts 1 through 64 and defaults to 32 when only a token is given.
- The result carries `total`, `truncated`, a nullable opaque `next_page_token`
  and `sessions` using the existing archive summary shape.
- Each page reads one admitted snapshot. The first page captures the maximum
  retained `archived_sequence`. All pages use that ceiling and the descending
  `(archived_at_ms, session_id)` keyset. Later archives stay outside the
  traversal even at a tied timestamp or after a clock step back. Purged rows
  are skipped even if they supplied the cursor or ceiling. `total` is the live
  count for that snapshot. A continuation is returned only when another row
  remains within the ceiling and keyset.
- The opaque token binds the workspace UUID, archive sequence ceiling, and
  keyset position. Refusals occur in this order:
  1. An invalid limit or malformed or oversized token fails before Store admission.
     Token decoding checks its canonical base64url encoding, payload version and
     length, both identities, and SQLite integer ranges. The ceiling is positive
     and an archive timestamp of zero is valid.
  2. Native workspace admission applies the explicit `--if-workspace-uuid` fence.
  3. A token for another workspace fails before archive or sequence comparison.
  4. A token ceiling above the snapshot's committed workspace sequence fails
     before archive rows are queried.
  The paging input refusals use `REQUEST_INVALID` with exit code 2 and
  `retryable: false`.
- The query uses existing Store columns.

### 4.4 Observer consumer contract

PANEL-004 publishes a new interface specification for read-only observers. It
records these obligations. Podway cannot enforce them because it has no
resident process; they are the terms on which polling is supported.

- Poll only while a view is visible. Run at most one Podway process per worktree
  and at most four overall.
- Use `status --compact` as the change probe. Poll the focused worktree every
  2 s or slower and every other listed worktree every 10 s or slower. Fetch
  `observe` and history only when the change marker moves.
- Pass `--timeout 250ms` on every poll.
- On `WORKSPACE_BUSY`, back off exponentially to 30 s. On
  `WORKSPACE_MAINTENANCE`, show a pending-maintenance state and poll every 30 s
  to 60 s.
- Select the worktree with an explicit absolute `--worktree` path and run with a
  sanitized environment.
- Keep the operator-adopted manifest digest pin and verify parity across both
  probes under section 4.2.

The specification also fixes how an observer presents typed states:

| Code | `action_class` | Presentation |
|---|---|---|
| `WORKSPACE_NOT_INITIALIZED`, `SESSION_NOT_FOUND` | `empty` | Empty state |
| `WORKSPACE_BUSY`, `WORKSPACE_MAINTENANCE` | `retry` | Busy; retry with backoff |
| `WORKSPACE_CONTRACT_MISMATCH`, `LEGACY_RUNTIME_STATE_UNSUPPORTED`, `WORKSPACE_SCHEMA_UNSUPPORTED` | `target_incompatible` | Store written by another Podway release |
| `NOT_A_GIT_WORKTREE`, `WORKTREE_GONE` | `target_missing` | Stale worktree registration |
| `WORKSPACE_STATE_UNREADABLE` | `operator_repair` | Unreadable; show the code only |
| `HISTORY_PAGE_TOKEN_STALE` | `refresh` | Restart paging from the first page |

Incompatibility is per worktree: one refused Store does not make Podway
unavailable for other worktrees.

The sensitivity table classifies every field of the remote-eligible families:

- identifiers, counters, revisions and timestamps: safe to display;
- task titles, reasons, goal text, blocker text and item projections: user
  content, rendered as escaped text;
- `workspace.root` and any argv: local paths that stay on the host;
- `mutation_templates`, `allowed_actions`, suggestions and recovery recipes:
  guidance for the executing agent, never executed and never rendered as
  controls by an observer;
- `message` and error details: diagnostics that are never forwarded.

An observer displays Podway's counters, decision entries, remaining budgets and
readiness as given and never derives, sums or resets them. The specification
also records Gul as the host of the human operations console and the carried
views listed in section 2.

## 5. Failure handling and compatibility boundaries

- Every Task that changes a canonical asset changes the contract manifest
  digest. Stores written by the previous release are then refused, as for every
  release today. PANEL adds no predecessor and no migration.
- Released closed families never change. Each new shape is a new family:
  `podway.read-profile-result/v1` and `podway.session-archive-list-result/v3`.
  Their schemas are registered before they are served.
- The Output v4 envelope keeps its identifier, its top-level fields and every
  existing result branch. PANEL-001 adds to the enrolled Output v4 schema only
  the result branches that admit the two new families: the `--read-schemas`
  alternative of `version` and the flag-selected alternative of `archive list`.
  Earlier features added result branches the same way. ADR-0045 records the
  additions, and complete new and existing envelopes validate against the
  enrolled schema.
- Flagless `archive list` and `version --json` keep their current bytes for the
  same inputs. `version --json --identity` keeps its family, fields and
  formatting. Its `contract_manifest_digest` and dependent `build_identity`
  report the new contract identity as described in section 4.2.
- Reads stay write-free. No Task adds a read side effect, a background process, a
  network call or a user-global file.
- The handshake is bounded by the existing 1,048,576-byte output ceiling and
  fails closed when a result would exceed it.
- The legacy and writer-mismatch refusals keep their codes, exits and
  retryability.
- Stop and report instead of improvising when the cited interface revision
  contradicts sections 4.1 through 4.4, when a design would require a second
  envelope or a new contract generation, or when a catalogued `retryable` value
  would have to change.

## 6. Roadmap ownership, dependencies, and traceability

PANEL has no unfinished prerequisite. Its Tasks run in numeric order.
[XREFS](../roadmap/README.md#xrefs-session-correlation-refs) depends on
completed PANEL because its read joins the read-profile declaration.

| Task | Owns |
|---|---|
| `PANEL-001` | ADR-0045; requirement text; registered schemas for the read profile and the paged archive list, with their Output v4 result branches; the canonical read-profile declaration and its verifier check |
| `PANEL-002` | Section 4.3 in Store, Engine and CLI |
| `PANEL-003` | Section 4.2 in Protocol and CLI |
| `PANEL-004` | Section 4.4 specification, sensitivity table and runtime skill guidance |
| `PANEL-005` | Integrated qualification and closeout preparation |

External prerequisites are owned elsewhere and are not Podway Tasks: the cited
interface set in the Gul repository, and Gul's adapter, pinning and worktree
enumeration. PANEL's Tasks need only the cited interface revision.

PANEL's closeout retires this dossier after every reference has a durable
owner. The XREFS dossier links to the roadmap and to durable authorities for
PANEL's outcomes, never to this file.

### Review items for first Tasks

An independent review of the registration raised these items. The owning Task
settles each one and updates this dossier before implementation. IDs are the
review's own.

| Review ID | Item | Owning Task | Open Master question |
|---|---|---|---|
| R5-01 (R1-06, R2-22) | ADR-0045 fixes the published retry bit by class, preserves the native catalog and records the two representations of `HISTORY_PAGE_TOKEN_STALE`. | `PANEL-001` | None |
| R5-06 (R1-21, R2-21) | ADR-0045 fixes both target-less probe vectors, the handshake field paths, the exact pre-PANEL fallback and the operator pin rules under Rev 1.5.0. | `PANEL-001`, served by `PANEL-003` | None |
| R5-08 | Section 4.3 binds the first page's archive sequence ceiling using the existing `archived_sequence` column. Tests cover a later archive at the same timestamp and after a clock step back, along with purge during traversal. | `PANEL-002` | None |

## 7. Verification and release acceptance

Each Task defines its focused regression tests before implementation and passes
`make test` before review. In addition:

- PANEL-001 passes `make contract-manifest` review and
  `tools/verify_contracts.py` with the new families and declaration enrolled.
- PANEL-002 proves page boundaries, equal-timestamp ordering, archival and purge
  between pages, token refusal and byte-identical flagless output.
- PANEL-003 proves that every catalogued read and error code appears exactly
  once, that `version --json` is byte-identical at a fixed version, and that
  the identity result keeps its schema and formatting while its digest equals
  the enrolled manifest and its `build_identity` binds that digest.
- PANEL-005 runs an isolated two-process check: an observer polling at the
  section 4.4 limits beside an active writer leaves writer outcomes and Store
  bytes unaffected and sees only the documented typed states.

Development completion establishes no release. Release, installation, consumer
activation and any target release need separate owner authorization.

## 8. References

- [ADR-0038: Remove the Daemon](../architecture-decision-records/0038-remove-the-daemon.md)
- [ADR-0039: Opt-in Contract Generations](../architecture-decision-records/0039-opt-in-contract-generations.md)
- [ADR-0040: Deprecation in the Changelog](../architecture-decision-records/0040-deprecation-in-changelog-changed-section.md)
- [CLI Specification](../specs/interfaces/cli-specification.md)
- [JSON Contract](../specs/interfaces/json-contract.md)
- [Errors and Exit Codes](../specs/interfaces/errors-and-exit-codes.md)
- [Automation Client Contract](../specs/interfaces/automation-client-contract.md)
- [SQLite Model](../specs/storage/sqlite-model.md)
- [Transactions, Concurrency, and Idempotency](../specs/storage/transactions-concurrency-and-idempotency.md)
- [Security and Trust](../specs/operations/security-and-trust.md)
- [Goals and Non-Goals](../specs/product/goals-and-non-goals.md)
- [ADR-0045: Declare the Cockpit Read Profile](../architecture-decision-records/0045-declare-the-cockpit-read-profile.md)
