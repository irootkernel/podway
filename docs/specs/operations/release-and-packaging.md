# Release and Packaging

## Release scope

Podway releases one native macOS executable, `podway`, with the embedded
`analysis-v3`, `bug-fix-v3`, `small-change-v3` and `sw-dev-v3` bases and their
default groups, reviewable schemas and specifications, documentation, shell
completion, MIT License, checksums
and cumulative changelog. There is no daemon or LaunchAgent in the archive.
Linux, Windows, Intel macOS, translated, universal, fat and cross-built artifacts
are not release or support targets.

## Versioning

Product releases use semantic versioning. Product and contract versions are
independent. Current public identities are `podway.output/v4`, `podway.error/v2`,
`podway.version-result/v2`, `podway.contract-manifest/v2`, workspace configuration
v1/v2/v3/v4, user-config v1, Procedure v3, Execution Group v1, and direct SQLite
generation 18. The manifest has no
`supported_ipc_ids`. Breaking public changes require an explicit versioned
contract and adopted compatibility plan; there is no inferred migration promise.

The Aquarium managed development producer/controller and their bundle/service
schemas are retired by V2DFC-009. No replacement Aquarium publication or activation
contract is adopted. Development qualification below is a nonpublishable Podway
verification artifact, not a managed development service generation.

## Integration settings compatibility

The accepted [integration-settings contract](integration-settings.md) provides
workspace v3/user-config v1 documents and a read-only permission query without changing
Procedure or Store schemas. Released workspace v1/v2 and default initialization
bytes remain unchanged. New assets, routes and errors require coherent manifest
and adapter-catalog regeneration; consumers re-pin the complete manifest.
This exception declares no Store predecessor or migration and authorizes no
release, installation, backend activation or external-consumer modification.

The repository-only metadata verifier and
[`contracts/dolgorae-metadata-v1/`](../../../contracts/dolgorae-metadata-v1/)
registry are development tooling, outside the public manifest asset inventory,
release archive and adapter catalog. Their frozen foreign schema IDs remain
offline registry keys. Source qualification includes these repository files;
adding them changes neither packaged manifest identity nor Store writer identity.

