# Observer Consumer Contract

[ADR-0045](../../architecture-decision-records/0045-declare-the-cockpit-read-profile.md)
defines Podway's read-only observer boundary. The
[canonical read-profile declaration](../../../assets/specifications/read-profile-v1.json),
[JSON contract](json-contract.md#cockpit-read-results) and
[static error table](errors-and-exit-codes.md#cockpit-read-profile-error-table)
own the native declaration, wire shapes and error metadata. Gul binds these
under Gul Interface Set v1 Rev 1.5.0 (`2f75708`). Gul owns discovery, authorization,
scheduling and remote presentation.

## Admission

Gul discovers worktrees with Git for registered repositories (and may also
register explicitly opted-in standalone non-Git directory workspaces under
[ADR-0047](../../architecture-decision-records/0047-standalone-directory-workspaces.md)).
Invoke the registered absolute Podway binary on the same host using fixed argv,
no shell and only the environment declared by registration. For workspace reads,
pass global `--contract-generation 2` before the subcommand, `--worktree
<absolute-root>` (or `--workspace <absolute-root>`) for the registered target
and `--json`. Bound process time and stdout, validate stdout as one JSON
document against the admitted envelope and result schema, and keep stderr on the
host. Bounded lock admission is the only declared local effect of remote-eligible
reads. The observer reads no private runtime files and provides no mutation,
recovery or executor controls.

1. From a fixed neutral non-repository directory, run
   `podway version --json --identity` without a target flag. Require
   `podway.output/v4` and `podway.version-result/v2`.
2. Use the registered interim read set and its static error table only for the
   recognized pre-PANEL `v0.2.19` identity whose `contract_manifest_digest`
   equals both the operator pin and
   `sha256:5adf1b330eadafaf6f5e72f3741d0289c76a6d1753fb39a88ee0fd3ccae0c5ea`.
   This is the only case that skips the second probe. The interim set uses
   flagless `archive list` v2. A version string alone cannot select the fallback.
3. For every other identity, including development builds reporting `v0.2.19`,
   run `podway version --json --read-schemas` in the same neutral directory
   without a target flag. Require `podway.output/v4` and
   `podway.read-profile-result/v1`. Require exact equality of `product`,
   `version` (including its `v` prefix), `contract_manifest_schema` and
   `contract_manifest_digest` across both results, and require the common
   digest to match the operator-adopted pin. Validate `envelopes`,
   `default_contract_generation`, `read_schemas` and `errors` against the
   pinned contract.

Bind each registered read ID to its exact `(route, command)` pair in
`read_schemas[]` (36 active typed reads, 15 remote-eligible). Reject duplicate
pairs and mismatches with the registered `target` kind (`"worktree"` or
`"none"`). Admit only the intersection of the schemas registered for that read
ID and the declared variants for generation 2 or shared `null`. Remote dispatch
also requires `remote: true`, enabled remote exposure and authorization for the
registered worktree. A missing required read, missing or malformed handshake,
unsupported schema or pin mismatch marks Podway's areas `incompatible`.

Under [ADR-0046](../../architecture-decision-records/0046-record-session-correlation-refs.md)
(R5-11), the presence of `(route: "session.context", command: "context show")`
in `podway version --json --read-schemas` is also the producer capability
signal for `--context-ref` on `start` and `context show`. Callers check this
handshake before passing `--context-ref` so older binaries do not reject the
flag as a usage error.

Under [ADR-0047](../../architecture-decision-records/0047-standalone-directory-workspaces.md),
`read-profile-v1.json` keeps `target` values `"worktree"` (representing any
workspace-targeted read, whether Git worktree or standalone directory) and
`"none"`, 36 active typed reads, 15 remote-eligible reads, and the 108-code
static error-action table unchanged. Observers detect standalone directory
workspace support via `podway version --json --identity` using the pinned
`contract_manifest_digest` or the first released Podway version shipping DIRWS,
rather than probing error codes or expecting a new field in `read-profile-v1.json`.
Consumers passing `--worktree <absolute-root>` remain compatible across both
workspace kinds.

## Polling

Poll only visible views. Allow one in-flight Podway process per workspace and
at most four overall. Use `status --compact` at intervals of at least 2 s for
the focused worktree and 10 s for other listed worktrees. Pass `--timeout 250ms`
on every poll. Fetch `observe` and history for the first valid
`(workspace.uuid, workspace.latest_workspace_sequence)` and whenever that pair
changes. A changed UUID invalidates the worktree's cached detail and
continuations. An error supplies no new marker. If the session named by a
previous `observe` was archived before a history or group read without
`--archived`, that read returns `SESSION_ID_MISMATCH` (`refresh`) with a null
`actual_session_id`, never a workspace-state failure; refresh `observe`, then
read the retained session with `--archived`.

On `WORKSPACE_BUSY`, double the retry interval up to 30 s. On
`WORKSPACE_MAINTENANCE`, show pending maintenance and retry every 30–60 s.

## Console and paging

Gul hosts worktree inventory, session and graph detail, trace, decisions,
rework, goals, blockers, item metadata and retained sessions. Label truncated
windows and unavailable values explicitly. `SESSION_NOT_FOUND` describes the
current slot. A visible retained-session view can still read `archive list`,
which has its own success marker.

The declared v3 row is `archive list --limit`. Use `--limit <N>` with `N` in
`1..64` and continue with `--page-token <TOKEN>` from the same query. A
token-only call also selects `podway.session-archive-list-result/v3` and
defaults to 32. Either paging flag selects v3 in both contract generations.
V3 traverses the first page's high-water mark (`archived_sequence <= ceiling`)
in descending `(archived_at_ms, session_id)` order. Later archives stay outside
the traversal and purged rows are skipped. `total` is live for each snapshot.
`truncated` is true if and only if another row follows within that ceiling and
the result returns a non-null `next_page_token`.

Flagless `archive list` returns v2 with `count`, `truncated`, `oldest` and at most
256 newest summaries. The v2 window has no continuation.

## Typed states

Use the pinned static table for the action class and unchanged-request retry.
The native `retryable` bit does not drive observer retry. Validate the native
`exit_code` locally and render recognized codes with Gul-owned text. An unknown
code or class maps to Gul's fixed unknown-error identifier with class
`operator_repair` and `retryable: false`. Keep the unknown native value on the
Mac.

| Native code | Exit | Class | Static `retryable` | Presentation |
| --- | ---: | --- | --- | --- |
| `WORKSPACE_NOT_INITIALIZED` | 5 | `empty` | `false` | No initialized workspace |
| `SESSION_NOT_FOUND` | 1 | `empty` | `false` | No current session |
| `WORKSPACE_BUSY` | 4 | `retry` | `true` | Busy, with exponential backoff |
| `WORKSPACE_MAINTENANCE` | 4 | `retry` | `true` | Pending maintenance, with 30–60 s polling |
| `WORKSPACE_CONTRACT_MISMATCH` | 5 | `target_incompatible` | `false` | Different Store writer contract |
| `LEGACY_RUNTIME_STATE_UNSUPPORTED` | 5 | `target_incompatible` | `false` | Legacy Store |
| `WORKSPACE_SCHEMA_UNSUPPORTED` | 5 | `target_incompatible` | `false` | Unsupported Store schema |
| `NOT_A_GIT_WORKTREE` | 5 | `target_missing` | `false` | Stale registration, drop from inventory |
| `WORKTREE_GONE` | 5 | `target_missing` | `false` | Stale registration, drop from inventory |
| `WORKSPACE_STATE_UNREADABLE` | 5 | `operator_repair` | `false` | Unreadable, show the code only |
| `HISTORY_PAGE_TOKEN_STALE` | 4 | `refresh` | `false` | Restart at page one with fresh state |

`target_incompatible` affects only the refused worktree. Archive v3 paging
input refusals use exit-2 `REQUEST_INVALID` with `retryable: false` and keep
that code and class.

## Field sensitivity

Project on the host through an allowlist keyed by registered read ID and exact
result schema. An absent DTO, a `remote: false` read or a field outside its DTO
grants no remote output. In the ledger, **S** means safe display, **T** means
escaped inert text, **H** means host-only, **G** means guidance omitted from the
remote projection and never executed or offered as controls, and **X** means
diagnostics never forwarded. Apply these rules through optional fields,
nullable branches and array elements. Unlisted fields are omitted.

### Envelopes and errors

Map `result.schema` to `schema`, `generated_at` directly,
`workspace.uuid` and `workspace.latest_workspace_sequence` to `source.revision`
as `<uuid>:<sequence>`, the sequence to `source.sequence` and the projected
result to `data`. Where paging applies, use the native `result.next_page_token`
for the host-side mapping to `page.next_cursor`. Only the Gul cursor crosses
the remote boundary.

In Output v4, **S** covers `schema`, `request_id`, `command`, `generated_at`,
`workspace.{uuid,latest_workspace_sequence}`,
`session.{id,lifecycle,revision_before,revision_after}` and registered
`warnings[].code`. **T** covers `session.title`. **H** covers `workspace.root`,
`warnings[].path`, native `next_page_token`, `history_before` and all `argv[]`.
**X** covers `warnings[].message`.

Remote errors contain only `code`, `class` and static `retryable`. Keep the
other native envelope fields, `message`, stderr and raw `details` on the Mac.
For `WORKSPACE_CONTRACT_MISMATCH`, the Mac-local detail allowlist consists of
`details.actual_product_version` when `details.schema` is
`podway.workspace-contract-mismatch-details/v2`. Its value is the exact
`v`-prefixed Podway release matching the stored writer digest, or `null` when
that digest is unregistered. V1 supplies no writer version. Recovery text and
recipes are host-only guidance and grant no observer action.

### Remote-eligible results

There are 15 remote-eligible `(route, command)` rows across 12 unique route IDs
and 15 distinct result schemas (within 36 active typed reads in
`read_schemas[]`). Each result's `schema` is **S**. The seven
group and history families also share **S** `workspace`, `session`,
`session_location`, `session_revision`, `truncated` and `total`, and **H**
`next_page_token`.

| Route | Command | Result schema | Remaining fields |
| --- | --- | --- | --- |
| `group.list` | `group list` | `podway.successor-group-list-result/v1` | `rows[]` uses Group summary. |
| `group.prior_work` | `group prior-work` | `podway.successor-history-prior-work-result/v1` | **S** `group.{activation_sequence,execution,definition_digest,goal_revision}` and `rows[].choice`. Expand `group.design_attempt` as Scoped attempt, `group.predecessor` as `Group ref \| null`, `group.plan` as Plan and `group.working_copy_basis` as Working-copy basis. **T** `rows[].rationale`. Expand `rows[].source.group` as Group ref, `source.attempt` as nullable Scoped attempt and `source.item` as nullable Plan item. |
| `group.show` | `group show` | `podway.successor-group-show-result/v1` | **S** `group.{base_digest,anchor,goal_revision,terminal_attempt}` and `rows[].{entry_ordinal,choice}`. **T** `rows[].{reason,actor}`. Expand `group.{summary,plan,working_copy_basis,closure}` as Group summary, Plan, Working-copy basis and nullable Closure. Expand `rows[].attempt` as Scoped attempt and `rows[].goal_assessment` as nullable Goal assessment. In `rows[].assessment[]`, use nullable Scoped attempt for `source` and Plan item for `items[].binding`. `rows[].assessment[].items[].scalar` is `true \| integer \| string \| null`. Use **T** for `string` and **S** for `true \| integer \| null`. In `rows[].guard_bindings[]`, use Scoped attempt for `source` and Plan item for `binding`. |
| `history.attempts` | `history attempts` | `podway.successor-history-attempts-result/v1` | `rows[]` uses Attempt row. |
| `history.blockers` | `history blockers` | `podway.successor-history-blockers-result/v1` | `attempt` uses Scoped attempt. **S** `rows[].{blocker_id,attempt_id,state,created_at,resolved_at}`. **T** `rows[].reason`. |
| `history.dag` | `history dag` | `podway.successor-history-dag-result/v1` | `detail.scope` uses Scope. **S** `detail.{definition_digest,projection_digest,encoding}`, `offset`, `size` and `unit`. **H** raw `data`. Reassemble in Unicode-scalar order and verify `projection_digest` before parsing and applying the DAG projection allowlist below. |
| `history.goal_revisions` | `history goal-revisions` | `podway.successor-goal-revision-history-result/v1` | **S** `rows[].{goal_revision,predecessor}`. **T** `rows[].actor`. Expand `rows[].successor` as Scoped attempt and `rows[].closure` as Closure. |
| `session.archive_list` | Flagless `archive list` | `podway.session-archive-list-result/v2` | **S** `count` and `truncated`. `oldest` is a nullable Archive summary and `sessions[]` uses Archive summary. |
| `session.archive_list` | `archive list --limit` | `podway.session-archive-list-result/v3` | **S** `total` and `truncated`. **H** `next_page_token`. `sessions[]` uses Archive summary. |
| `session.archive_show` | `archive show` | `podway.successor-session-archive-show-result/v1` | `archive` uses Archive summary, `observation` uses Observation v8 and `disposition` uses Disposition. Optional `attempt_history` has Attempt row `attempts[]`, **S** `trace_length` and **H** `history_before`. |
| `session.context` | `context show` | `podway.session-context-result/v1` | **S** `workspace`, `session`, `session_location` and `session_ref`. Classify every `context_refs[]` entry outside **S**: native output returns exact stored refs on the host, and observers must withhold handle-bearing foreign refs (for example `aq:haepari:lock-request:<request-id>`) from remote projections (ADR-0046 R5-05). Under this observer contract's fail-closed default, every `context_refs[]` entry stays **H** (host-only on the Mac) unless the consumer's own remote-projection contract explicitly allowlists its `(tool, kind)` as **T** (sanitized display text, never **S**) without exposing host handles; Podway owns no remote-projection allowlist, so unrecognized kinds remain **H**. Agents must not run `context show` because its output enters model context as tool output; never forward recorded `context_refs[]` to a model provider or load them into a model prompt. |
| `session.observe` | `observe` | `podway.observation-result/v8` (generation 2), `podway.observation-result/v7` (generation 1) | Use the corresponding Observation shape. Gul selects generation 2. |
| `session.status` | `status` | `podway.observation-result/v7` | Observation v7 in both generations. |
| `session.status` | `status --compact` | `podway.scoped-compact-status-result/v1` | Reuse Observation's `workspace`, `workspace_sequence`, `lifecycle`, `cursor`, `base`, `items` and `retained_group_count`. **S** `trace_length`. |
| `session.status` | `status --verbose` | `podway.scoped-verbose-status-result/v1` | `observation` uses Observation v7. `attempts[]` uses Attempt row. **S** `trace_length`. **H** `history_before`. |

### Shared shapes

- **Scope** has **S** `kind` and, for group scope, `group_execution_id` and
  `definition_digest`. **Scoped attempt** has **S** `session`, `base_digest`,
  `node` and `attempt`, and uses Scope for `scope`.
- **Group ref** has **S** `execution` and `definition_digest`. **Plan item**
  has **S** `item`, `revision` and `value_digest`. **Plan** has **S**
  `design_attempt` and `item_set_digest`, and Plan item `items[]`.
  **Working-copy basis** has **S** `digest` and **H** `descriptor`.
- **Group summary** has **S** `activation_sequence`, `execution`,
  `definition_digest`, `design_attempt`, `predecessor`, `outcome`,
  `closure_cause` and `decision_entries_total`. **Closure** has **S** `cause`
  and `closed_at`, Scoped attempt `source`, **T** `feedback.{reason,text}` and
  Working-copy basis `feedback.working_copy_basis`.
- **Goal assessment** has **S** `revision` and `outcome`. **Delegation binding**
  has Scoped attempt `target` and **S** `package_digest`.
- **Attempt row** has Scoped attempt `attempt`. **S** covers `lifecycle`,
  `validity`, `opened_at`, `closed_at`, `decision_entry`, `selected_group`,
  `trace_sequence`, `blocker_count`, `items[].{item,item_type,revision,recorded}`
  and `decision.option`. **T** covers `reason`, `actor` and `decision.reason`.
  Expand `decision.goal_assessment` and `delegation` as Goal assessment and
  Delegation binding.
- **Archive summary** has **S** `session_id`, `lifecycle`, `session_revision`,
  `archive_slot`, `archived_at_ms` and `archived_workspace_revision`, and **T**
  `task_title`. **Disposition** has **S** `kind`, `session_revision`,
  `successor_session_id` and `recorded_at`, **T** `summary`, `reason` and
  `actor`, and **H** `reference`.
- **DAG projection** has **S** `schema`, `definition_digest`, `entry`,
  `nodes[].{id,use,type,entry,terminal,manual_rework_target,manual_rework_before_first_activation}`,
  `edges[].{from,to,option,effect}` and `execution_group.{anchor,success_return}`.

### Observation

- In **Observation v7**, **S** covers `workspace`, `workspace_sequence`,
  `lifecycle`, `decision_entry`, `next_decision_entry`, `open_blockers[]`,
  `retained_group_count`, `remaining_activations`, `remaining_attempts`,
  `base.{id,digest,goal_tracking}`,
  `cursor.{session,session_revision,goal_revision,selected_group}`,
  `selection.{execution,definition_digest,outcome,terminal_attempt}`,
  `counters[].{scope,node,attempt_count,decision_entry}`,
  `items[].{item,revision,recorded}`, `goal.{revision,outcome}`,
  `goal.criteria[].{id,status}` and
  `lifecycle_guidance.{activity,current_terminal_disposition}`. **T** covers
  `title`, `base.version`, `goal.{statement,actor}` and `goal.criteria[].statement`.
  Expand `cursor.attempt`, `plan` and `delegation` as Scoped attempt, Plan and
  Delegation binding. **G** covers `lifecycle_guidance.operations[]`, including
  `command` and `requires_explicit_authorization`.
- **Observation v8** uses the v7 rules and adds **G** `mutation_templates[]`,
  including `command`, `requires_explicit_authorization`,
  `preconditions.{session_revision,attempt,goal_revision,selected_group}`,
  `authority`, `idempotency_key_required` and `stdin_template`. Its `argv[]`
  is also **H**.
- Under `guidance`, **S** covers `ready`, `items[].{item,required,satisfied}`,
  `evidence[].declaration.{scope,node,required,items[]}`,
  `option_guard_statuses[].{option_id,state}` and their
  `predicates[].{item,state}`. Use Scoped attempt for `evidence[].attempt` and
  `option_guard_statuses[].predicates[].source`. **G** covers
  `available_operations`, `manual_rework_targets`, `allowed_option_ids`,
  `replan_option_ids`, `suggestions` and any `allowed_actions`.
- Under `guidance.placement`, **S** covers `id`, `use`, `next`, `terminal`,
  `evidence_from[]` using the evidence declaration above, `routes` option
  keys and values `.{to,effect}`, `skip.{allowed,reason_required}`, and
  `delegation.{binding_ref,role_snapshot_digest,max_rounds,after_accept}`.
  **H** covers `delegation.role_ref`.
- Under `guidance.definition`, **S** covers `type`, `options[].id`,
  `reason.required`, `assessment.target` and `assessment.outcomes` option keys
  and enum values. **T** covers `title`, `intent`, `description`, `objective`,
  `prompt`, `options[].{label,criteria}` and `reason.prompt`. **G** covers
  `instructions[]` and `evidence_guidance[]`.
- Under `guidance.definition.items[]`, **S** covers `id`, `type`, `required`,
  `min_length`, `max_length`, `multiline`, `minimum`, `maximum`, `min_items`,
  `max_items`, `max_item_length`, `max_total_length`, `unique`,
  `allowed_media_types[]`, `operation_id`, `operation_digest` and
  `accepted_outcomes[]`. **T** covers `prompt`, `help` and `choices[]`.
  In item `required_when[]` and definition `options[].guards[]`, **S** covers
  `item`, `field`, `evidence.{scope,node,item}`, `empty`, `non_empty`, `at_least`
  and `at_most`. For `equals` and `not_equals`, use **T** for strings and **S**
  for booleans or integers. Treat predicates as inert display data.

Full recorded `history item` values, artifact locations and non-target path
selectors are host-only. Display Podway's counters, decision entries, remaining
budgets and readiness as returned. Do not derive, sum or reset them, substitute
one revision for another or turn missing values into zero.
