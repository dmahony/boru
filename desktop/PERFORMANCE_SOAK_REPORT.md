# BRT-065 UI performance and memory validation

**Status: FAIL; overall provisional performance-budget acceptance NOT MET.** Startup and idle-memory limits fail; 20 route cycles exceeded the RSS-growth allowance; one repeated media run exceeded the 128 MiB RSS/PSS allowance. Thumbnail latency and the later thumbnail-burst run were within budget. The historical 1,000-event burst FAIL on build `5dbf6ac1…` is superseded for the renderer drain metric by task `t_d70e43dd` run4 on artifact `18506adf…`: peak 1,000, drain 46 ms (PASS vs 5 s). The 10k-message scroll, qualifying peer-transfer, Windows/macOS and matched-Iced rows remain NOT RUN; no overall sign-off is claimed.

## Provisional baseline provenance

The budgets in this report are the **provisional BRT-006 baseline selected by the operator at the user's direction on 2026-12-09 because no inspectable source thresholds were discoverable**. They are prospective targets, not previously approved values. Any measured miss is FAIL and requires triage; missing evidence remains NOT RUN.

## Revision and environment

- Current task source revision: `e4fcc1d90`; integrated screen-share base: `578bdc5986cde33277315f34c865e9e4e82f7d45`; disposable 10k seeder: `581cb04ec3df5eff2aef38df783973fa3b1ede1e`.
- Continuation-pass source revision: `2c7a8181ad74929abc1ed2e20653ec6fd48aa0f5` (adds aggregate event-backlog/listener diagnostics and the runtime probe) built as `5dbf6ac1…`; the new event-burst and listener-count evidence below belongs to that build, not to `e4fcc1d90`.
- Host: DEBSRV, Debian 12 x86_64, isolated Xvfb display `:106`, task-owned WebDriver/native driver ports `4971/4974`, isolated `run10043` profile. Native Windows/macOS hosts were not available.
- Final Tauri release build (custom protocol enabled) succeeded via `/home/dan/bin/rb`; binary `/media/4TBA/boru-build/work-target-1/release/boru-desktop`, SHA-256 `ba61491217be05382acf675c81bb8bd7ca7c1cfa69b89739f38791ce34c5df89` (45,034,648 bytes). One later WebDriver attempt returned HTTP 500 after launch; it produced no new accepted sample and does not replace the complete archived media run on the prior two-frame artifact.
- The 10k signed-message profile was seeded with `DesktopRuntime`, `ConversationStore`, and `MessageStore` through the committed opt-in seeder. The UI opened the real room, but renders only the newest 50 entries and exposes no older-history scroll handler; this cannot satisfy the 10k scrolling workload.
- Frontend checks on DEBSRV: latest `pnpm test` 12 files/41 tests PASS; `pnpm typecheck` PASS; release Vite build PASS (benchmark-enabled JS 424.75 kB raw/129.27 kB gzip; CSS 12.94/3.48 kB gzip). Root Iced `rb check --features gui --bin boru` PASS before the final media-only change. A full `rb test --features gui` attempt exited 255 during broad test binary/link work without a reliable test summary; do not count it as PASS.
- Windows/macOS and matched Tauri/Iced runs remain NOT RUN. Older build/smoke probes below are historical only and do not supersede this measured run.

## Automated frontend and bundle checks

| Check | Result | Evidence |
|---|---|---|
| Frontend tests | PASS | DEBSRV `pnpm test`: 12 files, 41 tests |
| TypeScript typecheck | PASS | `pnpm typecheck` |
| Vite production build | PASS | DEBSRV `VITE_MEDIA_BENCHMARK=1 pnpm build`, Vite 7.1.12 |
| Bundle inventory | PASS (size only) | Benchmark-enabled JS 424.75 kB raw / 129.27 kB gzip; CSS 12.94 / 3.48 kB gzip; HTML 0.35 / 0.26 kB gzip. Size is not a performance pass. |
| Iced release compile | PASS (compile only) | DEBSRV optimized `boru` build; no interactive session claimed |
| Tauri release build | PASS | `/home/dan/bin/rb build --release --manifest-path desktop/src-tauri/Cargo.toml --features custom-protocol`; artifact hash recorded above |
| Iced compile check | PASS (compile only) | `/home/dan/bin/rb check --features gui --bin boru`; no Iced runtime or paired comparison |
| Iced functional runtime | NOT RUN | Compile evidence only |

No render/IPC optimization was made: no measured profile identifies an actionable hotspot, so speculative changes were avoided. Existing Iced source was not altered by the renderer instrumentation integration.

## Runtime measurement matrix — Linux / Debian 12

Startup sample counts are 5 cold-process launches and 10 subsequent launches; idle has 31 observations / 30 CPU intervals; route cycles have 20 samples; the final visibility media run has 15 UI rows and 187 process-tree samples. Percentiles use nearest-rank (`sorted[ceil(p*n)-1]`, zero-based). Raw series are archived under `desktop/performance-results/`.