Manifest-specific qualification distinguishes a freshly candidate-created Store
from an authentic selected previous-manifest Store. Matching-writer Direct
reads, fresh writes and exact original replay preserve receipt/recovery and
completion across permission changes and absent/poisoned HOME. An undeclared
previous writer refuses those operations without mutation; its settings query
uses Git/configuration only. The
[qualification method](../../implementation-tips/testing.md#integration-manifest-qualification)
requires actual selected binaries, original requests and persistent/native
witnesses, without editing writer identity, migration, predecessor or reset.
This local matrix and an unsupported metadata observation establish no release,
installation, external adapter or activation qualification.

## Contract generations

[ADR-0039](../../architecture-decision-records/0039-opt-in-contract-generations.md)
defines a contract generation as a closed, named selection of result and
error-detail families over the shared Output v4 and Error v2 envelopes, routes,
error codes and Store identity. The canonical
[`contract-generations.json`](../../../assets/specifications/contract-generations.json)
declares each generation's status from the closed set `reserved`, `supported`,
`deprecated` and `retired`. Generation 2 is `supported`. Generation 1, the
direct contract shipped since `v0.2.13`, is `deprecated` from the first release
that ships generation 2 and remains the default until removal; no runtime
warning is emitted, and
[ADR-0040](../../architecture-decision-records/0040-deprecation-in-changelog-changed-section.md)
records the CHANGELOG placement of the deprecation.

Consumers that pin Podway's contract manifest re-pin on every release
(ADR-0039). After re-pinning, an automation consumer adopts generation 2 by
passing `--contract-generation 2` on every invocation and consuming
`podway.observation-result/v8` plus the scoped generation-2 detail families of
`CRITERION_CITATION_INVALID` and `WORKSPACE_CONTRACT_MISMATCH`. The selection
is presentation-only and never changes request identity, idempotency, stored
outcomes, replay, Store state or writer identity. Consumers using the deprecated
default must re-pin and consume `podway.observation-result/v7` at the scoped
cutover.

Generation 1 is removed only when every criterion of ADR-0039 decision 8 holds:
Aquarium and Dolgorae have published, qualified releases that select generation
2 on every invocation and consume its families; at least one stable Podway
release has shipped generation 2 as an opt-in with packaged conformance
evidence; no open feedback remains against the generation-2 shapes; and the
owner records the removal decision on the roadmap. The planned removal release
is `v0.3.0`. Removal makes generation 2 the default, adds a value-aware
retirement entry so `--contract-generation 1` returns `COMMAND_RETIRED` naming
its replacement, deletes the families only generation 1 uses, and marks
generation 1 `retired` in the declaration.

## Target architectures

The sole supported target is `aarch64-apple-darwin`. Validation runs on native
Apple Silicon with host architecture and thin Mach-O architecture both `arm64`.
The release builder rejects translated execution, non-thin-arm64 binaries,
cross-built output and relabeled artifacts, and requires the Rust toolchain pinned
by `rust-toolchain.toml`.

## Release archive contents

```text
podway-<version>-<target>/
  bin/podway
  share/completions/podway.zsh
  share/completions/podway.bash
  share/completions/podway.fish
  share/podway/presets/
  share/podway/schemas/
  share/podway/spec/
  share/podway/docs/examples/json/
  share/podway/tests/fixtures/contract/
  share/podway/tests/fixtures/v2/
  share/podway/contracts/contract-manifest-v2.json
  LICENSE
  README.md
  CHANGELOG.md
```

Presets remain embedded for runtime availability; source copies permit inspection
and customization. The packaged specs, fixtures and manifest let consumers pin the
same contract identity as the executable. Canonical source assets and manifest
membership, not a parallel documentation copy, determine the exact packaged set.

### Local archive construction

Agent-operated full/reduced release selection is owned by
[AGENTS.md](../../../AGENTS.md#release-gate-selection). A full gate runs `make dist`
from the exact clean release commit on native Apple Silicon. It performs native
and clean-source preflight before the development gate, release sentinels and
bounded fuzzing; repeats preflight at packaging; builds the single release CLI;
and writes deterministic archive, checksum, provenance and Dolgorae handoff under
`dist/`. Full qualification and final bundle verification are required.

The builder snapshots the non-symlink executable through a file descriptor.
Identity validation, hook probes, archive bytes and recorded binary digest all use
that immutable snapshot. A failed probe, timeout, ambiguous identity, unexpected
layout, missing member or stale manifest blocks packaging. Release-profile test
hooks must be disabled for every artifact class. Distribution rejects dirty tracked
or nonignored untracked source and rejects `--allow-dirty`. Its changelog must use
the current release's publication date with no remaining `Unreleased` section.

The Rust `podway-contract-verifier` reconstructs the source/package manifest and
its exact offline schema registry, validates the complete Output v4 and closed
version-result v2, and recomputes release-profile build identity. Its interface is:

```bash
podway-contract-verifier --contract-root <source-or-packaged-root> --podway <release-profile-podway> --expected-target aarch64-apple-darwin --expected-source-commit <sha>
```

The `podway.contract-verification/v2` receipt identifies the single binary,
product/version/target/source, manifest schema/digest, build identity and asset/
schema counts. Python tooling orchestrates this verifier; it does not implement a
second partial identity or schema validator. Manifest self/member drift, duplicate
paths/IDs, missing/extra schemas, unregistered references, and external filesystem
or network references block qualification.

### Non-distribution development qualification

The closed artifact classes are `distribution` and `development-qualification`.
The latter enables the V2DFC-009 precommit native dry run without asserting a clean
committed distribution. It must finish before delegated acceptance and the normal
completion commit. Freeze the exact development source, capture
`tools/release_archive.py source-snapshot`, and pass `make test`,
`make release-prepare` and `make test-fuzzing` before building and packaging that
unchanged release-profile CLI.

Use `package --artifact-class development-qualification --gate development
--allow-dirty --development-source-snapshot-sha256 <hash>
--development-checks <frozen-checks-receipt>`, then the `qualify`,
`create` handoff and `verify` bundle commands with `--gate development`, as listed
in the [release workflow](../../implementation-tips/release.md#non-distribution-development-qualification).
This is explicitly nonpublishable. It permits an open current changelog section
or one newer `Unreleased` section followed immediately by the published current
version. It records truthful `source_dirty` and keeps separate HEAD/tree and source
snapshot identities. The snapshot covers sorted tracked and nonignored untracked source
paths, regular-file modes and bytes, including tracked deletions; ignored runtime
and private artifacts are excluded. Every stage checks the snapshot against the
current source. A changed candidate invalidates the corresponding gate evidence.
No distribution clean-source, patch-baseline, native-target or disabled-hook rule
is waived.

### Packaged qualification and cleanup

Qualification invokes the same Rust verifier against the extracted
`share/podway` root, then runs the exact scenario registry in
`tools/release_evidence.py` against the extracted digest-pinned CLI. The real CLI
E2E harness creates standalone scratch Git worktrees, applies actual direct
commands, and proves lifecycle/Goal rework, fences with no effects/outcome,
response loss and full replay, stdin recording, delegation, evidence continuations,
legacy refusal/reset, retired-route guidance and disabled debug hooks.

One helper-owned private root contains the immutable CLI snapshot and every
fixture. Prefer mounted writable `/Volumes/RootKernel/tmp`, otherwise the system
temporary directory. Explicit fixture-root and `TMPDIR` bindings, bounded deadlines
and process-group cleanup prevent scenarios from falling back to active worktrees.
No managed account runtime, socket, daemon process or service control is involved.
Success requires reaped children, released fixture locks, and an empty owned
worktree directory. Failure/interruption reports exact recoverable owned paths;
reconcile only those paths before retrying. Installed legacy account runtime and
LaunchAgent state remain untouched.

Packaging first records the closed required scenario list as `pending`.
Qualification changes it atomically to `passed` only after every scenario and
cleanup passes. Failure leaves pending provenance byte-for-byte unchanged.
Handoff creation rejects pending, malformed or incomplete evidence. Final offline
bundle verification independently re-extracts the archive and compares its layout,
checksum, single binary, manifest-bound assets, adapter catalog, source identities,
lockfile, provenance and handoff in both directions.

### Reduced patch qualification

A reduced gate requires Master's explicit choice, a separately confirmed successful
`make test` on the same clean code candidate, an exact patch-version increment,
and the recorded tested baseline. Run
`make dist-patch PRIOR_MAKE_TEST_PASSED=yes PATCH_BASE_COMMIT=<sha>` only from the
clean version-bumped release commit. After the baseline, only canonical version and
release metadata may change. The predecessor declaration and manifest path must
match the patch verifier's closed policy. Any compiled predecessor registry or
migration implementation must already be in that tested baseline; the reduced
gate cannot add or alter them. Other changes, missing confirmation or a
failed guard stop the release; switching to full requires a new instruction.

Patch qualification does not run fuzzing or packaged runtime scenarios. Its closed
provenance/handoff omit those fields and never represent them as `skipped` or
`passed`. Its own sentinels and final bundle verification remain required.

## Checksums and provenance

Every downloadable archive has a SHA-256 checksum. Full/development evidence uses
`podway.release-provenance/v3` and `podway.dolgorae-compatibility-handoff/v4`;
patch evidence uses provenance v4 and handoff v5. These closed contracts bind
artifact class, single binary digest, archive digest, build and manifest identities,
source commit/tree/snapshot and dirty state, target, toolchain, Cargo.lock, signing/
notarization status and the exact gate evidence. Development evidence uses
`make test + make release-prepare + make test-fuzzing: passed` and is nonpublishable.

The handoff embeds the manifest-bound
[`podway.dolgorae-adapter-contract/v3`](../../../release/dolgorae-adapter-contract-v3.json)
with direct routes, schemas, errors, diagnostics, reactivation and writer-predecessor
rules plus downstream acceptance requirements. The catalog omits the final manifest
digest to avoid self-reference; the handoff supplies that pin. Source/package
catalog drift is rejected. Preparing this contract does not certify Aquarium or
Dolgorae adoption or change either external repository.

### Consumer adoption prerequisites

Every public contract correction must land before the stable `v0.2.13` candidate
is qualified. Aquarium and Dolgorae pin that final release's exact contract
identity once, after the canonical assets, manifest and adapter are settled.
Intermediate source identities and earlier development receipts do not authorize
consumer activation or promise compatibility with the final release.

Installation of `v0.2.13` waits for Aquarium and Dolgorae releases that support
the direct contract generation. Their implementation and qualification belong
to their own repositories; a prepared Podway handoff alone proves neither.

Aquarium adoption requires exact successor Output v4, Error v2 and scoped
observation families, commit-bound mutation results and read-only outcome
recovery. It must use the matching Procedure v3 and group contracts and preserve
the single cursor, explicit fences, evidence and delegation bounds, and original
request identity. Existing development worktrees using the earlier contract
require their original writer.

Dolgorae must adopt adapter contract v3 and pin the exact manifest v2 and version
result v2 identities, routes, schemas, error catalog and Store compatibility.
Version text alone cannot establish consumer compatibility. Both consumers must
qualify and release their changes before installation; legacy writer retirement
still requires the original owners and separate authorization described below.

## Installation

Install the single qualified `podway` through the archive or original package
manager. Verify its version/manifest/build identity, then initialize each desired
worktree with `podway init`. No daemon or service installation, automatic worktree
scan or account-state initialization is required. An existing legacy installed
service is retired only under separate explicit authorization through its original
supported owner; installing this CLI does not authorize stopping it.

## Code signing and notarization

Public macOS artifacts SHOULD be Developer ID signed, notarized, stapled where
supported, and verified on the release host. Unsigned artifacts are valid when
release notes accurately describe signing/notarization status. Signing status does
not replace release readiness. Any signing or artifact-byte change after
qualification requires qualification of the final changed bytes.

## Upgrade

Select the exact original writer and current candidate from their Store
generations and writer manifest identities. Before installing the successor
or resetting a worktree, settle existing work with its original compatible
writer or preserve the worktree, its history and the verified original writer.
Installing a new writer or receiving an error recovery recipe gives no authority
to retire a service, discard runtime or rewrite sources.

### Historical daemon retirement

For a daemon-era worktree, retire every affected legacy writer through its
original supported owner under separate explicit authority. Use the old
binary's `podway daemon uninstall` where applicable and the original controller
for any Aquarium managed development service. Confirm the writers have stopped
before installing the successor or performing an approved reset. Resolve
`~/.podway` account cleanup under its own authority. Leave unresolved installed
service state at read-only inspection.
The `v0.2.13` cutover classifies generations 1–13 and old maintenance markers as
unsupported legacy state. Its independent upgrade QA uses frozen inputs and
does not start or retire an installed daemon.

### Store generation 18 transition

Store generation 18 under
[ADR-0047](../../architecture-decision-records/0047-standalone-directory-workspaces.md)
builds on generation 17's `successor_session_context_refs` layout, adds
discriminated `workspace_kind` and `directory_root_fingerprint` binding to
`workspace_state` with kind-tagged maintenance markers (`v2`/`v3`), and
declares no predecessor. It refuses Store generations 1–17 (including
`v0.2.18`–`v0.2.19` Store 16, `v0.2.13`–`v0.2.17` Store 15, and unreleased
generation-17 development Stores) before SQLite recovery, mutation, or SHM
creation, emitting `LEGACY_RUNTIME_STATE_UNSUPPORTED` with
`podway.legacy-runtime-state-unsupported-details/v4` and an
explicit-authorization reset recipe. Same-filename prior-schema maintenance
markers (`workspace-reset-marker/v1`, `workspace-removal-marker/v2`, and
`workspace-maintenance-intent-marker/v1`) fail closed before lease acquisition
with `WORKSPACE_MAINTENANCE` and `diagnose_writer` guidance. On Store 18
input, an older `v0.2.18`–`v0.2.19` writer refuses with
`WORKSPACE_SCHEMA_UNSUPPORTED`
(`podway.workspace-schema-unsupported-details/v2`, actual generation 18,
supported generation 16). Finish or abandon older sessions with their original
writer, or confirm an unfenced `reset --all --yes` to discard history and
initialize fresh Store 18 state.

### Store generation 17 transition

Store generation 17 under
[ADR-0046](../../architecture-decision-records/0046-record-session-correlation-refs.md)
added `successor_session_context_refs` outside every record digest and declared
no predecessor; it remained an unreleased development boundary superseded by
Store generation 18 before publication.

### Procedure v3 direct cutover

The `v0.2.17` release wrote Procedure v2 Stores at generation 15. The `v0.2.18`–`v0.2.19`
Procedure v3 and Execution Group v1 writers used generation 16 and declared no predecessor,
refusing generations 1–15 before SQLite recovery, mutation or SHM creation.
On an authentic Store 15, those `v0.2.18`–`v0.2.19` writers emitted `LEGACY_RUNTIME_STATE_UNSUPPORTED`
with `podway.legacy-runtime-state-unsupported-details/v2`, generation 15 and
an explicit-authorization reset recipe (the current generation-18 writer emits `v4`). Preserve the Store to continue v2 work
with the original writer. Neither presentation selector changes the model or
converts source, sessions, retained values or outcomes. Procedure v2 source
selected for `start` on a readable successor workspace is refused separately.

After preserving any desired evidence and confirming no other writer still uses
the exact discard target, an explicitly authorized reset may discard unsupported
older runtime. Use the identified executable and owning worktree:

```bash
podway --worktree <root> --json reset --all --yes --idempotency-key <new-key>
```

This unfenced discard request deletes current and inactive runtime history and
establishes a fresh UUID and current writer. It preserves configuration unrelated
to retired runtime modes, Procedure files, `.gitignore`, Git and unrelated files.
It does not adopt an old default preset or edit any custom Procedure. Start an
explicitly supported base, then begin and use its design anchor to activate a
compatible group. Preserve exact request and key if reset response is lost.

An admitted schema generation with a different writer digest reports
`WORKSPACE_CONTRACT_MISMATCH` unless an exact predecessor is explicitly supported.
Predecessors belong to the applicable release or following open-development
commit and require their own verified forward contract. Use owned isolated
worktrees for development with changed contract assets.

[Upgrade QA](../../implementation-tips/release-upgrade-qa.md) defines isolated
refusal, reset/replay, fresh lifecycle and reverse-refusal cases with exact
input and cleanup requirements. Qualification of those fixtures establishes no
installed-writer retirement, release, or consumer activation.

## Downgrade

An older writer refuses a known newer Store before mutation, including attempted
reset or removal. The `v0.2.17` binary reports `WORKSPACE_SCHEMA_UNSUPPORTED`
with `podway.workspace-schema-unsupported-details/v1`, actual generation 16 and
supported generation 15, on a Store 16 input. An unsupported downgrade supplies
no conversion or reset authority. Use a compatible writer for the newer Store.
For the distinct case of permitted discard of a corrupt or foreign-bound
current or older runtime, follow the
[storage recovery policy](../storage/recovery-retention-and-maintenance.md) and
obtain explicit authority covering the exact destructive operation.

## Uninstall

Remove the binary through its original installation mechanism. This does not
delete any worktree's `.podway`. Use the supported, explicitly confirmed
`workspace remove` operation if that complete workspace content is no longer
wanted. Account service removal, if any legacy generation remains installed,
requires separate authorization and its original generation's owner.

## Release readiness

`make test` is the required development gate. Full release readiness requires
successful `make dist` on the exact clean release commit, including release
sentinels, bounded fuzzing, release build, packaged direct qualification, disabled
hook proof, handoff and final verification. A confirmed patch gate establishes
readiness only through its own reduced contract. A development-qualification dry
run establishes the adopted development proof and never stable-release readiness.

No hosted CI, independent signature, approval quorum, holdout archive or attestation
bundle is required. Publication, installation and runtime activation are separately
authorized operations. Changed executable/contract/source or artifact bytes
invalidate the affected exact-candidate qualification.

### Qualification and publication sequence

After separate explicit publication authorization, retain the qualified source and
all four artifact bytes (archive, checksum, provenance and handoff) unchanged:

1. reverify the qualified clean commit/tree, artifact names and SHA-256 identities;
2. record selected previous-release tag, asset IDs and digests and keep them intact;
3. create and push the annotated version tag for the exact qualified commit;
4. confirm repository release immutability before creating the release;
5. create a draft tied to that tag and upload exactly the four qualified files;
6. compare host-reported digests, download each draft asset by immutable asset ID,
   and independently verify the complete bundle;
7. publish only after those checks, then require `immutable=true`;
8. download every published asset by ID, verify again, and recheck previous assets;
9. record authorization, publisher/UTC time, URL/release/tag IDs, source/tree,
   asset IDs/digests, binary/manifest/lockfile/build/provenance/handoff identities,
   signing/notarization and verification results in the release's publication report.

Do not rebuild, rewrite, resign or mutate qualified artifacts during publication.
If immutability is unavailable, a mutable release is not an automatic fallback:
a separate explicit release-time decision must identify the missing control and
pinned asset identities. Otherwise leave/remove the draft and do not claim a
published stable release. The historical v0.2.0 sequence and its release-specific
owners remain recorded in the
[v0.2.0 release report](../../roadmap/archive/v0.2.0-release-report.md).

## Support policy

Podway supports currently supported macOS major versions on native Apple Silicon.
The native gate checks the deployment load command without promising a separately
pinned minimum macOS version. Another architecture/OS requires a superseding ADR
and native release gate.

## License

Source and release archives include the MIT License. Third-party dependencies keep
their own licenses and require compatibility review.
