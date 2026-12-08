# AGENTS.md

Repository guidance for AI coding agents working on Podway.

The core behavior below is the complete local authority for how agents inspect,
implement, and verify work in this repository. These rules favor correctness and
caution over speed; apply them proportionally for trivial work.

## Core Behavior

### 1. Lead with Conclusions

- State the result or current finding first, followed by useful evidence and material
  limits.
- Do not repeatedly restate requirements or narrate routine work.

### 2. Reuse Verified Information

- Inspect the requested code and its named authorities before changing anything. Resolve
  discoverable facts before asking Master.
- Reuse established facts instead of reading or searching for them again. Recheck only
  the affected information when relevant state changes, evidence conflicts, or missing
  context makes it unreliable.
- State material assumptions and surface meaningful trade-offs. Ask when unresolved
  ambiguity would materially change the result, and push back on conflicts with
  repository authority, safety, or Master's goal.

- Read relevant tests and the nearest authoritative document or machine contract.
- Present materially different interpretations and recommend one before implementation.
- Before changing a feature, read applicable directory AGENTS.md files and the canonical documents relevant to the change. Respect the selected harness's native instruction scope and precedence.

### 3. Act on Sufficient Evidence

- Stop investigating once the evidence supports action. When the root cause is
  established, implement the smallest complete, durable fix within the authorized scope.
- Weigh correctness, performance, maintainability, and structural fit rather than diff
  size alone. If a broader design exceeds scope, complete a bounded step that satisfies
  current acceptance criteria.
- Reuse established patterns. Avoid speculative features, abstractions, configurability,
  compatibility layers, and handling for states repository invariants make impossible.
  Simplify complexity that the required behavior does not justify.
- Touch only what the outcome and its verification require. Preserve unrelated user
  work, match local style, and remove only artifacts made obsolete by this change.
- Record only independent remaining work in `docs/deferred-feedback/`. Promote
  epic-sized work to a TODO candidate or roadmap unit; never defer current correctness
  or acceptance work.
- Reuse established crate boundaries, domain types, public envelopes, error models,
  and test patterns. Add defensive handling at real trust, persistence, concurrency,
  process, protocol, and filesystem boundaries.
- Match local Rust, Python, YAML, JSON, SQL, and documentation style. Do not
  refactor, reformat, rename, or clean up adjacent code without task authority.
- Remove imports, variables, functions, files, contract entries, generated references,
  and documentation made obsolete by the change; mention unrelated defects instead
  of changing them.
- Read directory-guide adoption coverage in the root documentation index. Maintain affected canonical documents and existing applicable guides, including guides outside that coverage. Within adopted coverage, add guides for new feature boundaries as part of the authorized work. Report uncovered areas without unrelated backfill; guide absence alone adds no workflow blocker. Finish affected documentation before candidate review.

### 4. Carry Authorization Forward

- Continue already approved work without asking for confirmation again. Ask only when a
  material change exceeds that authorization or an applicable rule requires a distinct
  approval.
- Preserve boundaries between implementation, installation, staging, commits, and
  publication. Check for relevant state changes before acting on an approved proposal.

### 5. Verify in Proportion to Risk

- Define success checks before implementation. Verify the affected behavior and relevant
  failure paths with rigor proportionate to the actual risk.
- Run focused checks first and honor required repository gates. Broaden or repeat checks
  when changes, failures, or unresolved concerns justify it.
- Do not add tests merely to appear rigorous or use prose matching as a substitute for
  behavior verification.
- For a bug, reproduce the failure when practical and identify or add a regression
  check that fails for the right reason before making it pass.
- For behavior or contract changes, update success, failure, and compatibility checks.
  For refactors, establish relevant behavior before editing and verify it afterward.
- Use `Makefile` targets for standard formatting, linting, contract verification,
  testing, fuzzing, and distribution work.
- Do not treat scaffolding, compilation, mocked success, or a focused test as proof
  when acceptance requires a real CLI, persistence, concurrency, crash, or
  release path.
- For multi-step work, keep a short plan with verification for every step.

### 6. Finish When Complete

- Continue until deliverables and required verification are complete or a concrete
  blocker prevents progress.
