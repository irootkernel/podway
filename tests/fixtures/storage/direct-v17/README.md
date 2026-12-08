# Frozen direct generation-17 classification and marker fixtures

`generation-17-populated.sql` is a self-contained text SQL dump of an authentic
Store generation-17 database produced by the unchanged generation-17 `podway`
CLI built from commit `6e2f50165ef95b24e11f7939fc9b8d00315eb6c1`, immediately
before `DIRWS-003` introduced Store generation 18 under
[ADR-0047](../../../../docs/architecture-decision-records/0047-standalone-directory-workspaces.md).

The exporter ran the real CLI against a disposable Git worktree using the
built-in `small-change-v3` preset and its default execution group:

1. initialized the workspace (`init`),
2. started session 1 with `--context-ref`, began, executed the group to
   completion, closed out, and recorded a `not_required` terminal disposition,
3. started session 2 with two `--context-ref` values (auto-archiving session 1),
   began session 2, and recorded an item so the Store retains one archived
   terminal session, one current running session, 3 `successor_session_context_refs`
   rows, 25 retained `mutation_outcomes` rows, and 25 `operational_journal` rows.

`interrupted-markers.json` freezes prior-schema maintenance marker JSON
payloads (`podway.workspace-maintenance-intent-marker/v1`,
`podway.workspace-reset-marker/v1`, and `podway.workspace-removal-marker/v2`)
constructed to the canonical generation-17 marker schemas and workspace identity
for commit `6e2f50165ef95b24e11f7939fc9b8d00315eb6c1` (as synthetic fixture
payloads rather than live crashed CLI runtime captures). They are written into the current marker
filenames (`maintenance-intent.json`, `reset-all.marker`, `removal.marker`) and
verified against the generation-17 rules and generation-18 classifier.

No binary `.sqlite3` database image is tracked.

## Replay layouts

Replay `generation-17-populated.sql` into a fresh SQLite database with WAL
autocheckpointing disabled (`PRAGMA wal_autocheckpoint = 0`):

- **Checkpointed main header**: run `PRAGMA wal_checkpoint(TRUNCATE)` before
  copying the main database file (and any empty WAL, without `-shm`) into a
  target worktree's `.podway/runtime/state.sqlite3`.
- **WAL-only header witness**: create an empty database whose main header has
  `user_version = 0` in WAL mode, disable autocheckpointing, replay the SQL so
  `PRAGMA user_version = 17` lives only in committed WAL frames, and copy the
  main file and `-wal` while the fixture connection remains open, without
  copying `-shm`.

The generation-18 Direct Store classifier and CLI must refuse either layout
with exit 5 `LEGACY_RUNTIME_STATE_UNSUPPORTED`
(`podway.legacy-runtime-state-unsupported-details/v4`, `store_schema_version: 17`)
before SQLite admission, recovery, or shared-memory creation, leaving all
`.podway/runtime/` bytes unchanged and creating no `-shm` file.

Replaying any payload from `interrupted-markers.json` into its current marker
filename inside `.podway/runtime/` must be classified before taking any
maintenance lease (writing no lockfile or `-shm`) and return exit 4
`WORKSPACE_MAINTENANCE` with `diagnose_writer` guidance directing the operator
to inspect or finish with the original writer.

## Non-migration role

These fixtures preserve an authentic generation-17 Store and prior-schema
markers solely as rejected legacy classification and upgrade-QA inputs. They are
not a second canonical DDL, a migration source, or an executable contract for
Store generation 18.
