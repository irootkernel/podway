# Schemas

These JSON Schema Draft 2020-12 files define Podway's versioned structural contracts.

The current daemon-free public envelopes are `output-v4.schema.json` and
`error-v2.schema.json`. Current result and detail families are selected by the
protocol registries and the command-to-result branches in those envelopes.
`v2-result-components-v4.schema.json` owns their shared bounded components.
IPC requests, daemon status, durable jobs, admission metadata, runtime modes and
legacy result generations were retired by V2DFC-008.

`workspace-v1.schema.json` and `workspace-v2.schema.json` describe configuration
input after YAML parsing. A legacy `job_queue` value is accepted within global
parser bounds and ignored. Workspace v2 accepts only the optional legacy `prod`
mode. Both legacy members are omitted from canonical serialization.
`procedure-v2.schema.json` defines the current closed, bounded authoring shape.
`procedure-v3.schema.json`, `execution-group-v1.schema.json` and
`execution-group-records-v1.schema.json` define the internal successor model and
record components. They share unchanged item/node declaration definitions by
canonical references and enroll in the development manifest and offline/embedded
registries. Registration does not admit successor documents to the public parser
or runtime. [Model contracts](../../docs/specs/domain/execution-groups.md) state
availability, port semantics, identity and compatibility boundaries.

`version-result-v2.schema.json` and `contract-manifest-v2.schema.json` own the
current single-binary version and manifest identity. Version emits Output v4.
The manifest has no IPC IDs. Output v3/version v1/manifest v1, managed-runtime and
Aquarium development-service schemas are retired by V2DFC-009; no managed service
replacement is adopted.

`read-profile-result-v1.schema.json` defines the closed target-less cockpit
handshake, and `session-archive-list-result-v3.schema.json` defines the
worktree-targeted paged archive list under
[ADR-0045](../../docs/architecture-decision-records/0045-declare-the-cockpit-read-profile.md).

`session-context-result-v1.schema.json` defines the closed worktree-targeted
session correlation ref read served by `session.context` (`context show`) in
both contract generations under
[ADR-0046](../../docs/architecture-decision-records/0046-record-session-correlation-refs.md).
`legacy-runtime-state-unsupported-details-v3.schema.json` and
`workspace-schema-unsupported-details-v3.schema.json` record the Store
generation 17 refusal bounds alongside the retained closed `v1` and `v2`
families.

Delegation documents, receipts, current projections and authoring views retain
their semantic and byte bounds. `x-podway-max-utf8-bytes` records byte caps that
JSON Schema `maxLength`, which counts Unicode characters, cannot enforce alone.
Unsigned integer inputs must use integer JSON literals; the parser rejects
zero-fraction forms such as `1.0` even where JSON Schema accepts them.

JSON Schema does not express every semantic rule, including duplicate identifiers,
min/max relationships, graph liveness, path containment and canonicalization.
The [procedure specification](../../docs/specs/domain/procedure-and-item-specification.md)
defines those additional checks.
