//! Native Windows signed-loopback updater fixture. The launcher invokes the
//! production test-only handoff, which performs Tauri signature verification.
use base64::Engine as _;
use minisign::{sign, KeyPair};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use zip::{write::SimpleFileOptions, ZipWriter};

const EXE_ENV: &str = "BORU_TEST_CANDIDATE_EXE";

fn signed_archive(executable: &[u8]) -> (Vec<u8>, String, String) {
    // Unencrypted in-memory keypair: minisign refuses to sign with an
    // encrypted secret key, and no password/key material may be persisted.
    let pair = KeyPair::generate_unencrypted_keypair().expect("ephemeral minisign keypair");
    let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    writer
        .start_file("Boru/boru-desktop.exe", SimpleFileOptions::default())
        .unwrap();
    writer.write_all(executable).unwrap();
    let archive = writer.finish().unwrap().into_inner();
    let signature = sign(
        None,
        &pair.sk,
        std::io::Cursor::new(&archive[..]),
        None,
        None,
    )
    .expect("sign updater archive")
    .into_string();
    let public_key = pair.pk.to_box().expect("encode public key").into_string();
    let b64 = base64::engine::general_purpose::STANDARD;
    (archive, b64.encode(signature), b64.encode(public_key))
}

fn server(
    archive: Vec<u8>,
    signature: Option<String>,
) -> (
    String,
    Arc<AtomicBool>,
    Arc<AtomicUsize>,
    Arc<AtomicUsize>,
    thread::JoinHandle<()>,
) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback updater");
    listener
        .set_nonblocking(true)
        .expect("nonblocking listener");
    let endpoint = format!(
        "http://127.0.0.1:{}/update.json",
        listener.local_addr().unwrap().port()
    );
    let archive_url = endpoint.replace("/update.json", "/candidate.zip");
    let mut platform = serde_json::json!({ "url": archive_url });
    if let Some(signature) = signature {
        platform["signature"] = serde_json::Value::String(signature);
    }
    let manifest = serde_json::to_vec(&serde_json::json!({
        "version": "99.0.0-fixture", "notes": "loopback diagnostics fixture", "pub_date": "2026-12-25T00:00:00Z",
        "platforms": { "windows-x86_64": platform }
    })).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let manifest_requests = Arc::new(AtomicUsize::new(0));
    let archive_requests = Arc::new(AtomicUsize::new(0));
    let thread_stop = Arc::clone(&stop);
    let thread_manifest_requests = Arc::clone(&manifest_requests);
    let thread_archive_requests = Arc::clone(&archive_requests);
    let worker = thread::spawn(move || {
        while !thread_stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream
                        .set_nonblocking(false)
                        .expect("blocking accepted loopback stream");
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .expect("bounded loopback read");
                    serve_request(
                        &mut stream,
                        &manifest,
                        &archive,
                        &thread_manifest_requests,
                        &thread_archive_requests,
                    );
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10))
                }
                Err(_) => break,
            }
        }
    });
    (endpoint, stop, manifest_requests, archive_requests, worker)
}

