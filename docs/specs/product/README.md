# Product Overview

## Goal

Podway is a local procedure guard for one task in one workspace: a non-bare
Git worktree by default, or an explicitly opted-in standalone non-Git directory
workspace under
[ADR-0047](../../architecture-decision-records/0047-standalone-directory-workspaces.md)
(directory runtime to be delivered across DIRWS-002 through DIRWS-005). It keeps
the active graph node, required inputs, goal criteria, decisions, and declared
rework paths explicit without executing the work itself.

## Core lifecycle

```text
initialize a worktree
  -> start one cursor-free prepared Procedure v3 session
  -> begin it at the unique graph entry, optionally defining the initial goal
  -> define or revise the goal and criteria when the Procedure enables them
  -> record the design and activate one execution group
  -> satisfy each active action node
  -> complete, retry, decide, or follow declared rework
  -> return the group's results to the base and close the goal
  -> record terminal ownership, then archive or start the next task
```

Podway answers which Procedure governs the task, which node is active, which
formal conditions remain unsatisfied, which transitions are valid, and which
declared rework path applies.

## Product composition

Podway ships one `podway` CLI. Its in-process Direct Engine reads one committed
snapshot or commits a fenced mutation and its validated success outcome in the
owning workspace. Native maintenance leases and SQLite serialize compatible
writers; there is no durable admission queue or FIFO guarantee. Authoritative
task state and maintenance locks live under the owning workspace's
`.podway/runtime/`. Podway creates no daemon, socket, LaunchAgent, account
state, or global workspace registry.

The current source accepts `podway.procedure/v3` and `podway.execution-group/v1`.
It emits successful results through `podway.output/v4` and ships `analysis-v3`,
`bug-fix-v3`, `small-change-v3`, and `sw-dev-v3`, each with a default group.
Failures use `podway.error/v2`. Version identity and the contract manifest use
their v2 families. The current runtime observes through `podway.observation-result/v7`
in the deprecated default generation 1, and through
`podway.observation-result/v8` under `--contract-generation 2`.
Workspace configuration supports v1/v2/v3; the explicit settings seam also parses
user-config v1. Scoped result families retain independent versions.

The accepted [integration permission contract](../operations/integration-settings.md)
allows only explicit read-only user defaults with worktree overrides. Its
query does not authorize backend dispatch or introduce user-global
runtime state; ordinary Direct work remains independent of HOME and Dolgorae.

## Principles

1. The current task and its formal next action come first.
2. Procedure definitions are bounded data, never executable code.
3. Retry, decisions, and declared rework are explicit graph transitions.
4. Successful mutations commit atomically with fenced, idempotent outcomes;
   rejected mutations have no outcome and are re-evaluated on retry.
5. Automation consumes versioned JSON and stable error codes.
6. Workspace-local state is not copied into a global task ledger.
7. Same-user local trust prevents accidents; it is not a security boundary.

## Non-goals

Podway is not a workflow server, project manager, CI system, command runner, Git
mutation layer, AI runtime, evidence archive, artifact store, remote collaboration
service, or multi-user access-control system. It performs no network I/O and
stores artifact metadata rather than artifact bytes.

## Supported boundary

The supported release target is native Apple Silicon macOS. Direct SQLite
generation 17 is the canonical Store. It declares no predecessor. Generations
1–16 are refused unchanged
with `LEGACY_RUNTIME_STATE_UNSUPPORTED`. Explicitly confirmed reset discards
their runtime history and creates a fresh workspace without conversion or backup.
Newer generations are refused even by destructive commands and require a
compatible writer. The [SQLite model](../storage/sqlite-model.md) owns writer
compatibility, and [release and packaging](../operations/release-and-packaging.md)
owns separately authorized consumer adoption and legacy-writer retirement.

Continue with [goals and non-goals](goals-and-non-goals.md), [terminology and
invariants](terminology-and-invariants.md), and [user workflows](user-workflows.md).