- Once material constraints are resolved or clearly reported, provide the handoff and
  stop. Report the result, necessary evidence, skipped checks and their reasons, and
  remaining uncertainty without opening unrelated work.

### 7. Delegate Selectively

- Use a sub-agent only for an independent task when the expected benefit outweighs
  coordination cost.
- Honor explicitly required independent reviews and any restrictions on delegation. Keep
  tightly coupled work local.

## Master Preferences

- Use English for internal planning, but never reveal private chain-of-thought.
  Provide concise conclusions and useful evidence instead.
- Respond to Master in Korean using polite speech. When directly addressing the
  user, use exactly `Master`.
- Keep code, comments, documentation, prompts, templates, CLI/help text, logs,
  reports, schemas, and artifacts in English unless Master explicitly requests
  another language.

## Aquarium Development Guide

- Use `$aquarium:task-handler` for one named roadmap task, `$aquarium:epic-handler`
  for one roadmap epic, and `$aquarium:epic-validator` to cold-validate a completed
  epic.
- Use `$aquarium:new-project`, `$aquarium:new-feature`, or `$aquarium:refactor` for
  explicitly requested Ouroboros-assisted design workflows.
- Use `$aquarium:war-room` to diagnose a difficult bug and stop at an adopted task,
  epic, or incomplete-investigation proposal.
- Use `$aquarium:dev-setup-global` for user-global tools, services, and MCP setup.
- Use `$aquarium:dev-setup` for repository-local tooling and operating guidance,
  `$aquarium:docs-setup` for canonical documentation and roadmap setup,
  and `$aquarium:test-setup` for the common Make testing contract.
- Use `$aquarium:release-handler` for one stable release lifecycle and
  `$aquarium:release-qa` for exact committed-candidate scenario verification.
- Use `$use-mulgae` for an authorized review, run inspection, finding follow-up,
  configuration diagnosis, cleanup plan, or recovery.
- Use `$use-gaori` when a selected long or noisy check is routed through Gaori or
  existing Gaori evidence must be inspected.
- Use `$use-gaori-status` for Gaori-calculated duration and outcome history.
- Let Aquarium workflows use Podway by default for Git-backed work unless Master opts
  out before the first managed-session mutation. Use `$use-podway` directly for an
  explicitly requested Procedure v2 lifecycle, goal, diagnosis, recovery,
  cancellation, or discard operation. Route Procedure authoring to the separately
  installed `$create-podway-procedure` skill. No Aquarium skill owns a Podway
  session; reconcile an existing session only when starting a different one.
- Treat `.podway/procedures/aquarium-*-v2.yaml` as repository-local Aquarium workflow
  evidence and routing authority.
- Use `$lore-commits` for non-trivial commit messages and `$lore-query` to inspect
  recorded decision context.
- Use the separately installed upstream `$deslop` skill for task-owned cleanup when
  an Aquarium workflow requests it.
- Keep `.mulgae/**`, `.gaori/runs/**`, and `.podway/runtime/**` as local runtime
  evidence. Do not cite their paths or identities as durable tracked evidence; use
  the default `evidence/aquarium/` root only for an approved
  `aquarium.promoted-evidence/v1` package when a downstream consumer requires it.
- Repository-specific rules in Project Configuration override these defaults.
- Use `$use-sorage` only when Master explicitly requests a broker operation. Check only the requested inbox or outbox; Project registration does not authorize discovery. Resolve Handoff, review, revision, retention, deletion, and Vault operations through that skill; never edit the managed Vault or derived `.sorage/INBOX.md` directly.

## Project Configuration

### Repository Index and Authorities

- `CHANGELOG.md` owns cumulative release notes and the planned next stable release.
- Aquarium release notes: CHANGELOG.md

Start with `docs/README.md`. When sources disagree, use its precedence order:

1. accepted ADRs under `docs/architecture-decision-records/`;
2. canonical machine assets under `assets/` and executable contracts under
   `contracts/`;
3. behavioral specifications under `docs/specs/`;
4. architecture and implementation guidance under `docs/architecture/` and
   `docs/implementation-tips/`;
5. the active `docs/roadmap/README.md` and adopted TODO design dossiers for
   unfinished work;
