# Android FUSE packfile failure: diagnostic plan

## Objective

Identify the first operation at which a valid Git upload-pack response becomes an invalid or unreadable pack during clone on Android shared storage. The target is a falsifiable root cause, not another confirmation that the failure correlates with `/storage/emulated/0`.

A diagnosis is considered conclusive only when the failing run records enough evidence to distinguish:
1. incorrect/truncated/corrupted side-band payload delivery;
2. incorrect assembly or write of the temporary pack;
3. read-after-write inconsistency on shared storage;
4. zlib input/state failure despite identical bytes;
5. an indexer/pack-parser defect or an invalid interaction between these stages.

## Known facts and limits

- The observed error is `error reading from the zlib stream; class=Zlib (5)`, sometimes accompanied by `packfile trailer mismatch`.
- The same workload has been reported to succeed in app-private storage and fail in `/storage/emulated/0` on affected Android devices.
- A reported reproducer splits a compressed object across side-band-64k frames. This is a strong lead, not proof that the Android failure has the same immediate cause.
- In the latest GitSync diagnostic run, a complete 69,707-byte pack was read successfully through libgit2 ODB from both private and shared storage. The live clone failed while indexing at 61/71 objects; the visible temporary file was 65,514 bytes.
- The previous snapshot attempt did not preserve the failing file: temporary-file discovery missed the `pack_git2_*` name and the failure path omitted `.git`.
- The existing git2 progress callback does not expose raw pkt-line frames. Do not infer frame boundaries from progress byte counters.
- The FNV-1a fingerprint is diagnostic only; use SHA-256 for preserved artifacts.
- Do not claim that mmap was disabled unless the exact libgit2 build and code path prove it. Do not use nonexistent options or `set_mwindow_size(0)`.

## Evidence-handling rules

- Every run gets a unique run ID. Log device model, Android/API version, app build/commit, libgit2 version/build flags, destination filesystem/path class, protocol, and test fixture ID. Redact credentials, URLs with tokens, and repository contents.
- Record monotonic timestamps and byte offsets. Distinguish received bytes, bytes passed to the indexer, bytes written, bytes read back, and indexed objects; these are not interchangeable counters.
- Preserve the exact failing temporary pack and associated index/sideband capture before libgit2 cleanup. Write to a private diagnostic directory first, then copy to shared storage; record both copy results and SHA-256.
- Never overwrite a prior capture. Include file size, SHA-256, PACK header/version/object count, trailer bytes, and whether the file is complete.
- Each experiment must state a hypothesis, controlled variables, expected observations for each outcome, and a stop/continue decision.

## Phase 0 — make the evidence path reliable

1. Derive the pack directory from the actual repository git directory (the path ending in `.git`), not by rebuilding it from the user-selected worktree path.
2. Enumerate and recognize libgit2 temporary pack names including `pack_git2_*`, as well as finalized `.pack` files. Log every candidate path, size, and modification time.
3. Capture the temporary pack at the earliest safe point before cleanup. If the callback cannot safely copy it, add a libgit2-side diagnostic hook at the point where the temporary pack is closed/removed or where the indexer reports failure.
4. Save the captured file and metadata into app-private storage, fsync/close it, compute SHA-256, then copy it to shared storage and verify SHA-256 again.
5. Add a self-test for path derivation and temporary-name discovery. It must exercise the exact `.git/objects/pack/pack_git2_*` layout.
6. Run a clone on the affected device and verify that a failing run produces a non-empty, stable capture before attempting any deeper interpretation.

**Gate:** do not proceed until a failure capture is reliably preserved, or a libgit2 cleanup hook is implemented and verified. A missing capture is a diagnostic failure, not a result about FUSE.

## Phase 1 — capture the actual side-band stream

The Rust/git2 progress callbacks are insufficient. Instrument the transport/side-band demultiplexer in the exact libgit2 version used by the APK.

### Confirmed libgit2 1.9.7 call path (source inspection)

