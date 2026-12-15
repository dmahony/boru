# `peer-integration` workflow path: fmt/Clippy independence

Inspection of the checked-in workflow graph (2026-12-15):

- `.github/workflows/beta.yaml` exposes `workflow_dispatch` and invokes
  `.github/workflows/tests.yaml` through the `tests` reusable-workflow job.
- `.github/workflows/tests.yaml` defines the test/build matrix and does not
  define dependencies on the CI fmt or Clippy jobs.
- `.github/workflows/ci.yaml` defines `check_fmt` and `clippy_check` as
  independent jobs. No `peer-integration` job or reference to that lane exists
  in this checkout, and neither fmt nor Clippy is a dependency of `tests.yaml`.

Therefore, repository-wide fmt or Clippy failures in `ci.yaml` do not prevent
invoking the beta/tests acceptance path. No workflow/configuration change is
needed or made. This is only a workflow-graph finding; it does not claim that
fmt, Clippy, or any acceptance run succeeds. The acceptance run itself is
tracked separately by the dependent CI execution task.