fn serve_request(
    stream: &mut TcpStream,
    manifest: &[u8],
    archive: &[u8],
    manifest_requests: &AtomicUsize,
    archive_requests: &AtomicUsize,
) {
    let mut request = [0u8; 4096];
    let Ok(size) = stream.read(&mut request) else {
        return;
    };
    let path = String::from_utf8_lossy(&request[..size]);
    let (content_type, body) = if path.starts_with("GET /update.json ") {
        manifest_requests.fetch_add(1, Ordering::SeqCst);
        ("application/json", manifest)
    } else if path.starts_with("GET /candidate.zip ") {
        archive_requests.fetch_add(1, Ordering::SeqCst);
        ("application/zip", archive)
    } else {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    };
    let header = format!("HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
}

fn spawn_launcher(
    exe: &PathBuf,
    endpoint: &str,
    public_key: &str,
    data_dir: &std::path::Path,
) -> Child {
    Command::new(exe)
        .env("BORU_DIAGNOSTICS_UPDATE_STAGE_ONCE", "once")
        .env("BORU_DIAGNOSTICS_UPDATE_CAPTURE_STDIO", "1")
        .env("BORU_DIAGNOSTICS_UPDATE_PUBLIC_KEY", public_key)
        .env("BORU_DIAGNOSTICS_UPDATE_ENDPOINT", endpoint)
        .env("BORU_DIAGNOSTICS_UPDATE_DATA_DIR", data_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("start outer Boru launcher")
}

fn candidate_executable() -> PathBuf {
    let exe = std::env::var_os(EXE_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            panic!("FIXTURE NOT RUN: set {EXE_ENV} to the same-revision boru-desktop.exe")
        });
    assert!(
        exe.is_file(),
        "{EXE_ENV} must name a real same-revision executable"
    );
    exe
}

#[test]
fn ephemeral_signature_verifies_and_rejects_a_changed_archive_byte() {
    let (archive, signature, public_key) = signed_archive(b"test payload");
    let b64 = base64::engine::general_purpose::STANDARD;
    let public_key = minisign::PublicKey::from_box(
        minisign::PublicKeyBox::from_string(
            &String::from_utf8(b64.decode(public_key).unwrap()).unwrap(),
        )
        .unwrap(),
    )
    .unwrap();
    let signature = minisign::SignatureBox::from_string(
        &String::from_utf8(b64.decode(signature).unwrap()).unwrap(),
    )
    .unwrap();
    assert!(minisign::verify(
        &public_key,
        &signature,
        std::io::Cursor::new(&archive),
        true,
        false,
        false
    )
    .is_ok());
    let mut changed = archive;
    changed[0] ^= 1;
    assert!(minisign::verify(
        &public_key,
        &signature,
        std::io::Cursor::new(changed),
        true,
        false,
        false
    )
    .is_err());
}

#[test]
fn outer_launcher_stages_signed_loopback_update() {
    let exe = candidate_executable();
    let source_commit = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("git rev-parse");
    let source_commit = String::from_utf8_lossy(&source_commit.stdout)
        .trim()
        .to_owned();
    let bytes = std::fs::read(&exe).expect("read candidate executable");
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let (archive, signature, public_key) = signed_archive(&bytes);
    let (endpoint, stop, manifest_requests, archive_requests, worker) =
        server(archive, Some(signature));
    let root = TempDir::new().expect("unique disposable test root");
    let data_dir = root.path().join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let mut child = spawn_launcher(&exe, &endpoint, &public_key, &data_dir);
    let deadline = Instant::now() + Duration::from_secs(45);
    while Instant::now() < deadline && child.try_wait().expect("poll launcher").is_none() {
        thread::sleep(Duration::from_millis(100));
    }
    let _ = Command::new("taskkill")
        .args(["/PID", &child.id().to_string(), "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    let status = child.wait().expect("wait outer launcher");
    stop.store(true, Ordering::Relaxed);
    let _ = worker.join();
    for name in ["candidate-stdout.log", "candidate-stderr.log"] {
        let path = data_dir.join(name);
        if let Ok(metadata) = std::fs::metadata(&path) {
            if metadata.len() <= 64 * 1024 {
                if let Ok(contents) = std::fs::read_to_string(&path) {
                    eprintln!("CANDIDATE {name}: {contents}");
                }
            } else {
                eprintln!("CANDIDATE {name}: output exceeded 64 KiB; omitted");
            }
        }
    }
    let journal = data_dir.join("activation").join("update-activation.json");
    assert!(
        journal.is_file(),
        "staging journal missing; launcher status={status}"
    );
    let journal_text = std::fs::read_to_string(&journal).unwrap();
    eprintln!("SIGNED LOOPBACK JOURNAL: {journal_text}");
    let journal_value: serde_json::Value = serde_json::from_str(&journal_text).unwrap();
    assert_eq!(manifest_requests.load(Ordering::SeqCst), 1);
    assert_eq!(archive_requests.load(Ordering::SeqCst), 1);
    let phase = journal_value["phase"].as_str().unwrap_or_default();
    assert!(
        phase == "confirmed" || phase == "pending_health",
        "unexpected activation phase: {phase}"
    );
    if phase == "confirmed" {
        // The candidate child authenticated and acknowledged health, so the
        // launcher durably confirmed the new slot and kept the previous one.
        assert_eq!(journal_value["previousKnownGood"], "installed");
        assert_ne!(journal_value["knownGood"], "installed");
        assert!(journal_value["candidate"].is_null());
    } else {
        assert_eq!(journal_value["knownGood"], "installed");
        assert!(journal_value["candidate"].is_object());
    }
    println!("FIXTURE STAGED source_commit={source_commit} candidate_sha256={digest} journal={} phase={phase} active_slot={} native_health={}", journal.display(), journal_value["knownGood"], if phase == "confirmed" { "CONFIRMED" } else { "NOT_RUN" });
}

fn assert_rejected_update(
    exe: &PathBuf,
    archive: Vec<u8>,
    signature: Option<String>,
    public_key: &str,
    rejection_marker: &str,
    expected_archive_requests: usize,
) {
    let (endpoint, stop, manifest_requests, archive_requests, worker) = server(archive, signature);
    let root = TempDir::new().expect("unique disposable test root");
    let data_dir = root.path().join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let mut child = spawn_launcher(exe, &endpoint, public_key, &data_dir);
    let deadline = Instant::now() + Duration::from_secs(45);
    while Instant::now() < deadline && child.try_wait().expect("poll launcher").is_none() {
        thread::sleep(Duration::from_millis(100));
    }
    if child.try_wait().expect("check launcher state").is_none() {
        let _ = Command::new("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = child.kill();
    }
    let status = child.wait().expect("wait outer launcher");
    stop.store(true, Ordering::Relaxed);
    let _ = worker.join();

    let stderr = std::fs::read_to_string(data_dir.join("candidate-stderr.log"))
        .expect("candidate stderr capture exists");
    assert!(
        stderr.contains(rejection_marker),
        "expected updater rejection marker {rejection_marker:?}; launcher status={status}; stderr={stderr}"
    );
    assert!(
        stderr.to_ascii_lowercase().contains("signature"),
        "expected a signature-specific rejection; stderr={stderr}"
    );
    assert_eq!(manifest_requests.load(Ordering::SeqCst), 1);
    assert_eq!(
        archive_requests.load(Ordering::SeqCst),
        expected_archive_requests
    );

    let journal: serde_json::Value = serde_json::from_slice(
        &std::fs::read(data_dir.join("activation").join("update-activation.json"))
            .expect("launcher activation journal exists"),
    )
    .expect("launcher activation journal parses");
    assert_eq!(journal["phase"], "confirmed");
    assert_eq!(journal["knownGood"], "installed");
    assert!(journal["candidate"].is_null());
}

#[test]
fn outer_launcher_rejects_an_invalid_update_signature() {
    let exe = candidate_executable();
    let (mut archive, signature, public_key) = signed_archive(b"test payload");
    archive[0] ^= 1;
    assert_rejected_update(
        &exe,
        archive,
        Some(signature),
        &public_key,
        "BORU_DIAGNOSTICS_UPDATE_DOWNLOAD_REJECTED:",
        1,
    );
}

#[test]
fn outer_launcher_rejects_an_update_with_a_missing_signature() {
    let exe = candidate_executable();
    let (archive, _signature, public_key) = signed_archive(b"test payload");
    assert_rejected_update(
        &exe,
        archive,
        None,
        &public_key,
        "BORU_DIAGNOSTICS_UPDATE_CHECK_REJECTED:",
        0,
    );
}
