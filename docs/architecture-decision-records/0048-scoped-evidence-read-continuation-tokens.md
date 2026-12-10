# ADR-0048: Settle the Scoped Evidence Read Continuation Contract

- Status: Accepted
- Date: 2026-12-10
- Acceptance date: 2026-12-10
- Acceptance owner: Master, choosing to settle the shipped behavior for `v0.2.20` post-publication release-QA finding `QA-PANEL-F01` during `v0.2.21` correction work
- Delivery owner: none; this record settles behavior shipped since `v0.2.18` and changes no code, canonical asset, read profile or Store layout
- Supersedes in part: [ADR-0024](0024-bounded-evidence-scale-and-paged-read-back.md), only the continuation-token format and the stale and exhausted token refusals, and only for the Procedure v3 scoped `evidence.read` route (`podway.scoped-evidence-read-result/v1`)
- Preserves: [ADR-0024](0024-bounded-evidence-scale-and-paged-read-back.md) (every other bounded-evidence and paging decision), [ADR-0038](0038-remove-the-daemon.md), [ADR-0044](0044-versioned-execution-groups.md) (decision 6), [ADR-0045](0045-declare-the-cockpit-read-profile.md)

## Context

ADR-0024 accepted `evidence.read` with an opaque token of at most 256 base64url
characters. Its binary payload binds a version byte, the session, consumer
attempt, source attempt, item, complete-value digest and logical offset. A
changed bound snapshot fails retryably with `EVIDENCE_PAGE_TOKEN_STALE`, an
offset at or past the logical end fails with `EVIDENCE_PAGE_TOKEN_EXHAUSTED`,
and malformed, oversized, cross-session and wrong-binding tokens fail as
`REQUEST_INVALID`. `V2SCL` implemented that contract for the Procedure v2
writer and its `podway.evidence-read-result/v1` family.

The ADR-0044 cutover, shipped in `v0.2.18`, moved the CLI `evidence read`
route to the Procedure v3 scoped Engine read. Its closed result is
`podway.scoped-evidence-read-result/v1`. The read pages current evidence
through the same bounded paginator as the retained history reads from
ADR-0044 decision 6, so it issues the history continuation token and uses the
history refusals instead of the ADR-0024 token and codes. The
[canonical result schema](../../assets/schemas/scoped-evidence-read-result-v1.schema.json)
pins that token pattern. The
[command catalog](../../assets/specifications/command-catalog.yaml) binds the
route only to the scoped family, and the
[read profile](../../assets/specifications/read-profile-v1.json) declares the
route with that family.

The `v0.2.20` release QA found that the JSON, error and CLI specifications
still described the ADR-0024 token and codes for the current route. ADR-0044
decision 6 already requires the current-only `evidence.read` semantics to be
preserved. Those semantics are unchanged: the read is limited to the current
consumer and a declared reference, pages are bounded and report totals and
truncation, and tokens are bound to identity. The remaining question is which
token format and refusal codes apply to the scoped route.

## Decision

For the Procedure v3 scoped `evidence.read` route:

1. **Token format.** `next_page_token` is null on the terminal page. Otherwise
   it is a string matching `^sha256:[0-9a-f]{64}:[0-9a-f]{16}$`: a binding
   digest, then the next logical offset as 16 lowercase hexadecimal digits.
   The binding is the SHA-256 digest of canonical JSON over these values:
   - the result schema, workspace UUID and session ID;
   - the digest of the retained session snapshot content;
   - the session location (`current`) and session revision;
   - the evidence selection: consumer attempt, source selector, source
     attempt, item ID, item revision and complete-value digest.

   Callers treat the token as opaque. It is not an authentication or
   authorization credential. On every read, the Engine recomputes the binding
   from the current authoritative snapshot.
2. **Stale binding.** A well-formed token whose binding differs from the
   recomputed binding fails with `HISTORY_PAGE_TOKEN_STALE`: exit 4,
   `retryable: true`, empty closed details and no state change. A change to
   any bound value, including a session revision advance, makes an earlier
   token stale. The client restarts paging from the first page with fresh
   state. The read profile classifies the code as `refresh`.
3. **Exhausted offset.** A well-formed, currently bound token whose offset is
   at or past the logical end of the value fails with `REQUEST_INVALID`:
   exit 2, not retryable and no state change. The Engine never issues such a
   token.
