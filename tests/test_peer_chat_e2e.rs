//! Child-process endpoint startup/rendezvous probe used by multi-process chat tests.
use std::{io::{BufRead, BufReader}, process::{Command, Stdio}, time::Duration};

use iroh::{endpoint::presets, Endpoint};

const READY: &str = "BORU_ENDPOINT_READY";

/// Child entry point. The parent invokes this exact test with `--nocapture` so
/// the flushed line is available immediately rather than buffered by libtest.
#[tokio::test]
async fn child_endpoint_ready_probe() {
    if std::env::var_os("BORU_ENDPOINT_PROBE_CHILD").is_none() {
        return;
    }
    let endpoint = Endpoint::builder(presets::Minimal)
        .bind()
        .await
        .expect("bind probe endpoint");
    println!("{READY} {} {:?}", endpoint.id(), endpoint.addr());
    use std::io::Write;
    std::io::stdout().flush().expect("flush READY line");
    // Remain alive while the parent validates the rendezvous line.
    tokio::time::sleep(Duration::from_secs(30)).await;
}

#[tokio::test]
async fn parent_observes_child_endpoint_ready_within_timeout() {
    const TIMEOUT: Duration = Duration::from_secs(20);
    let exe = std::env::current_exe().expect("current test executable");
    let argv = [exe.display().to_string(), "--exact".into(), "child_endpoint_ready_probe".into(), "--nocapture".into()];
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .env("BORU_ENDPOINT_PROBE_CHILD", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn child test harness");

    let stdout = child.stdout.take().expect("piped stdout");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let mut result = Ok(0);
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) if line.starts_with(READY) => {
                    result = Ok(line.len());
                    break;
                }
                Ok(_) => continue,
                Err(error) => { result = Err(error); break; }
            }
        }
        let _ = tx.send(result.map(|_| line));
    });
    let line = rx.recv_timeout(TIMEOUT).expect("child did not print READY before timeout").expect("read READY line");
    assert!(line.starts_with(READY), "unexpected child line: {line:?}; argv={argv:?}");
    let fields: Vec<_> = line.trim().splitn(3, ' ').collect();
    assert_eq!(fields.len(), 3, "READY must carry NodeId and endpoint address: {line:?}");
    assert!(!fields[1].is_empty() && fields[2].starts_with("EndpointAddr"), "invalid endpoint rendezvous: {line:?}");

    child.kill().expect("stop probe child");
    let output = child.wait_with_output().expect("collect child status");
    assert_eq!(output.status.code(), None, "probe child should be stopped by the parent's bounded cleanup; argv={argv:?}, stdout={line:?}, stderr={}", String::from_utf8_lossy(&output.stderr));
}
