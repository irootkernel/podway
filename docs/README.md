# Contributor Documentation

This directory is the canonical home for the human-readable knowledge needed to
understand, change, test and release the single `podway` CLI and its in-process
Direct Engine. Worktree-local authority, fenced success-only transactions and
write-free snapshot reads are the current product boundaries.

## Start here

1. [Architecture](architecture/) explains system boundaries, components, data
   flow, repository layout, and risks.
2. [Architecture Decision Records](architecture-decision-records/) preserve the
   reasons behind accepted and superseded decisions.
3. [Specifications](specs/) define required product, domain, interface, storage,
   operational, and quality behavior.
4. [Implementation Tips](implementation-tips/) explain how to work safely in the
   repository and run verification.
5. [TODO](todo/) holds candidate work and the authoritative design dossiers for
   adopted work that is not yet complete.
6. [Deferred Feedback](deferred-feedback/) records small review findings that are
   intentionally postponed.
7. [Roadmap](roadmap/) owns adopted work, ordering, and status.

[Examples](examples/) provide walkthroughs and versioned known-answer payloads.
Use the [Procedure v3 continuation walkthrough](examples/continuation-v3.md)
with the checked-in [runtime skill](../skills/use-podway/SKILL.md) and
[authoring skill](../skills/create-podway-procedure/SKILL.md) for the matching
successor CLI. The walkthrough covers first activation, current evidence,
correction, justified replanning and base closeout.

