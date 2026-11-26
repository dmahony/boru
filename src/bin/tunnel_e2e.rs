//! BRT-054 two-peer tunnel runtime harness (evidence-only; not committed).
//!
//! Runs the real `boru_core::tunnel` stack (iroh endpoint + TunnelProtocol +
//! TunnelService + LocalTunnelListener + local service scanner) as two separate
//! processes on two separate hosts so the five BRT-054 runtime scenarios can be
//! exercised across a real LAN link.
//!
//! Modes:
//!   owner     — binds an echo TCP service, scans local services, creates a
//!               tunnel, signs a TunnelOffer and serves it. Commands arrive via
//!               an appended-line control file: new-tunnel, cancel, revoke,
//!               status, quit.
//!   client    — reads an offer, verifies the capability (same check the Iced
//!               client performs), binds a loopback LocalTunnelListener, then
//!               transfers payloads on command. Commands: transfer [hold_ms],
//!               cancel, connect <offer.json>, status, quit.
//!   intruder  — untrusted third endpoint: dials the owner and attempts
//!               open_tunnel with (a) the stolen capability, (b) a self-signed
//!               capability, (c) enrollment without a token. All must be
//!               rejected and no bytes may flow.
//!
//! Every harness writes JSON Lines evidence to --out.

use std::{
    io::Write as _,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    str::FromStr,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use boru_core::tunnel::{
    open_tunnel,
    service::{TunnelDefinition, TunnelDuration, TunnelService, TunnelTarget},
    LocalTunnelListener, TunnelCapability, TunnelId, TunnelOffer, TunnelProtocol, BORU_TUNNEL_ALPN,
};
use iroh::{endpoint::presets, protocol::Router, Endpoint, EndpointAddr, PublicKey};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tokio_util::sync::CancellationToken;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock before unix epoch")
        .as_millis() as u64
}

fn hex_id(id: TunnelId) -> String {
    hex::encode(id.0)
}

struct JsonLog {
    path: PathBuf,
    file: Mutex<std::fs::File>,
}

impl JsonLog {
    fn new(path: &Path) -> Result<Self> {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .with_context(|| format!("open log {}", path.display()))?;
        Ok(Self {
            path: path.to_path_buf(),
            file: Mutex::new(file),
        })
    }