6. examples, TODO candidates, deferred feedback, and archived roadmap history.

Apply these distinctions as well:

- Use current source, tests, SQLite migrations, and runtime evidence to determine
  existing implementation reality.
- Treat a mismatch between implementation and an accepted ADR, canonical asset, or
  normative specification as a conformance failure. Do not silently choose one side.
- Use the active roadmap for adopted work, ordering, and status. Use an adopted TODO
  dossier for the decision-complete plan of unfinished work; neither overrides an
  implemented higher-authority contract.
- Update every affected specification, machine asset, test, and roadmap entry when a
  behavior change crosses those boundaries.
- Use `Makefile` as the entry point for repository-standard checks. Read the nearest
  relevant authority rather than copying detailed feature design into this file.

#### Direct Execution Authority

[ADR-0038](docs/architecture-decision-records/0038-remove-the-daemon.md) owns
the implemented direct model. Current behavior is specified in the
[transaction contract](docs/specs/storage/transactions-concurrency-and-idempotency.md),
[SQLite model](docs/specs/storage/sqlite-model.md), and
[JSON contract](docs/specs/interfaces/json-contract.md); current structure is in
[System Architecture](docs/architecture/system.md). The
[requirements traceability](docs/specs/quality/requirements-traceability.md) maps
the implemented direct model to its production and verification owners. These
documents authorize no installed-runtime change, release, installation, or
external consumer modification.

#### Architecture and Ownership

- `podway-core` owns pure domain values, invariants, transitions, item satisfaction,
  status derivation, and domain errors. Keep infrastructure out of it.
- `podway-config` owns workspace and Procedure parsing, semantic validation,
  canonicalization, digests, and path-safe local Procedure resolution.
- `podway-protocol` owns public envelopes, compatibility, bounded direct decoding,
  public error serialization, and the internal `podway-contract-verifier` binary
  for single-binary release identity and offline packaged contract verification.
- `podway-store` owns direct SQLite persistence, atomic success outcomes, maintenance
  admission and writer-contract classification; `podway-git` owns read-only native
  Git/worktree discovery and standalone directory workspace discovery under
  [ADR-0047](docs/architecture-decision-records/0047-standalone-directory-workspaces.md)
  (directory runtime delivery tracked by DIRWS-002 through DIRWS-005).
- `podway-presets` embeds and validates the reviewable YAML in `assets/presets/`.
- `podway-engine` composes the typed Direct API, pure preparation/projections,
  native workspace and artifact access, and descriptor-safe maintenance protocols.
  It must not depend on removed daemon or service hosting.
- `podway-cli` owns command grammar, Direct Engine invocation, rendering, help and
  shell completion. It must not reach into Store internals.
- Preserve the dependency direction documented in
  `docs/architecture/repository-structure.md`; do not create cycles or reverse
  infrastructure dependencies.

#### Product and Runtime Invariants

- Podway is a local procedure guard for one task in one workspace: a non-bare
  Git worktree by default, or an explicitly opted-in standalone non-Git
  directory workspace under
  [ADR-0047](docs/architecture-decision-records/0047-standalone-directory-workspaces.md)
  (contract registered in DIRWS-001; runtime delivered across DIRWS-002 through
  DIRWS-005). It is not a project manager, CI system, shell runner, Git
  mutation layer, arbitrary workflow engine, evidence archive, AI runtime, or
  remote collaboration service.
- Keep the Procedure v3 graph lifecycle ordered with one active attempt across
  the base and the selected execution group. Do not introduce parallel active
  nodes, undeclared routes, expressions, plugins, or execution hooks without
  a new accepted architecture decision and explicitly adopted work.
- Podway enforces formal progression conditions; it does not execute the work or
  judge the semantic truth of recorded results.
- Serialize direct mutations per workspace through the Engine and Store. Keep them
  atomic, ordered, idempotent, and fail-closed on stale revisions, attempts,
  identities, writer contracts or unsupported state. Record only validated success
  outcomes in the same transaction as their state changes; rejections have none.
