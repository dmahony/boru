//! Isolated subprocess supervisor for application integration tests.
use std::{ffi::OsStr, io::{BufRead, BufReader, Read}, path::Path, process::{Child, Command, ExitStatus, Stdio}, sync::mpsc::{self, Receiver, RecvTimeoutError}, thread, time::{Duration, Instant}};
use tempfile::TempDir;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppKind { Tauri, Iced }
#[derive(Debug)]
enum Output { Stdout(String), Stderr(String) }
fn forward_output<R: Read + Send + 'static>(stream: R, is_out: bool, tx: mpsc::Sender<Output>) {
    thread::spawn(move || for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { break };
        if tx.send(if is_out { Output::Stdout(line) } else { Output::Stderr(line) }).is_err() { break; }
    });
}

/// One child process with an isolated profile and captured stdout/stderr.
pub struct AppProcess { kind: AppKind, data_dir: TempDir, child: Child, rx: Receiver<Output>, output: Vec<Output> }
impl AppProcess {
    /// Spawn directly (without a shell wrapper) with a fresh BORU_DATA_DIR.
    pub fn spawn<I, S>(kind: AppKind, executable: impl AsRef<OsStr>, args: I) -> std::io::Result<Self>
    where I: IntoIterator<Item = S>, S: AsRef<OsStr> {
        let data_dir = tempfile::Builder::new().prefix("boru-peer-").tempdir()?;
        let mut child = Command::new(executable).args(args).env("BORU_DATA_DIR", data_dir.path()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let (tx, rx) = mpsc::channel();
        forward_output(stdout, true, tx.clone());
        forward_output(stderr, false, tx.clone());
        Ok(Self { kind, data_dir, child, rx, output: Vec::new() })
    }
    pub fn kind(&self) -> AppKind { self.kind }
    pub fn data_dir(&self) -> &Path { self.data_dir.path() }
    pub fn pid(&self) -> u32 { self.child.id() }
    /// Wait for an exact stdout line; apps must emit a marker for semantic readiness.
    pub fn wait_ready(&mut self, marker: &str, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        loop {
            self.drain_until(deadline);
            if self.output.iter().any(|o| matches!(o, Output::Stdout(s) if s == marker)) { return Ok(()); }
            if let Some(status) = self.child.try_wait().map_err(|e| e.to_string())? {
                return Err(format!("{} exited before readiness ({status}); output: {}", self.kind_label(), self.output_text()));
            }
            if Instant::now() >= deadline { return Err(format!("timed out waiting for {marker:?}; output: {}", self.output_text())); }
        }
    }
    pub fn output(&mut self, timeout: Duration) -> Vec<String> {
        self.drain_until(Instant::now() + timeout);
        self.output.iter().map(|o| match o { Output::Stdout(s) => format!("stdout: {s}"), Output::Stderr(s) => format!("stderr: {s}") }).collect()
    }
    /// Terminate and reap the child. Child exposes no portable graceful-signal API.
    pub fn shutdown(&mut self, _timeout: Duration) -> std::io::Result<ExitStatus> {
        if let Some(status) = self.child.try_wait()? { return Ok(status); }
        self.child.kill()?;
        self.child.wait()
    }
    fn drain_until(&mut self, deadline: Instant) {
        loop { let now = Instant::now(); if now >= deadline { return; }
            match self.rx.recv_timeout(deadline - now) { Ok(v) => self.output.push(v), Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return }
        }
    }
    fn output_text(&self) -> String { self.output.iter().map(|o| match o { Output::Stdout(s) | Output::Stderr(s) => s.as_str() }).collect::<Vec<_>>().join(" | ") }
    fn kind_label(&self) -> &'static str { match self.kind { AppKind::Tauri => "Tauri", AppKind::Iced => "Iced" } }
}
impl Drop for AppProcess { fn drop(&mut self) { if self.child.try_wait().ok().flatten().is_none() { let _ = self.child.kill(); let _ = self.child.wait(); } } }

#[cfg(test)] mod tests {
    use super::*;
    #[test] fn isolated_profiles_readiness_outputs_shutdown() {
        let script = "printf 'READY\\n'; sleep 30";
        let mut a = AppProcess::spawn(AppKind::Iced, "sh", ["-c", script]).unwrap();
        let mut b = AppProcess::spawn(AppKind::Tauri, "sh", ["-c", script]).unwrap();
        assert_ne!(a.data_dir(), b.data_dir()); assert_ne!(a.pid(), b.pid());
        a.wait_ready("READY", Duration::from_secs(2)).unwrap(); b.wait_ready("READY", Duration::from_secs(2)).unwrap();
        assert!(a.output(Duration::ZERO).iter().any(|s| s == "stdout: READY"));
        assert!(a.shutdown(Duration::from_secs(1)).is_ok());
        assert!(b.shutdown(Duration::from_secs(1)).is_ok());
    }
    #[test] fn readiness_reports_early_exit_and_output() {
        let mut peer = AppProcess::spawn(AppKind::Tauri, "sh", ["-c", "echo startup-failed >&2; exit 7"]).unwrap();
        assert!(peer.wait_ready("READY", Duration::from_secs(2)).unwrap_err().contains("startup-failed"));
    }
}