| Workload / provisional budget | Samples | Result | Notes |
|---|---:|---|---|
| Cold start to interactive room, >=5; p95 <=5.0 s | 5/5 | **FAIL** | Process-spawn-to-room-marker p95 16.2956 s (5 cold-process samples), nearest-rank; raw `linux-debian12-run10043-startup-raw.json`. |
| Warm start, >=10; p95 <=2.5 s | 10/10 | **FAIL** | Subsequent fresh app-process launches p95 16.1210 s (10 warm-process samples), nearest-rank; periodic ~16 s stalls require triage. Same raw startup file. |
| Idle CPU after 60 s warmup for 5 min, <=2% one core; RSS <=350 MiB | 31 snapshots/300 s; 30 CPU intervals | **CPU PASS / RSS FAIL** | Mean CPU 0.54835%; summed RSS max 496,028 KiB (484.4 MiB), above the 350 MiB cap; PSS max 316,633 KiB (309.2 MiB), below it. RSS sum double-counts shared mappings, so PSS is shown as context, not substituted for the RSS criterion. Raw `linux-debian12-run10043-seeded-room-idle-raw.json`; only newest 50 messages were rendered. |
| Seeded 10,000-message room, >=3 full scroll sweeps; p95 <=33 ms, p99 <=50 ms, no stall >250 ms | 0/3 qualifying | NOT RUN | Bounded older-history paging/windowed rendering is implemented in sibling change `916d0637…`, but no qualifying 10k scroll-sweep runtime series was collected in this task. The pre-fix newest-50 limitation and exploratory 17/17/68 ms observations are historical, not evidence for the current UI. |
| 20 route cycles; growth <=max(10%,50 MiB), subscriptions/listeners return to baseline | 20 | **FAIL (RSS)** / listener counts PASS (continuation build) | Process-tree RSS grew 54,664 KiB (53.38 MiB) against a 50 MiB larger allowance on `93adcfc9…`; the continuation build `5dbf6ac1…` observed aggregate listener count 1 at baseline, 1 after every one of 20 route cycles, and 1 after 5 s idle (raw `linux-debian12-t62a3aa51-event-burst-listener-raw.json`). Wrapped invoke p95/p99 35/44 ms and event queue peak/depth 0 on the original build. |
| First visible thumbnail p95 <=2.0 s | 5 first-visible samples | PASS (Linux/Xvfb only) | Two-animation-frame visibility marker; nearest-rank p95 11 ms. PNG fixture 8,235 bytes, SHA-256 `572adc249900ebd5433b91e276abec7c047d272d7c370dcb8b641f99ff1e20a7`. Raw `linux-debian12-run10043-media-visibility-raw.json`. |
| Burst of 100 thumbnails; <=128 MiB RSS increase, no stall >250 ms | 5 x 100 thumbnails | **FAIL (observed high-water); later run within budget** | One dense repeat observed +135.13 MiB RSS / +135.90 MiB PSS in a later video trial; the complete visibility run observed +93.90 MiB RSS over its pre-suite baseline and max timer-gap 9 ms during thumbnail windows. Long-task observer unavailable. Preserve the earlier miss; raw `linux-debian12-run10043-media-highwater-raw.json` and `linux-debian12-run10043-media-visibility-raw.json`. |
| 1 GiB or largest documented peer-transfer; throughput/errors/peak RSS and <=128 MiB increase | 0 qualifying peer-transfer bytes | NOT RUN | 88,824-byte WebM exercised only the local media IPC upload/read/preview path; it is not a peer transfer or 1 GiB fixture. Actual `downloadMedia`/peer-transfer streaming and memory gate remain NOT RUN. The media IPC read method assembles a Blob and is not evidence for large-file boundedness. |
| Small Tauri command latency p95 <=100 ms, p99 <=250 ms; backlog <=1,000 and drains within 5 s | 140 route invokes; 854 media invokes; 1,000-event burst x2 on `5dbf6ac1…`, 1,000-event burst on `18506adf…` | **PARTIAL (latency) / PASS (latest burst)** | Historical continuation build `5dbf6ac1…` burst runs drained in 17,129/17,695 ms (FAIL; preserved below). After coalescing, run4 on source `1b33764d…`, artifact SHA-256 `18506adf…`, peaked at 1,000 and drained in 46 ms with 3 wrapped invokes (p50/p95/p99 2/7/7 ms); peak and drain budgets PASS for the live renderer bridge only. Earlier route/media invoke latency summaries remain separate. Raw `linux-debian12-t_d70e43dd-event-burst-run4-raw.json`. Native Rust event-emission cadence remains unmeasured. |
| CPU/memory profile and soak | 0 | NOT RUN | Build and unit tests are not profiling evidence |
| Matched Tauri vs Iced comparison | 0 pairs | NOT RUN | No same-host/OS/workload/fixture/build-mode paired run |

## Other OSes and fixture status

- Windows: NOT RUN; no Windows runtime host/evidence.
- macOS: NOT RUN; no macOS runtime host/evidence.
- Thumbnail fixture: measured on Linux/Xvfb; image identity/hash/size recorded in raw media result.
- Qualifying 1 GiB/largest documented peer-transfer fixture: NOT RUN; local 88,824-byte WebM is media IPC only, not a peer transfer.

## Decision and remaining gate

Frontend tests/typecheck/build and release Tauri build pass; Iced compiles. Cold/warm startup p95s are 16.2956/16.1210 s, and the 5-minute room-idle run's process-tree RSS sum reached 484.4 MiB (>350 MiB), while PSS was 309.2 MiB and mean CPU 0.54835%. Route-cycle RSS grew 53.38 MiB (>50 MiB); one media repeat exceeded the 128 MiB high-water limit, though the separate complete thumbnail visibility run stayed within it. These budget misses require triage without threshold changes. The 10k scroll, qualifying peer transfer, listener counts, event-burst behavior, matched Iced/Tauri, and Windows/macOS remain NOT RUN/PARTIAL. No overall acceptance sign-off is claimed.

## Recovery probe — 2026-12-14 11:05 +1100

Revalidated source and remote environment without changing the integrated source or starting/attaching to any shared GUI session:

- HEAD remains `578bdc5986cde33277315f34c865e9e4e82f7d45`; verified source hashes remain the recorded values for the Tauri manifest, root lockfile, Tauri `lib.rs`, and `desktop/src/main.tsx`.
- DEBSRV is Debian 12 x86_64. The verified release artifact still exists at `/media/4TBA/boru-build/work-target-1/release/boru-desktop`, size 44,596,120 bytes, SHA-256 `4aef0e94cdf6cb41991e07c6a8626f0a46004cb113ef5a8f6a80a64df24a4dcb`; no rebuild was performed.
- Current process inventory shows persistent unrelated `tauri-driver`/`WebKitWebDriver` pairs on ports 4485/4490, 4529/4534, 4539/4544, 4569/4574, 4589/4594, 4599/4604, 4619/4624, 4629/4634, 4639/4644, 4649/4654, and 4449/4454; Xvfb displays :84–:87 and :99–:100 also remain live. Their ownership is unattributed. No matching `cargo`/`rustc` or `boru-desktop` process appeared in this probe. No process was stopped or reused.
- Runtime sample count remains zero. A fresh, task-owned interactive session and deterministic 10k-message/media fixtures are still not available to this worker, so startup-to-room, scrolling, route-cycle, thumbnail, transfer, live IPC/event-backlog and soak rows remain **NOT RUN**. This probe adds no performance sample and no budget verdict. Windows/macOS and matched Iced/Tauri remain NOT RUN.

## Recovery probe — 2026-12-14 12:13 +1100

Performed a fresh read-only DEBSRV probe; did not attach to or stop existing sessions:

- Verified the release artifact checksum again: SHA-256 `4aef0e94cdf6cb41991e07c6a8626f0a46004cb113ef5a8f6a80a64df24a4dcb` at `/media/4TBA/boru-build/work-target-1/release/boru-desktop`.
- At the initial read-only probe, the selected candidate WebDriver ports `4811/4814` and prior `4452/4453` were not listening, but multiple unrelated `tauri-driver`/`WebKitWebDriver` processes and Xvfb displays remained active and unattributed. No `boru-desktop` process was listed. I did not reuse those sessions; the separate task-owned WebDriver session is documented below.
- Fixture scan under `/media/4TBA/boru-build` found no file larger than 100 MiB; the PNGs found were unrelated evidence images, not a documented thumbnail/transfer fixture. No qualifying 1 GiB or largest-documented transfer fixture was identified. Thumbnail and transfer rows remain **NOT RUN**, not PASS.
- This probe produced zero workload samples and changes no matrix counts or verdicts. All original provisional budgets and sample-count requirements are unchanged; every runtime row stays **NOT RUN**.
- Follow-up task-owned interactive launch via a fresh `xvfb-run -a dbus-run-session` session, isolated temporary HOME/XDG profile, and newly allocated tauri-driver/native-driver ports created a WebDriver session successfully. The visible WebView reported title `Boru`, URL `http://127.0.0.1:1420/`, and initial text `Boru Peer-to-peer chat, without a central server. Connecting…` plus media-transfer controls. WebDriver session creation took 25.62 s (includes driver startup and is NOT an app-start sample); no room was opened and no seeded workload was available, so this is harness smoke evidence only, not an interactive-room timing or budget sample. Portal FUSE permission warnings persisted. All benchmark sample counts remain unchanged and runtime budgets remain NOT RUN.

## Recovery probe — 2026-12-14 14:31 +1100

Fresh DEBSRV probe from this task run:

- Source HEAD remains `578bdc5986cde33277315f34c865e9e4e82f7d45`; Tauri manifest/lib/frontend hashes remain unchanged (`0fb337a9…`, `637904c7…`, `eb8586b5…`).
- Debian 12 x86_64. The verified release artifact remains `/media/4TBA/boru-build/work-target-1/release/boru-desktop`, 44,596,120 bytes, SHA-256 `4aef0e94cdf6cb41991e07c6a8626f0a46004cb113ef5a8f6a80a64df24a4dcb`.
- Read-only process inventory again found multiple persistent `tauri-driver`/`WebKitWebDriver` sessions (including earlier ports 4449/4454 and other unattributed pairs). Candidate ports 4811/4814 and 4452/4453 were free, but no task-owned display/WebDriver allocation was established in this run. I did not attach to, stop, or reuse any existing process.
- A broad fixture scan under `/media/4TBA/boru-build` exceeded the 40-second probe limit; it yields no fixture conclusion. Earlier scoped scan evidence recorded no >100 MiB candidate and no qualifying documented fixture. The timeout is not evidence of fixture availability.
- No workload ran and no sample count changed. Cold/warm startup, 10k scrolling, route cycles, thumbnail/transfer fixtures, live instrumentation, matched Iced/Tauri, and Windows/macOS remain **NOT RUN**. The prior WebView harness smoke is not a workload measurement.

## Recovery probe — 2026-12-14 14:39–14:46 +1100 — isolated idle-process series

This run collected one limited workload row; it does not close the acceptance gate:

- Host/build: DEBSRV, Debian 12 x86_64; integrated source HEAD `578bdc5986cde33277315f34c865e9e4e82f7d45`; release executable `/media/4TBA/boru-build/work-target-1/release/boru-desktop`, SHA-256 `4aef0e94cdf6cb41991e07c6a8626f0a46004cb113ef5a8f6a80a64df24a4dcb`.
- Created a task-owned Xvfb session on display `:101`, ports `4871/4874`, with fresh isolated HOME/XDG/runtime roots at `/tmp/boru-bench-t23df7522-run10031`. Verified loopback listeners and exact process ancestry before creating WebDriver session `f221dd65-0131-4cd5-a015-b82f89b3acdc`; page title was `Boru`, and body showed the initial “Connecting…” screen. No room was entered, so this is not representative of the required first-interactive-room state.
- Warm-up 60 s, then 30 interval samples 10 s apart covering 300 s. Linux `/proc/<pid>/stat` CPU tick deltas use 100 ticks/s; per-interval `% of one logical core = delta_ticks / (100 * 10) * 100`. Arithmetic mean of the 30 intervals: `0.1667%`; RSS range `194,208–194,360 KiB` (`189.7–189.8 MiB`). No percentile metric applies to this idle series. Raw timestamp, CPU tick, CPU %, and RSS values are archived at `desktop/performance-results/linux-debian12-run10031-idle-raw.json`.
- The process is the initial connecting view with no room, seeded messages, route changes, or media; therefore the idle CPU/RSS budget row is **PARTIAL, context-limited**, not a pass for the representative workload. No startup, scroll, route, thumbnail, transfer, or IPC/event-backlog samples were produced.
- Closed the exact WebDriver session and terminated only the known task-owned PIDs (driver wrapper, Xvfb, D-Bus, Tauri/WebKit driver, app). Verified those PIDs exited and ports `4871/4874` are no longer listening. Unattributed pre-existing sessions were not touched.
- Windows/macOS, matched Iced/Tauri, all other runtime criteria, and fixture-dependent rows remain **NOT RUN**. Budgets and required counts are unchanged.