- Keep authoritative task state and maintenance locks under the owning workspace's
  `.podway/runtime/`. Podway neither reads nor creates user-global account or
  runtime state.
  [ADR-0041](docs/architecture-decision-records/0041-user-integration-settings.md)
  and [ADR-0042](docs/architecture-decision-records/0042-separate-user-settings-namespace.md)
  permit only explicit read-only integration settings at
  `$HOME/.config/podway/config.yaml`; ordinary Direct operations must not read HOME
  or user settings. This exception grants no global writer, registry, credentials,
  provider execution or workspace-removal ownership of that file.
- Podway must not mutate Git, make network requests, execute configured commands,
  store artifact bytes, or act as a security boundary against same-user processes.
- Treat public JSON, schemas, error codes, command routes, canonicalization,
  SQLite layout, and packaged manifest identity as compatibility-sensitive contracts.
  Preserve stable machine fields and error semantics; automation must never depend
  on human-readable output.
- Keep input, output, collections, paths, timeouts, journal, and concurrency
  bounded. Avoid panics on user-controlled input and preserve non-UTF-8-safe internal
  path handling.
- Use the Rust toolchain pinned by `rust-toolchain.toml`. Podway's supported release
  target is native Apple Silicon macOS only unless repository authority changes.

#### Canonical Assets and Generated Outputs

- Edit canonical presets, public schemas, and executable specifications only in
  `assets/presets/`, `assets/schemas/`, and `assets/specifications/`.
- Treat `contracts/`, `quality/`, `release/`, and `tests/fixtures/` according to their
  documented executable-contract and evidence roles; they are not documentation
  mirrors.
- Never create a second source tree or hand-edit a derived copy. Change the canonical
  source and use the documented `Makefile` or repository tool workflow.
- Keep temporary plans, logs, generated reports, fuzz corpora, release output, and
  host-local evidence out of canonical documentation and source trees. Use ignored
  locations such as `artifacts/`, `dist/`, `target/`, and `.podway/` as documented.
- Do not rewrite accepted ADR decisions. Add a new ADR with the next identifier and
  link supersession in both records when an architectural decision changes.

### Commit Messages

- Every developer-authored subject uses one header and a concise English imperative summary: `[FEAT]`, `[FIX]`, `[DEV]`, `[TEST]`, `[DOC]`, `[CI]`, `[REL]`, or `[INT]`.
- Use `[FEAT]` for new user-facing capabilities, `[FIX]` for defects, and `[DEV]` for development tools, build configuration, dependencies, or internal integration. Use `[TEST]`, `[DOC]`, or `[CI]` for changes limited to that concern, and `[INT]` for internal contracts or refactoring.
- Release metadata commits use exactly `[REL] Release v<version>`. Tool-generated commits retain their native subjects and provenance; never hand-author a `[SANHO]` synchronization commit.
- End every developer-authored message with one trailer block containing exactly one `Aquarium-Workflow:`, `Aquarium-Epic:`, and `Aquarium-Task:`, in that order. Separate the block from the subject or optional body with one blank line; do not put blank lines between trailers.
- `Aquarium-Workflow` records the responsible `aquarium:<canonical-skill-name>`. Preserve a verified original skill through later commits, including changes from documentation, development, or test setup. Child phases and reviews inherit an established parent's owner; independently approved workflows own their candidate. Use `aquarium:task-commit` only for a direct commit without an original Aquarium workflow, and `none` for work outside Aquarium.
- Resolve a Task and its parent Epic from the accepted relationship and canonical roadmap, including a standing `EPIC-000` where applicable. Preserve native IDs, suffixes, and scope qualification. Epic-owned work uses `Aquarium-Task: none`; work without either owner uses `none` for both. Resolve unknown relationships instead of treating them as absent.
- Put primary work IDs in these attributes rather than the subject or legacy `Task:` and `Task-Relationship:` aliases. Use `$lore-commits` for useful decision context on non-trivial changes; optional Lore trailers may repeat. Preserve required evidence, release-note, and tool provenance trailers.
- Parse the prepared message and actual post-hook commit with `git interpret-trailers --parse`; verify all three attributes against the accepted candidate. Attribution never grants staging, commit, amend, push, or publication authority.

- Inspect the active roadmap and adopted task dossier before resolving the primary work relationship. Do not substitute a release program ID for a Task or Epic ID.