The app lockfile resolves `libgit2-sys 0.18.8+1.9.7` and `git2 0.21.0`. In libgit2 v1.9.7, `git_smart__download_pack` in `src/libgit2/transports/smart_protocol.c` parses side-band packets and calls `writepack->append(writepack, p->data, p->len, stats)` once for each `GIT_PKT_DATA` payload. This is the correct point to log frame sequence, payload length/hash, and cumulative pack offset.

`git_indexer_append` in `src/libgit2/indexer.c` writes each payload through `append_to_pack`. On Android (`!GIT_WIN32`), that path uses `p_pwrite`, not mmap. It then increments the in-memory pack size, invalidates existing mwindow mappings with `git_mwindow_free_all`, and parses objects. During parsing, `git_packfile_stream_read` in `src/libgit2/pack.c` obtains bytes through `pack_window_open` → `git_mwindow_open` → read-only mmap, then passes those bytes to zlib. Thus the relevant mixed-I/O boundary is **pwrite during append, followed by mmap during immediate indexer readback**; it is not mmap-based writing.

The generic `error reading from the zlib stream` is set in `git_packfile_stream_read` when either `git_zstream_set_input` or `git_zstream_get_output_chunk` fails. `zstream_seterr` accepts `Z_OK`, `Z_STREAM_END`, and `Z_BUF_ERROR` (the latter is explicitly nonfatal for incomplete input); other zlib return codes become errors. Therefore a merely incomplete compressed stream at a side-band boundary should not, by itself, produce this error. The exact zlib return code/message and bytes seen through the mmap window must be captured before the wrapper overwrites the message.