## Recovery probe — 2026-12-14 15:38 +1100 — room-fixture capability check

- Reconfirmed integrated HEAD `578bdc5986cde33277315f34c865e9e4e82f7d45`, and the prior run's raw idle-series JSON is present and valid. `git diff --check` passes; source remains unmodified.
- Inspected the repository's deterministic Tauri test fixture at `desktop/src-tauri/src/test_fixture.rs`: it seeds two rooms and a 1,200-message history into a `tempfile::TempDir`, but the module is compiled only under `cfg(test)` and is not exposed as an app-launch seeding command. It cannot seed the separately launched production WebView profile. It is also below the required 10,000-message workload.
- Fresh DEBSRV process/port probe confirms the previously observed Xvfb and WebDriver processes still exist under unattributed ownership; port `4449/4454` is actively held. No other app process or task-owned room-seeding session was adopted. I did not attach to or stop existing processes.
- No valid workload sample was added. Startup-to-room, warm starts, seeded 10k scrolling, route cycles, thumbnail burst, qualifying transfer, live command/event metrics, matched Iced/Tauri, and Windows/macOS remain **NOT RUN**. The prior connecting-view idle series remains context-limited and is not a representative-room pass. No performance budget is signed off.

## Recovery probe — 2026-12-14 16:12 +1100 — fresh continuation check

- In this task worktree, HEAD remains `578bdc5986cde33277315f34c865e9e4e82f7d45`; only the pre-existing untracked report/results are present. The archived run10031 idle JSON remains the only runtime sample set; all workload counts and provisional budgets above are unchanged.
- Fresh `ssh debsrv` probe: Debian 12 x86_64, 212 GiB free on `/media/4TBA`; verified release executable remains 44,596,120 bytes with SHA-256 `4aef0e94cdf6cb41991e07c6a8626f0a46004cb113ef5a8f6a80a64df24a4dcb`. No `boru-desktop`, `cargo`, or `rustc` process was running at probe time. The wrapper-lock path was not located by the read-only candidate scan; no build was started, and the unchanged verified artifact was retained.
- Unattributed persistent drivers remain (tauri-driver parent/child PIDs 73197/73198, 74387/74388, 84702/84703, 87343/87344, 89840/89841, 96048/96049, 97603/97604, 98709/98710, 107508/107509, 109612/109613, 113503/113504, and 3003608/3003610); Xvfb displays :84–:87, :99 and :100 are occupied. I did not attach to, reuse, or stop them. Candidate ports 4901/4904, 4911/4914 and 4921/4924 were free at probe time, but free ports alone do not provide a seeded room or measurement harness.
## Recovery probe — 2026-12-14 17:14 +1100 — disposable room seeder and UI workload

