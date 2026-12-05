# Specifications

These documents define the behavior Podway must satisfy. They cover the CLI and
its in-process Direct Engine as one product and are grouped by concern:

- [Product](product/): goals, vocabulary, workflows, and supported boundaries.
- [Domain](domain/): procedures, items, transitions, rework, and presets.
- [Interfaces](interfaces/): direct CLI, JSON, automation, errors, and exit codes.
- [Storage](storage/): SQLite state, transactions, recovery, and retention.
- [Operations](operations/): trust, observability, installation, packaging and legacy cutover.
- [Historical runtime reset](operations/runtime-reset.md): the retired account-runtime contract, retained for historical reference; it is not a current command surface.
- [Quality](quality/): tests, acceptance criteria, and traceability.

## Integration permission

- [Integration settings](operations/integration-settings.md): the accepted narrow
  user-settings exception, worktree override, explicit read-only query and
  manifest-specific continuity/refusal and compatibility-verification boundary.
  Its availability section distinguishes
  the accepted contract from current executable support.

## Scoped execution

- [Execution groups](domain/execution-groups.md): Procedure v3 and Execution Group v1 source and
  graph admission, canonical identities and projections, exact item interfaces,
  immutable identity, bounded caller records and pure session lifecycle transitions.
- [Execution group consumer contract](interfaces/execution-group-consumers.md):
  versioned external assignment, assessment, settlement, replacement authority
  and late-result handling for consumers of the scoped Direct interface.

## Supervised delegation

- [Host-neutral supervised delegation](interfaces/supervised-delegation.md): the opt-in contract, including Direct-work compatibility, package/receipt identity, runtime gates, and separate integration/rollout boundaries. Native routes and explicit custom-Procedure admission are implemented in source; this entry does not claim an installed stable-release capability.

## Cockpit observation

- [Observer consumer contract](interfaces/observer-consumer-contract.md):
  identity and read-profile admission, polling limits, typed states, paging
  and field sensitivity for Gul's read-only cockpit.

Machine-readable counterparts live under [`assets/`](../../assets/) and
[`contracts/`](../../contracts/). Task status and implementation-order notes do
not belong in specifications; use the [roadmap](../roadmap/) or [TODO](../todo/).
