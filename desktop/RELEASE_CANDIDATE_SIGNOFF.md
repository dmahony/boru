# BRT-069 Release-candidate sign-off

**Decision: NO-SHIP / acceptance not approved for the current checkout.**

**Reviewed checkout:** `093535a16f76928bbd1d73ecbe2c5d487d0ea5fe` (2026-12-30). This decision is scoped to that checkout and evidence available in this worktree. Passing frontend build/test results do not override missing native, persistence, security, rollback, or release evidence.

## Scope and disposition

This is an acceptance record, not a claim that every legacy feature has equivalent Tauri implementation. The source task points to the BRT-002 parity matrix and implementation guide in the attachment to `t_463610ce`; those files are not present in this checkout, so the authoritative row inventory cannot be enumerated or certified here. Rows below capture all criteria/evidence areas available from the task and parent handoffs. They are explicit dispositions, not inferred passes.

| Acceptance area | Status | Evidence / reason |
|---|---|---|
| BRT-002 parity matrix, every authoritative row | **BLOCKED — inventory unavailable** | Neither the matrix nor the referenced guide is present in this worktree. No complete row-by-row parity sign-off can be claimed. |
| Frontend regression tests and production build | **PASS (limited)** | Exact-checkout `desktop` suite and production build passed per BRT-068 handoff (12 files / 41 tests); this verifies frontend checks only. |
| Native Linux/Windows release smoke on this checkout | **NOT VERIFIED** | BRT-068 records native rows NOT RUN/NOT VERIFIED and native release artifacts NOT RUN for exact source HEAD `093535a16`. |
| BRT-061 packaging integration | **FAIL / NOT INTEGRATED** | BRT-068 reports packaging commit `6d72d6d9d` is not an ancestor of `093535a16`; release workflow absent at that HEAD. Earlier branch evidence is not evidence for this checkout. |
| Signed update + rollback release gate | **NOT VERIFIED for this checkout** | BRT-062/BRT-061 parent notes describe separate-branch Linux test-key rollback and package checks; production signing and packaged Windows rollback are not proven here. No production release verification is claimed. |
| Rollback to old Iced with upgraded profile/data | **NOT VERIFIED** | No disposable profile upgrade/backup restore into a provenance-identified old Iced executable was run. No identity/data preservation result is available for the supported boundary. |
| Iced frontend remains functional | **PARTIAL** | Compile check passed per performance handoff; Iced runtime and rollback restore were NOT RUN. |
| Protocol/workflow regressions | **PARTIAL / NOT ACCEPTED** | Historical Iced↔Iced DM, file/reopen, and tunnel slices are documented by BRT-067; mixed-version execution, Tauri DM/file controls, companion workflow, and offline-relay ACK remain unverified/unsupported. These are not current-checkout end-to-end proofs. |
| Resilience / persistence | **PARTIAL / NOT ACCEPTED** | Runtime restart deduplication test passed in a parent branch. OS kill/update/sleep/network/relay/disk-failure, attachment/call teardown, and exactly-once recipient delivery remain untested. |
| Security gate | **FAIL / NOT ACCEPTED** | BRT-066 remains blocked: hostile-input/IPC exploitation, packaged cross-OS WebView verification, screen-share consent/revocation disposition, and independent review outstanding. |
| Performance/accessibility gate | **FAIL / NOT ACCEPTED** | Historical performance evidence: cold/warm start, summed RSS, route-cycle growth, and thumbnail high-water thresholds failed; several workloads/platform rows not run. Accessibility evidence is a single limited screenshot; automation/manual/platform checks and matrix approval are absent. |
| Release exceptions documented | **PASS (this record only)** | This checklist records unresolved items without waiving them or changing thresholds. |

## Rollback boundary

**Supported boundary is not established by this evidence.** The only safe conclusion is that a rollback-preservation claim cannot be made until a disposable copy of a representative profile is upgraded by the exact candidate and restored/opened by a provenance-identified old Iced build. That drill must compare identity/key material, database integrity, and representative user data before/after; retain hashes and logs while redacting secrets. Do not use a real profile for destructive testing. No database downgrade or cross-version write compatibility is assumed. Keep the original profile untouched and preserve a verified pre-upgrade backup. If the old Iced build cannot safely read candidate-written state, release documentation must say so and define the restore boundary before ship.

## Ship gate

**NO-SHIP.** Re-open sign-off only after the authoritative BRT-002 matrix/guide is available and every row has a tested PASS or owner-approved intentional limitation; exact-candidate native package/install/runtime evidence is present; backup/restore into the old Iced build proves identity and data preservation; and performance, accessibility, protocol, resilience, and security blockers are either resolved and re-tested or explicitly accepted by the accountable release owner. No threshold is waived by this report.

## Evidence provenance

Parent-task handoffs are treated as historical context only, not as current-source evidence. In particular, BRT-061's owner-directed task completion explicitly said acceptance was incomplete; BRT-068's exact-checkout matrix says NOT_ACCEPTED_INCOMPLETE; BRT-066 remains NOT ACCEPTED. No update, upload, installer, profile, or release artifact was modified by this sign-off.