- Inspected production setup: the app derives its profile from Tauri `app_data_dir()` and starts `DesktopRuntime` only when `secret_key.txt` exists. The earlier 1,200-message fixture remains `cfg(test)` and is not used for these production-profile measurements.
- This run implemented `desktop/src-tauri/src/bin/seed_benchmark_profile.rs`, an opt-in CLI harness that refuses non-empty profiles and any message count other than 10,000. A repeat seed attempt against this non-empty profile exited 1 with the expected refusal before writing. It uses `DesktopRuntime`, `ConversationStore::save_to_sqlite`, and `MessageStore::insert_chat_message`, writes a fresh identity key, signs unique rows, verifies `count_signed_messages_for_topic == 10,000`, reads via the production keyset reader, and stops the runtime cleanly. Built with `/home/dan/bin/rb build --release --manifest-path desktop/src-tauri/Cargo.toml --bin seed_benchmark_profile` (exit 0, 1m25s); rebuilt the release app with the same wrapper (exit 0, 55s). Release app SHA-256 remains `4aef0e94cdf6cb41991e07c6a8626f0a46004cb113ef5a8f6a80a64df24a4dcb`; current committed seeder SHA-256 `fc7bc3189de735da73dc4ed84799702f6a75ced3a6dd9d0dd5cd337f63e099e1`.
- Seeded a fresh, task-owned DEBSRV profile at `/media/4TBA/boru-build/brt065-run10043/data/computer.iroh.boru.desktop`; CLI output: `signed_messages=10000 page_reader_verified=true`. With task-owned display `:102` (1440x1000x24) and WebDriver ports 4931/4934, actual app title was `Boru`, URL `http://127.0.0.1:1420/`, and status `Connected`. Selecting the room displayed the newest 50 messages (09951–10000) and composer. The UI's `open_room` path renders 50 rows and no older-history scroll handler is present; therefore the required 10k-message UI scroll workload cannot be measured/passed from this UI. The generated message-store database was 7,258,112 bytes, SHA-256 `7dce8f8882625f52eeea6e4e0be89fb2d62a140a2f96e9e99af43c2be25ab7fd` after the UI run.
- **Exploratory route cycles:** 20 actual room open/back UI cycles completed. Open-to-visible sample count 20; nearest-rank p95 0.092805 s, max 0.096308 s. After a 60-second session warm-up and selecting the room, process RSS baseline was 226,684 KiB; after cycle 20 close RSS was 227,096 KiB (growth 412 KiB / 0.4023 MiB). This measured memory increase is within the numeric allowance, but listener/subscription counts were not externally observable; route-cycle acceptance remains PARTIAL, not PASS. This exploratory set (`linux-debian12-run10043-workload-raw.json`) is a different, earlier instrumentation build than the production-custom-protocol 20-cycle set that produced the 54,664 KiB growth in `linux-debian12-run10043-route-ipc-raw.json`; the fail-closed route verdict stands on the latter, larger-evidenced set, and neither set observed listener/subscription counts.
- **Run10043 5-minute seeded-room idle series:** selected the task-owned room button in WebDriver session `773d4ade-0d62-49cd-98cd-7bb2989c04cc`, confirmed the document contained `benchmark-message-10000`, then warmed up 60 s. The 31 RSS/PSS observations are 10 s apart from t=0 to t=300 s; there are 30 CPU intervals. App root PID 2283665 plus observed descendants 2283677/2283687 were sampled, excluding Tauri/WebKit WebDriver ancestors. `/proc/<pid>/stat` `utime+stime` deltas use 100 ticks/s. Values reconciled against the archived JSON (re-derived independently in the parent-close review on 2026-12-14 21:3x +1100): process-tree CPU arithmetic mean `0.54835%` of one core (max `1.2963%`; mean meets the <=2% budget); summed process-tree RSS peaked at `496,028 KiB` (`484.4 MiB`), above the 350 MiB cap; PSS peaked at `316,633 KiB` (`309.2 MiB`), below the cap. Summed RSS grew 6,456 KiB and PSS 5,112 KiB across the 300 s window. Raw 31 observations, 30 CPU deltas, PID set and monotonic timestamps are in `desktop/performance-results/linux-debian12-run10043-seeded-room-idle-raw.json`. Memory row is **FAIL on the summed-RSS criterion** (PSS context does not override it), CPU row is within budget; the UI open path displays only the newest 50 messages (room marker count exactly 50), so this is not a 10k scrolling soak.
- **Final run10043 reconciliation:** raw JSON was re-parsed after the latest continuation. Startup nearest-rank p95 is 16.2956 s cold (5) / 16.1210 s warm (10); the current archived 31-point idle file has mean CPU 0.54835%, process-tree RSS sum max 496,028 KiB (484.4 MiB) and PSS max 316,633 KiB (309.2 MiB). This corrects earlier prose values that did not match the archived JSON.
- **Archived workload evidence:** 20 room route cycles completed (RSS growth 54,664 KiB / 53.38 MiB; listener counts NOT MEASURED); 5 x 100 thumbnail trials have two-frame first-visible p95 11 ms and a later complete-run RSS rise of 93.90 MiB; a separate dense media repeat hit +135.13 MiB RSS / +135.90 MiB PSS, which remains a FAIL. Wrapped invokes were 140 route samples (p95/p99 35/44 ms) and 854 media-run samples (6/7 ms); no event burst was generated, so full event-backlog acceptance is PARTIAL.
- **Artifact provenance:** startup/idle/route raw sets use release artifact SHA-256 `93adcfc95bad81cc3ac5ab7bcf800226682cdb02404c4cd329b0ee1bd2ed3e0d`; the 5-trial visibility set uses artifact `5156c31a92fc1fa2db8be92d9fc1b7e8654a71d98007bbb13df07a77f9243324` and source revision `0d021779e0e9562c99c06b5bb3a2e6dfa1782189`; high-water repeat uses artifact `6f94b89e25012260710a27af6dfb6fc035c62783a9cd1a08d434659db407a163`. The final release built from current source `e4fcc1d90` has SHA-256 `ba61491217be05382acf675c81bb8bd7ca7c1cfa69b89739f38791ce34c5df89`; an attempted remeasurement on it returned WebDriver HTTP 500 before any new raw result was saved. Do not attribute earlier samples to this final binary.
- **Still open / NOT RUN:** 10k scrolling (the rendered UI only exposes 50 recent messages); qualifying large peer-transfer fixture/streaming memory; event-burst backlog under load; listener-count reset; matched Tauri/Iced; Windows/macOS. The 88,824-byte WebM was local media IPC upload/read/playback only, not a peer transfer. No performance sign-off is claimed.
- The failed final remeasurement produced a stale copy of an earlier JSON result; that mislabeled `media-final-raw.json` was removed rather than presented as final-build evidence. All retained JSON files parse successfully; `git diff --check` passes.

## Parent-close evidence review — 2026-12-14 21:28 +1100 (no new workload)

This closing pass re-derived every archived metric from the raw JSON with an independent nearest-rank implementation and did not run or claim any new workload. Verification performed:

