# BRT-068 release smoke matrix — 2026-12-30

## Verdict

**NOT ACCEPTED / incomplete.** This document records the exact-source checks performed in `wt/t_bcca2fee` at `093535a16` and the boundaries of upstream runtime evidence. No Linux+Windows release smoke matrix is claimed.

## Scope and provenance

- In-scope targets: Linux x86_64 and Windows x86_64 only. macOS was not built, packaged, tested, or used as a blocker.
- Checked-out source: `093535a16` (`docs(onboarding): approve privacy copy as canonical shipped copy`).
- Important integration boundary: BRT-061 source commit `6d72d6d9d` is **not an ancestor** of this HEAD and exists only on `wt/t_8856d1b8`; this checkout does not contain its packaging changes. The release workflow `.github/workflows/tauri-release.yml` is also absent at this HEAD. Therefore the BRT-061 runtime results below are contextual prior evidence, not evidence for artifacts built from this revision.
- Evidence date is 2026-12-30 (system date for this run); no native Windows machine or native Linux GUI VM was controlled during this run.

## Matrix

| Check | Linux x86_64 | Windows x86_64 | Evidence / limitation |
|---|---|---|---|
| Exact-source frontend tests/build | PASS | PASS (shared frontend only) | `pnpm test -- --run`: 12 files, 41 tests passed; `pnpm build`: TypeScript and Vite passed. Not a native package check. |
| Native release build/artifact from this HEAD | NOT RUN | NOT RUN | No exact-source Tauri release workflow/artifact was built in this run. |
| Clean install/reinstall and profile sentinel | NOT VERIFIED for this HEAD | NOT VERIFIED for this HEAD | Prior BRT-061 report: Linux DEB install/reinstall sentinel PASS; Windows NSIS/MSI install/uninstall/reinstall PASS, but those source changes are not in this checkout. |
| Visible packaged launch | NOT VERIFIED for this HEAD | NOT VERIFIED for this HEAD | Prior report: Linux AppImage and Windows MSI launch were reported PASS (some owner-confirmed); not attributable to this HEAD. |
| Profile migration | NOT RUN | NOT RUN | No native migration fixture or readback run. |
| Deep links | NOT RUN | NOT RUN | No installed-package protocol activation run. |
| Notifications | NOT RUN | NOT RUN | No OS notification permission/delivery run. |
| Calls | NOT RUN | NOT RUN | No two-peer native call/media run. BRT-053 handoff says React/Tauri screen-share lifecycle is absent; calls have incomplete device enumeration and no native matrix. |
| Screen-sharing | NOT SUPPORTED / UI absent in this checkout | NOT SUPPORTED / UI absent in this checkout | No React/Tauri consent/capture lifecycle. Do not advertise this as supported. |
| WebView runtime dependency/bootstrap | NOT RUN | NOT RUN | Prior BRT-061 report specifically says WebView2-absent Windows bootstrap path NOT RUN; installed machine had WebView2 159.0.4402.78. |
| Retained CLI and diagnostics | NOT RUN | NOT RUN | No installed-package CLI/diagnostics exercise for this exact source. |
| Updater | NOT VERIFIED for this HEAD | NOT VERIFIED for this HEAD | Prior BRT-062 Linux disposable-key rollback drill passed on a packaged debug AppImage; production signing/publication gated. Windows evidence was signature staging/rejection only, not packaged rollback. Release workflow absent here. |
| Native dependency/runtime inventory | NOT RUN | NOT RUN | No clean-image dependency inspection/launch was performed. |

## Reproducible checks performed

From `desktop/` on 2026-12-30:

```text
pnpm test -- --run
PASS: 12 test files, 41 tests

pnpm build
PASS: tsc -b and Vite production build
JS: 417.95 kB (126.82 kB gzip)
CSS: 12.94 kB (3.48 kB gzip)
```

These establish frontend build/test reproducibility only. They do not establish a native package, installation, runtime, updater, or Windows result.

## Upstream packaged evidence (context only; not promoted to this revision)

BRT-061 handoff (`t_8856d1b8`) reports Linux DEB install/reinstall with sentinel preservation and Windows NSIS/MSI install/uninstall/reinstall with sentinel preservation; it also reports visible AppImage/MSI launch (Linux offline launch and Windows visible launch owner-confirmed). It explicitly leaves WebView2-absent bootstrap untested and says acceptance is incomplete. Its commit `6d72d6d9d` is outside this checkout's ancestry, so these results are retained as context and not counted as PASS here.

BRT-062 handoff (`t_0ad311ce`) reports a Linux x86_64 disposable test-key signed updater failure/rollback drill with sentinel preservation. Production key provisioning/publication remain maintainer-gated; Windows package rollback was not tested. This does not cover an artifact built from the present HEAD.

## Conclusion

Acceptance criteria are not met: no dated exact-source native runtime evidence exists for each supported platform, broad smoke scenarios remain untested, and upstream packaging/release work is not integrated at this source revision. No unsupported feature is claimed as working. Do not treat this report as release approval; require an integrated source revision plus native Linux and Windows runs, with the outstanding rows above either passed or explicitly dispositioned.
