# TODO and Adopted Design Dossiers

This directory owns planning documents for work that is not complete. Every
`TODO-*.md` file declares either `Candidate` or `Adopted`. Completed work does not
remain in this directory.

## Candidate documents

A candidate has not entered the active roadmap. It contains:

1. Context
2. Goal
3. Non-goals
4. Rough Scope
5. Open Decisions
6. Roadmap Promotion Conditions
7. References

A candidate does not contain task status, implementation order, completion
evidence, or normative product behavior. Promotion requires resolving its
material decisions and registering the adopted work in the active roadmap.

### Research candidates

A candidate whose purpose is to preserve investigation results may additionally
contain a research baseline date, an external landscape survey, a ledger of
preferred and rejected directions, illustrative non-contractual sketches, risks,
and experiment questions. It declares `Dossier type: research and design
candidate` in its status block.

The additional material is subject to the same authority limit as the rest of the
document. A preferred direction is a record of what an investigation favored, not
a decision the product has taken, and an illustrative sketch must be marked
non-contractual where it appears. External comparisons are snapshots and must
carry the date on which they were reviewed.

A research candidate must still satisfy the seven-part structure above, and its
promotion conditions must state which of its recorded preferences require an
accepted ADR before they bind anything.

## Adopted design dossiers

An adopted dossier is the authoritative, decision-complete implementation plan
for one unfinished roadmap epic or for one release program composed of a closed
set of related epics. It contains:

1. Status and authority
2. Verified context and evidence
3. Goals, non-goals, and scope
4. Accepted design decisions and interfaces
5. Failure handling and compatibility boundaries
6. Roadmap ownership, dependencies, and traceability
7. Verification and release acceptance
8. References

The active roadmap remains the sole owner of task order and status. A dossier may
map requirements to roadmap task IDs, but it must not maintain a competing status
table. Specifications, accepted ADRs, and canonical machine assets remain the
sources of truth for implemented behavior; a dossier records intended changes
until the owning task updates those sources.

A release-program dossier must name its release target, enumerate every owning
epic, define their dependency graph, and map each epic's tasks independently. It
must not use the release-program identifier as a synthetic epic or task prefix.

## Lifecycle

- Keep an adopted dossier here while any task in its owning epic is incomplete.
  A shared release-program dossier remains while any consumer epic is unfinished
  or canonically references it. Each intermediate closeout replaces only its own
  links and promotes its own outcomes; only the last accepted consumer may retire
  the dossier/index entry after all references and durable owners are settled.
- When only part of a candidate is adopted, promote only the selected findings
  into their actual roadmap tasks. Retain unselected findings under a continuing
  candidate owner; extracting a bounded adopted dossier can leave the original
  candidate for the remainder. Do not implicitly adopt or resolve the rest.
- Before converting or deleting a candidate or adopted dossier, preserve the
  full details of every still-open DF entry in its continuing candidate or
  independent register entry and update all references. Each Open entry keeps
  one detailed owner, including its source, rationale and revisit condition;
  duplicate detail tables and a second status authority are unnecessary.
  Promotion closes the selected deferral, not implementation or acceptance;
  the roadmap alone owns those states. Partial promotion leaves every unselected
  entry Open under its continuing detailed owner.
- Update the dossier before implementation when a material design decision
  changes. During implementation, promote every lasting decision and behavior to
  its proper durable authority: accepted ADRs, canonical machine assets,
  specifications, architecture, implementation tips, examples, and roadmap
  evidence as applicable.
- After the owner accepts the exact closeout candidate and before marking the
  epic complete, replace every roadmap and documentation link
  to the dossier with the appropriate durable authority, remove the dossier from
  this index, and delete its `TODO-*.md` file. For a shared dossier, apply this
  deletion only at the last-consumer boundary above. No completed behavior, rationale,
  operational tip, compatibility boundary, or verification claim may exist only
  in the deleted dossier.
- Do not move a completed TODO dossier into `docs/roadmap/archive/`. That directory
  is reserved for compacting historical roadmap records when the active roadmap
  becomes too large; it is not a TODO completion destination.
- Do not bind executable evidence to a temporary TODO path. Do not leave generated
  reports, logs, mutable qualification receipts, or temporary plans here.

## Current adopted dossiers

- The [standalone directory workspaces dossier](TODO-podway-standalone-directory-workspaces.md)
  records the design for
  [DIRWS](../roadmap/README.md#dirws-standalone-directory-workspaces): opt-in
  standalone non-Git directory workspaces (`ADR-0047`, Store generation 18),
  ordered after completed XREFS.
- The [session correlation refs dossier](TODO-podway-session-correlation-refs.md)
  records the design for
  [XREFS](../roadmap/README.md#xrefs-session-correlation-refs): correlation refs
  recorded on a session at `start`.
- The [execution-group continuation dossier](TODO-podway-continuation-groups.md)
  records the shared design for
  [FRAME, GROUP, TRACE and ADOPT](../roadmap/README.md#execution-group-continuation-program).
  The roadmap records all four Epics as complete and links to their delivered
  outcomes. [ADR-0044](../architecture-decision-records/0044-versioned-execution-groups.md)
  and [PROOF](TODO-podway-graph-evolution-feasibility.md) still reference the dossier.

## Related candidates

These two documents group possible epic scopes. Their working labels reserve
no roadmap identifiers and establish no task order or implementation commitment.
Each remains `Candidate`; adoption requires closing its decisions and registering
bounded work in the active roadmap. Existing-interface guidance was delivered by
CALLS; AGENT delivered batches and returned observations.

Select work from a concrete product need and each finding's revisit condition.
These groupings are not two sequential implementation commitments.
Independent improvements do not wait for the entire PROOF program. A selected
scope carries its applicable correctness and verification obligations; grouping
does not waive them.

| Working label | Candidate | Proposed outcome | Source feedback |
|---|---|---|---|
| Future executor qualification | [Executor integration](TODO-podway-executor-integration.md) | Real adapter and selected-build qualification beyond the bounded INTEG readiness work | Existing real executor candidate |
| PROOF | [Graph evolution feasibility](TODO-podway-graph-evolution-feasibility.md) | S1-S6 coordination research and the unperformed S7 comparison. The [adopted continuation scope](../roadmap/README.md#execution-group-continuation-program) is complete through FRAME, GROUP, TRACE and ADOPT. | Existing graph and continuation research |

The WEBUI operations-console candidate was retired on 2026-11-29. The owner
selected Gul as the host of the human operations console, so Podway adds no Web
host or listener. The [observer consumer contract](../specs/interfaces/observer-consumer-contract.md#console-and-paging)
carries its views forward without mutation controls. The candidate owned no
deferred-feedback entry.

The [deferred-feedback register](../deferred-feedback/README.md) retains each
feedback ID and source. Candidate-owned details live in the linked candidate;
grouping alone does not resolve a deferral or populate its promoted task.
CNTRT's three selected entries retain their original details and implemented
regression owners in [durable testing guidance](../implementation-tips/testing.md#cntrt-feedback-traceability).
DF-026, DF-028, DF-045 and DF-050 retain their full independent entries there.

## Supporting research notes

The `references/` documents preserve dated research, rejected alternatives,
illustrative models, risks and unresolved implementation questions. They are
non-normative supporting material for PROOF, not additional epic candidates,
adopted dossiers or competing experiment plans. The dated continuation adoption
amendment links the selected owner-directed design; it does not convert research
hypotheses into empirical results. Future designs must revalidate
external comparisons and obtain accepted authority for any product change.

- [Graph engineering research](references/graph-engineering-research.md)
- [Continuation generations research](references/continuation-generations-research.md)
