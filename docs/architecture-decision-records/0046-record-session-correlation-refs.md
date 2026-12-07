# ADR-0046: Record Session Correlation Refs

- Status: Accepted
- Acceptance authority: Master delegated ADR-0046 acceptance in the XREFS Execution Envelope at `2026-12-07T21:28:31+09:00`.
- Delivery owners: [XREFS](../roadmap/README.md#xrefs-session-correlation-refs)
- Extends: [ADR-0045](0045-declare-the-cockpit-read-profile.md) (adds `session.context` to the remote-eligible read allowlist once served by `XREFS-005`)
- Shared interface: Gul (`irootkernel/gul`), `docs/aquarium-interfaces/README.md`, Aquarium Interface Set v1, Rev 1.5.0 (D51, R1-26), commit `2f75708eacd933c62acf1fbc62af95309bfbb529`

## Context ref grammar, bounds and merge

A context ref is an attribution hint, never authority. Podway validates only the
grammar, character set and byte bounds from Aquarium Interface Set v1 (D10,
D13, D25 and R1-26). It never resolves a foreign ref, reads Git `HEAD`, computes
`aq:git:repo` or `aq:git:worktree`, filters queries by ref or takes workflow
decisions from recorded refs.

Every ref has the form `aq:<tool>:<kind>:<native-id>` and must match:

```text
^aq:[a-z][a-z0-9]{0,31}:[a-z][a-z0-9-]{0,31}:[A-Za-z0-9][A-Za-z0-9._-]{0,186}$
```

Bounds and merge order:

- A session records at most 16 refs. Each ref is at most 256 bytes.
- The serialized `AQUARIUM_CONTEXT` value is bounded to 4,096 raw bytes,
  counted before UTF-8 validation or JSON parsing, including whitespace and
  separators.
- Explicit `--context-ref` values come first in argv order, followed by ambient
  refs from `AQUARIUM_CONTEXT` in their given order. Duplicates are removed,
  keeping the first occurrence.
- Explicit inputs fail closed: more than 16 explicit `--context-ref` flags or
  any malformed or oversize explicit ref fails with exit-2 `REQUEST_INVALID`
  before workspace access.
- Ambient inputs fail open: ignore the entire `AQUARIUM_CONTEXT` value if it
  exceeds 4,096 raw bytes, contains invalid UTF-8 or JSON, is not a top-level
  JSON object, does not set `v` to the exact integer `1`, or omits `refs` or
  sets `refs` to `null` or a non-array value. Unknown top-level keys are
  ignored.
- Within a valid ambient `refs` array, drop non-string elements, entries that
  fail the grammar or 256-byte limit and unique ambient entries beyond the
  sixteenth merged slot individually. Podway applies no redaction rules of its
  own, so grammar and byte bounds are the complete ref filter.

Podway declares three native ref forms for other tools to record:
`aq:podway:session:<uuid>`, `aq:podway:attempt:<uuid>` and
`aq:podway:group-execution:<uuid>`. All three are worktree-local; an observer
keys them by `workspace.uuid`, which changes on workspace reset.

Crate ownership keeps environment access out of the domain and persistence
layers: `podway-core` owns the pure ref value type and bounds, `podway-protocol`
owns bounded decoding of `AQUARIUM_CONTEXT` and validation of the context read
family, and `podway-cli` alone reads `AQUARIUM_CONTEXT` and passes merged refs
through the typed Direct request. Engine and Store remain
environment-independent.

## Identity exclusion and ambient diagnostic channel (D11, R5-09)

Explicit and ambient refs are excluded from every operational identity and
digest surface under D11. Refs never enter:

- canonical request identity or idempotency keys;
- Procedure, session, receipt or record digests;
- the operational journal;
- mutation templates, recovery recipes, guidance text or delegation packages.

Because refs are outside canonical request identity, an exact retry with
different explicit or ambient refs replays the original committed success
envelope and leaves the first recorded refs in place without conflict.

Under R5-09, the ambient diagnostic channel on `start` is `stderr`, never
`warnings[]`, in both human and JSON output modes, as recorded in the
[CLI specification](../specs/interfaces/cli-specification.md#output-and-exits).
`podway-cli` reads `AQUARIUM_CONTEXT` once per non-dry-run `start` invocation
after explicit `--context-ref` validation succeeds and before workspace
dispatch, including on exact replay, refused starts and interactive
continuations; `start --dry-run` and pre-dispatch explicit-ref or syntax
failures never read it. Whenever `AQUARIUM_CONTEXT` is ignored as a whole or
any ambient entry is dropped, `start` proceeds and writes exactly one bounded
diagnostic line to `stderr`, even under `--json` or `--quiet`. That line is
fixed Podway-owned text, optionally with counts or a closed reason code, and
never contains a ref value, ambient bytes or raw parser text. Keeping ambient
diagnostics out of `warnings[]` preserves byte-identical stdout on exact replay
in both retry directions: a first attempt with invalid ambient input replayed
with valid ambient input, and a first attempt with valid ambient input replayed
with invalid ambient input.

## Recording across start branches (R5-10)

`start` is the only recording verb and accepts repeatable `--context-ref <REF>`.
Every other command rejects `--context-ref` with exit-2 `REQUEST_INVALID`.

Under R5-10, every successful session-creating `start` branch records the merged
refs on the newly created session in the same transaction, immutable afterwards:

- plain `session.start` with no existing current session;
- `session.start` auto-archiving a disposed terminal current session;
- `session.start_replace` with `--on-existing preserve` or
  `--on-existing delete`;
- interactive `start` resolutions that create a replacement session (including
  interactive dispose-and-archive of an undisposed terminal session, which
  dispatches `session.start_replace` without `--on-existing`).

Refs attach only to the newly created session. An archived predecessor keeps its
own previously recorded refs unchanged. `start --dry-run` (plain, fenced or
policy) validates explicit `--context-ref` values fail-closed before workspace
access and neither reads `AQUARIUM_CONTEXT` nor records refs. The `start` result
family and its serialized bytes remain unchanged.

## Store generation 17

Persisting session refs changes the enrolled Store DDL, so XREFS-003 introduces
Store generation 17 (`PRAGMA user_version = 17`) with its own canonical DDL
asset (`assets/specifications/sqlite-v17.sql`). Refs are stored in
session-scoped rows outside every record digest, survive session archival and
are removed with their session by replacement deletion
(`start --on-existing delete`), session reset, archive purge, runtime reset and
workspace removal.

Generation 17 declares no predecessor and performs no migration. Stores of
generations 1 through 16 are refused before SQLite admission, recovery or
shared-memory creation, preserving existing refusal codes, exits and
retryability under [ADR-0038](0038-remove-the-daemon.md). Only a separately
authorized release may declare a writer predecessor.

## Session context read, sensitivity and capability signal (R5-05, R5-11)

The read route `session.context`, invoked as
`context show [--session <UUID> [--archived]]`, returns the closed
`podway.session-context-result/v1` family in both contract generations. Without
`--session` it reads the current session. Output v4 keeps its identifier,
top-level fields and all existing branches, adding only the `sessionContext`
branch (`command: "session.context"`, required `workspace`, prohibited
`session`, result `urn:podway:schema:session-context-result:v1`).

The result carries `schema`, `workspace`, `session`, `session_location`
(`current` or `archived`), `session_ref` (`aq:podway:session:<session>`) and
`context_refs` (up to 16 unique valid refs in stored order). The read is
write-free, accepts the ordinary optional workspace and session fences, stays
within the existing 1,048,576-byte output ceiling and is remote-eligible
(extending the remote-eligible allowlist in
[ADR-0045](0045-declare-the-cockpit-read-profile.md) when `XREFS-005` enrolls
the route).

Under R5-05, native `podway.session-context-result/v1` returns exact stored
refs. Observers must classify `context_refs` outside the safe display identifier
class and withhold handle-bearing foreign refs (for example
`aq:haepari:lock-request:<request-id>`) from remote projections, keeping those
entries host-only on the Mac.

Under Aquarium Interface Set v1 (sections 7.6 and 12), recorded context refs
must never be forwarded to a model provider or loaded into a model prompt,
including through tool outputs shown to a model. Podway itself sends no model
prompts and serves no MCP tool responses; `context show` exists for read-only
observers and human operators, and Podway's runtime skill (updated in
`XREFS-005`) must not direct agents to load stored refs into model context.

Under R5-11, the producer capability signal for `--context-ref` and
`context show` is the presence of `(route: "session.context", command: "context show")`
in `podway version --json --read-schemas`. XREFS-005 enrolls that row in the
[read-profile declaration](../../assets/specifications/read-profile-v1.json)
once the route is served. Callers check the handshake before passing
`--context-ref` so older binaries do not reject the flag as a usage error.

XREFS-001 registers `podway.session-context-result/v1` and the Output v4
`sessionContext` branch ahead of CLI delivery. It serves no new CLI flags or
routes and leaves `read-profile-v1.json` active `read_schemas` unchanged at 35
entries.