- Source HEAD in the task worktree is `e4fcc1d9029a3c96fb59f770f44aedd17fffae4e` ("Measure rendered thumbnail visibility and transfer rates"), descending from the integrated prerequisite `578bdc5986cde33277315f34c865e9e4e82f7d45`; `git status` shows only the untracked report and `desktop/performance-results/`.
- Startup raw: 5 cold samples p95 `16.2956 s` (range 2.1155–16.2956 s), 10 warm samples p95 `16.1210 s` (range 2.1853–16.1210 s) — both reproduce the report and both exceed the 5.0 s / 2.5 s budgets.
- Seeded-room idle raw: 31 snapshots over 300.89 s, 30 CPU intervals; recomputed mean `0.54834%` of one core (max `1.2963%`), summed RSS max `496,028 KiB` (`484.4 MiB`), PSS max `316,633 KiB` (`309.2 MiB`). The CPU criterion passes; the RSS criterion fails. Earlier prose values that disagreed with the archive (mean 1.5421%, RSS 708,960 KiB, PSS 524,430 KiB) were corrected in place above; the previously written verdict is unchanged.
- Route/API raw: 20 cycles, p95 `0.3357 s`, process-tree RSS 493,448 → 548,112 KiB, growth `54,664 KiB` (`53.38 MiB`) against a 50 MiB-or-10% allowance → FAIL; wrapped invoke n=140, p95/p99 `35/44 ms`, queue peak/depth 0 at 2 s and 5 s.
- Media visibility raw: 5 still-image trials, first-visible p95 `11 ms` (PASS), max responsiveness gap `17 ms`, process-tree RSS 469,844 → 566,000 KiB (`+93.90 MiB`, within the 128 MiB allowance), 854 invokes p95/p99 `6/7 ms`.
- Media high-water raw: dense-repeat window recorded `+135.13 MiB` RSS / `+135.90 MiB` PSS → FAIL retained; the file itself notes only selected window rows of that dense series were saved, so this FAIL rests on a partial-series archive and must not be softened.
- External artifact provenance re-checked read-only on DEBSRV: `/media/4TBA/boru-build/work-target-1/release/boru-desktop` = 45,034,648 bytes, SHA-256 `ba61491217be05382acf675c81bb8bd7ca7c1cfa69b89739f38791ce34c5df89` (current source `e4fcc1d90`); seeded fixture DB = 7,258,112 bytes, SHA-256 `7dce8f8882625f52eeea6e4e0be89fb2d62a140a2f96e9e99af43c2be25ab7fd`. Local `desktop/public/media-benchmark.webm` = 88,824 bytes, SHA-256 `93f17db47fa2679e316541fb8b28d8d4888ae4d1e95a51775cc78e0ae8f246fc`, matching the media raw files. The 8,235-byte PNG thumbnail fixture is deterministically generated in-browser by `desktop/src/media-benchmark.ts` (`canvas.toBlob`, SHA-256 `572adc249900ebd5433b91e276abec7c047d272d7c370dcb8b641f99ff1e20a7`) and is not a stray file.
- Which bytes these numbers belong to: startup/idle/route use artifact `93adcfc9…`; thumbnail visibility uses `5156c31a…` at source `0d021779e`; the high-water repeat uses `6f94b89e…`. Only the startup/idle/route/RSS FAIL rows above are attributed to `93adcfc9…`; nothing is attributed to the final `ba614912…` binary, on which the remeasurement failed before producing a sample.

### Remaining fail-closed rows (verbatim from the matrix above), owned by continuation card t_62a3aa51

- **FAIL** — Cold start p95 `16.2956 s` vs `<=5.0 s` (5 samples, `93adcfc9…`).
- **FAIL** — Warm start p95 `16.1210 s` vs `<=2.5 s` (10 samples, `93adcfc9…`).
- **FAIL** — 5-minute seeded-room idle summed process-tree RSS `484.4 MiB` vs `<=350 MiB` (CPU within budget).
- **FAIL** — 20 route cycles RSS growth `53.38 MiB` vs 50 MiB-or-10% allowance; listener/subscription counts `NOT RUN`.
- **FAIL** — 100-thumbnail dense-repeat high-water `+135.13 MiB` RSS / `+135.90 MiB` PSS vs `<=128 MiB` (partial-series archive); the separate complete visibility run measured `+93.90 MiB` within budget.
- **NOT RUN** — 10,000-message scrolling (UI renders newest 50 rows only; no older-history scroll handler; exploratory 50-row sweeps are not 10k evidence).
- **NOT RUN** — qualifying 1 GiB-or-largest-documented peer transfer (only an 88,824-byte local media IPC upload/read/playback exists).
- **NOT RUN** — listener/subscription count return-to-baseline after route cycles.
- **PARTIAL** — small Tauri command latency (wrapped invoke p95/p99 `35/44 ms` route, `6/7 ms` media; no event burst generated, native dispatch not covered).
- **NOT RUN** — CPU/memory profiler soak; **NOT RUN** — matched Tauri vs Iced (same host/OS/workload/fixture/build mode).
- **NOT RUN** — Windows; **NOT RUN** — macOS.

No budget, sample count, or verdict was changed by this review; only a prose/archive mismatch in the idle section was corrected against the raw data. Acceptance remains NOT MET.

The event-burst and listener-count entries in this parent-close list are superseded by the continuation pass below (measured burst FAIL; listener counts observed returning to baseline).



## Continuation pass — 2026-12-14 22:02–22:20 +1100 — event burst, listener counts, build provenance (t_62a3aa51)

Continued BRT-065 from parent t_23df7522 without changing any budget, sample-count requirement, or prior verdict. Every earlier raw file is preserved byte-for-byte; the new evidence runs on a new build and is attributed separately from the `93adcfc9…`, `5156c31a…`, `6f94b89e…`, and `ba614912…` artifacts.

### Build and source provenance for this pass