4. **Malformed token.** A token that does not match the pattern, or whose
   offset is zero, fails with `REQUEST_INVALID`, exit 2, with no state change.
5. **Mismatched bindings are not distinguished.** The binding is a one-way
   digest, so the Engine cannot tell a token issued for another workspace,
   session, route, item or selection from one whose bound snapshot changed
   later. Every well-formed token whose binding does not match takes
   decision 2. For this route, this replaces ADR-0024's `REQUEST_INVALID`
   classification of well-formed cross-session and wrong-binding tokens.
6. **Order.** The Engine checks, in this order:
   1. the supplied workspace UUID, during ordinary workspace resolution;
   2. the session fence, the running consumer attempt and the
      consumer-attempt fence;
   3. current-evidence availability (`EVIDENCE_NOT_AVAILABLE`);
   4. the token: syntax, then binding, then offset.

## Unchanged decisions

- The rest of ADR-0024 still governs:
  - the scale envelope;
  - how `evidence.read` selects and fences what it reads;
  - page bounds: at most 256 KiB of encoded page data within a response of
    at most 320 KiB, with text pages ending at Unicode scalar boundaries and
    list pages at entry boundaries;
  - one terminal page for scalar items;
  - the metadata-only observation guidance;
  - bound-failure reporting;
  - `EVIDENCE_NOT_AVAILABLE` and `ATTEMPT_CONTENT_LIMIT_EXCEEDED`.
- ADR-0044 decision 6 is preserved.
- `EVIDENCE_PAGE_TOKEN_STALE` and `EVIDENCE_PAGE_TOKEN_EXHAUSTED` stay in the
  [error catalog](../../assets/specifications/error-codes.json) with their
  detail schemas. They also stay in the read-profile `error_actions`, as
  `refresh` and `fix_request`. Their only producer is the Engine's Procedure
  v2 evidence projection: `project_evidence_read_v1` and the typed
  `DirectReadCommandV1::Evidence` read. That projection returns
  `podway.evidence-read-result/v1` with the ADR-0024 base64url token, and
  `output-v4` still admits that family for `evidence.read`. The shipped CLI
  never constructs that read, so no CLI route emits either code.
  ADR-0024's token and refusal decisions still describe the legacy
  projection. Retiring the codes, the legacy family or the token type would
  be a separate contract change, which this ADR does not make.

## Rejected alternatives

- Moving the scoped route to the ADR-0024 base64url token and
  `EVIDENCE_PAGE_TOKEN_*` codes. This would break the canonical schema pattern
  and route shape that have shipped since `v0.2.18`. It would also split the
  paginator that the scoped route shares with the retained history reads.
- Mapping only the scoped route's exhausted and mismatched tokens to
  `EVIDENCE_PAGE_TOKEN_EXHAUSTED` and `EVIDENCE_PAGE_TOKEN_STALE`. This would
  change error mapping, details and tests during a correction release, for
  refusals that callers already handle through `REQUEST_INVALID` and the
  `refresh` class.
- Leaving the specifications on the ADR-0024 description. The implementation
  and the canonical schema would keep contradicting normative text.

## Consequences

- The [JSON contract](../specs/interfaces/json-contract.md#evidence-paging),
  [error specification](../specs/interfaces/errors-and-exit-codes.md#bounded-input-and-evidence-failures),
  [CLI specification](../specs/interfaces/cli-specification.md#evidence-reads)
  and [automation client contract](../specs/interfaces/automation-client-contract.md#bounded-evidence-scale-and-paging-aut-evr-001008)
  describe the scoped route by this record. They label the ADR-0024 token and
  codes as the legacy Procedure v2 projection.
- Executable proof:
  - The CLI checks
    `e2e_v2dfc007_runtime_cli::evidence_continuations_preserve_unicode_pages_and_rework_invalidates_old_tokens`
    and
    `e2e_v2dfc007_runtime_cli::scoped_evidence_read_refuses_exhausted_offsets_and_stales_foreign_bindings_without_effect`
    pin the token pattern, the stale, exhausted and malformed refusals, and
    the absence of effects.
  - The Engine unit test
    `successor_execution::history::tests::continuation_rejects_each_changed_identity_at_the_same_revision`
    pins that a changed workspace or session at the same revision makes a
    well-formed token stale.
- No code, schema, catalog, read profile, manifest digest or Store change
  follows from this record.