Relevant pinned source: [smart_protocol.c](https://github.com/libgit2/libgit2/blob/v1.9.7/src/libgit2/transports/smart_protocol.c), [indexer.c](https://github.com/libgit2/libgit2/blob/v1.9.7/src/libgit2/indexer.c), [pack.c](https://github.com/libgit2/libgit2/blob/v1.9.7/src/libgit2/pack.c), [mwindow.c](https://github.com/libgit2/libgit2/blob/v1.9.7/src/libgit2/mwindow.c), [zstream.c](https://github.com/libgit2/libgit2/blob/v1.9.7/src/util/zstream.c).

For each pkt-line, record:
- frame length and channel (data/progress/fatal);
- stream sequence number and monotonic timestamp;
- payload length and cumulative pack-payload offset;
- whether the frame is flush/delimiter/response-end;
- SHA-256 of payload bytes, or a rolling hash plus a securely preserved raw fixture when payload disclosure is acceptable;
- return/error status from frame parsing.

Do not log credentials or unrelated protocol messages. Prefer a local deterministic fixture for payload capture.

**Gate:** establish the exact concatenated pack payload length and hash, and whether the frame containing the failing compressed object is complete and correctly delivered to the pack writer.

## Phase 2 — trace pack writes and readback

Instrument the libgit2 pack/indexer path at the points where received pack bytes are appended and where the indexer reads them. For each operation record:
- logical pack offset and requested length;
- actual bytes accepted/returned;
- file descriptor identity and path (redacted to path class where needed);
- syscall result, errno, short write/read, seek offset, and file size before/after;
- SHA-256 of bounded chunks at the writer input and at readback;
- whether reads overlap a region that is still being written.

On failure, preserve the file before cleanup. Compare:
1. concatenated side-band payload;
2. bytes accepted by pack writer;
3. bytes read back by indexer;
4. preserved on-disk bytes.

Use chunked hashes and first-differing-offset reporting. A whole-file hash alone cannot localize the first divergence.

**Gate:** identify the first boundary where bytes or lengths diverge. If all bytes match, move to decompression/parser tracing.

## Phase 3 — trace zlib and indexer state

At the exact inflate call used by libgit2, record (without logging object contents):
- compressed input offset and length;
- bytes actually consumed;
- zlib return code and message;
- output bytes produced;
- stream end / need-input / data-error state;
- object header/type/declared size and object ordinal where available;
- indexer error code and the caller that propagates it.

Re-run the preserved failing pack as an immutable input in app-private storage and shared storage, using the same instrumented libgit2 build. Also run the same pack through an independent Git implementation/tool where available.

**Gate:** determine whether zlib receives different bytes, receives identical but incomplete bytes, reports a data error on identical complete bytes, or succeeds while a higher-level indexer fails.

## Phase 4 — deterministic Android replay and controlled matrix

Use the anonymized `raw_response.bin`/mock server fixture already associated with libgit2 issue #7122, after verifying its provenance and checksum. Replay the exact response on the affected Android device; do not rely only on a live remote repository whose response may change.

Run the same fixture in:
- app-private storage;
- shared storage `/storage/emulated/0`;
- shared storage with a completed pack copied in after transfer (separates streaming writes from later reads);
- repeated runs with the same build and fixture.

Keep protocol, fixture bytes, libgit2 build, app build, and repository contents constant. Record the Android build fingerprint and filesystem/storage configuration.

Interpretation:
- Fails in both locations with identical input: investigate side-band/parser/zlib/indexer independently of FUSE.
- Fails only while streaming into shared storage, but succeeds after copying the completed pack: investigate concurrent read/write visibility, write ordering, or file-size/seek semantics.
- Fails when reading the completed copied pack only on shared storage: investigate filesystem read/seek behavior.
- Side-band bytes differ from writer input: investigate transport demultiplexing/buffering.
- Writer input matches disk but indexer readback differs: investigate file I/O/cache/seek path.
- All bytes match and zlib fails identically: investigate zlib call parameters/state and libgit2 parser logic.

## Phase 5 — isolate and prove the cause

For the first divergent operation:
1. Create a minimal reproducer that contains only the relevant fixture and operation.
2. Change one variable at a time (storage location, streaming vs completed file, protocol framing, libgit2 build/version).
3. Repeat enough times to distinguish deterministic failure from a race.
4. Verify a proposed fix against the original failing fixture and the affected Android device.
5. Verify the fix does not regress private storage or normal repositories.

A root-cause report must include:
- the first failing operation and source location in libgit2 / Android I/O path;
- exact input/output lengths and hashes immediately before and after it;
- reproducible steps and fixture checksum;
- why the failure is specific to the affected Android/storage conditions;
- a fix or a narrowly scoped upstream issue with evidence.

## Implementation order

1. Fix and test temporary pack discovery, correct git-dir path derivation, and preserve the failing pack before cleanup.
2. Build an instrumented libgit2 diagnostic variant that captures decoded side-band DATA payload boundaries, pack writer/indexer I/O, and the original zlib error. The current patch uses a fail-closed script against the exact locked Cargo registry source; app-level progress callbacks alone cannot supply this evidence.
3. Add zlib/indexer boundary diagnostics.
4. Add deterministic fixture replay on Android and run the private/shared matrix.
5. Localize the first divergence, construct a minimal reproducer, then test a fix.

## Current status

- Phase 0: **capture path exercised on Android; complete failing-pack preservation not yet achieved**.
  - Fixed temporary-pack discovery to include extensionless `pack_git2_*` files and both worktree/bare git-dir pack layouts.
  - Added a Rust regression test for capturing an extensionless `pack_git2_*` file under `.git/objects/pack`.
  - Made each clone use a unique snapshot directory and retained the most recent successful pre-cleanup snapshot path so the failure handler can replay it after libgit2 removes its temporary file.
  - Android run `log_0(9).log` confirms that the extensionless temporary file is found and copied into the per-run private snapshot directory. After the clone fails, the handler successfully reuses the last snapshot even though the original pack directory is already unavailable.
  - The preserved snapshot is only 65,514 bytes. Its size and trailing bytes remain unchanged through progress `61/71`; it is not a complete pack. `pack_io=OK` confirms ordinary sequential/seek reads of the snapshot, not pack validity. Reindexing the snapshot fails identically in private and shared storage with `missing trailer at the end of the pack`.
  - The clone error remains `error reading from the zlib stream; class=Zlib (5)`. The complete-pack ODB probe still succeeds in both storage locations. These observations narrow the failure to the streaming/indexing path but do not identify the first faulty operation.
  - Still required: establish why the temporary file remains 65,514 bytes while the indexer reports 61 objects, preserve the complete input at the point of failure (or capture writer input), add SHA-256/chunk hashes, verify Rust test/build in CI, and inspect the captured artifact independently.
- Source inspection completed for the exact dependency version (`libgit2 1.9.7`). The download path appends each DATA side-band payload to the indexer; Android writes with `pwrite`, then the indexer immediately reads through read-only mmap windows. The generic zlib error masks the underlying zlib return code/message; `Z_BUF_ERROR` is accepted as nonfatal, so a simple frame boundary/incomplete-input condition alone does not explain the reported fatal error.
- Phase 1: **native Android logcat sink implemented; build and device execution pending**. `scripts/patch-libgit2-diagnostics.py` patches only the locked `libgit2-sys 0.18.8+1.9.7` source in Cargo's registry after `cargo fetch`, and fails closed if the pinned source anchors differ. On Android it routes the diagnostic records through `__android_log_print` with tag `GitSyncLibgit2`; on host builds it retains `stderr`. The patch also adds the Android `liblog` link directive from the pinned crate's build script. It logs decoded DATA side-band payload sequence/length/cumulative offset and append result in `git_smart__download_pack`; logical indexer append offsets and each `pwrite` result/errno in `indexer.c`; and the underlying zlib return code/message, input/output counters, pack offset, and mmap window length before `pack.c` replaces the error with its generic message. These records still do not capture raw pkt-line header bytes, payload hashes, or mmap bytes themselves. The next gate is a successful Android APK build, followed by checking that a known side-band DATA record reaches the collected logcat and then reproducing the zlib failure to obtain `inflate_failure`. A successful CI build alone does not complete this phase.
- Expanded byte-level instrumentation is now implemented in `scripts/extend-libgit2-diagnostics.py` and invoked after the pinned-source patcher:
  - SHA-256 for each decoded side-band DATA payload before `writepack->append`.
  - SHA-256 for each `pwrite` input chunk and each logical indexer append.
  - SHA-256 for the exact read-only mmap window returned to `git_packfile_stream_read`, with pack offset and window length.
  - A record for every actual zlib `inflate()` call: input SHA-256/length, consumed and remaining input, output capacity/produced bytes, zlib return code/message, totals, Adler checksum, and data type.
  - Failure records retain the pre/post zstream counters and the mmap-window fingerprint before the generic libgit2 error replaces the zlib message.
  - This is diagnostic-only instrumentation; it does not change zlib inputs, pack bytes, or mmap/write behavior. It still does not preserve raw pkt-line headers or the full raw server response.
  - **Build/device verification pending**. CI must first prove the patch applies to the locked 1.9.7 sources and compiles; then an Android run must verify the new records are present in the exported logcat ZIP.
- Phase 2–5: **not started**.
- Existing complete-pack ODB read probe passed on private and shared storage, but it does not test the streaming write/read race.
- No root cause or fix has been established.


## Clone-correlated log markers

The Dart clone wrapper records `clone_start` and `clone_end` with a per-operation ID and the final success/error message in the regular application log. The native `GitSyncLibgit2` logcat capture remains a separate ZIP entry; these app-level records make it possible to distinguish a standalone ODB probe from a failed clone when correlating timestamps. Device verification is still required.

The native transport instrumentation now emits `clone_begin id=N` and `clone_end id=N result=...` around `git_smart__download_pack`. Each decoded side-band DATA/append pair includes that native `clone_id`. Indexer `pwrite`, mmap, and zlib records do not yet carry an explicit ID; they must be interpreted only when timestamped between the matching native begin/end markers. The Dart wrapper separately logs its own `clone_start`/ `clone_end` ID and final user-visible error in the normal app log. These IDs are independent; correlate the two streams by timestamps, not by assuming the numeric IDs match.

## Lightweight Android diagnostic app (proposed next workstream)

The current full GitSync APK is an unnecessarily heavy vehicle for repeating one clone experiment. Add a dedicated diagnostic entry point/app whose only job is to reproduce the libgit2 clone and export evidence. Keep it separate from production UI and background services, but reuse the same pinned Rust/git2/libgit2 code and diagnostic patchers so that the test exercises the same native implementation.

### Minimal UI

One screen, no navigation or account setup:
- **Clone destination** — editable path, defaulting to a safe test directory on shared storage (the user can change it).
- **Log destination** — editable folder/path, defaulting to a dedicated diagnostics folder in shared storage.
- **Test** — runs the fixed mock-server/fixture clone scenario, shows current phase and final result, and prevents overlapping runs.

The harness must not silently switch the requested destination to app-private storage. It must report the canonical destination path and whether the target is app-private or shared storage before starting.

### Log export

After every run (success or failure), automatically write a uniquely named run directory containing:
- ordinary app/test-run log with run ID, timestamps, app build/commit, Android/device metadata, selected paths, fixture ID and final error;
- GitSyncLibgit2 native logcat records for the same run;
- available pack snapshot(s), metadata and SHA-256 fingerprints;
- a small manifest describing which artifacts were captured and which were unavailable.

Write to a user-visible external location such as Documents/GitSyncDiagnostics or Download/GitSyncDiagnostics, using Android's Storage Access Framework or MediaStore as appropriate for the supported Android versions. Do not rely on broad legacy storage permissions. Export must be best-effort and must never overwrite an earlier run; show the resulting directory/URI and report partial export failures explicitly.

### Installation and preservation of existing settings

The desired update-in-place behavior requires the diagnostic APK to use the **same Android application ID and signing certificate** as the installed GitSync APK, and a compatible/increased versionCode. Android then treats it as an update and normally preserves app data. A different application ID installs side-by-side but does not inherit the existing app's settings. A different signing certificate cannot update the installed app and may force an uninstall, so this must be verified before implementation.

Important caveat: an APK signed with the CI's ephemeral debug keystore will not reliably update an APK signed by another key (including a Play-installed build). First identify the actual distribution/signing path used on the test device. Do not claim settings preservation until an update-over-existing-install test confirms it. If the installed build comes from Play, the diagnostic build must use a signing route compatible with that installed package; otherwise offer a side-by-side harness rather than asking the user to uninstall and lose data.

### Keeping builds short

A separate screen alone will not make the native build fast: the pinned Rust/libgit2 library is the essential code under test and must still be compiled for Android. The harness should avoid compiling production-only Flutter UI, integrations, background services, code generation, release assets and unrelated features where technically possible. Prefer a small dedicated Flutter target or native Android shell linked to the same Rust diagnostic library, with Cargo/Gradle caches retained. Measure each CI stage before and after; do not remove Rust tests or change libgit2 versions merely to shorten the build.

The build workflow should produce the diagnostic APK only when the commit message contains [build-apk] (or on manual dispatch, if retained). Documentation-only changes must not start an Android build. Keep the existing full-app build available separately until the harness is validated.

### Acceptance gates

1. Confirm application ID, signing certificate fingerprint and version-code behavior against the APK currently installed on the test device.
2. Build the smallest viable harness while linking the exact same pinned Rust/git2/libgit2 implementation and instrumentation.
3. Verify that installing it over the existing app succeeds without uninstalling and that existing settings/data remain intact. If signature compatibility cannot be guaranteed, use a side-by-side package and explicitly record that it has separate settings.
4. Verify one-button clone execution against the same mock fixture, for both shared and private destinations.
5. Verify native and app logs carry a common run ID (or an unambiguous correlation manifest), and include the actual clone failure rather than only an ODB probe.
6. Verify automatic export to the selected external folder on the supported Android versions, including a failure run and a partial-export case.
7. Compare clean and cached CI build times. Set a practical target only after measuring; the goal is to remove unnecessary Flutter/app work, not to promise a sub-minute build while compiling the same Rust dependency.

### Status

- This workstream is **planned, not implemented**. The existing diagnostic instrumentation remains the source of truth until the lightweight harness passes the acceptance gates above.
- First implementation task: inspect the Android application ID, signing configuration and installed APK provenance; then choose between an update-compatible diagnostic variant and a side-by-side package. Do not create a second app ID and describe it as an in-place update.
- The current assets/libgit2-logcat.log plus assets/log_0.log pair from APK build #55 proves the app-level clone failed with Zlib (5), but the native log lacks clone_begin, side-band records and inflate_failure. The harness must make this correlation gap impossible: capture logs for the complete run, not just a filtered tag dump detached from the app's run lifecycle.

### Repository configuration inspected after drafting this proposal

- Android namespace and release application ID are both `com.viscouspot.gitsync`.
- The current debug build adds `.dev`, so its package is `com.viscouspot.gitsync.dev`; it is not an update to a release-installed `com.viscouspot.gitsync`.
- The current workflow builds `flutter build apk --debug --target-platform=android-arm64`. It does not show a stable debug signing key being configured in the repository. CI-generated debug signing therefore must not be assumed compatible across builds.
- Consequently, the current Test APK cannot be assumed to install over a release/Play install, and even repeated CI debug APKs may not be update-compatible if their debug signing certificate changes. This is a concrete likely contributor to the reinstall/settings-reset friction, but the installed package name and signing certificate on the test device still need to be checked.
- The diagnostic harness should use an explicitly configured, stable signing identity for its intended install target. Do not commit a keystore or passwords; use protected CI secrets. If no compatible signing identity is available, a side-by-side package is safer than pretending update-in-place will work.


## Lightweight diagnostic APK — first implementation

A separate Flutter entrypoint now exists at `lib/diagnostic_main.dart`. The CI APK build targets this entrypoint rather than the full production UI. It reuses the repository's existing Rust/libgit2 bridge and therefore exercises the same pinned native Git implementation; it is not a mock Git implementation.

The minimal screen provides:
- HTTPS repository URL;
- clone destination path, with Android directory picker;
- optional log output path;
- one action to clone and then export a combined diagnostic log.

The capture includes app-side clone lifecycle/progress/sideband messages and attempts to append Android logcat records for the `GitSyncLibgit2` tag. If direct writing to the entered log path is unavailable, the app opens Android's save-file picker and writes the log through the picker.

### Important limitations before device use

- This is a reduced Dart entrypoint, not yet a separately minimized Android/Flutter project. The existing `pubspec.yaml` plugin graph and Rust crate still participate in the build, so build-time savings must be measured rather than assumed.
- The diagnostic APK currently uses the existing debug build type and its `.dev` application ID (`com.viscouspot.gitsync.dev`). It has **not** been proven installable over an already installed diagnostic APK while retaining app data: GitHub-hosted runners may generate different debug signing keys. Same application ID alone is insufficient; Android also requires a matching signing certificate. Do not uninstall the current app to test this APK until its signer fingerprint has been compared.
- The harness currently makes unauthenticated HTTPS clones. SSH and authenticated-provider setup are not included yet.
- No successful Android device test has been performed for this new entrypoint, SAF export behavior, or logcat capture. CI compilation is the next gate, followed by installation/update verification and an on-device run.

### Acceptance sequence

1. Confirm the new target compiles and the artifact is produced.
2. Compare package name and signing-certificate SHA-256 with the installed diagnostic app before attempting an update.
3. Verify that updating in place preserves app data; if signing differs, stop and plan a safe migration rather than uninstalling.
4. On device, clone the same mock repository to shared and private destinations; confirm the exported file contains matching app run ID, native clone/sideband markers, indexer writes, mmap/zlib records, and final status.
5. Measure build stages against the full-app build. Only split into a standalone Flutter project or native Android shell if this entrypoint does not materially reduce build time.

## Standalone Kotlin diagnostic app — implementation started

A separate native Android project now lives under `diagnostic-android/`; its JNI Rust library is in `diagnostic-rust/`. This is no longer the reduced Flutter entrypoint. The CI workflow is being changed to build this project directly, without installing Flutter, running Dart dependency resolution, generating Flutter-Rust-Bridge bindings, running the full Flutter analyzer, or compiling the production Flutter application.

Current implementation:
- Native Kotlin Activity with HTTPS repository URL and clone destination path fields.
- Native Rust JNI entrypoint using `git2 = 0.21.0`, with vendored libgit2/OpenSSL, HTTPS, SSH and static zlib features aligned with the main Rust crate.
- CI runs the existing fail-closed libgit2 diagnostic patcher against the pinned `libgit2-sys 0.18.8+1.9.7` source before compiling the JNI library.
- Arm64-only APK; separate package ID `com.viscouspot.gitsync.diagnostic`, so it installs side-by-side and does not require changing or uninstalling GitSync.
- The app requests Android's all-files access special permission to test a raw shared-storage destination such as `/storage/emulated/0/Download/...`.
- After each clone it collects `GitSyncLibgit2` and `GitSyncDiag` logcat tags and saves a report automatically under `Downloads/GitSyncDiagnostics` through MediaStore.
- The current harness is unauthenticated HTTPS only; use a public repository or mock server that does not require credentials.

Build status at the time of this update: CI run #67 failed in the instrumentation preparation step because Cargo resolved libgit2-sys 0.18.9+1.9.8 instead of the patcher's required 0.18.8+1.9.7. The native crate now pins libgit2-sys 0.18.8 explicitly; CI run #68 is in progress. A successful APK build is not yet confirmed, and there has been no device-side verification of JNI loading, shared-storage permission, clone behavior, or automatic log export. Do not treat the implementation as complete until the APK is installed and the same mock clone is run against both shared and private destinations.

Expected build-time savings are not yet measured. The expensive native libgit2/Rust compile remains by design; the Flutter engine, plugin graph, FRB code generation, Dart package resolution, and production UI compilation are removed from this diagnostic APK path.

### Kotlin APK build failure #68

CI run #68 reached the native Rust build. The pinned libgit2 patch step passed. The failure was in vendored OpenSSL cross-compilation, not Kotlin or libgit2 diagnostics:
`/bin/sh: aarch64-linux-android-ranlib: not found` while running OpenSSL `make install_dev`.

The NDK provides `llvm-ranlib`, not a target-prefixed `aarch64-linux-android-ranlib` executable. The workflow now exports:
`RANLIB_aarch64_linux_android="$NDK_BIN/llvm-ranlib"`
alongside the existing Android linker, C compiler and archiver settings. The next CI run must confirm that OpenSSL completes and then proceed to JNI linking and Gradle packaging. APK/device verification remains pending.

### Plain HTTP test server: TLS/SSH removed

The test server uses plain `http://`, so the standalone diagnostic crate no longer enables `https` or `ssh`, and no longer enables `vendored-openssl`. It keeps vendored libgit2 and static zlib. The OpenSSL-only NDK `ranlib` compatibility setup was removed from the workflow.

This is appropriate only for the isolated diagnostic harness and an unauthenticated test endpoint. HTTP is unencrypted; do not send passwords, tokens, private repository credentials, or other secrets through it. The main GitSync application dependencies are unchanged.

The first run triggered by the Cargo feature change (#73) was cancelled by a subsequent workflow-file update before a build result was produced. A successful build without OpenSSL is still pending.

