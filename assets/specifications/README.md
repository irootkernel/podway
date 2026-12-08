# Implementation Specifications

- `error-codes.json`: stable public error and exit-code catalog, including current typed-guard failures.
- `authoring-diagnostics.json`: stable authoring-time diagnostic catalog with ambiguity-based option replacements.
- `command-catalog.yaml`: command classification, direct execution behavior, and preconditions.
- `read-profile-v1.json`: cockpit read selectors, active and reserved result families, legacy local reads, and static per-code action classes under [ADR-0045](../../docs/architecture-decision-records/0045-declare-the-cockpit-read-profile.md).
- `sqlite-v18.sql`: current Direct Store layout for scoped execution, session correlation refs, and discriminated workspace kinds under [ADR-0047](../../docs/architecture-decision-records/0047-standalone-directory-workspaces.md).
- `sqlite-v17.sql`: prior Direct writer layout retained for explicit compatibility fixtures.
- `sqlite-v16.sql`: prior Direct writer layout retained for explicit compatibility fixtures.
- `sqlite-v15.sql`: prior Direct writer layout retained for explicit compatibility fixtures.
- `state-transition-matrix.csv`: compact transition reference.
- `canonicalization-v1.json`: machine-readable canonical JSON and Procedure normalization rules.

The Aquarium managed development producer/controller and their external schemas
are retired by V2DFC-009. Current release and non-distribution qualification rules
are owned by [release and packaging](../../docs/specs/operations/release-and-packaging.md).

`command-catalog.yaml` records every closed result discriminator in `result_schemas`;
multiple entries represent command-selected variants. Runtime errors in
`error-codes.json` and authoring findings in `authoring-diagnostics.json` are
separate automation namespaces. `error-codes.json` uses `details_schema` only for
errors with a closed public detail family or a discriminated family whose typed
variants are closed. The
transition matrix binds each state-changing route to its terminal `result_schema`
and uses `none` where no closed terminal result is defined. A
`procedure_digest_file_source_only` precondition is an optional caller guard that
applies to Procedure-file starts and is invalid for preset starts. A
`session_fence_optional_paired` precondition is the optional paired
`--if-session-id` and `--if-session-revision` session fence on plain `start`;
one without the other is `REQUEST_INVALID`.
The `cli` field identifies one representative route spelling; it is not an
exhaustive inventory of mutually exclusive flags. The CLI specification and
generated help own the complete command grammar.

The read profile binds closed catalogued results by `(route, command)`, including
flag-selected variants. Its static error table takes exit codes from
`error-codes.json` and derives `retryable` from `action_class == "retry"`.

Narrative rationale and operational rules are in the
[contributor specifications](../../docs/specs/). These files are canonical build
inputs and should be consumed directly by tests where practical. Their logical
release path remains `spec/` for compatibility.