    fn emit(&self, mut value: serde_json::Value, mode: &str) {
        if let Some(obj) = value.as_object_mut() {
            obj.insert("t_ms".into(), now_ms().into());
            obj.insert("mode".into(), mode.into());
        }
        let line = serde_json::to_string(&value).unwrap_or_else(|_| "{}".into());
        let mut file = self.file.lock().expect("log lock");
        let _ = writeln!(file, "{line}");
        let _ = file.flush();
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

#[derive(Default)]
struct Args {
    client_key: Option<String>,
    offer: Option<PathBuf>,
    out: PathBuf,
    control: Option<PathBuf>,
    listen_port: u16,
    payload_bytes: usize,
    max_seconds: u64,
    label: String,
    secret_key: Option<String>,
    tcp_port: u16,
}

fn parse_args(argv: Vec<String>) -> Result<Args> {
    let mut args = Args {
        out: PathBuf::from("/tmp/tunnel_e2e.jsonl"),
        payload_bytes: 1024 * 1024,
        max_seconds: 900,
        label: "tunnel".into(),
        ..Default::default()
    };
    let mut iter = argv.into_iter();
    while let Some(flag) = iter.next() {
        let mut next = |name: &str| iter.next().with_context(|| format!("{name} needs a value"));
        match flag.as_str() {
            "--client-key" => args.client_key = Some(next("--client-key")?),
            "--offer" => args.offer = Some(PathBuf::from(next("--offer")?)),
            "--out" => args.out = PathBuf::from(next("--out")?),
            "--control" => args.control = Some(PathBuf::from(next("--control")?)),
            "--listen-port" => args.listen_port = next("--listen-port")?.parse()?,
            "--payload-bytes" => args.payload_bytes = next("--payload-bytes")?.parse()?,
            "--max-seconds" => args.max_seconds = next("--max-seconds")?.parse()?,
            "--label" => args.label = next("--label")?,
            "--secret-key" => args.secret_key = Some(next("--secret-key")?),
            "--tcp-port" => args.tcp_port = next("--tcp-port")?.parse()?,
            other => anyhow::bail!("unknown argument {other}"),
        }
    }
    Ok(args)
}

fn deterministic_payload(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed | 1;
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.extend_from_slice(&state.to_le_bytes());
    }
    out.truncate(len);
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

async fn bind_endpoint(port: u16, secret_key: Option<iroh::SecretKey>) -> Result<Endpoint> {
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port);
    let mut builder = Endpoint::builder(presets::Minimal);
    if let Some(key) = secret_key {
        builder = builder.secret_key(key);
    }
    let endpoint = builder.bind_addr(addr)?.bind().await?;
    Ok(endpoint)
}

fn def_json(def: &TunnelDefinition) -> serde_json::Value {
    serde_json::json!({
        "id": hex_id(def.id),
        "status": def.status.label(),
        "target": match def.target { TunnelTarget::Tcp { host, port } => format!("{host}:{port}") },
        "allowed_peer": def.allowed_peer.fmt_short().to_string(),
        "active_connections": def.active_connections,
        "expires_at_ms": def.expires_at_ms,
    })
}

fn connection_json(service: &TunnelService, id: TunnelId) -> serde_json::Value {
    match service.connection_info(id) {
        Some(info) => serde_json::json!({
            "route": info.route.label(),
            "bytes_sent": info.bytes_sent,
            "bytes_received": info.bytes_received,
            "connected_at_ms": info.connected_at_ms,
            "tcp_connections": info.tcp_connections,
            "reconnecting": info.reconnecting,
        }),
        None => serde_json::Value::Null,
    }
}

/// Serve the shared TCP echo service on an already-bound listener.
fn serve_echo(listener: TcpListener, log: Arc<JsonLog>) {
    tokio::spawn(async move {
        let mut conn_no: u64 = 0;
        loop {
            let Ok((mut stream, peer)) = listener.accept().await else {
                break;
            };
            conn_no += 1;
            let log = Arc::clone(&log);
            let no = conn_no;
            tokio::spawn(async move {
                let mut buf = [0u8; 16 * 1024];
                let mut hasher = Sha256::new();
                let mut bytes_in: u64 = 0;
                let mut bytes_out: u64 = 0;
                loop {
                    match stream.read(&mut buf).await {
                        Ok(0) => break,
                        Ok(n) => {
                            hasher.update(&buf[..n]);
                            bytes_in += n as u64;
                            if stream.write_all(&buf[..n]).await.is_err() {
                                break;
                            }
                            bytes_out += n as u64;
                        }
                        Err(_) => break,
                    }
                }
                let _ = stream.shutdown().await;
                log.emit(
                    serde_json::json!({
                        "event": "target_connection",
                        "conn": no,
                        "peer": peer.to_string(),
                        "bytes_in": bytes_in,
                        "bytes_out": bytes_out,
                        "sha256_in": hex::encode(hasher.finalize()),
                    }),
                    "owner",
                );
            });
        }
    });
}

struct OwnerTunnels {
    service: Arc<TunnelService>,
    endpoint: Endpoint,
    client_key: PublicKey,
    log: Arc<JsonLog>,
    created: Vec<TunnelId>,
}

impl OwnerTunnels {
    fn create(&mut self, target_port: u16, sequence: usize) -> Result<TunnelOffer> {
        let id_bytes: [u8; 32] = rand::random();
        let tunnel_id = TunnelId(id_bytes);
        let def = self.service.create_tunnel_for_duration(
            tunnel_id,
            self.endpoint.id(),
            TunnelTarget::tcp(Ipv4Addr::LOCALHOST.into(), target_port),
            self.client_key,
            TunnelDuration::TenMinutes,
        )?;
        let capability = TunnelCapability::sign(
            self.endpoint.secret_key(),
            self.client_key,
            tunnel_id,
            def.created_at_ms,
            def.expires_at_ms,
        );
        let offer = TunnelOffer {
            tunnel_id,
            capability,
            service_name: format!("e2e-echo-{sequence}"),
            is_http: false,
            owner_endpoint_addr: self.endpoint.addr(),
            expires_at_ms: def.expires_at_ms,
            preferred_local_port: None,
        };
        self.created.push(tunnel_id);
        self.log.emit(
            serde_json::json!({
                "event": "offer",
                "sequence": sequence,
                "tunnel_id": hex_id(tunnel_id),
                "target_port": target_port,
                "offer": offer,
                "definition": def_json(&def),
            }),
            "owner",
        );
        Ok(offer)
    }