Use the installed `lore-commits` skill whenever preparing a non-trivial commit.
After the title and any useful body, append only the git trailers that preserve
decision context not evident from the diff, such as `Constraint:`, `Rejected:`,
`Confidence:`, `Scope-risk:`, `Reversibility:`, `Directive:`, `Tested:`,
`Not-tested:`, and `Related:`. Separate trailers from the body with a blank line,
use `alternative | reason` for each `Rejected:` trailer, and omit Lore trailers for
trivial changes with no meaningful decision context.

### Project-Specific Operating Rules

#### Verification

##### Podway Release Upgrade Hands-on QA

- Every full `$aquarium:release-qa` pass for an intended stable Podway release
  must read and execute [the repository upgrade scenario](docs/implementation-tips/release-upgrade-qa.md)
  as an independent required cluster. The v0.2.12-to-v0.2.13 case proves unchanged
  legacy refusal, explicit destructive reset, and a working fresh direct workspace.
  It does not launch the previous daemon or promise transparent migration.
- The coordinator may download only the selected previous stable release's Apple
  Silicon archive, checksum and provenance into the assigned fixture and verify
  them without new authentication. This is the repository-specific exception to
  Aquarium's metadata-only discovery/offline rule. Workers use only those verified
  local inputs and retain no-network/no-credential constraints.
- Compare the previous and candidate canonical SQLite/writer identities. Every
  generation 1–13 is unsupported legacy input, including pre-v10; use the reviewed
  frozen historical fixtures and require byte-identical refusal with no SHM. Missing
  authentic fixture evidence is `INCOMPLETE`, not permission to run an old daemon.
  The cutover declares no predecessor; later direct migrations require an explicit
  release-owned predecessor declaration.
- Run only the exact candidate CLI — and, in a direct-to-direct pass, the
  checksum- and provenance-verified previous-release CLI under the owner
  exception recorded 2026-10-22 — in standalone Git fixtures below the assigned
  evidence root, with explicit worktree paths and bounded child cleanup. The
  previous CLI may run against owned fixtures only, for exactly two purposes:
  creating authentic previous-release Stores, and confirming that it refuses
  the new Store. It runs without daemons, installation or account state. Do not
  install either CLI, use named modes or account namespaces, launch/control old
  installed services, or touch Aquarium's persistent development runtime.
- Treat missing prerequisites or safe-execution gaps as `INCOMPLETE` and reproducible
  expected-behavior mismatches as findings. A confirmation pass reruns this cluster
  only when it belongs to the frozen full-pass matrix.

##### Release Gate Selection

- This subsection is the single source of truth for agent-operated release gate
  selection and confirmation. Documentation that describes `make dist` applies to
  the full gate and does not override this agent workflow.
- When Master requests a release, first ask whether to use the full gate or the
  reduced patch gate. Do not infer the choice from an earlier release.
- Use `make dist` for the full gate.
- The reduced gate is available only for an exact patch-version increment after
  the same clean code candidate passed `make test`. Ask Master separately whether
  that `make test` run succeeded. Proceed only after an explicit yes.
- Record the tested baseline commit before changing version metadata, then run
  `make dist-patch PRIOR_MAKE_TEST_PASSED=yes PATCH_BASE_COMMIT=<sha>` from the
  clean version-bumped release commit.
- The reduced gate permits only canonical version and release-metadata changes
  after the tested baseline. Any other change, missing or negative confirmation,
  or failed check stops the release. Do not fall back to the full gate without a
  new instruction.
- A successful reduced gate establishes patch release readiness through its own
  provenance and handoff contract. Do not claim that omitted fuzzing or packaged
  runtime qualification ran, and do not add a `skipped` result to patch evidence.