- Branch `wt/t_62a3aa51` @ `2c7a8181ad74929abc1ed2e20653ec6fd48aa0f5` (parent `e4fcc1d90`, integrated screen-share base `578bdc5986cde33277315f34c865e9e4e82f7d45`).
- Release build: `/home/dan/bin/rb build --release --manifest-path desktop/src-tauri/Cargo.toml --features custom-protocol`, exit 0, 5m33s. Artifact `/media/4TBA/boru-build/work-target-3/release/boru-desktop`, 44,794,008 bytes, SHA-256 `5dbf6ac11b77d8868bb9c911b7a39904f04e332a96909bd52e98e0bdf7c2da29`.
- Build attribution note: Tauri embeds the renderer assets compressed, so the new JS symbols are not greppable in the executable. Attribution rests on (a) the recorded artifact hash and build time, and (b) the fact that the run snapshots contain `eventBacklogDepth`/`eventBacklogPeak`/`subscriptionListenerCount`, keys that do not exist in the parent-build snapshots (see `linux-debian12-run10043-route-ipc-raw.json`).
- Frontend: `pnpm test` 14 files / 51 tests PASS; `pnpm typecheck` PASS; `pnpm build` PASS (JS 424.09 kB raw / 128.74 kB gzip; CSS 12.94 / 3.48 kB gzip; HTML 0.35 / 0.26 kB gzip).
- Iced frontend: `/home/dan/bin/rb check --features gui --bin boru` PASS (compile only; no Iced runtime or paired comparison claimed).
- Seeded profile: copied from run10043 into the disposable run root; `message_store.db` 7,258,112 bytes, SHA-256 `7dce8f8882625f52eeea6e4e0be89fb2d62a140a2f96e9e99af43c2be25ab7fd` before the run (identical to the parent fixture), 10,000 signed rows, room `BRT-065 benchmark room`.
- Isolated runtime: task-owned Xvfb `:107` (1440x1000x24), tauri-driver/WebKitWebDriver ports `4981/4984`, fresh HOME/XDG roots under `/media/4TBA/boru-build/brt065-run-t62a3aa51`. No unattributed Xvfb/WebDriver session was attached to, reused, or stopped. Cleanup: recorded wrapper plus exact port-bound driver processes (`2361178/2361180`) were stopped; ports `4981/4984` and display `:107` were verified closed. (Killing the `dbus-run-session` wrapper alone did not reap its driver children — the stop script now matches the exact port pair.)

### Source changes in this pass (aggregate-only)

- `desktop/src/instrumentation.ts`: added `eventBacklogDepth` / `eventBacklogPeak` (events that have arrived but whose handler has not settled) and an aggregate `subscriptionListenerCount` provider. The snapshot still contains counts/timings only — no command names, arguments, payloads, results, or errors.
- `desktop/src/subscriptions.ts`: counts arrival/settlement around the existing serialized chain and registers the aggregate listener count.
- Tests: `instrumentation.test.ts` (diagnostics key contract and backlog counter), `subscriptions.test.ts` (listener count returns to zero after unsubscribe; 1,000-event burst drains within 5 s in the jsdom harness).
- `desktop/benchmark-harness/brt065_runtime_probe.py`, `start_session.sh`, `stop_session.sh`: reproducible W3C WebDriver probe for these two rows.

The jsdom unit harness passes its 5 s drain assertion because the mocked `invoke` resolves immediately. The live WebView does not: each snapshot refresh also re-opens the seeded room through `RoomView`'s `useEffect([snapshot])`, so the live measurement below is the evidence of record for the budget, not the unit test.

### Route-cycle listener counts — 20 real UI cycles

Method: for each cycle, navigate `Shared media` (unmounts `RoomView`), return to `Chats`, click the seeded room, and wait until `benchmark-message-10000` is rendered. Aggregate listener count is read from `window.__boruPerformanceDiagnostics.snapshot()` after each cycle.

| Quantity | Value |
|---|---|
| Cycles completed | 20/20 |
| Cycle wall time p95 (nearest-rank) | 0.3360 s |
| Cycle wall time max / min | 0.3423 s / 0.3008 s |
| Listener count: baseline | 1 |
| Listener count after each cycle | 1 (all 20) |
| Listener count after 2 s / 5 s idle | 1 / 1 |
| Registered JS callbacks at burst time | 22, of which exactly one matched the `boru://ui-event` arrival path |

Verdict: the listener/subscription return-to-baseline clause is **observed and PASSES on build `5dbf6ac1…`**. The same matrix row's RSS-growth clause remains **FAIL** on `93adcfc9…` (53.38 MiB vs the 50 MiB allowance) and was not re-measured here, so the row overall stays **FAIL**. Raw: `desktop/performance-results/linux-debian12-t62a3aa51-event-burst-listener-raw.json` (SHA-256 `adf27ad5796b0a7a5ac23a3a509c9fdcb64aedead3ba8c6e068854b3beffa966`).

### Event-burst backlog and drain — measured FAIL

Method: 1,000 `boru://ui-event` notices were delivered synchronously inside the live WebView through `window.__TAURI_INTERNALS__.runCallback(...)`, the same callback bridge the Rust side uses, to the exact production listener. This exercises the real `SubscriptionManager` chain, WebKit scheduler, and real Tauri commands. It does **not** exercise native Rust event-emission cadence: a real emitter would interleave delivery, so this is a worst-case burst, not a claim about emit pacing.

| Run | Peak backlog | Sync injection | Drain to zero | Wrapped invokes | Invoke p50/p95/p99 |
|---|---:|---:|---:|---:|---|
| 1 (after 20 cycles, 60 s warm-up) | 1,000 | 3 ms | 17,129 ms | 4,994 | 5 / 8 / 15 ms |
| 2 (repeat) | 1,000 | 3 ms | 17,695 ms | 4,991 | 5 / 8 / 15 ms |

Verdict: peak backlog is **within** the 1,000 bound, but the drain is **FAIL** against the 5 s budget in both runs. Raw: `desktop/performance-results/linux-debian12-t62a3aa51-event-burst-listener-raw.json` (SHA-256 `adf27ad5…`) and `desktop/performance-results/linux-debian12-t62a3aa51-event-burst-repeat2-raw.json` (SHA-256 `029147eef4d3198ee51abb09801602211ade71c614cde9785deae9f3bb83326d`).

### Seeded 10,000-message scrolling — NOT RUN (code-grounded)

The UI cannot generate the required three full sweeps, as verified in source on `2c7a8181a`:

- `desktop/src-tauri/src/commands/open_room.rs` opens the room with `load_messages_page(runtime, &conversation, None, None, …)`; the bridge default page limit is 50 and the response carries `next_cursor` when more history exists.
- `desktop/src-tauri/src/lib.rs` `load_messages_page` reads `params.limit + 1`, computes `has_more`, truncates to the limit, and emits `next_cursor`.
- `desktop/src/main.tsx:177-178` (`RoomView.loadRoom`) calls only `open_room`, discards `nextCursor`, and stores that single page in `messages`.
- `desktop/src/main.tsx:220` renders `messages.map(...)` directly; there is no windowing/virtualization.
- No `onScroll`, `scrollTop`, `scrollHeight`, `IntersectionObserver`, or virtualization handler exists anywhere in `desktop/src` (grep: no matches).
- A `getMessagesPage` client wrapper exists at `desktop/src/room-client.ts:28`, but the room view has no call site for it.

