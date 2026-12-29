use std::{fs::OpenOptions, io::Write};

/// Emit a temporary, identifier-free DM transport stage when the E2E harness opts in.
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
    let line = format!("{stage}={result}\n");
    let _ = file.write_all(line.as_bytes());
}