- Full-gate packaged qualification uses the single extracted CLI and helper-owned
  scratch Git worktrees described in the
  [release workflow](docs/implementation-tips/release.md#runtime-isolation-and-cleanup).
  Do not stop, repoint or reuse an installed legacy account runtime or LaunchAgent.
- Cleanup is part of qualification: all bounded child processes must be reaped,
  fixture locks released and exact owned worktrees removed. After failure or
  interruption, reconcile only reported helper-owned paths before retrying; never
  broadly delete a temporary directory. Report unresolved process/path blockers.
- The adopted V2DFC-009 native development dry run runs before task acceptance and
  the normal completion commit. It uses `development-qualification`, captures the
  exact source snapshot before final `make test`, `make release-prepare` and
  `make test-fuzzing`, and truthfully records dirty source. Package, qualify,
  handoff and bundle verification all use `--gate development` with disabled hooks.
  This class is nonpublishable and does not relax clean full/patch release guards.

- Run an exact focused test first when practical. Cargo integration tests are
  aggregated through each crate's `int_suite`; follow the documented exact-test
  invocation rather than creating an unregistered test target.
- Use `make test-unit`, `make test-int`, `make architecture`, or another narrow
  target while iterating.
- Run `make test` before sharing a development revision that changes executable
  behavior or contracts. This is the required development gate.
- Run `make dist` only when full release or distribution readiness is in scope. It
  includes the development gate, bounded fuzzing, release build, native
  qualification, Dolgorae handoff, and final bundle verification. Use
  `make dist-patch` only under the confirmed patch conditions above.
- Optional diagnostics and direct Cargo commands support investigation but do not
  replace `make test`, `make dist`, or `make dist-patch` for their respective claims.
- For documentation-only or agent-guidance-only changes, read back the file, verify
  references and authority claims, and run `git diff --check`; broader executable
  gates are unnecessary unless the documentation changes executable commands or
  normative behavior.
- After any formatting, generation, test, or release command, inspect `git status`
  and the complete diff so generated or evidence changes are intentional.

##### Mulgae Code Review Overrides

- Outside the `$aquarium:task-handler` workflow, use Mulgae only when Master
  explicitly requests a review. An explicit task-handler invocation authorizes
  its task-scoped Mulgae review phase.
- Configure the `logic`, `security`, `maintainability`, `product`,
  `documentation`, and `testing` roles using the assignments in
  `.mulgae/config.yaml`. Preserve the configured `60m` timeout for ZCode.
- Select exactly one authorized target through `$use-mulgae`. Use `--workspace`
  only when Master explicitly requests the whole workspace. Preflight the same
  target and roles, confirm project binding and admitted source selection, and
  stop on unsafe or unexpected source selection before provider work.
- Track only `.mulgae/config.yaml` within `.mulgae/`. Preserve existing
  `.mulgaeignore` files; Mulgae no longer processes them. Keep `.mulgae/local.yaml`,
  every other `.mulgae/**` path, provider homes, credentials, raw transcripts,
  diagnostics, and exported review bundles untracked and private.

##### Gaori Test Evidence Overrides

Route long or noisy repository checks through these configured command IDs:

- preparation and static checks: `prepare`;
- unit tests: `unit`;
- integration tests: `integration`;
- end-to-end tests: `e2e`;
- complete development gate: `full`;
- complete distribution gate, only for release readiness: `dist`.

For a dynamically selected Rust test, use:

```bash
gaori --json run --tag rust --tag unit -- cargo test -p <package> --test int_suite <source>::<function> -- --exact
```

Track portable `.gaori/tester.yaml` and explicitly reviewed
`.gaori/tester/rules/*.yaml`. Keep toolchain metadata, rule proposals, runs,
and every other `.gaori/**` path local; never stage configuration or rules
without explicit authorization.

#### Repository Safety and Delivery

- Do not commit, amend, push, tag, publish, release, install, uninstall, start, stop,
  or replace a daemon or LaunchAgent without explicit authorization.
- Do not discard, overwrite, unstage, or otherwise disturb unrelated user changes.
- Do not use a user's active worktree or installed daemon as a disposable test
  target. Use isolated fixtures and temporary directories through established test
  helpers.
- Do not manually edit `.podway/` databases, runtime links, global registry data,
  sockets, service metadata, or LaunchAgent files to simulate supported behavior.
- Keep `Cargo.lock` committed and use `--locked` in repository-standard Cargo gates.
- Keep one logical task and its direct verification in one commit.
- Keep completion reports compact: state the outcome, changed files, verification
  performed, and actionable remaining risks or blockers. Distinguish development
  gate success from commit, push, release, installation, and runtime activation.