    fn last(&self) -> Option<TunnelId> {
        self.created.last().copied()
    }
}

async fn owner(args: Args) -> Result<()> {
    let log = Arc::new(JsonLog::new(&args.out)?);
    let client_key_str = args
        .client_key
        .clone()
        .context("owner requires --client-key (hex public key of peer B)")?;
    let client_key = PublicKey::from_str(&client_key_str).context("parse --client-key")?;

    // The echo service runs as a separate process so the real local-service
    // scanner (which excludes the calling pid) enumerates it like a real service.
    let exe = std::env::current_exe().context("current exe")?;
    let mut child = std::process::Command::new(exe)
        .args([
            "echo",
            "--tcp-port",
            "0",
            "--out",
            &args.out.to_string_lossy(),
        ])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .context("spawn echo service")?;
    let mut child_stdout = std::io::BufReader::new(child.stdout.take().context("echo stdout")?);
    let mut ready_line = String::new();
    std::io::BufRead::read_line(&mut child_stdout, &mut ready_line)?;
    let ready: serde_json::Value =
        serde_json::from_str(ready_line.trim()).context("decode echo ready line")?;
    let target_port = ready["port"].as_u64().context("echo port")? as u16;
    log.emit(
        serde_json::json!({"event": "echo_service", "port": target_port, "pid": ready["pid"]}),
        "owner",
    );

    // Scenario 1a: real local-service scan must enumerate the echo service.
    let suggestions =
        boru_core::local_service_scan::scan_local_services(Some(std::process::id()), Vec::new())
            .await;
    let matched = suggestions.iter().find(|s| s.port == target_port);
    log.emit(
        serde_json::json!({
            "event": "scan",
            "target_port": target_port,
            "suggestion_count": suggestions.len(),
            "found_target": matched.is_some(),
            "match": matched.map(|s| serde_json::json!({"port": s.port, "label": s.label, "is_http": s.is_http})),
            "suggestions": suggestions.iter().map(|s| serde_json::json!({"port": s.port, "label": s.label})).collect::<Vec<_>>(),
        }),
        "owner",
    );
    anyhow::ensure!(
        matched.is_some(),
        "local service scanner did not enumerate the echo service on port {target_port}"
    );

    let secret = args
        .secret_key
        .as_deref()
        .map(iroh::SecretKey::from_str)
        .transpose()
        .context("parse --secret-key")?;
    let endpoint = bind_endpoint(args.listen_port, secret).await?;
    let service = Arc::new(TunnelService::new());
    let protocol = TunnelProtocol::with_service(Arc::clone(&service), endpoint.id());
    let _router: Router = Router::builder(endpoint.clone())
        .accept(BORU_TUNNEL_ALPN, protocol)
        .spawn();

    let mut tunnels = OwnerTunnels {
        service: Arc::clone(&service),
        endpoint: endpoint.clone(),
        client_key,
        log: Arc::clone(&log),
        created: Vec::new(),
    };
    let first = tunnels.create(target_port, 1)?;

    log.emit(
        serde_json::json!({
            "event": "ready",
            "role": "owner",
            "peer_id": endpoint.id().to_string(),
            "endpoint_addr": endpoint.addr(),
            "target_port": target_port,
            "first_tunnel_id": hex_id(first.tunnel_id),
            "control": args.control,
        }),
        "owner",
    );

    let control_path = args.control.clone();
    let mut control_offset: u64 = 0;
    let deadline = Instant::now() + Duration::from_secs(args.max_seconds);
    let mut seen_states: std::collections::HashMap<String, String> = Default::default();
    let mut quit = false;

    while !quit && Instant::now() < deadline {
        // State transition log.
        for def in service.list_tunnels() {
            let state = format!(
                "{}|{}|{}",
                def.status.label(),
                def.active_connections,
                connection_json(&service, def.id)["tcp_connections"]
            );
            let key = hex_id(def.id);
            if seen_states.get(&key) != Some(&state) {
                seen_states.insert(key.clone(), state);
                log.emit(
                    serde_json::json!({
                        "event": "state",
                        "tunnel_id": key,
                        "definition": def_json(&def),
                        "connection": connection_json(&service, def.id),
                    }),
                    "owner",
                );
            }
        }

        if let Some(path) = &control_path {
            if let Ok(content) = std::fs::read_to_string(path) {
                if (content.len() as u64) > control_offset {
                    let new = content[control_offset as usize..].to_string();
                    control_offset = content.len() as u64;
                    for line in new.lines() {
                        let line = line.trim();
                        if line.is_empty() {
                            continue;
                        }
                        let mut parts = line.split_whitespace();
                        let cmd = parts.next().unwrap_or_default();
                        log.emit(
                            serde_json::json!({"event": "control_received", "cmd": line}),
                            "owner",
                        );
                        match cmd {
                            "new-tunnel" => {
                                let sequence = tunnels.created.len() + 1;
                                match tunnels.create(target_port, sequence) {
                                    Ok(offer) => log.emit(
                                        serde_json::json!({
                                            "event": "ready_offer",
                                            "sequence": sequence,
                                            "tunnel_id": hex_id(offer.tunnel_id),
                                            "offer": offer,
                                        }),
                                        "owner",
                                    ),
                                    Err(error) => log.emit(
                                        serde_json::json!({"event": "error", "cmd": "new-tunnel", "error": format!("{error:#}")}),
                                        "owner",
                                    ),
                                }
                            }
                            "cancel" => match tunnels.last() {
                                Some(id) => match service.cancellation_token(id) {
                                    Ok(token) => {
                                        token.cancel();
                                        log.emit(
                                            serde_json::json!({
                                                "event": "owner_cancel",
                                                "tunnel_id": hex_id(id),
                                                "result": "cancelled",
                                            }),
                                            "owner",
                                        );
                                    }
                                    Err(error) => log.emit(
                                        serde_json::json!({"event": "error", "cmd": "cancel", "error": format!("{error}")}),
                                        "owner",
                                    ),
                                },
                                None => {}
                            },
                            "revoke" => match tunnels.last() {
                                Some(id) => match service.revoke_tunnel_with_termination(id, true)
                                {
                                    Ok(def) => log.emit(
                                        serde_json::json!({
                                            "event": "owner_revoke",
                                            "tunnel_id": hex_id(id),
                                            "result": "revoked",
                                            "final_state": def_json(&def),
                                            "remaining_tunnels": service.list_tunnels().len(),
                                        }),
                                        "owner",
                                    ),
                                    Err(error) => log.emit(
                                        serde_json::json!({"event": "error", "cmd": "revoke", "error": format!("{error}")}),
                                        "owner",
                                    ),
                                },
                                None => {}
                            },
                            "status" => {
                                let snapshot: Vec<_> = service
                                    .list_tunnels()
                                    .iter()
                                    .map(|def| serde_json::json!({
                                        "definition": def_json(def),
                                        "connection": connection_json(&service, def.id),
                                    }))
                                    .collect();
                                log.emit(
                                    serde_json::json!({"event": "status", "tunnels": snapshot}),
                                    "owner",
                                );
                            }
                            "quit" => quit = true,
                            other => log.emit(
                                serde_json::json!({"event": "error", "error": format!("unknown command {other}")}),
                                "owner",
                            ),
                        }
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    log.emit(
        serde_json::json!({
            "event": "owner_exit",
            "tunnels": service.list_tunnels().iter().map(|d| def_json(d)).collect::<Vec<_>>(),
            "accepted_connections": connection_json(&service, first.tunnel_id),
        }),
        "owner",
    );
    endpoint.close().await;
    let _ = child.kill();
    let _ = child.wait();
    Ok(())
}

struct ClientListener {
    addr: SocketAddr,
    cancel: CancellationToken,
    live: Arc<boru_core::tunnel::TunnelLiveInfo>,
}

async fn transfer(addr: SocketAddr, bytes: usize, seed: u64, hold_ms: u64, label: &str, log: &JsonLog) {
    let started = Instant::now();
    let mut stream = match connect_with_retry(addr, Duration::from_secs(30)).await {
        Ok(stream) => stream,
        Err(error) => {
            log.emit(
                serde_json::json!({"event": "transfer_failed", "label": label, "stage": "connect", "error": format!("{error:#}")}),
                "client",
            );
            return;
        }
    };
    let payload = deterministic_payload(bytes, seed);
    let sent_hash = sha256_hex(&payload);
    // With a hold, write half the payload, pause, then write the rest so the
    // owner can terminate the link mid-stream.
    let (first, second) = if hold_ms > 0 {
        payload.split_at(payload.len() / 2)
    } else {
        (payload.as_slice(), &[][..])
    };
    if let Err(error) = stream.write_all(first).await {
        log.emit(
            serde_json::json!({"event": "transfer_failed", "label": label, "stage": "write_first", "written": first.len(), "error": format!("{error:#}")}),
            "client",
        );
        return;
    }
    let _ = stream.flush().await;
    if hold_ms > 0 {
        log.emit(
            serde_json::json!({"event": "transfer_midstream", "label": label, "written": first.len(), "hold_ms": hold_ms}),
            "client",
        );
        tokio::time::sleep(Duration::from_millis(hold_ms)).await;
        if let Err(error) = stream.write_all(second).await {
            log.emit(
                serde_json::json!({"event": "transfer_failed", "label": label, "stage": "write_second", "written": first.len(), "error": format!("{error:#}")}),
                "client",
            );
            return;
        }
    }
    let _ = stream.shutdown().await;
    let mut echoed = Vec::new();
    match stream.read_to_end(&mut echoed).await {
        Ok(_) => {
            let received_hash = sha256_hex(&echoed);
            log.emit(
                serde_json::json!({
                    "event": "transfer",
                    "label": label,
                    "sent_bytes": payload.len(),
                    "received_bytes": echoed.len(),
                    "sha256_sent": sent_hash,
                    "sha256_received": received_hash,
                    "match": payload == echoed,
                    "wall_ms": started.elapsed().as_millis() as u64,
                }),
                "client",
            );
        }
        Err(error) => log.emit(
            serde_json::json!({
                "event": "transfer_failed",
                "label": label,
                "stage": "read",
                "sent_bytes": payload.len(),
                "received_bytes": echoed.len(),
                "sha256_sent": sent_hash,
                "error": format!("{error:#}"),
            }),
            "client",
        ),
    }
}

async fn connect_with_retry(addr: SocketAddr, timeout: Duration) -> Result<TcpStream> {
    let deadline = Instant::now() + timeout;
    let mut last = None;
    while Instant::now() < deadline {
        match TcpStream::connect(addr).await {
            Ok(stream) => return Ok(stream),
            Err(error) => {
                last = Some(error);
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        }
    }
    Err(anyhow::anyhow!(
        "connect {addr} failed: {}",
        last.map(|e| e.to_string()).unwrap_or_else(|| "timeout".into())
    ))
}

async fn port_refuses(addr: SocketAddr) -> bool {
    matches!(
        tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(addr)).await,
        Ok(Err(_))
    )
}

async fn accept_offer(
    endpoint: &Endpoint,
    my_key: PublicKey,
    path: &Path,
    log: &Arc<JsonLog>,
    sequence: usize,
) -> Result<ClientListener> {
    let bytes = std::fs::read(path).with_context(|| format!("read offer {}", path.display()))?;
    let offer: TunnelOffer = serde_json::from_slice(&bytes).context("decode TunnelOffer")?;
    let now = now_ms();
    // Same verification the Iced client performs before showing an offer.
    let verified = offer.capability.verify_for(
        &offer.capability.owner_endpoint_id,
        &my_key,
        offer.tunnel_id,
        now,
        true,
    );
    let expiry_ok = offer.expires_at_ms > now;
    log.emit(
        serde_json::json!({
            "event": "offer_verified",
            "sequence": sequence,
            "tunnel_id": hex_id(offer.tunnel_id),
            "service_name": offer.service_name,
            "capability_ok": verified.is_ok(),
            "capability_error": verified.err().map(|e| format!("{e:?}")),
            "not_expired": expiry_ok,
            "owner_endpoint_addr": offer.owner_endpoint_addr,
        }),
        "client",
    );
    anyhow::ensure!(verified.is_ok(), "offer capability verification failed");
    anyhow::ensure!(expiry_ok, "offer expired");

    let local = LocalTunnelListener::bind_loopback(
        endpoint.clone(),
        offer.owner_endpoint_addr.clone(),
        offer.tunnel_id,
        offer.capability.clone(),
        offer.preferred_local_port.unwrap_or(0),
    )
    .await
    .context("bind loopback listener")?;
    let addr = local.local_addr()?;
    let live = local.live_info();
    let cancel = CancellationToken::new();
    let run_cancel = cancel.clone();
    tokio::spawn(async move {
        let _ = local.run(run_cancel).await;
    });
    log.emit(
        serde_json::json!({
            "event": "listening",
            "sequence": sequence,
            "tunnel_id": hex_id(offer.tunnel_id),
            "local_addr": addr.to_string(),
        }),
        "client",
    );
    Ok(ClientListener { addr, cancel, live })
}

async fn client(args: Args) -> Result<()> {
    let log = Arc::new(JsonLog::new(&args.out)?);
    let offer_path = args.offer.clone().context("client requires --offer")?;
    let secret = args
        .secret_key
        .as_deref()
        .map(iroh::SecretKey::from_str)
        .transpose()
        .context("parse --secret-key")?;
    let endpoint = bind_endpoint(0, secret).await?;
    let my_key = endpoint.id();

    let mut current: Option<ClientListener> = None;
    let mut live_info: Option<Arc<boru_core::tunnel::TunnelLiveInfo>> = None;
    let mut sequence = 0usize;

    let first = accept_offer(&endpoint, my_key, &offer_path, &log, 1).await?;
    live_info = Some(Arc::clone(&first.live));
    let mut first_addr = first.addr;
    sequence = 1;
    current = Some(first);

    // Wait for the link keeper to establish the tunnel before the first transfer.
    let connected_deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < connected_deadline {
        if let Some(live) = &live_info {
            if live.snapshot().connected_at_ms != 0 {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if let Some(live) = &live_info {
        log.emit(
            serde_json::json!({"event": "link_state", "connection": {
                "route": live.snapshot().route.label(),
                "connected_at_ms": live.snapshot().connected_at_ms,
                "reconnecting": live.snapshot().reconnecting,
            }}),
            "client",
        );
    }

    log.emit(
        serde_json::json!({
            "event": "ready",
            "role": "client",
            "peer_id": my_key.to_string(),
            "control": args.control,
        }),
        "client",
    );

    transfer(first_addr, args.payload_bytes, 0xB054, 0, "scenario2-transfer", &log).await;

    let mut quit = false;
    let mut control_offset: u64 = 0;
    let deadline = Instant::now() + Duration::from_secs(args.max_seconds);
    while !quit && Instant::now() < deadline {
        if let Some(path) = &args.control {
            if let Ok(content) = std::fs::read_to_string(path) {
                if (content.len() as u64) > control_offset {
                    let new = content[control_offset as usize..].to_string();
                    control_offset = content.len() as u64;
                    for line in new.lines() {
                        let line = line.trim();
                        if line.is_empty() {
                            continue;
                        }
                        let mut parts = line.split_whitespace();
                        let cmd = parts.next().unwrap_or_default();
                        log.emit(
                            serde_json::json!({"event": "control_received", "cmd": line}),
                            "client",
                        );
                        match cmd {
                            "transfer" => {
                                let hold_ms = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                                let label = parts.next().unwrap_or("transfer");
                                transfer(first_addr, args.payload_bytes, 0xB054, hold_ms, label, &log)
                                    .await;
                            }
                            "cancel" => {
                                if let Some(listener) = current.take() {
                                    listener.cancel.cancel();
                                    tokio::time::sleep(Duration::from_millis(300)).await;
                                    let closed = port_refuses(listener.addr).await;
                                    log.emit(
                                        serde_json::json!({
                                            "event": "client_close",
                                            "local_addr": listener.addr.to_string(),
                                            "port_refuses": closed,
                                            "live": {
                                                "reconnecting": listener.live.snapshot().reconnecting,
                                                "tcp_connections": listener.live.snapshot().tcp_connections,
                                            },
                                        }),
                                        "client",
                                    );
                                }
                            }
                            "connect" => match parts.next() {
                                Some(path) => {
                                    sequence += 1;
                                    match accept_offer(&endpoint, my_key, Path::new(path), &log, sequence).await {
                                        Ok(listener) => {
                                            first_addr = listener.addr;
                                            live_info = Some(Arc::clone(&listener.live));
                                            current = Some(listener);
                                            tokio::time::sleep(Duration::from_millis(1500)).await;
                                            transfer(
                                                first_addr,
                                                args.payload_bytes,
                                                0xB054,
                                                0,
                                                &format!("connect-{sequence}"),
                                                &log,
                                            )
                                            .await;
                                        }
                                        Err(error) => log.emit(
                                            serde_json::json!({"event": "error", "cmd": "connect", "error": format!("{error:#}")}),
                                            "client",
                                        ),
                                    }
                                }
                                None => log.emit(
                                    serde_json::json!({"event": "error", "error": "connect needs an offer path"}),
                                    "client",
                                ),
                            },
                            "status" => {
                                let snapshot = current.as_ref().map(|listener| {
                                    let info = listener.live.snapshot();
                                    serde_json::json!({
                                        "local_addr": listener.addr.to_string(),
                                        "route": info.route.label(),
                                        "bytes_sent": info.bytes_sent,
                                        "bytes_received": info.bytes_received,
                                        "tcp_connections": info.tcp_connections,
                                        "reconnecting": info.reconnecting,
                                        "connected_at_ms": info.connected_at_ms,
                                    })
                                });
                                log.emit(
                                    serde_json::json!({"event": "client_status", "listener": snapshot}),
                                    "client",
                                );
                            }
                            "quit" => quit = true,
                            other => log.emit(
                                serde_json::json!({"event": "error", "error": format!("unknown command {other}")}),
                                "client",
                            ),
                        }
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    if let Some(listener) = current.take() {
        listener.cancel.cancel();
    }
    log.emit(serde_json::json!({"event": "client_exit"}), "client");
    endpoint.close().await;
    Ok(())
}

async fn intruder(args: Args) -> Result<()> {
    let log = Arc::new(JsonLog::new(&args.out)?);
    let offer_path = args.offer.clone().context("intruder requires --offer")?;
    let bytes = std::fs::read(&offer_path)?;
    let offer: TunnelOffer = serde_json::from_slice(&bytes)?;
    let endpoint = bind_endpoint(0, None).await?;
    log.emit(
        serde_json::json!({
            "event": "intruder_ready",
            "intruder_peer_id": endpoint.id().to_string(),
            "allowed_peer_in_offer": offer.capability.allowed_peer_endpoint_id.to_string(),
            "tunnel_id": hex_id(offer.tunnel_id),
        }),
        "intruder",
    );

    let connection = endpoint
        .connect(offer.owner_endpoint_addr.clone(), BORU_TUNNEL_ALPN)
        .await
        .context("dial owner endpoint")?;

    // (a) stolen capability belonging to the trusted peer.
    match open_tunnel(&connection, offer.tunnel_id, offer.capability.clone()).await {
        Ok((mut send, mut recv)) => {
            let _ = send.write_all(b"intruder").await;
            let buf = recv.read_to_end(256).await.unwrap_or_default();
            log.emit(
                serde_json::json!({"event": "intruder_open", "case": "stolen_capability", "result": "ACCEPTED", "bytes_echoed": buf.len()}),
                "intruder",
            );
        }
        Err(error) => log.emit(
            serde_json::json!({"event": "intruder_open", "case": "stolen_capability", "result": "rejected", "error": format!("{error:#}")}),
            "intruder",
        ),
    }

    // (b) self-signed capability naming this intruder.
    let now = now_ms();
    let forged = TunnelCapability::sign(
        endpoint.secret_key(),
        endpoint.id(),
        offer.tunnel_id,
        now,
        now + 60_000,
    );
    match open_tunnel(&connection, offer.tunnel_id, forged).await {
        Ok(_) => log.emit(
            serde_json::json!({"event": "intruder_open", "case": "self_signed_capability", "result": "ACCEPTED"}),
            "intruder",
        ),
        Err(error) => log.emit(
            serde_json::json!({"event": "intruder_open", "case": "self_signed_capability", "result": "rejected", "error": format!("{error:#}")}),
            "intruder",
        ),
    }

    // (c) enrollment without a token for an untrusted key.
    match boru_core::tunnel::enroll_tunnel(&connection, offer.tunnel_id, None).await {
        Ok(_) => log.emit(
            serde_json::json!({"event": "intruder_open", "case": "enroll_without_token", "result": "ACCEPTED"}),
            "intruder",
        ),
        Err(error) => log.emit(
            serde_json::json!({"event": "intruder_open", "case": "enroll_without_token", "result": "rejected", "error": format!("{error:#}")}),
            "intruder",
        ),
    }

    log.emit(serde_json::json!({"event": "intruder_exit"}), "intruder");
    endpoint.close().await;
    Ok(())
}

async fn echo_service(args: Args) -> Result<()> {
    let log = Arc::new(JsonLog::new(&args.out)?);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, args.tcp_port)).await?;
    let port = listener.local_addr()?.port();
    println!("{}", serde_json::json!({"event": "echo_ready", "port": port, "pid": std::process::id()}));
    use std::io::Write as _;
    std::io::stdout().flush().ok();
    serve_echo(listener, log);
    loop {
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}

/// Attempt a single authenticated open against an offer's tunnel.
/// Used after revoke to prove the owner still rejects the (now invalid) tunnel.
async fn probe(args: Args) -> Result<()> {
    let log = Arc::new(JsonLog::new(&args.out)?);
    let offer_path = args.offer.clone().context("probe requires --offer")?;
    let bytes = std::fs::read(&offer_path)?;
    let offer: TunnelOffer = serde_json::from_slice(&bytes)?;
    let endpoint = bind_endpoint(0, None).await?;
    let connection = endpoint
        .connect(offer.owner_endpoint_addr.clone(), BORU_TUNNEL_ALPN)
        .await
        .context("dial owner endpoint")?;
    let outcome = open_tunnel(&connection, offer.tunnel_id, offer.capability.clone()).await;
    match outcome {
        Ok(_) => log.emit(
            serde_json::json!({"event": "probe", "tunnel_id": hex_id(offer.tunnel_id), "result": "accepted"}),
            "probe",
        ),
        Err(error) => log.emit(
            serde_json::json!({"event": "probe", "tunnel_id": hex_id(offer.tunnel_id), "result": "rejected", "error": format!("{error:#}")}),
            "probe",
        ),
    }
    endpoint.close().await;
    Ok(())
}

fn keygen() -> Result<()> {
    let secret = iroh::SecretKey::generate();
    println!(
        "{}",
        serde_json::json!({
            "secret_key": hex::encode(secret.to_bytes()),
            "public_key": secret.public().to_string(),
        })
    );
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut argv: Vec<String> = std::env::args().skip(1).collect();
    anyhow::ensure!(!argv.is_empty(), "usage: tunnel_e2e <owner|client|intruder> [options]");
    let mode = argv.remove(0);
    if mode == "keygen" {
        return keygen();
    }
    let args = parse_args(argv)?;
    match mode.as_str() {
        "owner" => owner(args).await,
        "client" => client(args).await,
        "intruder" => intruder(args).await,
        "echo" => echo_service(args).await,
        "probe" => probe(args).await,
        other => anyhow::bail!("unknown mode {other}"),
    }
}
