# Frozen direct generation-16 classification fixture

`generation-16-populated.sql` is a self-contained text SQL dump of an authentic
Store generation-16 database produced by the unchanged generation-16 `podway`
CLI built from commit `f1b159ce27a9b8d2ec5a283c9997dbb51bdae7fe`, immediately
before `XREFS-003` introduced Store generation 17 under
[ADR-0046](../../../../docs/architecture-decision-records/0046-record-session-correlation-refs.md).

The exporter ran the real CLI against a disposable Git worktree using the
built-in `small-change-v3` preset and its default execution group:

1. initialized the workspace (`init`),
2. started, began, executed the group to completion, closed out, and recorded a
   `not_required` terminal disposition on session 1,
3. started session 2 (auto-archiving session 1), began session 2, and recorded
   an item on session 2 so the Store retains both one archived terminal session
   and one current running session with 25 retained `mutation_outcomes` and
   `operational_journal` rows.

No binary `.sqlite3` database image is tracked.

## Replay layouts

Replay `generation-16-populated.sql` into a fresh SQLite database with WAL
autocheckpointing disabled (`PRAGMA wal_autocheckpoint = 0`):

- **Checkpointed main header**: run `PRAGMA wal_checkpoint(TRUNCATE)` before
  copying the main database file (and any empty WAL, without `-shm`) into a
  target worktree's `.podway/runtime/state.sqlite3`.
- **WAL-only header witness**: create an empty database whose main header has
  `user_version = 0` in WAL mode, disable autocheckpointing, replay the SQL so
  `PRAGMA user_version = 16` lives only in committed WAL frames, and copy the
  main file and `-wal` while the fixture connection remains open, without
  copying `-shm`.

The generation-17 Direct Store classifier and CLI must refuse either layout
with exit 5 `LEGACY_RUNTIME_STATE_UNSUPPORTED`
(`podway.legacy-runtime-state-unsupported-details/v3`, `store_schema_version: 16`)
before SQLite admission, recovery, or shared-memory creation, leaving all
`.podway/runtime/` bytes unchanged and creating no `-shm` file.

## Non-migration role

This SQL dump preserves an authentic generation-16 Store solely as a rejected
legacy classification and upgrade-QA input. It is not a second canonical DDL, a
migration source, or an executable contract for Store generation 17.