Consequence: only the newest 50 rows are mounted, so the 10k scrolling workload cannot be produced by this UI. The earlier 50-row exploratory 17/17/68 ms remains non-evidence. Implementing bounded older-history loading is owned by sibling card t_8bb5c328; this card deliberately did not edit the room view.

### Qualifying transfer fixture — NOT RUN

- Largest documented local fixture is still `desktop/public/media-benchmark.webm`, 88,824 bytes, SHA-256 `93f17db47fa2679e316541fb8b28d8d4888ae4d1e95a51775cc78e0ae8f246fc` (local media IPC upload/read/preview only).
- `docs/catalogue-limits.md` documents a 1 GiB/file *limit*, not a fixture; no ≥1 GiB or documented peer-transfer fixture exists in the tree. Peer-transfer throughput/peak-RSS row remains **NOT RUN**.

### Matched Iced/Tauri, Windows, macOS

- Iced: `rb check --features gui --bin boru` PASS (compile only). The Iced binary accepts `--data-dir`, but there is no seeded 10k Iced profile, no automated Iced room-open/scroll harness, and no equivalent aggregate instrumentation; no same-host/workload/fixture/build-mode paired run was produced → **NOT RUN**.
- Windows: **NOT RUN** (no Windows host). macOS: **NOT RUN** (no macOS host). CPU/memory profiler soak also remains **NOT RUN**.

### Status after this pass (fail-closed)

- Unchanged FAILs: cold start 16.2956 s, warm start 16.1210 s, idle summed RSS 484.4 MiB, route RSS growth 53.38 MiB, media high-water +135.13 MiB.
- Newly measured FAIL: 1,000-event renderer burst drain 17.13 s / 17.70 s vs ≤5 s.
- Newly observed: listener/subscription counts return to baseline across 20 route cycles (counts PASS; route RSS clause still FAIL).
- Still NOT RUN: 10k scroll (code-grounded; t_8bb5c328), qualifying transfer, matched Iced/Tauri, profiler soak, Windows, macOS.
- Overall provisional acceptance remains **NOT MET**; no threshold, sample count, or prior verdict was changed.

## Event-burst coalescing follow-up — 2026-12-14 (t_d70e43dd)

Implemented renderer event batching and selective room refresh, then reran the live WebView probe against a fresh seeded profile on DEBSRV. The 1,000-event acceptance is now **PASS for the measured renderer bridge**; the previously measured 17.13/17.70 s FAIL remains preserved above as historical pre-fix evidence. This does not establish native Rust emit pacing or overall performance acceptance.

- Source revision used for the release build: `1b33764d91a86d83c39bf7ccf3fda611d8935c28`; release artifact SHA-256 `18506adfaf97593caec68cc1e4707b212cfc0a23cfd74b41346a8f170b650160` (44,790,168 bytes), DEBSRV target `/media/4TBA/boru-build/work-target-11/release/boru-desktop`.
- Build provenance: `RB_SLOTS=31 rb build --release --manifest-path desktop/src-tauri/Cargo.toml --features custom-protocol` PASS; the isolated slot was used because the default slot had competing workspaces and had produced an artifact without the current frontend source. Verified the remote embedded frontend JS hash matched local `desktop/dist/assets/index-CCFSWVjP.js` (`5038b3d9…`). `rb check --features gui --bin boru` PASS (compile only).
- Frontend verification after integrating the sibling bounded-history work: `pnpm test` PASS (16 files / 68 tests), `pnpm typecheck` PASS, `pnpm build` PASS (JS 429.52 kB / 130.58 kB gzip; CSS 13.01 / 3.49 kB gzip). The checks include batching/backlog and selected-room refresh tests; no Tauri command names, event payloads, or message contents are stored in instrumentation.
- Runtime: fresh disposable 10k profile `brt065-run-t_d70e43dd-run4` (seeded DB 7,245,824 bytes); task-owned Xvfb `:111` and tauri-driver/WebKitWebDriver ports `4997/5000`. The probe completed 20 route cycles (listener count 1 after each; baseline/after idle 1), then injected 1,000 notices through the production JS callback bridge.

| Probe run | 1,000-event peak | Drain | Invokes during drain | Result |
|---|---:|---:|---:|---|
| run4, artifact `18506adf…` | 1,000 | 46 ms | 3 | **PASS** (peak <=1,000 and drain <=5,000 ms) |

Run4 raw: `desktop/performance-results/linux-debian12-t_d70e43dd-event-burst-run4-raw.json` (records source revision and artifact SHA-256). Probe checks loaded/rendered row counts rather than message text; session identifiers, cursor epochs, command identifiers, arguments, and event payloads are not retained. The three wrapped invokes are aggregate-only counts; p50/p95/p99 latency was 2/7/7 ms.

Two earlier attempts on this follow-up were retained as separate raw files: run1 used a stale default-slot artifact lacking the expected backlog/listener diagnostic keys; run2/run3 exposed that the route probe waited on a specific message string in a windowed list. They are incomplete harness attempts, not performance verdicts. The successful run4 used the isolated build slot and an aggregate-only rendered-row readiness predicate.

The existing startup, idle RSS, route RSS, and media high-water FAILs remain unchanged and are still reflected in the matrix above. Other NOT RUN rows (10k scroll sweeps, qualifying peer transfer, matched Iced/Tauri, profiler soak, Windows/macOS) remain NOT RUN; provisional budgets and required sample counts are unchanged. Overall provisional acceptance remains **NOT MET**.