Current adopted work is tracked by the [active roadmap](roadmap/).
Among the two [cockpit consumer Epics](roadmap/README.md#cockpit-consumer-epics),
[PANEL](roadmap/README.md#panel-cockpit-read-profile) is Completed:
[ADR-0045](architecture-decision-records/0045-declare-the-cockpit-read-profile.md),
the [observer consumer contract](specs/interfaces/observer-consumer-contract.md)
and [PANEL integrated qualification](implementation-tips/testing.md#panel-integrated-qualification)
retain the delivered read-only observer profile and verification.
[XREFS](roadmap/README.md#xrefs-session-correlation-refs) is Completed:
[ADR-0046](architecture-decision-records/0046-record-session-correlation-refs.md),
the [observer consumer contract](specs/interfaces/observer-consumer-contract.md),
the [CLI specification](specs/interfaces/cli-specification.md),
the [JSON contract](specs/interfaces/json-contract.md),
the [SQLite model](specs/storage/sqlite-model.md), and
[XREFS integrated qualification](implementation-tips/testing.md#xrefs-integrated-qualification)
retain the delivered session correlation ref recording (`start --context-ref`,
ambient `AQUARIUM_CONTEXT`), Store generation 17, and `context show` read
contract and verification.
[DIRWS](roadmap/README.md#dirws-standalone-directory-workspaces) completed after
XREFS; it introduced explicitly opted-in standalone non-Git directory
workspaces ([ADR-0047](architecture-decision-records/0047-standalone-directory-workspaces.md),
Store generation 18). The
[architecture model](architecture/git-worktree-and-filesystem.md),
[CLI specification](specs/interfaces/cli-specification.md),
[Standalone directory maintenance matrix](specs/storage/recovery-retention-and-maintenance.md#standalone-directory-maintenance-matrix),
and [DIRWS integrated qualification](implementation-tips/testing.md#dirws-integrated-qualification)
retain the delivered contract and verification.
No target release is assigned.
[HANDS](roadmap/README.md#hands-hands-on-usability-corrections) completed the
ten usability corrections from the `v0.2.18` hands-on evaluation. The
[CLI specification](specs/interfaces/cli-specification.md) and
[integrated qualification](implementation-tips/testing.md#hands-integrated-qualification)
retain the delivered behavior and verification. No target release is assigned.
The [execution-group continuation program](roadmap/README.md#execution-group-continuation-program)
targets `v0.2.18` for its first public release. FRAME implements the internal
model through successor schemas, Config source admission and Core lifecycle
rules. The [model contract](specs/domain/execution-groups.md) and
[integration checks](implementation-tips/testing.md#execution-group-integration-checks)
describe the delivered model and its verification owners.

GROUP owns transactional operation and persistence, TRACE owns retained-history
reads, and ADOPT owns the public cutover to Procedure v3, Execution Group v1
and Store generation 16. The
[shared design dossier](todo/TODO-podway-continuation-groups.md) retains the
new-session-only cutover and retained-history requirements from
[ADR-0044](architecture-decision-records/0044-versioned-execution-groups.md). The
roadmap owns Epic status and the planned release target.
Release, installation and consumer activation each require separate approval.
[TYPED](roadmap/README.md#typed-typed-boundary-ownership) is completed and
owner-accepted. Its six Tasks delivered shared wire names and bounds, typed
delegation acceptance, workspace identity comparison, pure artifact facts and
bounded citation diagnostics. [System Architecture](architecture/system.md), the
[Rust codebase guide](architecture/rust-codebase.md) and the
[integrated qualification](implementation-tips/testing.md#typed-integrated-qualification)
preserve implemented owners, regression coverage and proof limits. The twelve
[original feedback and revisit conditions](implementation-tips/testing.md#typed-source-feedback-and-revisit-conditions)
remain intact. Its execution dossier is retired; the roadmap alone owns status.
No target release is assigned, and development completion establishes no release,
installation, runtime activation or live executor qualification.
[CANON](roadmap/README.md#canon-canonical-integer-contract-alignment) is complete;
its integer rules and compatibility boundaries are in the
[JSON contract](specs/interfaces/json-contract.md), and its regression owners are
in [testing guidance](implementation-tips/testing.md).
[AGENT](roadmap/README.md#agent-agent-interaction-simplification) is completed
and owner-accepted. It delivered atomic criterion assessment batches, shared
stdin-owned fence classification, coherent commit-bound observations and native
caller qualification through AGENT-001 to AGENT-006. The
[interaction contracts](specs/interfaces/json-contract.md),
[transaction rules](specs/storage/transactions-concurrency-and-idempotency.md),
[caller workflows](specs/product/user-workflows.md) and
[regression owners](implementation-tips/testing.md#agent-integrated-qualification)
preserve the behavior, first-submission and recovery boundaries accepted in
[ADR-0043](architecture-decision-records/0043-atomic-assessment-and-commit-bound-observations.md).
Its execution dossier is retired; the roadmap alone owns status. No target
release is assigned, and development completion implies no release, installation,
runtime activation or external-consumer acceptance.
The [INTEG readiness epic](roadmap/README.md#integ-dolgorae-integration-readiness)
is completed and owner-accepted. It delivered default-disabled user/worktree
integration permission, an explicit Git/config-only query and repository-only
metadata verification under
[ADR-0041](architecture-decision-records/0041-user-integration-settings.md) and
[ADR-0042](architecture-decision-records/0042-separate-user-settings-namespace.md).
The [integration-settings specification](specs/operations/integration-settings.md)
owns delivered behavior, namespace separation and permission-versus-readiness
limits. [Settings regression owners](implementation-tips/testing.md#integration-settings-regression-owners),
[metadata controls](implementation-tips/testing.md#repository-metadata-verifier-controls)
and [manifest-specific qualification](implementation-tips/testing.md#integration-manifest-qualification)
preserve the verification methods, same-writer continuity and authentic
previous-writer refusal/query-isolation boundaries. The metadata observation
retained an unsupported capabilities family; real adapter qualification remains
in the [continuing executor candidate](todo/TODO-podway-executor-integration.md).
The execution dossier is retired and the roadmap alone owns status. This outcome
authorizes no release, installation, external-consumer change or activation.

The [MAINT epic](roadmap/README.md#maint-maintenance-and-recovery-safety)
delivered maintenance admission ownership, human confirmation and recovery
guidance, and deterministic durability and concurrency verification.
The [maintenance specification](specs/storage/recovery-retention-and-maintenance.md)
owns recovery admission, while the [integrated qualification and feedback history](implementation-tips/testing.md#maint-integrated-qualification)
preserve verification owners and limits. Unknown WAL generations remain refused
for destructive maintenance. The roadmap owns completion status; release,
installation and external-consumer changes require their own authorization.

The [GUIDE epic](roadmap/README.md#guide-agent-guidance-and-contract-generation-2)
is completed and owner-accepted. It delivered agent-facing guidance fixes and
the opt-in contract generation 2 accepted by
[ADR-0039](architecture-decision-records/0039-opt-in-contract-generations.md):
fenced plain start, observation v6 with executable lifecycle templates,
enriched generation-2 error details, and the generation-1 deprecation of
[ADR-0040](architecture-decision-records/0040-deprecation-in-changelog-changed-section.md).
Delivered behavior lives in the [contract generations](specs/interfaces/json-contract.md#contract-generations)
specifications and the [functional regression owners](implementation-tips/testing.md#functional-regression-owners);
its dossier is retired and the roadmap alone owns status. Inclusion in
`v0.2.15` still requires a separately authorized release.
The [structural simplification program](roadmap/README.md#structural-simplification-program)
delivers projection construction, document admission, same-snapshot state and
request admission reuse in the sequence `VIEWS -> PARSE -> STATE -> ADMIT`.
Implemented ownership lives in
[projection composition](architecture/system.md#request-scoped-read-composition),
[document admission reuse](architecture/system.md#document-admission-reuse),
[staged snapshot state reuse](architecture/system.md#staged-snapshot-state-reuse) and
[invocation-local admission reuse](architecture/system.md#invocation-local-prepared-graph-reuse),
with [functional regression owners](implementation-tips/testing.md#functional-regression-owners).
VIEWS, PARSE, STATE and ADMIT are completed and owner-accepted. Their dossiers
are retired; the roadmap alone owns status.
Elapsed-time tests, latency percentiles, throughput benchmarks and performance
baselines/thresholds are excluded. Existing CLI/JSON interfaces and persisted
validation remain preserved. The separately adopted
[CALLS epic](roadmap/README.md#calls-agent-workflow-guidance) records the existing CLI
guidance, with [integrated qualification](implementation-tips/testing.md#integrated-cli-guidance-qualification)
and durable behavior under the specifications.
Implemented guidance is owned by the [CLI specification](specs/interfaces/cli-specification.md),
[built-in preset specification](specs/domain/built-in-presets.md) and
[durable feedback and regression ownership](implementation-tips/testing.md#guidance-source-feedback-and-revisit-conditions).
The roadmap retains the qualification and final acceptance boundaries.
Selected atomic criterion batches and returned observations are delivered by
[AGENT](roadmap/README.md#agent-agent-interaction-simplification); CALLS retains
its separate existing-interface guidance scope.
This program selects no release or external-consumer change.

The preceding [internal-improvement sequence](roadmap/README.md#current-internal-improvements)
is OPTIM, then BOUND, then READS. OPTIM and BOUND are completed and owner-accepted
on 2026-10-17. READS is completed and owner-accepted on 2026-10-19; its
[delivered behavior and correctness scope](implementation-tips/direct-cli-performance-qualification.md#reads-005-functional-closeout)
replace the retired design dossier.
On 2026-10-16 the owner withdrew OPTIM latency, count, and memory measurement,
including any baseline that would have blocked implementation. Completed OPTIM
behavior is one validated request-scoped read projection and one unpublished
batch draft. BOUND separates pure domain rules, persisted admission, typed
mutation failures and CLI responsibilities. READS delivers session-scoped
family acquisition, bounded changed-slot reloads, owned read projections and
typed fence-preflight facts while preserving eager validation. The owner
excluded all READS performance measurement from acceptance.
External/storage contracts and existing command-specific validation stay
preserved, including summary-only archive-list. These improvements are not a
selected release program.

The implemented direct model is specified by [ADR-0038](architecture-decision-records/0038-remove-the-daemon.md)
and the [direct execution requirements](specs/quality/requirements-traceability.md#direct-execution-requirements).
Historical feasibility baselines and withdrawn comparison registrations remain in the
[performance qualification guide](implementation-tips/direct-cli-performance-qualification.md).

## Canonical assets

Files consumed directly by builds and verification live outside this directory:

- [`assets/presets/`](../assets/presets/) contains built-in Procedure YAML;
- [`assets/schemas/`](../assets/schemas/) contains public JSON Schemas;
- [`assets/specifications/`](../assets/specifications/) contains executable
  catalogs, current Store DDL, transition data, and canonicalization rules;
- [`contracts/`](../contracts/) contains repository and interface contracts.

There are no generated documentation mirrors. Edit each canonical asset in place
and run the relevant contract checks.

## Precedence

When sources disagree, resolve them in this order:

1. accepted [ADRs](architecture-decision-records/);
2. canonical machine assets and executable contracts;
3. behavioral documents under [specs](specs/);
4. [architecture](architecture/) and [implementation guidance](implementation-tips/);
5. the active roadmap and adopted TODO design dossiers for unfinished work;
6. examples, TODO candidates, deferred feedback, and archived roadmap history.

The active roadmap owns status and ordering, and an adopted TODO dossier owns the
decision-complete implementation plan for its unfinished work. Neither overrides
implemented behavior in an ADR, machine asset, or specification. Update every
affected source when resolving a contradiction.

## Maintenance rules

- Write the root README, changelog, and all Markdown under `docs/` in English.
- Link to the narrowest stable document and heading that supports a claim.
- Update specifications, machine assets, ADRs, tests, and roadmap state together
  when a change crosses those boundaries.
- Keep temporary plans, generated reports, logs, and local evidence out of this
  canonical documentation tree.
- Run the documentation and contract verifiers before the complete `make test`
  gate.
