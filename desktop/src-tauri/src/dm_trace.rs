use std::{fs::OpenOptions, io::Write};

/// Emit a temporary, identifier-free stage only when the E2E harness opts in.
pub(crate) fn record(stage: &'static str, result: &'static str) {
    let Some(path) = std::env::var_os("BORU_DM_TRACE_PATH") else {
        return;
    };

    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let Ok(mut file) = options.open(path) else {
        return;
    };
    let _ = writeln!(file, "{stage}={result}");
}
