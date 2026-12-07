# ADR-0045: Declare the Cockpit Read Profile

- Status: Accepted
- Acceptance authority: Master delegated ADR-0045 acceptance in the PANEL Execution Envelope at `2026-12-05T18:16:58+09:00`.
- Delivery owners: [PANEL](../roadmap/README.md#panel-cockpit-read-profile)
- Extended by: [ADR-0046](0046-record-session-correlation-refs.md) (adds `session.context` to the remote-eligible read allowlist once served by `XREFS-005`)
- Shared interface: Gul (`irootkernel/gul`), `docs/aquarium-interfaces/README.md`, Aquarium Interface Set v1, Rev 1.5.0 (D51), commit `2f75708eacd933c62acf1fbc62af95309bfbb529`

## Native envelopes and observer boundary

Podway declares its native `podway.output/v4` and `podway.error/v2` envelopes
under D7, D8, D16–D18 and D23 as amended by D51. Gul invokes the same-user CLI.
Gul owns discovery, authorization, scheduling and remote rendering. Podway's
write-free reads stay worktree-local, with bounded native lock admission where
needed. The observer has no mutation, recovery or executor controls.

| Observer field | Native source |
| --- | --- |
| `schema` | `result.schema` |
| `generated_at` | `generated_at` |
| `source.revision` | `<workspace.uuid>:<workspace.latest_workspace_sequence>` |
| `source.sequence` | `workspace.latest_workspace_sequence` |
| `data` | `result` |
| `page.next_cursor` | `result.next_page_token` |

Only fields admitted by Gul's read ID and schema-specific DTO allowlist can
cross the remote boundary. Native page tokens stay on the Mac, where Gul
manages continuation. Remote errors expose `code`, `class` and the static
`retryable` bit. Native error text, detail diagnostics, paths and recovery argv
stay on the Mac.

## Closed declaration and remote reads

The [canonical declaration](../../assets/specifications/read-profile-v1.json)
binds each typed row to a unique `(route, command)`. Under D51 and R1-34 a read
has exactly `command`, `route`, `target`, `remote`, `local_effects`, `selector`
and `variants`. Each variant has exactly `schema` and `selector_value`. With
`selector: "contract_generation"`, use one shared `null` variant or one
variant for each integer generation `1` and `2`. Gul selects generation `2`
explicitly and admits only schemas common to the matching variants and its own
registered read ID. Podway's documented default remains generation `1`.

`read_schemas` covers the closed results of executable `query` and `static`
catalog entries, including flag-selected families. `reserved_read_schemas`
covers the two registered families pending their delivery Tasks. `doctor`
and `workspace show` emit Output v4 without `result.schema` and belong to
`legacy_local_reads`, each with `target: "worktree"` and
`local_effects: ["lock"]`. In `--json` mode, `help`, `completions` and
`__complete` emit generic Output v4 payloads without a closed `result.schema`.
Interface Set v1 §6.4 excludes these utilities and both legacy local reads
from the typed read profile. Bare `version --json` is also outside the
profile. `start --dry-run` and `reset --dry-run` are previews of mutation
routes. Worktree snapshot reads declare `local_effects: ["lock"]`.
Target-less reads and the Git/config-only `integration show dolgorae`
declare `local_effects: []`. The profile's `procedure format` read excludes
`--write`.

These 14 `(route, command)` pairs are remote-eligible in the profile. The
reserved row becomes dispatchable when PANEL-002 serves it.

| Route | Command |
| --- | --- |
| `group.list` | `group list` |
| `group.prior_work` | `group prior-work` |
| `group.show` | `group show` |
| `history.attempts` | `history attempts` |
| `history.blockers` | `history blockers` |
| `history.dag` | `history dag` |
| `history.goal_revisions` | `history goal-revisions` |
| `session.archive_list` | `archive list` |
| `session.archive_list` | `archive list --limit` (reserved) |
| `session.archive_show` | `archive show` |
| `session.observe` | `observe` |
| `session.status` | `status` |
| `session.status` | `status --compact` |
| `session.status` | `status --verbose` |

All other typed rows are local-only. `history item`, for example, exposes
full recorded values for local consumption.

## Static error table (R5-01)

The published `errors[]` joins each catalogued code and its native exit code
to the declaration's `action_class`. The published `retryable` is true only
for class `retry` (`WORKSPACE_BUSY` and `WORKSPACE_MAINTENANCE`). Gul uses
that class for unchanged requests after backoff. Error v2 bodies and the
native error catalog keep their existing bits, including the 15 other codes
whose native bit is true. `DELEGATION_BINDING_MISMATCH` maps to `refresh`
because the supplied execution identity disagrees with the current declaration
or package. Refreshing the declaration and package lets the caller reassess the
binding before attempting any further action with that identity.

| `HISTORY_PAGE_TOKEN_STALE` source | `exit_code` | `action_class` | `retryable` |
| --- | --- | --- | --- |
| Native Error v2 body | `4` | Absent | `true` |
| Published static row | `4` | `refresh` | `false` |

The observer restarts history paging from the first page with fresh state.

## Identity, handshake and reserved results (R5-06)

With the registered absolute binary path, Gul probes
`["version", "--json", "--identity"]` first. It then uses
`["version", "--json", "--read-schemas"]` for the handshake when required.
Both commands have `target: "none"` and run in a fixed neutral non-repository
working directory without a target flag. Both use Output v4. The first returns
`result.schema: "podway.version-result/v2"`. The second is reserved as
`result.schema: "podway.read-profile-result/v1"` for PANEL-003.

The two results agree on `result.product`, `result.version`,
`result.contract_manifest_schema` and `result.contract_manifest_digest`.
The digest must also match the operator-adopted pin. The handshake declares
`result.envelopes`, `result.default_contract_generation`, `result.read_schemas`
and `result.errors`. The interim registered read set is available only for the
exact pre-PANEL `v0.2.19` identity with digest
`sha256:5adf1b330eadafaf6f5e72f3741d0289c76a6d1753fb39a88ee0fd3ccae0c5ea`
matching the operator pin. Any other identity requires a complete, valid
handshake and digest parity. Gul treats a missing or malformed handshake,
missing required reads or a pin mismatch as `incompatible`.

The identity result keeps its schema, fields and formatting. Its
`build_identity` tracks `contract_manifest_digest` through the existing hash
preimage, which also includes `product`, `source_commit`, `version`, `target`
and `profile`.
Development builds on `main` that still carry Cargo version `0.2.19` have a
different manifest digest and fail closed as `incompatible` against Gul's
interim pin. Updating the pin still requires the post-PANEL handshake.

PANEL-001 registers closed Output v4 branches for the target-less handshake and
for the worktree-scoped `podway.session-archive-list-result/v3`. The latter
uses `archive list --limit` as its declaration row and `--page-token` as its
continuation selector. It carries `total`, `truncated`, a nullable
`next_page_token` and up to 64 existing archive summaries. PANEL-002 serves
this family when a paging flag is present. Flagless `archive list` retains
v2, and `version --json` retains its compact summary. PANEL-001 leaves CLI
dispatch and the native error catalog as delivered. The Store keeps its exact
writer-manifest policy under [ADR-0038](0038-remove-the-daemon.md).
