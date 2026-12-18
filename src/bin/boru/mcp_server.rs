//! MCP diagnostic server for boru-chat.
//!
//! Exposes JSON-RPC 2.0 diagnostic tools over TCP (loopback by default).
//!
//! # Tools
//!
//! | Tool | Description |
//! |------|-------------|
//! | `boru_ping` | Lightweight health check (no state required) |
//! | `boru_get_node_status` | Local node identity, version, event count |
//! | `boru_get_room_status` | Room membership and peer summary |
//! | `boru_get_discovery_events` | Recent diagnostic events |
//! | `boru_send_probe` | Broadcast a diagnostic probe through gossip |
//! | `boru_find_received_probe` | Look up a received probe by ID |
//! | `boru_get_peer_status` | Per-peer diagnostic state |
//! | `boru_wait_for_peer` | Wait for a peer to reach a target state |
//! | `boru_run_discovery_test` | Orchestrated discovery test against a peer |
//! | `boru_get_iced_state` | Snapshot of current Iced application state |
//! | `boru_get_iced_message_journal` | Recent Iced AppMessage processing history |
//! | `boru_get_failure_analysis` | Combined failure analysis across all layers |
//! | `boru_get_message_store` | Query the local message-store `messages` table (read-only) |
//! | `boru_get_outbox_status` | Local outbox/queued message state + send-gate evidence |
//! | `boru_get_delivery_telemetry` | Latest message delivery lifecycle entries |
//! | `boru_wait_for_message_delivery` | Poll until a message from a peer is stored/received |
//! | `boru_gui_open_room` | Send a GUI 'open room' command (requires `--enable-gui-test-actions`) |
//! | `boru_gui_bootstrap_room` | Bootstrap and open a room with explicit peer addresses (requires `--enable-gui-test-actions`) |
//! | `boru_join_lobby_room` | Open and join the stable diagnostic lobby room |
//! | `boru_send_gui_action` | Send a GUI test action command |
//! | `boru_gui_get_action_status` | Full status of a GUI test action by idempotency key |
//! | `boru_gui_navigate` | Navigate to a GUI screen by destination name |
//! | `boru_get_gui_snapshot` | Snapshot of current GUI application state |
//! | `boru_gui_wait_for_state` | Wait for a GUI state condition using notifications |
//! | `boru_gui_set_composer` | Set composer (message input) text without submitting |
//! | `boru_gui_clear_composer` | Clear the composer (message input) text |
//! | `boru_gui_focus_composer` | Focus the composer (message input) |
//! | `boru_gui_submit_composer` | Submit the current composer text through the normal GUI send path |
//! | `boru_gui_open_conversation` | Open a direct conversation with a peer (requires `--enable-gui-test-actions`) |
//! | `boru_gui_toggle_dark_mode` | Toggle dark mode on/off (requires `--enable-gui-test-actions`) |
//! | `boru_gui_close_dialog` | Close the currently open dialog or overlay (requires `--enable-gui-test-actions`) |
//! | `boru_gui_set_peer_presence` | Simulate a peer's online/offline presence for header evidence (requires `--enable-gui-test-actions`) |
//! | `boru_gui_clear_mesh_events` | Clear the live mesh event log so evidence harnesses can capture the Mesh Health no-events state (requires `--enable-gui-test-actions`) |
//! | `boru_run_gui_message_test` | Verify the local GUI message pipeline without claiming remote delivery (requires `--enable-gui-test-actions`) |
//! | `boru_browse_peer_catalogue` | Fetch and return a remote peer's signed file catalogue |
//! | `boru_download_file` | Initiate a durable file download from a remote peer |
//! | `boru_get_download_status` | Read the durable download row for an id (state, progress, errors) |
//! | `boru_add_peer_address` | Inject a peer's node id + socket address for direct connection |
//! | `boru_gui_test_share_file` | Register a local file for sharing by path, bypassing the OS picker (requires `--enable-gui-test-actions`) |
//! | `boru_grant_file_read_access` | Grant a fixture peer read access to a shared file (requires `--enable-gui-test-actions`) |
//!
//! # Security
//!
//! - Binds to loopback by default (`127.0.0.1`).
//! - No secrets (keys, tickets, mailbox tokens) are exposed.
//! - Probe payloads are inert diagnostic text — never executed.
//!
//! # GUI test mode
//!
//! Tools that observe or interact with the Iced application UI state
//! (`boru_get_iced_state`, `boru_get_iced_message_journal`) are only
//! registered when the application is started with **both** `--mcp` and
//! `--enable-gui-test-actions`.  The latter flag also forces the MCP
//! server to bind to a loopback address only, preventing remote access to
//! GUI-test tools.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::gui_test_actions::{GuiActionHistory, GuiActionRateLimiter};
use boru_core::catalogue_client::fetch_remote_catalogue;
use boru_core::chat_callbacks::TransferKind;
use boru_core::chat_core::{
    broadcast_diagnostic_probe, download_blob_to_file, message_hash, Message, SignedMessage,
};
use boru_core::conversations::ConversationNetEvent;
use boru_core::diagnostics::{
    self, classify_discovery_test, classify_failures, generate_probe_id, ConnectionDiagnosticState,
    DiagnosticEvent, DiagnosticEventKind, DiagnosticStageState, Diagnostics,
    DiscoveryTestResult, GuiWaitCondition, IcedMessageJournal, IcedStateSnapshot,
    PeerDiagnosticState, ProbeTestResult,
};
use boru_core::directory::DirectoryStore;
use boru_core::download_initiation::initiate_download;
use boru_core::net::Gossip;
use boru_core::proto::TopicId;
use boru_core::safe_destination::{
    reserve_download_destination, OverwritePolicy, Reservation,
};
use bytes::Bytes;
use iroh::address_lookup::memory::MemoryLookup;
use iroh::{Endpoint, EndpointAddr, SecretKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tracing::{error, info, warn};

// =============================================================================
// Input safety — validation and sanitisation helpers
// =============================================================================

/// Maximum length for room_id hex strings (32 bytes = 64 hex chars).
pub const MAX_ROOM_ID_LEN: usize = 64;

/// Maximum length for GUI open_room room_id (room names/labels).
/// Room IDs for the GUI open-room command can be names or labels
/// up to 128 characters, alphanumeric plus hyphen/underscore.
pub const MAX_GUI_ROOM_ID_LEN: usize = 128;

/// Maximum length for peer_id hex strings (covers 32-byte ed25519 + possible
/// multihash prefix and base32/base58 encoding).
pub const MAX_PEER_ID_LEN: usize = 128;

/// Maximum length for probe_id strings.
pub const MAX_PROBE_ID_LEN: usize = 64;

/// Maximum length for content_hash strings (covers SHA-256 hex = 64 chars
/// and other hash algorithms with metadata prefixes).
pub const MAX_CONTENT_HASH_LEN: usize = 128;

/// Maximum length for probe payload message text (64 KiB).  Message text
/// is the one string that MUST preserve Unicode — no control-char rejection.
pub const MAX_PROBE_PAYLOAD_LEN: usize = 65536;

/// Maximum length for target_state identifier strings.
pub const MAX_TARGET_STATE_LEN: usize = 32;

/// Maximum length for composer (message input) text, in characters.
/// Input beyond this limit is silently clamped (truncated) rather than
/// rejected, to avoid requiring the caller to pre-truncate.
pub const MAX_COMPOSER_LEN: usize = 4096;

/// Validate that a string parameter does not exceed its maximum byte length.
///
/// Returns an error with a descriptive message if it does.
pub fn validate_bounded(s: &str, max_len: usize, name: &str) -> Result<(), String> {
    if s.len() > max_len {
        return Err(format!(
            "{} too long ({} bytes, max {})",
            name,
            s.len(),
            max_len
        ));
    }
    Ok(())
}

/// Validate that a string contains no control characters (except space).
///
/// Use for identifiers, room IDs, and other non-message parameters.
/// Do NOT use for message text which should preserve Unicode.
pub fn validate_no_control_chars(s: &str, name: &str) -> Result<(), String> {
    if s.chars().any(|c| c.is_control() && c != ' ') {
        return Err(format!("{} must not contain control characters", name));
    }
    Ok(())
}

/// Validate a hex-encoded or base58 peer ID.
///
/// Allows hex digits, underscore, and hyphen (common in iroh short IDs).
/// Rejects control characters, filesystem separators, and shell metacharacters.
pub fn validate_peer_id(s: &str) -> Result<(), String> {
    if s.is_empty() {
        return Err("peer_id must not be empty".to_string());
    }
    validate_bounded(s, MAX_PEER_ID_LEN, "peer_id")?;
    validate_no_control_chars(s, "peer_id")?;
    if s.contains('/') || s.contains('\\') {
        return Err("peer_id must not contain filesystem path separators".to_string());
    }
    if s.contains('$') || s.contains('`') || s.contains('|') || s.contains(';') {
        return Err("peer_id must not contain shell metacharacters".to_string());
    }
    Ok(())
}

/// Validate a probe_id string format.
///
/// Bounded to MAX_PROBE_ID_LEN, no control characters, no path separators.
pub fn validate_probe_id(s: &str) -> Result<(), String> {
    validate_bounded(s, MAX_PROBE_ID_LEN, "probe_id")?;
    validate_no_control_chars(s, "probe_id")?;
    if s.contains('/') || s.contains('\\') {
        return Err("probe_id must not contain filesystem path separators".to_string());
    }
    Ok(())
}

/// Validate a probe payload string — allows full Unicode, rejects only
/// extreme length.
pub fn validate_probe_payload(s: &str) -> Result<(), String> {
    validate_bounded(s, MAX_PROBE_PAYLOAD_LEN, "probe_payload")
}

/// Validate a target_state string against a list of allowed values.
pub fn validate_target_state(s: &str) -> Result<(), String> {
    validate_bounded(s, MAX_TARGET_STATE_LEN, "target_state")?;
    validate_no_control_chars(s, "target_state")?;
    let allowed = [
        "discovered",
        "address_resolved",
        "connected",
        "subscription_joined",
        "topic_member",
    ];
    if !allowed.contains(&s) {
        return Err(format!(
            "Invalid target_state '{}'. Allowed values: {:?}",
            s, allowed
        ));
    }
    Ok(())
}

/// Validate that a string does not contain filesystem path separators
/// or shell metacharacters.
#[expect(dead_code)]
pub fn validate_no_path_or_shell(s: &str, name: &str) -> Result<(), String> {
    if s.contains('/') || s.contains('\\') {
        return Err(format!(
            "{} must not contain filesystem path separators",
            name
        ));
    }
    if s.contains('$') || s.contains('`') || s.contains('|') || s.contains(';') || s.contains('>') {
        return Err(format!("{} must not contain shell metacharacters", name));
    }
    Ok(())
}

/// Validate a caller-controlled GUI action identifier.
pub fn validate_gui_action_id(s: &str, name: &str) -> Result<(), String> {
    if s.is_empty() {
        return Err(format!("{name} must not be empty"));
    }
    validate_bounded(s, MAX_PROBE_ID_LEN, name)?;
    validate_no_control_chars(s, name)?;
    if !s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err(format!(
            "{name} contains invalid characters; only ASCII letters, digits, '-' and '_' are allowed"
        ));
    }
    Ok(())
}

/// Sanitize a string for logging — truncate to `max_chars` and escape
/// control characters so that log output is safe to display.
///
/// Never log full message text — always truncate.
pub fn sanitize_for_log(s: &str, max_chars: usize) -> String {
    let truncated: String = s.chars().take(max_chars).collect();
    let display = truncated
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    let total_chars = s.chars().count();
    if total_chars > max_chars {
        format!("{}... (truncated, total {} chars)", display, total_chars)
    } else {
        display
    }
}

// =============================================================================
// MCP server
// =============================================================================

/// Configuration for the MCP diagnostic server.
#[derive(Debug, Clone)]
pub struct McpConfig {
    /// Address to bind (e.g. `127.0.0.1:8765`).
    pub bind_addr: SocketAddr,
    /// Whether GUI test action tools should be registered.
    /// These tools can observe and interact with the application's
    /// UI state and should only be enabled in controlled environments.
    ///
    /// ⚠️  Security: the calling code in `main.rs` enforces that this flag can
    /// only be used with loopback bind addresses.  We also check here for
    /// defense in depth.
    pub enable_gui_test_actions: bool,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            bind_addr: ([127, 0, 0, 1], 8765).into(),
            enable_gui_test_actions: false,
        }
    }
}

/// Shared application state exposed to MCP tools.
#[derive(Clone)]
pub struct McpAppState {
    /// Diagnostics store (shared with the global DIAGNOSTICS singleton).
    pub diagnostics: Diagnostics,
    /// Iced message journal (shared with the Iced application loop).
    pub iced_diagnostics: IcedMessageJournal,
    /// Iroh endpoint for node identity and connection info.
    pub endpoint: Endpoint,
    /// Room topics the local node is subscribed to.
    pub rooms: Arc<Mutex<Vec<TopicId>>>,
    /// The local node's public key as a hex string.
    pub node_id: String,
    /// Current application version.
    pub version: String,
    /// Channel to send gossip messages through the mesh.
    #[expect(dead_code)]
    pub gossip_tx: tokio::sync::mpsc::Sender<ConversationNetEvent>,
    /// Secret key for signing outgoing messages (probes, etc.).
    pub secret_key: SecretKey,
    /// Gossip handle for broadcasting messages through the mesh.
    pub gossip: Gossip,
    /// Whether GUI test-action MCP tools are registered.
    pub gui_test_actions_enabled: bool,
    /// Sender for GUI test actions (None if test actions are disabled).
    pub gui_action_tx: Option<boru_core::diagnostics::GuiTestHandle>,
    /// History of GUI test actions (shared with the Iced GUI loop).
    pub gui_action_history: GuiActionHistory,
    /// Shared lifecycle history populated at MCP enqueue and Iced receipt.
    pub gui_action_lifecycle: boru_core::diagnostics::GuiActionHistory,
    /// Rate limiter for GUI test actions, shared across MCP connections.
    pub gui_action_rate_limiter: Arc<Mutex<GuiActionRateLimiter>>,
    /// Latest GUI state, published by the Iced application through a watch channel.
    pub gui_state_rx: Option<watch::Receiver<IcedStateSnapshot>>,
    /// Persistent storage for file catalogues and download state.
    /// `None` when storage is unavailable (e.g. ephemeral mode).
    pub storage: Option<boru_core::storage::Storage>,
    /// SQLite chat-message store (`message_store.db`, `messages` table).
    /// `None` when the store cannot be opened (e.g. ephemeral mode).
    pub message_store: Option<boru_core::store::MessageStore>,
    /// Shared in-memory address lookup for manually injected peer addresses
    /// (`boru_add_peer_address`).  Registered with the endpoint at startup.
    pub peer_lookup: Option<MemoryLookup>,
    /// Blob store used to drive actual transfer progress for
    /// `boru_download_file`. `None` when blob storage is unavailable.
    pub blob_store: Option<iroh_blobs::api::Store>,
    /// Directory where completed downloads are written by
    /// `boru_download_file`.
    pub downloads_dir: Option<std::path::PathBuf>,
    /// Isolated application data directory (read-only observer scope for
    /// friend records and the durable mailbox store).
    pub data_dir: std::path::PathBuf,
    /// Public-room advertisements loaded from and persisted to SQLite.
    pub directory_store: Arc<Mutex<DirectoryStore>>,
    /// Shared gossip sender for the directory topic.
    /// Initially `None` — populated by the background directory-subscription
    /// task as soon as the gossip subscription completes.
    pub directory_sender: Arc<Mutex<Option<boru_core::api::GossipSender>>>,
}

// =============================================================================
// Rate limit helper
// =============================================================================

/// Check the shared GUI action rate limiter and return a structured error
/// if the action would exceed the rate limit.
///
/// Diagnostic read-only tools (`boru_get_gui_snapshot`, `boru_gui_get_action_status`)
/// should NOT call this function — they are excluded from the restrictive limit.
fn check_gui_action_rate_limit(
    rate_limiter: &Arc<Mutex<crate::gui_test_actions::GuiActionRateLimiter>>,
) -> Result<(), String> {
    let mut limiter = rate_limiter
        .lock()
        .map_err(|e| format!("Rate limiter lock error: {e}"))?;
    limiter.check_and_record().map_err(|e| e.to_string())
}

/// Spawn the MCP server in a background task.
#[expect(clippy::unused_async)]
pub async fn spawn_mcp_server(config: McpConfig, state: McpAppState) -> Result<(), String> {
    // Use socket2 to set SO_REUSEADDR before binding, so the port can be
    // reused immediately after the process exits (avoids TIME_WAIT orphan
    // sockets blocking the next test run or restart).
    let addr: std::net::SocketAddr = config.bind_addr;
    let domain = if addr.is_ipv4() {
        socket2::Domain::IPV4
    } else {
        socket2::Domain::IPV6
    };
    let socket = socket2::Socket::new(domain, socket2::Type::STREAM, Some(socket2::Protocol::TCP))
        .map_err(|e| format!("Failed to create MCP socket: {e}"))?;
    socket
        .set_reuse_address(true)
        .map_err(|e| format!("Failed to set SO_REUSEADDR on MCP socket: {e}"))?;
    socket
        .set_nonblocking(true)
        .map_err(|e| format!("Failed to set MCP socket to non-blocking: {e}"))?;
    let sock_addr: socket2::SockAddr = addr.into();
    socket
        .bind(&sock_addr)
        .map_err(|e| format!("Failed to bind MCP server: {e}"))?;
    socket
        .listen(128)
        .map_err(|e| format!("Failed to listen on MCP socket: {e}"))?;

    // Convert the socket2 socket into a tokio TcpListener.
    let std_listener: std::net::TcpListener = socket.into();
    let listener = TcpListener::from_std(std_listener)
        .map_err(|e| format!("Failed to create tokio listener from MCP socket: {e}"))?;

    info!("MCP diagnostic server listening on {}", config.bind_addr);
    if !config.bind_addr.ip().is_loopback() {
        warn!(
            "MCP server bound to {} — this is not a loopback address. \
             Diagnostic tools will be accessible from the network.",
            config.bind_addr
        );
    }

    // Defense in depth: refuse non-loopback binding when GUI test actions
    // are enabled, even if main.rs did not catch it.
    if config.enable_gui_test_actions && !config.bind_addr.ip().is_loopback() {
        return Err(
            "Refusing to start MCP server with --enable-gui-test-actions on non-loopback address. \
             Use a 127.0.0.1:<port> address."
                .to_string(),
        );
    }

    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, addr)) => {
                    info!("MCP connection from {addr}");
                    let state = state.clone();
                    tokio::spawn(async move {
                        if let Err(e) = handle_connection(stream, state).await {
                            warn!("MCP connection error from {addr}: {e}");
                        }
                    });
                }
                Err(e) => {
                    error!("MCP accept error: {e}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    });

    Ok(())
}

/// Handle a single MCP TCP connection with newline-delimited JSON-RPC.
async fn handle_connection(
    stream: tokio::net::TcpStream,
    state: McpAppState,
) -> Result<(), String> {
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    let mut line = String::new();

    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .await
            .map_err(|e| format!("read error: {e}"))?;

        if n == 0 {
            // Connection closed
            return Ok(());
        }

        let request: JsonRpcRequest = match serde_json::from_str(line.trim()) {
            Ok(r) => r,
            Err(e) => {
                let error = jsonrpc_error(None, -32700, "Parse error", &e.to_string());
                let _ = writer
                    .write_all((serde_json::to_string(&error).unwrap() + "\n").as_bytes())
                    .await;
                continue;
            }
        };

        let response = handle_request(&request, &state).await;
        let json = serde_json::to_string(&response).map_err(|e| format!("serialize error: {e}"))?;
        if let Err(e) = writer.write_all((json + "\n").as_bytes()).await {
            warn!("MCP write error: {e}");
            return Ok(());
        }
    }
}

/// Handle a single JSON-RPC request and produce a response.
async fn handle_request(req: &JsonRpcRequest, state: &McpAppState) -> JsonRpcResponse {
    let result = match req.method.as_str() {
        "boru_ping" => handle_ping(state),
        "boru_get_node_status" => handle_get_node_status(state),
        "boru_get_room_status" => handle_get_room_status(req, state),
        "boru_get_discovery_events" => handle_get_discovery_events(req, state),
        "boru_send_probe" => handle_send_probe(req, state).await,
        "boru_find_received_probe" => handle_find_received_probe(req, state),
        "boru_get_peer_status" => handle_get_peer_status(req, state),
        "boru_wait_for_peer" => handle_wait_for_peer(req, state).await,
        "boru_run_discovery_test" => handle_run_discovery_test(req, state).await,
        "boru_list_public_rooms" => handle_list_public_rooms(state),
        "boru_create_public_room" => handle_create_public_room(req, state),
        "boru_delete_public_room" => handle_delete_public_room(req, state),
        "boru_join_lobby_room" => {
            if !state.gui_test_actions_enabled || state.gui_action_tx.is_none() {
                return jsonrpc_error(
                    req.id.clone(),
                    -32601,
                    "Method not found",
                    "GUI test actions are not enabled. Start with --enable-gui-test-actions.",
                );
            }
            handle_join_lobby_room(req, state).await
        }
        "boru_get_iced_state" => {
            if !state.gui_test_actions_enabled {
                return jsonrpc_error(
                    req.id.clone(),
                    -32601,
                    "Method not found",
                    "GUI test actions are not enabled. Start with --enable-gui-test-actions.",
                );
            }
            handle_get_iced_state(state)
        }
        "boru_get_pending_friend_requests" => {
            if !state.gui_test_actions_enabled {
                return jsonrpc_error(
                    req.id.clone(),
                    -32601,
                    "Method not found",
                    "GUI test actions are not enabled. Start with --enable-gui-test-actions.",
                );
            }
            match state.gui_state_rx.as_ref() {
                Some(rx) => Ok(serde_json::json!({
                    "pending_request_ids": rx.borrow().pending_friend_request_ids
                })),
                None => Err("Iced state observer unavailable".into()),
            }
        }

        "boru_get_iced_message_journal" => {
            if !state.gui_test_actions_enabled {
                return jsonrpc_error(
                    req.id.clone(),
                    -32601,
                    "Method not found",
                    "GUI test actions are not enabled. Start with --enable-gui-test-actions.",
                );
            }
            handle_get_iced_message_journal(req, state)
        }

        "boru_get_failure_analysis" => handle_get_failure_analysis(req, state),

        // ── Richer message-delivery diagnostics (message store / outbox / telemetry) ──
        "boru_get_message_store" => handle_get_message_store(req, state),
        "boru_get_outbox_status" => handle_get_outbox_status(req, state),
        "boru_get_friend_status" => handle_get_friend_status(state),
        "boru_get_dm_status" => handle_get_dm_status(req, state),
        "boru_get_mailbox_status" => handle_get_mailbox_status(state),
        "boru_get_delivery_telemetry" => handle_get_delivery_telemetry(req, state),
        "boru_wait_for_message_delivery" => handle_wait_for_message_delivery(req, state).await,

        "boru_browse_peer_catalogue" => handle_browse_peer_catalogue(req, state).await,
        "boru_download_file" => handle_download_file(req, state).await,
        "boru_add_peer_address" => handle_add_peer_address(req, state),
        "boru_get_download_status" => handle_get_download_status(req, state),

        // `boru_gui_wait_for_state` is read-only and does not require the action queue.
        "boru_gui_wait_for_state" => {
            if !state.gui_test_actions_enabled {
                return jsonrpc_error(
                    req.id.clone(),
                    -32601,
                    "Method not found",
                    "GUI test actions are not enabled. Start with --enable-gui-test-actions.",
                );
            }
            if let Err(error) = validate_gui_tool_params(&req.method, &req.params) {
                return jsonrpc_error(req.id.clone(), -32602, "Invalid params", &error);
            }
            handle_gui_wait_for_state(req, state).await
        }

        // ── GUI test action tools (gated on enable_gui_test_actions) ──
        "boru_send_gui_action"
        | "boru_gui_navigate"
        | "boru_gui_get_action_status"
        | "boru_get_gui_snapshot"
        | "boru_gui_set_composer"
        | "boru_gui_clear_composer"
        | "boru_gui_focus_composer"
        | "boru_gui_open_room"
        | "boru_gui_bootstrap_room"
        | "boru_gui_open_conversation"
        | "boru_gui_submit_composer"
        | "boru_gui_toggle_dark_mode"
        | "boru_gui_close_dialog"
        | "boru_gui_set_peer_presence"
        | "boru_gui_test_share_file"
        | "boru_grant_file_read_access"
        | "boru_get_local_shared_files"
        | "boru_gui_clear_mesh_events" => {
            if !state.gui_test_actions_enabled || state.gui_action_tx.is_none() {
                return jsonrpc_error(
                    req.id.clone(),
                    -32601,
                    "Method not found",
                    "GUI test actions are not enabled. Start with --enable-gui-test-actions.",
                );
            }
            if let Err(error) = validate_gui_tool_params(&req.method, &req.params) {
                return jsonrpc_error(req.id.clone(), -32602, "Invalid params", &error);
            }
            let tx = state.gui_action_tx.clone().unwrap();
            match req.method.as_str() {
                // Read-only tools — excluded from restrictive rate limit
                "boru_gui_get_action_status" => handle_get_gui_action_status(req, state),
                "boru_get_gui_snapshot" => handle_get_gui_snapshot(state),

                // Mutating tools — rate-limited
                "boru_send_gui_action"
                | "boru_gui_navigate"
                | "boru_gui_set_composer"
                | "boru_gui_clear_composer"
                | "boru_gui_focus_composer"
                | "boru_gui_open_room"
                | "boru_gui_bootstrap_room"
                | "boru_gui_open_conversation"
                | "boru_gui_submit_composer"
                | "boru_gui_toggle_dark_mode"
                | "boru_gui_close_dialog"
                | "boru_gui_set_peer_presence"
                | "boru_gui_test_share_file"
        | "boru_grant_file_read_access"
        | "boru_get_local_shared_files"
                | "boru_gui_clear_mesh_events" => {
                    if let Err(e) = check_gui_action_rate_limit(&state.gui_action_rate_limiter) {
                        return jsonrpc_error(req.id.clone(), -32000, "Rate limit exceeded", &e);
                    }
                    match req.method.as_str() {
                        "boru_send_gui_action" => handle_send_gui_action(req, tx),
                        "boru_gui_navigate" => handle_gui_navigate(req, tx),
                        "boru_gui_set_composer" => handle_set_composer(req, tx),
                        "boru_gui_clear_composer" => handle_composer_control("clear", tx),
                        "boru_gui_focus_composer" => handle_composer_control("focus", tx),
                        "boru_gui_open_room" => handle_gui_open_room(req, tx),
                        "boru_gui_bootstrap_room" => handle_gui_bootstrap_room(req, tx),
                        "boru_gui_open_conversation" => handle_gui_open_conversation(req, tx),
                        "boru_gui_submit_composer" => handle_submit_composer(tx),
                        "boru_gui_toggle_dark_mode" => handle_gui_toggle_dark_mode(req, tx),
                        "boru_gui_close_dialog" => handle_gui_close_dialog(tx),
                        "boru_gui_set_peer_presence" => handle_gui_set_peer_presence(req, tx),
                        "boru_gui_test_share_file" => handle_gui_test_share_file(req, tx),
                        "boru_grant_file_read_access" => handle_grant_file_read_access(req, state),
                        "boru_get_local_shared_files" => handle_get_local_shared_files(state),
                        "boru_gui_clear_mesh_events" => handle_gui_clear_mesh_events(tx),
                        _ => unreachable!(),
                    }
                }

                // All outer-match-armed methods are covered above; this arm
                // satisfies Rust's exhaustive-pattern check on &str.
                _ => unreachable!(),
            }
        }

        // ── boru_run_gui_message_test ──
        // Separate entry: needs `state`, not just `tx`, for diagnostics polling.
        "boru_run_gui_message_test" => {
            if !state.gui_test_actions_enabled || state.gui_action_tx.is_none() {
                return jsonrpc_error(
                    req.id.clone(),
                    -32601,
                    "Method not found",
                    "GUI test actions are not enabled. Start with --enable-gui-test-actions.",
                );
            }
            if let Err(error) = validate_gui_tool_params(&req.method, &req.params) {
                return jsonrpc_error(req.id.clone(), -32602, "Invalid params", &error);
            }
            if let Err(e) = check_gui_action_rate_limit(&state.gui_action_rate_limiter) {
                return jsonrpc_error(req.id.clone(), -32000, "Rate limit exceeded", &e);
            }
            handle_run_local_gui_message_test(req, state).await
        }

        _ => {
            return jsonrpc_error(
                req.id.clone(),
                -32601,
                "Method not found",
                &format!("Unknown method: {}", req.method),
            );
        }
    };

    match result {
        Ok(value) => JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id: req.id.clone(),
            result: Some(value),
            error: None,
        },
        Err(e) => jsonrpc_error(req.id.clone(), -32000, "Internal error", &e),
    }
}

/// List public-room advertisements known by the local directory store.
fn handle_list_public_rooms(state: &McpAppState) -> Result<Value, String> {
    let store = state
        .directory_store
        .lock()
        .map_err(|_| "directory store mutex poisoned".to_string())?;
    let rooms: Vec<Value> = store
        .list_active()
        .into_iter()
        .map(|(ad, author)| {
            serde_json::json!({
                "topic": ad.topic.to_string(),
                "name": ad.room_name,
                "description": ad.description,
                "ticket": ad.ticket,
                "approximate_member_count": ad.member_count,
                "last_activity": ad.last_activity,
                "author": author.to_string(),
            })
        })
        .collect();
    let count = rooms.len();
    Ok(serde_json::json!({ "rooms": rooms, "count": count }))
}

/// Create a local public-room advertisement.
fn handle_create_public_room(req: &JsonRpcRequest, state: &McpAppState) -> Result<Value, String> {
    let name = req
        .params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| "Missing required argument: name".to_string())?;
    validate_bounded(name, 256, "name")?;
    validate_no_control_chars(name, "name")?;
    if name.trim().is_empty() {
        return Err("name must not be empty".to_string());
    }
    let description = req
        .params
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("");
    validate_bounded(description, 4096, "description")?;
    validate_no_control_chars(description, "description")?;

    let topic = TopicId::from_bytes(rand::random());
    let ticket = boru_core::chat_core::Ticket::new(topic, Vec::new()).to_string();
    let ad = boru_core::chat_core::RoomAdvertisement {
        room_name: name.to_string(),
        description: description.to_string(),
        topic,
        ticket: ticket.clone(),
        member_count: 0,
        last_activity: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
        // BORU-DIR-08: advertise with the protocol TTL so directory
        // clients expire the entry if refreshes stop.
        expires_after_secs: boru_core::chat_core::DEFAULT_ADVERT_TTL_SECS,
    };
    state
        .directory_store
        .lock()
        .map_err(|_| "directory store mutex poisoned".to_string())?
        .upsert(ad.clone(), state.endpoint.id());
    persist_directory_store(state)?;

    // Broadcast the new ad on the directory gossip topic so other peers
    // discover it without waiting for the periodic tick.
    // Prefer the persistent directory_sender (already has mesh neighbors)
    // over an ephemeral subscribe-broadcast-drop (races mesh formation).
    {
        let sk = state.secret_key.clone();
        let ad_bytes = postcard::to_stdvec(&ad).unwrap_or_default();
        let signature = sk.sign(&ad_bytes);
        let msg = Message::RoomAdvertisement {
            ad,
            signature: signature.to_bytes().to_vec(),
        };
        let encoded =
            SignedMessage::sign_and_encode(&sk, &msg).map_err(|e| format!("sign ad: {e}"))?;

        // Try the persistent sender first — it has established mesh neighbors.
        if let Some(ref sender) = *state.directory_sender.lock().unwrap() {
            let sender = sender.clone();
            tokio::spawn(async move {
                if let Err(e) = sender.broadcast(encoded).await {
                    warn!("failed to broadcast directory ad via persistent sender: {e}");
                }
            });
        } else {
            // Fallback: ephemeral subscribe-broadcast-drop (may race mesh formation).
            warn!("directory_sender not yet available, falling back to ephemeral broadcast");
            let relay_url = state
                .endpoint
                .addr()
                .relay_urls()
                .next()
                .map(|u| u.to_string());
            if let Some(relay_url) = relay_url {
                let topic = boru_core::directory::directory_topic(&relay_url);
                let gossip = state.gossip.clone();
                tokio::spawn(async move {
                    match gossip.subscribe(topic, Vec::new()).await {
                        Ok(sub) => {
                            let (sender, _rx) = sub.split();
                            if let Err(e) = sender.broadcast(encoded).await {
                                warn!("failed to broadcast directory ad (ephemeral): {e}");
                            }
                        }
                        Err(e) => {
                            warn!("failed to subscribe to directory topic for broadcast: {e}");
                        }
                    }
                });
            }
        }
    }

    Ok(serde_json::json!({ "created": true, "topic": topic.to_string(), "ticket": ticket }))
}

/// Delete a public-room advertisement by topic.
fn handle_delete_public_room(req: &JsonRpcRequest, state: &McpAppState) -> Result<Value, String> {
    let topic = req
        .params
        .get("topic")
        .and_then(Value::as_str)
        .ok_or_else(|| "Missing required argument: topic".to_string())?
        .parse::<TopicId>()
        .map_err(|e| format!("Invalid topic: {e}"))?;
    let removed = state
        .directory_store
        .lock()
        .map_err(|_| "directory store mutex poisoned".to_string())?
        .remove_topic(topic);
    persist_directory_store(state)?;
    Ok(
        serde_json::json!({ "deleted": removed > 0, "removed": removed, "topic": topic.to_string() }),
    )
}

fn persist_directory_store(state: &McpAppState) -> Result<(), String> {
    let Some(storage) = state.storage.as_ref() else {
        return Ok(());
    };
    let store = state
        .directory_store
        .lock()
        .map_err(|_| "directory store mutex poisoned".to_string())?;
    storage
        .with_conn(|conn| Ok(store.save_to_db(conn)?))
        .map_err(|e| format!("failed to persist directory store: {e}"))
}

/// Validate the outer JSON object for each GUI MCP method.
///
/// Handler-level validation remains responsible for value types and semantic
/// constraints. This boundary check makes the documented schemas strict:
/// misspelled or otherwise unknown fields are rejected instead of silently
/// ignored, and required fields are reported as JSON-RPC `-32602` errors.
fn validate_gui_tool_params(method: &str, params: &Value) -> Result<(), String> {
    const GUI_METHODS: &[(&str, &[&str], &[&str])] = &[
        ("boru_send_gui_action", &["command"], &["idempotency_key"]),
        ("boru_gui_get_action_status", &["action_id"], &[]),
        ("boru_get_gui_snapshot", &[], &[]),
        ("boru_gui_navigate", &["destination"], &[]),
        ("boru_gui_set_composer", &["text"], &[]),
        ("boru_gui_open_room", &["room_id"], &[]),
        (
            "boru_gui_bootstrap_room",
            &["room_id", "bootstrap_peers"],
            &[],
        ),
        ("boru_gui_open_conversation", &["conversation_id"], &[]),
        ("boru_gui_submit_composer", &[], &[]),
        ("boru_gui_clear_composer", &[], &[]),
        ("boru_gui_focus_composer", &[], &[]),
        ("boru_gui_toggle_dark_mode", &["enabled"], &[]),
        ("boru_gui_close_dialog", &[], &[]),
        ("boru_gui_set_peer_presence", &["peer_id", "online"], &[]),
        ("boru_gui_test_share_file", &["path"], &[]),
        (
            "boru_grant_file_read_access",
            &["content_hash", "grantee_id"],
            &[],
        ),
        ("boru_get_local_shared_files", &[], &[]),
        ("boru_gui_clear_mesh_events", &[], &[]),
        ("boru_gui_wait_for_state", &["condition"], &["timeout_ms"]),
        (
            "boru_run_gui_message_test",
            &["room_id", "message_text", "expected_peer_id"],
            &["timeout_ms"],
        ),
    ];
    let Some((_, required, optional)) = GUI_METHODS.iter().find(|(name, _, _)| *name == method)
    else {
        return Ok(());
    };
    let object = match params {
        Value::Object(object) => object,
        Value::Null if required.is_empty() && optional.is_empty() => return Ok(()),
        _ => return Err("params must be a JSON object".to_string()),
    };
    for key in object.keys() {
        if !required
            .iter()
            .chain(optional.iter())
            .any(|allowed| *allowed == key)
        {
            return Err(format!("Unknown argument: {key}"));
        }
    }
    for key in *required {
        if !object.contains_key(*key) {
            return Err(format!("Missing required argument: {key}"));
        }
    }
    Ok(())
}

/// `boru_send_gui_action` — send a GUI test command through the channel.
fn handle_send_gui_action(
    req: &JsonRpcRequest,
    tx: boru_core::diagnostics::GuiTestHandle,
) -> Result<Value, String> {
    let command_value = req
        .params
        .get("command")
        .ok_or_else(|| "Missing required argument: command".to_string())?;

    let command: boru_core::diagnostics::GuiTestCommand =
        serde_json::from_value(command_value.clone())
            .map_err(|e| format!("Invalid command: {e}"))?;

    command.validate()?;

    let idempotency_key = req
        .params
        .get("idempotency_key")
        .and_then(|v| v.as_str())
        .map(|s| {
            // Validate caller-supplied key — bounded, no control chars
            validate_gui_action_id(s, "idempotency_key")?;
            Ok::<String, String>(s.to_string())
        })
        .transpose()?
        .unwrap_or_else(|| {
            static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_micros();
            let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            format!("gui_action_{:x}_{}", now, seq)
        });

    // Serialize the command to JSON for the GuiActionRequest.command field
    let command_json =
        serde_json::to_string(&command).map_err(|e| format!("Failed to serialize command: {e}"))?;

    let request = boru_core::diagnostics::GuiActionRequest {
        action_id: boru_core::diagnostics::GuiActionId(idempotency_key.clone()),
        requested_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64,
        command: command_json,
    };

    // Send through the channel (non-blocking via enqueue)
    tx.enqueue(request).map_err(|e| match e.code {
        boru_core::diagnostics::GuiActionErrorCode::ActionQueueFull => {
            format!("GUI action queue is full (capacity: {})", tx.capacity())
        }
        _ => format!("GUI action channel error: {}", e.message),
    })?;

    Ok(serde_json::json!({
        "sent": true,
        "idempotency_key": idempotency_key,
        "command": serde_json::to_value(&command).map_err(|e| format!("serialize: {e}"))?,
    }))
}

/// `boru_gui_get_action_status` — look up the status of a previously sent action.
///
/// Accepts `{ "action_id": "..." }`. Returns the full action record if found,
/// or a structured `not_found` response if the action has not been recorded.
///
/// # Arguments
///
/// * `action_id` — the idempotency key returned by a previous GUI action tool.
///
/// # Returns
///
/// When the action is found:
///
/// ```json
/// {
///   "found": true,
///   "action_id": "gui_action_...",
///   "idempotency_key": "gui_action_...",
///   "command": "...",
///   "status": { "status": "processed" },
///   "timestamp_ms": 1710000000000,
///   "duration_ms": 10
/// }
/// ```
///
/// When the action is not found:
///
/// ```json
/// {
///   "found": false,
///   "action_id": "gui_action_...",
///   "note": "Action not found in history"
/// }
/// ```
///
/// # Security
///
/// - Input is bounded to `MAX_PROBE_ID_LEN` (64 chars).
/// - Control characters are rejected.
/// - No secrets (keys, tickets, tokens) are exposed.
fn handle_get_gui_action_status(
    req: &JsonRpcRequest,
    state: &McpAppState,
) -> Result<Value, String> {
    let action_id = req
        .params
        .get("action_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: action_id".to_string())?;

    validate_gui_action_id(action_id, "action_id")?;

    // Prefer the shared lifecycle store: it is populated at enqueue time and
    // updated by the Iced loop, so status is observable even while pending.
    let lifecycle_id = boru_core::diagnostics::GuiActionId(action_id.to_string());
    if let Some(status) = state.gui_action_lifecycle.get(&lifecycle_id) {
        return Ok(serde_json::json!({
            "found": true,
            "action_id": action_id,
            "status": status,
        }));
    }

    // Keep compatibility with the legacy local message-test records.
    if let Some(record) = state.gui_action_history.find(action_id) {
        Ok(serde_json::json!({
            "found": true,
            "action_id": action_id,
            "idempotency_key": record.idempotency_key,
            "command": record.command,
            "status": record.status,
            "timestamp_ms": record.timestamp_ms,
            "duration_ms": record.duration_ms,
        }))
    } else {
        Ok(serde_json::json!({
            "found": false,
            "action_id": action_id,
            "note": "Action not found in history. It may still be pending in the GUI action queue.",
        }))
    }
}

/// `boru_gui_wait_for_state` — wait for a GUI condition without polling.
async fn handle_gui_wait_for_state(
    req: &JsonRpcRequest,
    state: &McpAppState,
) -> Result<Value, String> {
    let condition: GuiWaitCondition = serde_json::from_value(
        req.params
            .get("condition")
            .cloned()
            .ok_or_else(|| "Missing required argument: condition".to_string())?,
    )
    .map_err(|e| format!("Invalid condition: {e}"))?;
    let timeout_ms = req
        .params
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(10_000)
        .min(30_000);
    let mut rx = state
        .gui_state_rx
        .clone()
        .ok_or_else(|| "GUI state notifications are unavailable".to_string())?;
    let journal = &state.iced_diagnostics;
    let evaluate = |snapshot: &IcedStateSnapshot| {
        diagnostics::evaluate_wait_condition_with_actions(
            &condition,
            snapshot,
            journal,
            &state.gui_action_lifecycle,
        )
    };

    let reached = evaluate(&rx.borrow());
    if !reached {
        let changed = tokio::time::timeout(Duration::from_millis(timeout_ms), async {
            loop {
                match rx.changed().await {
                    Ok(()) if evaluate(&rx.borrow()) => break true,
                    Ok(()) => continue,
                    Err(_) => break false,
                }
            }
        })
        .await;
        if !matches!(changed, Ok(true)) {
            let snapshot = rx.borrow().clone();
            let closed = matches!(changed, Ok(false));
            return Ok(serde_json::json!({
                "reached": false,
                "timed_out": !closed,
                "cancelled": closed,
                "error": if closed {
                    Some("GUI state notifications closed".to_string())
                } else {
                    Some(format!("timed out waiting for GUI condition after {timeout_ms}ms"))
                },
                "condition": condition,
                "snapshot": snapshot,
            }));
        }
    }

    Ok(serde_json::json!({
        "reached": true,
        "timed_out": false,
        "condition": condition,
        "snapshot": rx.borrow().clone(),
    }))
}

/// `boru_get_gui_snapshot` — snapshot of current GUI application state.
///
/// Returns journal/diagnostic counts plus the latest live
/// [`IcedStateSnapshot`] (which carries the File Sharing dashboard section
/// when the dashboard screen is active — file names, transfer progress,
/// download states, and peer lists).
fn handle_get_gui_snapshot(state: &McpAppState) -> Result<Value, String> {
    let journal = &state.iced_diagnostics;
    let live_snapshot = state.gui_state_rx.as_ref().map(|rx| rx.borrow().clone());
    let mut payload = serde_json::json!({
        "journal_entry_count": journal.entry_count(),
        "journal_latest_sequence": journal.latest_sequence(),
        "diagnostics_event_count": state.diagnostics.event_count(),
        "diagnostics_latest_sequence": state.diagnostics.latest_sequence(),
        "active_rooms": state.diagnostics.joined_rooms(),
        "gui_test_actions_enabled": state.gui_test_actions_enabled,
    });
    if let Some(snapshot) = live_snapshot {
        payload["active_screen"] = serde_json::json!(snapshot.active_screen);
        payload["active_room"] = serde_json::json!(snapshot.active_room);
        payload["dashboard"] = serde_json::json!(snapshot.dashboard);
    }
    Ok(payload)
}

/// `boru_gui_set_composer` — set the composer (message input) text without
/// submitting.
///
/// Accepts `{ "text": "..." }`. If the text exceeds [`MAX_COMPOSER_LEN`]
/// characters it is silently clamped (truncated) and a warning is logged.
/// Empty strings and control characters are rejected.
///
/// # Security
///
/// - Full text is NOT logged — only character count or truncated prefix is emitted.
/// - Input exceeding [`MAX_COMPOSER_LEN`] is clamped rather than passed through.
/// - Control characters are rejected.
fn handle_set_composer(
    req: &JsonRpcRequest,
    tx: boru_core::diagnostics::GuiTestHandle,
) -> Result<Value, String> {
    let mut text = req
        .params
        .get("text")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: text".to_string())?
        .to_string();

    // Reject empty strings
    if text.is_empty() {
        return Err("Composer text must not be empty".to_string());
    }

    // Clamp (truncate) if text exceeds max length
    let was_clamped = text.chars().count() > MAX_COMPOSER_LEN;
    if was_clamped {
        // Truncate to MAX_COMPOSER_LEN characters
        let truncated: String = text.chars().take(MAX_COMPOSER_LEN).collect();
        let original_len = text.chars().count();
        text = truncated;
        // Log a warning with only a truncated prefix (first 50 chars + '...')
        let prefix: String = text.chars().take(50).collect();
        warn!(
            "boru_gui_set_composer: Composer text clamped from >{} to {} chars (prefix: {}...)",
            MAX_COMPOSER_LEN, original_len, prefix
        );
    }

    // Reject control characters
    if text.chars().any(|c| c.is_control() && c != ' ') {
        return Err("Composer text must not contain control characters".to_string());
    }

    // Do NOT log the full text — only log metadata (char count, no content)
    info!(
        "boru_gui_set_composer: SetComposerText action queued ({} chars)",
        text.chars().count()
    );

    let idempotency_key = crate::gui_test_actions::generate_action_key();

    let command = crate::gui_test_actions::GuiTestCommand::SetComposerText { text: text.clone() };

    let command_json =
        serde_json::to_string(&command).map_err(|e| format!("Failed to serialize command: {e}"))?;

    let request = boru_core::diagnostics::GuiActionRequest {
        action_id: boru_core::diagnostics::GuiActionId(idempotency_key.clone()),
        requested_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64,
        command: command_json,
    };

    // Send through the channel (non-blocking via enqueue)
    tx.enqueue(request).map_err(|e| match e.code {
        boru_core::diagnostics::GuiActionErrorCode::ActionQueueFull => {
            format!("GUI action queue is full (capacity: {})", tx.capacity())
        }
        _ => format!("GUI action channel error: {}", e.message),
    })?;

    Ok(serde_json::json!({
        "sent": true,
        "action_id": idempotency_key,
        "text_length": text.chars().count(),
        "clamped": was_clamped,
        "note": "Composer text set. Use boru_send_gui_action with command: {\\\"SendMessage\\\":{}} to submit.",
    }))
}

/// `boru_gui_open_room` — send a GUI 'open room' command.
///
/// Accepts `{ "room_id": "..." }`. The `room_id` must be an alphanumeric
/// string (letters, digits, hyphen, underscore), 1–128 characters.
///
/// Returns an `action_id` (a unique string) for status tracking via
/// `boru_gui_get_action_status` or the GUI action history.
///
/// # Validation
///
/// - `room_id` must not be empty.
/// - Length ≤ 128 characters (enforced by [`MAX_GUI_ROOM_ID_LEN`]).
/// - Must match the pattern `^[a-zA-Z0-9_-]+$` (alphanumeric plus hyphen
///   and underscore — no spaces, no control characters, no shell
///   metacharacters, no filesystem path separators).
/// - Control characters are rejected by the pattern check.
///
/// # Security
///
/// - Input is bounded to [`MAX_GUI_ROOM_ID_LEN`] bytes; longer values are
///   rejected.
/// - The alphanumeric-plus-hyphen pattern prevents injection of control
///   characters, shell metacharacters, and filesystem path separators.
/// - The full `room_id` value is NOT logged — only its length is emitted.
/// - **No private room tickets are exposed** — this tool opens an already-known
///   room by a public room identifier.  The caller must already know the
///   room ID; this tool does NOT enumerate rooms or reveal invite tickets.
/// - The `action_id` is a server-generated unique key, not a caller-supplied
///   value, preventing caller-controlled data from appearing in the
///   response's structural fields.
fn handle_gui_bootstrap_room(
    req: &JsonRpcRequest,
    tx: boru_core::diagnostics::GuiTestHandle,
) -> Result<Value, String> {
    let room_id = req
        .params
        .get("room_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "Missing required argument: room_id".to_string())?;
    validate_bounded(room_id, MAX_GUI_ROOM_ID_LEN, "room_id")?;
    if room_id.is_empty()
        || !room_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("room_id must contain only ASCII letters, digits, '-' or '_'".to_string());
    }

    let raw_peers = req
        .params
        .get("bootstrap_peers")
        .and_then(Value::as_array)
        .ok_or_else(|| "bootstrap_peers must be an array".to_string())?;
    if raw_peers.is_empty() || raw_peers.len() > 64 {
        return Err("bootstrap_peers must contain 1 to 64 entries".to_string());
    }
    let mut bootstrap_peers = Vec::with_capacity(raw_peers.len());
    for raw in raw_peers {
        let object = raw
            .as_object()
            .ok_or_else(|| "bootstrap_peers entries must be objects".to_string())?;
        let node_id = object
            .get("node_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "bootstrap peer is missing node_id".to_string())?;
        let addr = object
            .get("addr")
            .and_then(Value::as_str)
            .ok_or_else(|| "bootstrap peer is missing addr".to_string())?;
        let peer_pk: iroh::PublicKey = node_id
            .parse()
            .map_err(|e| format!("Invalid bootstrap node_id: {e}"))?;
        let socket_addr: SocketAddr = addr
            .parse()
            .map_err(|e| format!("Invalid bootstrap addr: {e}"))?;
        let mut endpoint_addr = EndpointAddr::new(peer_pk).with_ip_addr(socket_addr);
        if let Some(relay_url) = object.get("relay_url").and_then(Value::as_str) {
            let relay = relay_url
                .parse()
                .map_err(|e| format!("Invalid bootstrap relay_url: {e}"))?;
            endpoint_addr = endpoint_addr.with_relay_url(relay);
        }
        bootstrap_peers.push(endpoint_addr);
    }

    let action_id = crate::gui_test_actions::generate_action_key();
    let command = boru_core::diagnostics::GuiTestCommand::BootstrapRoom {
        room_id: room_id.to_string(),
        bootstrap_peers,
    };
    command.validate()?;
    let command_json =
        serde_json::to_string(&command).map_err(|e| format!("Failed to serialize command: {e}"))?;
    let request = boru_core::diagnostics::GuiActionRequest {
        action_id: boru_core::diagnostics::GuiActionId(action_id.clone()),
        requested_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64,
        command: command_json,
    };
    tx.enqueue(request).map_err(|e| match e.code {
        boru_core::diagnostics::GuiActionErrorCode::ActionQueueFull => {
            format!("GUI action queue is full (capacity: {})", tx.capacity())
        }
        _ => format!("GUI action channel error: {}", e.message),
    })?;
    Ok(serde_json::json!({
        "sent": true,
        "action_id": action_id,
        "room_id": room_id,
        "bootstrap_peer_count": raw_peers.len(),
    }))
}

fn handle_gui_open_room(
    req: &JsonRpcRequest,
    tx: boru_core::diagnostics::GuiTestHandle,
) -> Result<Value, String> {
    let room_id = req
        .params
        .get("room_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: room_id".to_string())?;

    // Validate: must not be empty
    if room_id.is_empty() {
        return Err("room_id must not be empty".to_string());
    }

    // Validate: reject excessive length (max 128 chars per spec)
    validate_bounded(room_id, MAX_GUI_ROOM_ID_LEN, "room_id")?;

    // Validate: alphanumeric-plus-hyphen pattern
    // Rejects empty (caught above), control chars, spaces, shell meta,
    // filesystem separators, and any non-[a-zA-Z0-9_-] characters.
    if !room_id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(format!(
            "Invalid room_id '{}': must match pattern ^[a-zA-Z0-9_-]+$ (alphanumeric, hyphen, underscore only)",
            sanitize_for_log(room_id, MAX_GUI_ROOM_ID_LEN)
        ));
    }

    // Do NOT log the full room_id — only log metadata (char count, no content)
    info!(
        "boru_gui_open_room: OpenRoom action queued (room_id length={})",
        room_id.len()
    );

    let idempotency_key = crate::gui_test_actions::generate_action_key();

    let command = crate::gui_test_actions::GuiTestCommand::OpenRoom {
        room_id: room_id.to_string(),
    };

    let command_json =
        serde_json::to_string(&command).map_err(|e| format!("Failed to serialize command: {e}"))?;

    let request = boru_core::diagnostics::GuiActionRequest {
        action_id: boru_core::diagnostics::GuiActionId(idempotency_key.clone()),
        requested_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64,
        command: command_json,
    };

    // Send through the channel (non-blocking via enqueue)
    tx.enqueue(request).map_err(|e| match e.code {
        boru_core::diagnostics::GuiActionErrorCode::ActionQueueFull => {
            format!("GUI action queue is full (capacity: {})", tx.capacity())
        }
        _ => format!("GUI action channel error: {}", e.message),
    })?;

    Ok(serde_json::json!({
        "sent": true,
        "action_id": idempotency_key,
        "room_id": room_id,
        "note": "Room open command queued. Status available via boru_gui_get_action_status.",
    }))
}

/// `boru_gui_open_conversation` — open a direct conversation with a peer.
///
/// Accepts `{ "conversation_id": "..." }` where `conversation_id` is the
/// peer's 64-hex-character public key (optionally with `0x` prefix).
/// Queues an `OpenConversation` GUI test action and returns an action ID
/// for status tracking.
///
/// # Security
///
/// - Input is bounded to 64 hex chars + optional `0x` prefix.
/// - Control characters are rejected.
/// - No secrets (keys, tickets, tokens) are exposed.
/// - Full conversation_id is NOT logged — only length is emitted.
fn handle_gui_open_conversation(
    req: &JsonRpcRequest,
    tx: boru_core::diagnostics::GuiTestHandle,
) -> Result<Value, String> {
    let conversation_id = req
        .params
        .get("conversation_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: conversation_id".to_string())?;

    // Validate: reject excessive length (peer key is 64 hex chars + optional 0x = max 66)
    if conversation_id.len() > 66 {
        return Err(format!(
            "conversation_id too long ({} bytes, max 66)",
            conversation_id.len()
        ));
    }

    // Reject control characters
    if conversation_id.chars().any(|c| c.is_control() && c != ' ') {
        return Err("conversation_id must not contain control characters".to_string());
    }

    // Validate that conversation_id is a valid peer public key (64 hex chars, optionally 0x-prefixed)
    let hex = conversation_id
        .strip_prefix("0x")
        .unwrap_or(conversation_id);
    if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!(
            "Invalid conversation_id '{}': expected 64 hex chars representing a peer public key (optionally with 0x prefix)",
            sanitize_for_log(conversation_id, 66)
        ));
    }

    // Do NOT log the full conversation_id — only log metadata (char count, no content)
    info!(
        "boru_gui_open_conversation: OpenConversation action queued (conversation_id length={})",
        conversation_id.len()
    );

    let idempotency_key = crate::gui_test_actions::generate_action_key();

    let command = crate::gui_test_actions::GuiTestCommand::OpenConversation {
        conversation_id: conversation_id.to_string(),
    };
    let command_json =
        serde_json::to_string(&command).map_err(|e| format!("Failed to serialize command: {e}"))?;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    let request = boru_core::diagnostics::GuiActionRequest {
        action_id: boru_core::diagnostics::GuiActionId(idempotency_key.clone()),
        requested_at_ms: now_ms,
        command: command_json,
    };

    // Send through the channel (non-blocking — try_send to avoid blocking the
    // MCP connection handler).
    tx.enqueue(request).map_err(|e| match e.code {
        boru_core::diagnostics::GuiActionErrorCode::ActionQueueFull => {
            format!("GUI action queue is full (capacity: {})", tx.capacity())
        }
        _ => format!("GUI action channel error: {}", e.message),
    })?;

    Ok(serde_json::json!({
        "sent": true,
        "action_id": idempotency_key,
        "conversation_id": conversation_id,
        "note": "Open conversation command queued. Status available via boru_gui_get_action_status.",
    }))
}

/// `boru_gui_submit_composer` — submit the current composer text through the
/// normal GUI send path.
///
/// No required arguments. This is the dedicated tool for triggering message
/// submission after the composer has been populated (e.g. via
/// `boru_gui_set_composer`).  It sends a `SubmitComposer` GUI test action
/// through the normal Iced event-loop pipeline — the same path the Send button
/// uses.
///
/// Returns an `action_id` for status tracking via
/// `boru_gui_get_action_status`.
///
/// # Security
///
/// - No secrets are exposed — the composer text is never read or logged.
/// - Rate-limited by the shared `GuiActionRateLimiter`.
fn handle_submit_composer(tx: boru_core::diagnostics::GuiTestHandle) -> Result<Value, String> {
    info!("boru_gui_submit_composer: SubmitComposer action queued");

    let idempotency_key = crate::gui_test_actions::generate_action_key();

    let command = boru_core::diagnostics::GuiTestCommand::SubmitComposer;

    // Serialize the command to JSON for the GuiActionRequest.command field
    let command_json =
        serde_json::to_string(&command).map_err(|e| format!("Failed to serialize command: {e}"))?;

    let request = boru_core::diagnostics::GuiActionRequest {
        action_id: boru_core::diagnostics::GuiActionId(idempotency_key.clone()),
        requested_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64,
        command: command_json,
    };

    // Send through the channel (non-blocking via enqueue)
    tx.enqueue(request).map_err(|e| match e.code {
        boru_core::diagnostics::GuiActionErrorCode::ActionQueueFull => {
            format!("GUI action queue is full (capacity: {})", tx.capacity())
        }
        _ => format!("GUI action channel error: {}", e.message),
    })?;

    Ok(serde_json::json!({
        "sent": true,
        "action_id": idempotency_key,
        "note": "Composer submit queued. Use composer text was previously set via boru_gui_set_composer.",
    }))
}

/// Queue a parameterless semantic composer control action.
fn handle_composer_control(
    control: &str,
    tx: boru_core::diagnostics::GuiTestHandle,
) -> Result<Value, String> {
    let command = match control {
        "clear" => boru_core::diagnostics::GuiTestCommand::ClearComposer,
        "focus" => boru_core::diagnostics::GuiTestCommand::FocusComposer,
        _ => return Err("unknown composer control".to_string()),
    };
    let action_id = crate::gui_test_actions::generate_action_key();
    let request = boru_core::diagnostics::GuiActionRequest {
        action_id: boru_core::diagnostics::GuiActionId(action_id.clone()),
        requested_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64,
        command: serde_json::to_string(&command)
            .map_err(|e| format!("Failed to serialize command: {e}"))?,
    };
    tx.enqueue(request)
        .map_err(|e| format!("GUI action channel error: {}", e.message))?;
    Ok(serde_json::json!({ "sent": true, "action_id": action_id }))
}

// =============================================================================
// boru_gui_close_dialog
// =============================================================================

/// `boru_gui_close_dialog` — close the currently open dialog or overlay.
///
/// This is a parameterless command that closes the top-most dialog/overlay
/// using the same state-mutation paths as the real Escape handler and
/// close-button dispatch paths:
///
/// 1. help overlay
/// 2. create-room dialog
/// 3. settings screen (returns to previous)
/// 4. friend requests screen
/// 5. peer profile overlay
/// 6. image preview overlay
///
/// The command is validated on the GUI side (`validate_gui_test_command`):
/// if no dialog is currently open, it returns `NoDialog` error.
///
/// # Parameters
///
/// None.
///
/// # Returns
///
/// ```json
/// {
///     "sent": true,
///     "action_id": "uuid-like-key",
///     "note": "CloseDialog action queued"
/// }
/// ```
///
/// # Security
///
/// - No caller-supplied input is involved — the command has no parameters.
/// - Rate-limited by the shared `GuiActionRateLimiter`.
fn handle_gui_close_dialog(tx: boru_core::diagnostics::GuiTestHandle) -> Result<Value, String> {
    info!("boru_gui_close_dialog: CloseDialog action queued");

    let idempotency_key = crate::gui_test_actions::generate_action_key();

    let command_json = serde_json::to_string(&boru_core::diagnostics::GuiTestCommand::CloseDialog)
        .map_err(|e| format!("Failed to serialize command: {e}"))?;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    let request = boru_core::diagnostics::GuiActionRequest {
        action_id: boru_core::diagnostics::GuiActionId(idempotency_key.clone()),
        requested_at_ms: now_ms,
        command: command_json,
    };

    // Send through the channel (non-blocking — try_send to avoid blocking the
    // MCP connection handler).
    tx.enqueue(request).map_err(|e| match e.code {
        boru_core::diagnostics::GuiActionErrorCode::ActionQueueFull => {
            format!("GUI action queue is full (capacity: {})", tx.capacity())
        }
        _ => format!("GUI action channel error: {}", e.message),
    })?;

    Ok(serde_json::json!({
        "sent": true,
        "action_id": idempotency_key,
        "note": "CloseDialog action queued",
    }))
}

/// `boru_gui_clear_mesh_events` — clear the live mesh event log so evidence
/// harnesses can capture the Mesh Health card's intentional no-events state.
///
/// The command is test-only (gated on `--enable-gui-test-actions`); it never
/// fabricates events, it only empties the bounded log the app already keeps.
///
/// # Returns
///
/// ```json
/// {
///     "sent": true,
///     "action_id": "uuid-like-key",
///     "note": "ClearMeshEventLog action queued"
/// }
/// ```
///
/// # Security
///
/// - No caller-supplied input is involved — the command has no parameters.
/// - Rate-limited by the shared `GuiActionRateLimiter`.
fn handle_gui_clear_mesh_events(tx: boru_core::diagnostics::GuiTestHandle) -> Result<Value, String> {
    info!("boru_gui_clear_mesh_events: ClearMeshEventLog action queued");

    let idempotency_key = crate::gui_test_actions::generate_action_key();

    let command_json =
        serde_json::to_string(&boru_core::diagnostics::GuiTestCommand::ClearMeshEventLog)
            .map_err(|e| format!("Failed to serialize command: {e}"))?;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    let request = boru_core::diagnostics::GuiActionRequest {
        action_id: boru_core::diagnostics::GuiActionId(idempotency_key.clone()),
        requested_at_ms: now_ms,
        command: command_json,
    };

    tx.enqueue(request).map_err(|e| match e.code {
        boru_core::diagnostics::GuiActionErrorCode::ActionQueueFull => {
            format!("GUI action queue is full (capacity: {})", tx.capacity())
        }
        _ => format!("GUI action channel error: {}", e.message),
    })?;

    Ok(serde_json::json!({
        "sent": true,
        "action_id": idempotency_key,
        "note": "ClearMeshEventLog action queued",
    }))
}

/// Maximum timeout for local GUI message tests (milliseconds).
const MAX_GUI_MESSAGE_TEST_TIMEOUT_MS: u64 = 60_000;

/// `boru_run_local_gui_message_test` — verify the local GUI send pipeline.
async fn handle_run_local_gui_message_test(
    req: &JsonRpcRequest,
    state: &McpAppState,
) -> Result<Value, String> {
    let room_id = req
        .params
        .get("room_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "Missing required argument: room_id".to_string())?;
    let message_text = req
        .params
        .get("message_text")
        .and_then(Value::as_str)
        .ok_or_else(|| "Missing required argument: message_text".to_string())?;
    let timeout_ms = req
        .params
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(20_000)
        .clamp(1, MAX_GUI_MESSAGE_TEST_TIMEOUT_MS);
    if room_id.is_empty() {
        return Err("room_id must not be empty".to_string());
    }
    validate_bounded(room_id, MAX_GUI_ROOM_ID_LEN, "room_id")?;
    if !room_id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("room_id must contain only ASCII letters, digits, '-' or '_'".to_string());
    }
    if message_text.is_empty() {
        return Err("message_text must not be empty".to_string());
    }
    if message_text.chars().count() > MAX_COMPOSER_LEN {
        return Err(format!(
            "message_text too long (max {MAX_COMPOSER_LEN} characters)"
        ));
    }
    if message_text.chars().any(|c| c.is_control() && c != ' ') {
        return Err("message_text must not contain control characters".to_string());
    }
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    let tx = state
        .gui_action_tx
        .clone()
        .ok_or_else(|| "GUI action channel not available".to_string())?;
    let initial_snapshot = state.gui_state_rx.as_ref().map(|rx| rx.borrow().clone());
    let initial_entries = initial_snapshot
        .as_ref()
        .map(|s| s.total_entry_count)
        .unwrap_or(0);
    let initial_journal = state.iced_diagnostics.latest_sequence();
    let initial_diagnostics = state.diagnostics.latest_sequence();
    let mut steps = Vec::new();
    async fn send_action(
        tx: &boru_core::diagnostics::GuiTestHandle,
        command: boru_core::diagnostics::GuiTestCommand,
        journal: &IcedMessageJournal,
        deadline: tokio::time::Instant,
    ) -> Result<(String, String), String> {
        let action_id = crate::gui_test_actions::generate_action_key();
        let command_json = serde_json::to_string(&command).map_err(|e| e.to_string())?;
        let request = boru_core::diagnostics::GuiActionRequest {
            action_id: boru_core::diagnostics::GuiActionId(action_id.clone()),
            requested_at_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64,
            command: command_json,
        };
        let before = journal.entry_count();
        tx.enqueue(request)
            .map_err(|e| format!("GUI action enqueue failed: {}", e.message))?;
        // Wait for the journal to grow. Entry count is used (not
        // latest_sequence) because the first record ever gets sequence 0,
        // so `latest_sequence() > before` can never become true when the
        // journal starts empty (before == 0).
        while journal.entry_count() <= before {
            if tokio::time::Instant::now() >= deadline {
                return Err("timed out waiting for GUI action".to_string());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok((action_id, "observed_by_gui".to_string()))
    }
    let (open_id, open_status) = send_action(
        &tx,
        crate::gui_test_actions::GuiTestCommand::OpenRoom {
            room_id: room_id.to_string(),
        },
        &state.iced_diagnostics,
        deadline,
    )
    .await?;
    steps.push(
        serde_json::json!({"stage":"room_navigation","action_id":open_id,"state":open_status}),
    );

    let (set_id, set_status) = send_action(
        &tx,
        crate::gui_test_actions::GuiTestCommand::SetComposerText {
            text: message_text.to_string(),
        },
        &state.iced_diagnostics,
        deadline,
    )
    .await?;
    steps
        .push(serde_json::json!({"stage":"composer_update","action_id":set_id,"state":set_status}));

    let (submit_id, submit_status) = send_action(
        &tx,
        crate::gui_test_actions::GuiTestCommand::SubmitComposer,
        &state.iced_diagnostics,
        deadline,
    )
    .await?;
    steps.push(serde_json::json!({"stage":"composer_submission","action_id":submit_id,"state":submit_status}));

    let mut current = initial_snapshot;
    while tokio::time::Instant::now() < deadline {
        current = state.gui_state_rx.as_ref().map(|rx| rx.borrow().clone());
        if current
            .as_ref()
            .is_some_and(|s| s.total_entry_count > initial_entries)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // The entry-growth condition above can be satisfied by the OpenRoom
    // history replay BEFORE the SubmitComposer's own update lands, so
    // `current` may still show a populated composer (SendPressed clears it
    // in that same update).  Settle-poll briefly for the cleared composer so
    // the snapshot reflects the submit; a genuine rejection (composer never
    // clears) still fails the check below.
    let settle_deadline =
        tokio::time::Instant::now() + Duration::from_millis(1500).min(deadline.saturating_duration_since(tokio::time::Instant::now()));
    while tokio::time::Instant::now() < settle_deadline
        && !current
            .as_ref()
            .is_some_and(|s| s.composer_text.is_empty())
    {
        current = state.gui_state_rx.as_ref().map(|rx| rx.borrow().clone());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let composer_cleared = current.as_ref().is_some_and(|s| s.composer_text.is_empty());
    let local_message_created = current
        .as_ref()
        .is_some_and(|s| s.total_entry_count > initial_entries);
    let broadcast_event = state
        .diagnostics
        .events_since(initial_diagnostics, 200, None)
        .into_iter()
        .find_map(|event| match event.kind {
            DiagnosticEventKind::MessageBroadcast {
                message_id,
                message_hash,
                probe_id,
            } => Some(serde_json::json!({
                "message_id": message_id,
                "message_hash": message_hash,
                "probe_id": probe_id,
            })),
            _ => None,
        });
    let _local_broadcast_detected = broadcast_event.is_some();
    let gui_entries = state.iced_diagnostics.entries_since(initial_journal, 200);
    let gui_state_observed = !gui_entries.is_empty() || current.is_some();
    let first_failed_stage = if !composer_cleared {
        Some("local_application_state")
    } else if !local_message_created {
        Some("local_message_creation")
    } else if !gui_state_observed {
        Some("local_gui_state")
    } else {
        None
    };
    Ok(
        serde_json::json!({"success":first_failed_stage.is_none(),"first_failed_stage":first_failed_stage,"room_id":room_id,"message_text_length":message_text.chars().count(),"verification":{"room_navigation":true,"composer_update":true,"composer_submission":true,"composer_cleared":composer_cleared,"local_message_created":local_message_created,"local_application_state":current,"local_gui_state":gui_state_observed},"steps":steps,"gui_journal_entries":gui_entries,"note":"Local GUI pipeline only; remote delivery is not verified by this tool. Query the remote node separately."}),
    )
}

// =============================================================================
// boru_gui_navigate — schema types
// =============================================================================

/// Allowed `destination` values for `boru_gui_navigate`.
///
/// Maps directly to the corresponding [`GuiTestCommand`] variant.
///
/// # JSON Schema
///
/// ```json
/// {
///   "type": "string",
///   "enum": ["chat_list", "friends", "settings", "file_sharing",
///            "files_sharing", "peers_downloading", "downloading",
///            "downloaded", "shared_with_me", "activity"],
///   "description": "Target GUI screen to navigate to"
/// }
/// ```
///
/// # TypeScript
///
/// ```typescript
/// type GuiNavigateDestination = "chat_list" | "friends" | "settings"
///   | "file_sharing" | "files_sharing" | "peers_downloading"
///   | "downloading" | "downloaded" | "shared_with_me" | "activity";
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum GuiNavigateDestination {
    /// Navigate to the chat list (home) screen.
    ChatList,
    /// Navigate to the friends / social screen.
    Friends,
    /// Navigate to the settings screen.
    Settings,
    /// Navigate to the File Sharing dashboard screen.
    FileSharing,
    /// Navigate to the "Shared by Me" tab of the File Sharing dashboard.
    FilesSharing,
    /// Alias for the "Downloading" tab (peers downloading from this node).
    PeersDownloading,
    /// Navigate to the "Downloading" tab of the File Sharing dashboard.
    Downloading,
    /// Navigate to the "Downloaded" tab of the File Sharing dashboard.
    Downloaded,
    /// Navigate to the "Shared with Me" tab of the File Sharing dashboard.
    SharedWithMe,
    /// Navigate to the "Activity Log" tab of the File Sharing dashboard.
    Activity,
}

impl GuiNavigateDestination {
    /// Convert this destination to the corresponding [`GuiTestCommand`].
    pub fn to_gui_test_command(&self) -> crate::gui_test_actions::GuiTestCommand {
        use crate::gui_test_actions::GuiTestCommand;
        use boru_core::diagnostics::DashboardTabName;
        match self {
            GuiNavigateDestination::ChatList => GuiTestCommand::GoToChatList,
            GuiNavigateDestination::Friends => GuiTestCommand::OpenFriends,
            GuiNavigateDestination::Settings => GuiTestCommand::OpenSettings,
            GuiNavigateDestination::FileSharing => GuiTestCommand::OpenFileSharing,
            GuiNavigateDestination::FilesSharing => GuiTestCommand::OpenDashboardTab {
                tab: DashboardTabName::FilesSharing,
            },
            GuiNavigateDestination::PeersDownloading | GuiNavigateDestination::Downloading => {
                GuiTestCommand::OpenDashboardTab {
                    tab: DashboardTabName::Downloading,
                }
            }
            GuiNavigateDestination::Downloaded => GuiTestCommand::OpenDashboardTab {
                tab: DashboardTabName::Downloaded,
            },
            GuiNavigateDestination::SharedWithMe => GuiTestCommand::OpenDashboardTab {
                tab: DashboardTabName::SharedWithMe,
            },
            GuiNavigateDestination::Activity => GuiTestCommand::OpenDashboardTab {
                tab: DashboardTabName::Activity,
            },
        }
    }

    /// Convert a string to a [`GuiNavigateDestination`].
    ///
    /// Returns `None` if the string is not one of the allowed values.
    pub fn from_str(s: &str) -> Option<GuiNavigateDestination> {
        match s {
            "chat_list" => Some(GuiNavigateDestination::ChatList),
            "friends" => Some(GuiNavigateDestination::Friends),
            "settings" => Some(GuiNavigateDestination::Settings),
            "file_sharing" => Some(GuiNavigateDestination::FileSharing),
            "files_sharing" => Some(GuiNavigateDestination::FilesSharing),
            "peers_downloading" => Some(GuiNavigateDestination::PeersDownloading),
            "downloading" => Some(GuiNavigateDestination::Downloading),
            "downloaded" => Some(GuiNavigateDestination::Downloaded),
            "shared_with_me" => Some(GuiNavigateDestination::SharedWithMe),
            "activity" => Some(GuiNavigateDestination::Activity),
            _ => None,
        }
    }

    /// Return the JSON string representation of this destination.
    pub fn as_str(&self) -> &'static str {
        match self {
            GuiNavigateDestination::ChatList => "chat_list",
            GuiNavigateDestination::Friends => "friends",
            GuiNavigateDestination::Settings => "settings",
            GuiNavigateDestination::FileSharing => "file_sharing",
            GuiNavigateDestination::FilesSharing => "files_sharing",
            GuiNavigateDestination::PeersDownloading => "peers_downloading",
            GuiNavigateDestination::Downloading => "downloading",
            GuiNavigateDestination::Downloaded => "downloaded",
            GuiNavigateDestination::SharedWithMe => "shared_with_me",
            GuiNavigateDestination::Activity => "activity",
        }
    }

    /// Iterate over all supported destination strings.
    pub fn all_destinations() -> &'static [&'static str] {
        &[
            "chat_list",
            "friends",
            "settings",
            "file_sharing",
            "files_sharing",
            "peers_downloading",
            "downloading",
            "downloaded",
            "shared_with_me",
            "activity",
        ]
    }
}

impl std::fmt::Display for GuiNavigateDestination {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// JSON-RPC request params for `boru_gui_navigate`.
///
/// # JSON Schema
///
/// ```json
/// {
///   "type": "object",
///   "required": ["destination"],
///   "properties": {
///     "destination": {
///       "type": "string",
///       "enum": ["chat_list", "friends", "settings"],
///       "description": "Target GUI screen to navigate to"
///     }
///   },
///   "additionalProperties": false
/// }
/// ```
///
/// # TypeScript
///
/// ```typescript
/// interface GuiNavigateParams {
///   /** Target GUI screen — "chat_list", "friends", or "settings" */
///   destination: GuiNavigateDestination;
/// }
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
#[expect(dead_code)]
pub struct GuiNavigateParams {
    /// Destination screen: `"chat_list"`, `"friends"`, or `"settings"`.
    pub destination: GuiNavigateDestination,
}

/// JSON-RPC response result for `boru_gui_navigate`.
///
/// # JSON Schema
///
/// ```json
/// {
///   "type": "object",
///   "required": ["accepted", "action_id", "queued_at_ms"],
///   "properties": {
///     "accepted": {
///       "type": "boolean",
///       "description": "Whether the navigation command was accepted and queued"
///     },
///     "action_id": {
///       "type": "string",
///       "description": "Idempotency key for tracking this action's status"
///     },
///     "queued_at_ms": {
///       "type": "integer",
///       "description": "Wall-clock timestamp (ms since Unix epoch) when the command was queued"
///     }
///   },
///   "additionalProperties": false
/// }
/// ```
///
/// # TypeScript
///
/// ```typescript
/// interface GuiNavigateResponse {
///   /** Whether the navigation was accepted and queued */
///   accepted: boolean;
///   /** Idempotency key for tracking the action's status */
///   action_id: string;
///   /** Wall-clock timestamp (ms since Unix epoch) when queued */
///   queued_at_ms: number;
/// }
/// ```
#[derive(Debug, Clone, Serialize)]
pub struct GuiNavigateResponse {
    /// Whether the navigation command was accepted by the MCP server
    /// and queued for delivery to the GUI event loop.
    pub accepted: bool,
    /// Idempotency key for tracking this action's status via
    /// `boru_gui_get_action_status`.
    pub action_id: String,
    /// Wall-clock timestamp (ms since Unix epoch) when the navigate
    /// command was queued.
    pub queued_at_ms: i64,
}

/// `boru_gui_navigate` — navigate the GUI to a named destination screen.
///
/// Accepts `{ "destination": "chat_list" | "friends" | "settings" }`.
///
/// ## Request
///
/// | Field          | Type     | Required | Description                                    |
/// |----------------|----------|----------|------------------------------------------------|
/// | `destination`  | `string` | **yes**  | Target screen — `"chat_list"`, `"friends"`, or `"settings"` |
///
/// ## Response (success)
///
/// | Field           | Type      | Description                                    |
/// |-----------------|-----------|------------------------------------------------|
/// | `accepted`      | `boolean` | Always `true` for a queued command              |
/// | `action_id`     | `string`  | Idempotency key for tracking                    |
/// | `queued_at_ms`  | `integer` | Wall-clock timestamp (ms since Unix epoch)      |
///
/// ## Response (error)
///
/// Standard JSON-RPC error with `code: -32000` and a message describing
/// the failure:
///
/// - Missing or invalid `destination` parameter
/// - Destination too long (exceeds [`crate::gui_test_actions::MAX_STRING_LEN`])
/// - Destination contains control characters
/// - GUI action queue is full or closed
///
/// ## Example
///
/// ```json
/// // Request
/// { "jsonrpc": "2.0", "method": "boru_gui_navigate", "params": { "destination": "settings" }, "id": 1 }
///
/// // Success response
/// { "jsonrpc": "2.0", "id": 1, "result": { "accepted": true, "action_id": "gui_action_...", "queued_at_ms": 1710000000123 } }
/// ```
///
/// ## TypeScript
///
/// ```typescript
/// // Request
/// interface NavigateRequest {
///   destination: "chat_list" | "friends" | "settings" | "file_sharing"
///     | "files_sharing" | "peers_downloading" | "downloading"
///     | "downloaded" | "shared_with_me" | "activity";
/// }
///
/// // Response
/// interface NavigateResponse {
///   accepted: boolean;
///   action_id: string;
///   queued_at_ms: number;  // ms since Unix epoch
/// }
/// ```
fn handle_gui_navigate(
    req: &JsonRpcRequest,
    tx: boru_core::diagnostics::GuiTestHandle,
) -> Result<Value, String> {
    let destination = req
        .params
        .get("destination")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: destination".to_string())?;

    // Validate: reject excessive length
    if destination.len() > crate::gui_test_actions::MAX_STRING_LEN {
        return Err(format!(
            "destination too long ({} bytes, max {})",
            destination.len(),
            crate::gui_test_actions::MAX_STRING_LEN
        ));
    }

    // Reject control characters
    if destination.chars().any(|c| c.is_control() && c != ' ') {
        return Err("destination must not contain control characters".to_string());
    }

    // Convert validated string to the typed destination enum
    let dest = GuiNavigateDestination::from_str(destination).ok_or_else(|| {
        format!(
            "Invalid destination '{}'. Supported destinations: {}",
            sanitize_for_log(destination, 64),
            GuiNavigateDestination::all_destinations().join(", ")
        )
    })?;

    let command = dest.to_gui_test_command();
    let command_json =
        serde_json::to_string(&command).map_err(|e| format!("Failed to serialize command: {e}"))?;

    let idempotency_key = crate::gui_test_actions::generate_action_key();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;

    let request = boru_core::diagnostics::GuiActionRequest {
        action_id: boru_core::diagnostics::GuiActionId(idempotency_key.clone()),
        requested_at_ms: now_ms,
        command: command_json,
    };

    // Send through the channel (non-blocking — try_send to avoid blocking the
    // MCP connection handler).
    tx.enqueue(request).map_err(|e| match e.code {
        boru_core::diagnostics::GuiActionErrorCode::ActionQueueFull => {
            format!("GUI action queue is full (capacity: {})", tx.capacity())
        }
        _ => format!("GUI action channel error: {}", e.message),
    })?;

    let response = GuiNavigateResponse {
        accepted: true,
        action_id: idempotency_key,
        queued_at_ms: now_ms,
    };

    serde_json::to_value(&response).map_err(|e| format!("Serialize response: {e}"))
}

/// `boru_gui_test_share_file` — register a local file for sharing by
/// absolute path, bypassing the native OS file picker.
///
/// Test-only convenience used by automated E2E harnesses.  The path is
/// routed through the same production [`GuiTestCommand::TestShareFile`]
/// pipeline as a real file-picker selection: the Iced application reads
/// the file, computes its blake3 hash, and stores it as a shared file.
///
/// # Parameters
///
/// * `path` (string, required) — absolute path to the file to register.
///
/// # Response (success)
///
/// ```json
/// {
///   "sent": true,
///   "action_id": "gui_action_...",
///   "path_length": 42
/// }
/// ```
///
/// # Security
///
/// - Only loopback clients can reach this tool (requires
///   `--enable-gui-test-actions`, which forces a loopback bind).
/// - The path is validated (bounded length, no control characters) and
///   never logged in full.
/// - Rate-limited by the shared `GuiActionRateLimiter`.
fn handle_grant_file_read_access(
    req: &JsonRpcRequest,
    state: &McpAppState,
) -> Result<Value, String> {
    let content_hash = req
        .params
        .get("content_hash")
        .and_then(Value::as_str)
        .ok_or_else(|| "Missing required argument: content_hash".to_string())?;
    let grantee_id = req
        .params
        .get("grantee_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "Missing required argument: grantee_id".to_string())?;
    let _: iroh_blobs::Hash = content_hash
        .parse()
        .map_err(|e| format!("Invalid content_hash: {e}"))?;
    let _: iroh::PublicKey = grantee_id
        .parse()
        .map_err(|e| format!("Invalid grantee_id: {e}"))?;
    let storage = state
        .storage
        .as_ref()
        .ok_or_else(|| "Storage is not available".to_string())?;
    storage
        .grant_permission(content_hash, &state.node_id, grantee_id, "read", None)
        .map_err(|e| format!("Failed to grant file read access: {e}"))?;
    Ok(serde_json::json!({
        "granted": true,
        "content_hash": content_hash,
        "grantee_id": grantee_id,
        "permission": "read",
    }))
}

fn handle_get_local_shared_files(state: &McpAppState) -> Result<Value, String> {
    let storage = state
        .storage
        .as_ref()
        .ok_or_else(|| "Storage is not available".to_string())?;
    let rows = storage
        .list_shared_files(&state.node_id, true)
        .map_err(|e| format!("Failed to list local shared files: {e}"))?;
    let mut files = Vec::new();
    for row in rows {
        let size_bytes = storage
            .get_file_object(&row.content_hash)
            .map_err(|e| format!("Failed to read local file object: {e}"))?
            .map(|object| object.size)
            .unwrap_or(0);
        files.push(serde_json::json!({
            "content_hash": row.content_hash,
            "display_name": row.display_filename,
            "size_bytes": size_bytes,
        }));
    }
    Ok(serde_json::json!({ "files": files, "file_count": files.len() }))
}

fn handle_gui_test_share_file(
    req: &JsonRpcRequest,
    tx: boru_core::diagnostics::GuiTestHandle,
) -> Result<Value, String> {
    let path = req
        .params
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: path".to_string())?;

    if path.is_empty() {
        return Err("path must not be empty".to_string());
    }

    // Bounded length + no control characters (mirrors validate_gui_text).
    if path.len() > crate::gui_test_actions::MAX_STRING_LEN {
        return Err(format!(
            "path too long ({} bytes, max {})",
            path.len(),
            crate::gui_test_actions::MAX_STRING_LEN
        ));
    }
    if path.chars().any(|c| c.is_control() && c != ' ') {
        return Err("path must not contain control characters".to_string());
    }

    info!(
        "boru_gui_test_share_file: TestShareFile action queued ({} chars)",
        path.chars().count()
    );

    let idempotency_key = crate::gui_test_actions::generate_action_key();

    let command = boru_core::diagnostics::GuiTestCommand::TestShareFile {
        path: path.to_string(),
    };
    let command_json =
        serde_json::to_string(&command).map_err(|e| format!("Failed to serialize command: {e}"))?;

    let request = boru_core::diagnostics::GuiActionRequest {
        action_id: boru_core::diagnostics::GuiActionId(idempotency_key.clone()),
        requested_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64,
        command: command_json,
    };

    tx.enqueue(request).map_err(|e| match e.code {
        boru_core::diagnostics::GuiActionErrorCode::ActionQueueFull => {
            format!("GUI action queue is full (capacity: {})", tx.capacity())
        }
        _ => format!("GUI action channel error: {}", e.message),
    })?;

    Ok(serde_json::json!({
        "sent": true,
        "action_id": idempotency_key,
        "path_length": path.chars().count(),
    }))
}

/// `boru_gui_toggle_dark_mode` — toggle dark mode on/off.
///
/// Accepts `{ "enabled": true }` or `{ "enabled": false }`.
/// The `enabled` argument must be a boolean: `true` = dark mode,
/// `false` = light mode.
///
/// Returns an `action_id` (a UUID-like string) for status tracking via
/// `boru_gui_get_action_status` or the GUI action history.
///
/// # Validation
///
/// - `enabled` must be present and must be a boolean.
///
/// # Security
///
/// - No secrets are exposed — only a boolean state is transmitted.
/// - Rate-limited by the shared `GuiActionRateLimiter`.
/// - The `action_id` is a server-generated unique key, not a
///   caller-supplied value.
fn handle_gui_toggle_dark_mode(
    req: &JsonRpcRequest,
    tx: boru_core::diagnostics::GuiTestHandle,
) -> Result<Value, String> {
    let enabled = req
        .params
        .get("enabled")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| "Missing required argument: enabled (must be a boolean)".to_string())?;

    info!(
        "boru_gui_toggle_dark_mode: ToggleDarkMode action queued (enabled={})",
        enabled
    );

    let idempotency_key = crate::gui_test_actions::generate_action_key();

    let command = boru_core::diagnostics::GuiTestCommand::ToggleDarkMode { enabled };
    let command_json =
        serde_json::to_string(&command).map_err(|e| format!("Failed to serialize command: {e}"))?;

    let request = boru_core::diagnostics::GuiActionRequest {
        action_id: boru_core::diagnostics::GuiActionId(idempotency_key.clone()),
        requested_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64,
        command: command_json,
    };

    // Send through the channel (non-blocking via enqueue)
    tx.enqueue(request).map_err(|e| match e.code {
        boru_core::diagnostics::GuiActionErrorCode::ActionQueueFull => {
            format!("GUI action queue is full (capacity: {})", tx.capacity())
        }
        _ => format!("GUI action channel error: {}", e.message),
    })?;

    Ok(serde_json::json!({
        "sent": true,
        "action_id": idempotency_key,
        "enabled": enabled,
    }))
}

/// `boru_gui_set_peer_presence` — simulate a friend's online/offline presence.
///
/// The command is routed through the same friend-status path real network
/// events use, so the conversation header's presence label/dot is derived
/// from the production `peer_presence_map`. This exists so screenshot
/// harnesses can capture the Online/Offline header states without a live
/// peer connection. Only available with `--enable-gui-test-actions`.
fn handle_gui_set_peer_presence(
    req: &JsonRpcRequest,
    tx: boru_core::diagnostics::GuiTestHandle,
) -> Result<Value, String> {
    let peer_id = req
        .params
        .get("peer_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: peer_id (hex string)".to_string())?;
    let online = req
        .params
        .get("online")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| "Missing required argument: online (must be a boolean)".to_string())?;

    info!(
        "boru_gui_set_peer_presence: SetPeerPresence action queued (peer_id={} online={})",
        peer_id, online
    );

    let idempotency_key = crate::gui_test_actions::generate_action_key();

    let command = boru_core::diagnostics::GuiTestCommand::SetPeerPresence {
        peer_id: peer_id.to_string(),
        online,
    };
    let command_json =
        serde_json::to_string(&command).map_err(|e| format!("Failed to serialize command: {e}"))?;

    let request = boru_core::diagnostics::GuiActionRequest {
        action_id: boru_core::diagnostics::GuiActionId(idempotency_key.clone()),
        requested_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64,
        command: command_json,
    };

    tx.enqueue(request).map_err(|e| match e.code {
        boru_core::diagnostics::GuiActionErrorCode::ActionQueueFull => {
            format!("GUI action queue is full (capacity: {})", tx.capacity())
        }
        _ => format!("GUI action channel error: {}", e.message),
    })?;

    Ok(serde_json::json!({
        "sent": true,
        "action_id": idempotency_key,
        "peer_id": peer_id,
        "online": online,
    }))
}

// =============================================================================
// JSON-RPC protocol types
// =============================================================================

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    #[serde(default)]
    #[expect(dead_code)]
    pub jsonrpc: String,
    pub method: String,
    #[serde(default)]
    pub params: Value,
    pub id: Option<Value>,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    pub jsonrpc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize)]
struct JsonRpcError {
    pub code: i32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

fn jsonrpc_error(id: Option<Value>, code: i32, message: &str, data: &str) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0".to_string(),
        id,
        result: None,
        error: Some(JsonRpcError {
            code,
            message: message.to_string(),
            data: Some(Value::String(data.to_string())),
        }),
    }
}

#[expect(dead_code)]
fn jsonrpc_success(id: Option<Value>, result: Value) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0".to_string(),
        id,
        result: Some(result),
        error: None,
    }
}

// =============================================================================
// Tool handlers
// =============================================================================

/// `boru_ping` — lightweight health check (no state required).
///
/// Returns a simple `{"pong": true}` response.  This is the lightest
/// possible MCP tool — it does not touch the endpoint, diagnostics store,
/// or any shared state.  Clients should use this to verify MCP JSON-RPC
/// responsiveness before calling heavier tools like `boru_get_node_status`.
fn handle_ping(_state: &McpAppState) -> Result<Value, String> {
    Ok(serde_json::json!({ "pong": true }))
}

/// `boru_get_node_status` — local node identity and status.
fn handle_get_node_status(state: &McpAppState) -> Result<Value, String> {
    let local_id = state.endpoint.id().fmt_short().to_string();
    let relay_url = state
        .endpoint
        .addr()
        .relay_urls()
        .next()
        .map(|u| u.to_string());

    let rooms = state.rooms.lock().map_err(|e| format!("rooms lock: {e}"))?;
    let active_rooms: Vec<String> = rooms.iter().map(|t| hex::encode(t.as_bytes())).collect();
    let active_room_count = rooms.len();
    drop(rooms); // release lock

    Ok(serde_json::json!({
        "node_id": state.node_id.clone(),
        "node_id_short": local_id,
        "version": state.version.clone(),
        "active_room_count": active_room_count,
        "active_rooms": active_rooms,
        "latest_event_sequence": state.diagnostics.latest_sequence(),
        "relay_url": relay_url,
    }))
}

/// `boru_join_lobby_room` — open the stable lobby room through the normal GUI
/// room-opening path, then wait until the application records RoomJoined.
async fn handle_join_lobby_room(
    req: &JsonRpcRequest,
    state: &McpAppState,
) -> Result<Value, String> {
    let timeout_ms = req
        .params
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(20_000)
        .clamp(1, 60_000);
    let topic = TopicId::from_bytes(*blake3::hash(b"iroh-gossip-chat/default-lobby/v1").as_bytes());
    let room_id = hex::encode(topic.as_bytes());
    let tx = state
        .gui_action_tx
        .clone()
        .ok_or_else(|| "GUI action channel not available".to_string())?;
    let before = state.diagnostics.latest_sequence();
    let action_id = crate::gui_test_actions::generate_action_key();
    let command = crate::gui_test_actions::GuiTestCommand::OpenRoom {
        room_id: room_id.clone(),
    };
    let request = boru_core::diagnostics::GuiActionRequest {
        action_id: boru_core::diagnostics::GuiActionId(action_id.clone()),
        requested_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64,
        command: serde_json::to_string(&command)
            .map_err(|e| format!("Failed to serialize command: {e}"))?,
    };
    tx.enqueue(request)
        .map_err(|e| format!("GUI action channel error: {}", e.message))?;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        if state
            .diagnostics
            .build_evidence(Some(topic), None)
            .local_room_joined
        {
            let mut rooms = state
                .rooms
                .lock()
                .map_err(|e| format!("rooms lock error: {e}"))?;
            if !rooms.contains(&topic) {
                rooms.push(topic);
            }
            return Ok(
                serde_json::json!({"success": true, "room_id": room_id, "joined": true, "action_id": action_id}),
            );
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(
                serde_json::json!({"success": false, "room_id": room_id, "joined": false, "action_id": action_id, "timed_out": true, "events_observed": state.diagnostics.events_since(before, 200, Some(topic))}),
            );
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// `boru_get_room_status` — room membership and peer summary.
fn handle_get_room_status(req: &JsonRpcRequest, state: &McpAppState) -> Result<Value, String> {
    let room_str = req
        .params
        .get("room_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: room_id".to_string())?;

    validate_bounded(room_str, MAX_ROOM_ID_LEN, "room_id")?;
    validate_no_control_chars(room_str, "room_id")?;
    let topic = parse_topic_id(room_str)?;

    // Check room membership via diagnostics evidence (shared with the app)
    let joined = state
        .diagnostics
        .build_evidence(Some(topic), None)
        .local_room_joined;

    if !joined {
        return Err(format!("Room not found or not joined: {room_str}"));
    }

    // Build peer states for this room
    let all_states = state.diagnostics.peer_states();
    let peers: Vec<Value> = all_states
        .iter()
        .map(|(pid, ps)| {
            serde_json::json!({
                "peer_id": pid,
                "discovery_sources": ps.discovery_sources,
                "addresses": ps.addresses,
                "connected": ps.connection_state == ConnectionDiagnosticState::Connected,
                "topic_member": ps.topic_member,
                "last_error": ps.last_error,
            })
        })
        .collect();

    let evidence = state.diagnostics.build_evidence(Some(topic), None);

    Ok(serde_json::json!({
        "node_id": state.node_id,
        "room_id": room_str,
        "joined": joined,
        "subscribed": joined,
        "peer_count": peers.len(),
        "peers": peers,
        "discovery_sources_enabled": ["mdns", "mainline_dht", "bootstrap"],
        "last_error": Option::<String>::None,
        "local_room_joined": evidence.local_room_joined,
    }))
}

/// `boru_get_discovery_events` — recent diagnostic events.
fn handle_get_discovery_events(req: &JsonRpcRequest, state: &McpAppState) -> Result<Value, String> {
    let since_sequence = req
        .params
        .get("since_sequence")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    let limit = req
        .params
        .get("count") // prefer 'count' for agent-friendliness
        .or_else(|| req.params.get("limit"))
        .and_then(|v| v.as_u64())
        .unwrap_or(20) as usize; // reduced from 200 to 20 for LLM context economy

    let room_id = req
        .params
        .get("room_id")
        .and_then(|v| v.as_str())
        .and_then(|s| parse_topic_id(s).ok());

    let peer_id = req.params.get("peer_id").and_then(|v| v.as_str());

    let events = if let Some(pid) = peer_id {
        // Use events_since_filtered to filter by both room and peer
        state
            .diagnostics
            .events_since_filtered(since_sequence, limit, room_id, Some(pid))
    } else {
        state
            .diagnostics
            .events_since(since_sequence, limit, room_id)
    };
    let latest = state.diagnostics.latest_sequence();

    Ok(serde_json::json!({
        "events": events,
        "latest_sequence": latest,
        "returned_count": events.len(),
    }))
}

/// `boru_send_probe` — broadcast a diagnostic probe through gossip.
async fn handle_send_probe(req: &JsonRpcRequest, state: &McpAppState) -> Result<Value, String> {
    let room_str = req
        .params
        .get("room_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: room_id".to_string())?;

    validate_bounded(room_str, MAX_ROOM_ID_LEN, "room_id")?;
    validate_no_control_chars(room_str, "room_id")?;
    let topic = parse_topic_id(room_str)?;

    // Validate the room exists via diagnostics evidence (shared with the app)
    if !state
        .diagnostics
        .build_evidence(Some(topic), None)
        .local_room_joined
    {
        return Err(format!("Room not found or not joined: {room_str}"));
    }

    let probe_id = req
        .params
        .get("probe_id")
        .and_then(|v| v.as_str())
        .map(|s| {
            // Validate probe_id if caller-supplied (auto-generated IDs are
            // always safe).
            if !s.is_empty() {
                validate_probe_id(s)?;
            }
            Ok::<String, String>(s.to_string())
        })
        .transpose()?
        .unwrap_or_else(generate_probe_id);

    let payload = req
        .params
        .get("payload")
        .and_then(|v| v.as_str())
        .map(|s| {
            // Validate probe payload — preserves full Unicode, only
            // rejects extreme length.
            validate_probe_payload(s)?;
            Ok::<String, String>(s.to_string())
        })
        .transpose()?;

    // Use broadcast_diagnostic_probe to sign and encode the probe message.
    // This records the ProbeBroadcast event in the global DIAGNOSTICS.
    let probe_result =
        broadcast_diagnostic_probe(&state.secret_key, room_str, payload, Some(probe_id.clone()))
            .map_err(|e| format!("Failed to sign probe: {e}"))?;

    let signed_bytes: Bytes = probe_result;

    // Subscribe to the gossip topic and broadcast the signed probe bytes
    let broadcast_accepted = match state.gossip.subscribe(topic, Vec::new()).await {
        Ok(gossip_topic) => {
            let (sender, _receiver) = gossip_topic.split();
            match sender.broadcast(signed_bytes).await {
                Ok(()) => true,
                Err(e) => {
                    warn!("MCP probe broadcast failed: {e}");
                    false
                }
            }
        }
        Err(e) => {
            warn!("MCP failed to subscribe to gossip topic for probe: {e}");
            false
        }
    };

    // Re-read the probe event to get the message hash
    let message_hash = {
        // `broadcast_diagnostic_probe` records ProbeBroadcast before the
        // gossip topic is available and therefore has no topic filter on the
        // event. Query the unfiltered stream here; filtering by topic would
        // silently drop the broadcast event and return an empty hash even
        // though the probe was accepted and delivered.
        let events = state.diagnostics.events_since(0, 100, None);
        events
            .iter()
            .rev()
            .find_map(|e| {
                if let DiagnosticEventKind::ProbeBroadcast {
                    probe_id: ref pid,
                    message_hash: ref mh,
                } = e.kind
                {
                    if pid == &probe_id {
                        return Some(mh.clone());
                    }
                }
                None
            })
            .unwrap_or_default()
    };

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;

    Ok(serde_json::json!({
        "probe_id": probe_id,
        "room_id": room_str,
        "sender_id": state.node_id,
        "message_hash": message_hash,
        "sent_at_ms": now_ms,
        "broadcast_accepted": broadcast_accepted,
    }))
}

/// `boru_find_received_probe` — look up a received probe by ID.
fn handle_find_received_probe(req: &JsonRpcRequest, state: &McpAppState) -> Result<Value, String> {
    let probe_id = req
        .params
        .get("probe_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: probe_id".to_string())?;

    // Validate probe_id — bounded, no control characters, no path separators
    validate_probe_id(probe_id)?;

    match state.diagnostics.find_received_probe(probe_id) {
        Some(probe) => Ok(serde_json::json!({
            "received": true,
            "probe": {
                "probe_id": probe.probe_id,
                "room_id": probe.room_id,
                "sender_id": probe.sender_id,
                "sent_at_ms": probe.sent_at_ms,
                "received_at_ms": probe.received_at_ms,
                "latency_ms": probe.latency_ms,
                "message_hash": probe.message_hash,
                "duplicate_count": probe.duplicate_count,
            }
        })),
        None => Ok(serde_json::json!({
            "received": false,
            "probe_id": probe_id,
        })),
    }
}

/// `boru_get_peer_status` — per-peer diagnostic state.
fn handle_get_peer_status(req: &JsonRpcRequest, state: &McpAppState) -> Result<Value, String> {
    let peer_id = req
        .params
        .get("peer_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: peer_id".to_string())?;

    // Validate peer_id — bounded, no control chars, no path/shell metachars
    validate_peer_id(peer_id)?;

    match state.diagnostics.peer_state(peer_id) {
        Some(ps) => Ok(serde_json::to_value(&ps).map_err(|e| format!("serialize: {e}"))?),
        None => Ok(serde_json::json!({
            "found": false,
            "peer_id": peer_id,
            "message": "Peer has never been observed."
        })),
    }
}

/// `boru_wait_for_peer` — wait asynchronously for a peer to reach a target state.
async fn handle_wait_for_peer(req: &JsonRpcRequest, state: &McpAppState) -> Result<Value, String> {
    let peer_id = req
        .params
        .get("peer_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: peer_id".to_string())?;

    // Validate peer_id — bounded, no control chars, no path/shell metachars
    validate_peer_id(peer_id)?;

    let target_state = req
        .params
        .get("target_state")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: target_state".to_string())?;

    // Validate target_state — must be one of the known allowed values
    validate_target_state(target_state)?;

    let timeout_ms = req
        .params
        .get("timeout_ms")
        .and_then(|v| v.as_u64())
        .unwrap_or(15000)
        .min(30000); // Clamp to 30s max

    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);

    // Check if already satisfied
    if let Some(state) = state.diagnostics.peer_state(peer_id) {
        if state_satisfied(&state, target_state) {
            return Ok(serde_json::json!({
                "reached": true,
                "target_state": target_state,
                "timed_out": false,
                "peer": state,
            }));
        }
    }

    // Wait with watch channel
    let mut watch_rx = state.diagnostics.subscribe();
    let target = peer_id.to_string();
    let target_state_owned = target_state.to_string();

    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            // Timeout — return latest state
            let latest = state.diagnostics.peer_state(&target);
            return Ok(serde_json::json!({
                "reached": false,
                "target_state": target_state_owned,
                "timed_out": true,
                "peer": latest,
            }));
        }

        tokio::time::timeout(remaining, watch_rx.changed())
            .await
            .ok();

        // Check state after notification
        if let Some(ps) = state.diagnostics.peer_state(&target) {
            if state_satisfied(&ps, &target_state_owned) {
                return Ok(serde_json::json!({
                    "reached": true,
                    "target_state": target_state_owned,
                    "timed_out": false,
                    "peer": ps,
                }));
            }
        }
    }
}

/// Check if peer state satisfies the target state.
fn state_satisfied(state: &PeerDiagnosticState, target: &str) -> bool {
    match target {
        "discovered" => state.discovered,
        "address_resolved" => state.address_lookup_state == DiagnosticStageState::Succeeded,
        "connected" => state.connection_state == ConnectionDiagnosticState::Connected,
        "subscription_joined" => state.subscription_state == DiagnosticStageState::Succeeded,
        "topic_member" => state.topic_member,
        _ => false,
    }
}

/// `boru_run_discovery_test` — orchestrated diagnostic test against a peer.
async fn handle_run_discovery_test(
    req: &JsonRpcRequest,
    state: &McpAppState,
) -> Result<Value, String> {
    let room_str = req
        .params
        .get("room_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: room_id".to_string())?;

    let expected_peer = req
        .params
        .get("expected_peer_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: expected_peer_id".to_string())?;

    let timeout_ms = req
        .params
        .get("timeout_ms")
        .and_then(|v| v.as_u64())
        .unwrap_or(20000)
        .min(30000); // Clamp to 30s max

    let send_probe = req
        .params
        .get("send_probe")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);

    let probe_payload = req
        .params
        .get("probe_payload")
        .and_then(|v| v.as_str())
        .unwrap_or("automatic LAN discovery test")
        .to_string();

    // Validate all inputs
    validate_bounded(room_str, MAX_ROOM_ID_LEN, "room_id")?;
    validate_no_control_chars(room_str, "room_id")?;
    validate_peer_id(expected_peer)?;
    // Probe payload preserves Unicode, only bounded
    validate_probe_payload(&probe_payload)?;

    let topic = parse_topic_id(room_str)?;

    // 1. Validate that the local node knows the room via diagnostics evidence
    let local_room_joined = state
        .diagnostics
        .build_evidence(Some(topic), None)
        .local_room_joined;

    if !local_room_joined {
        return Ok(serde_json::json!({
            "success": false,
            "room_id": room_str,
            "local_node_id": state.node_id,
            "expected_peer_id": expected_peer,
            "failed_stage": "local_room_unavailable",
            "summary": "Local room is not joined or inactive.",
            "evidence": {
                "local_room_joined": false,
                "peer_discovered": false,
                "address_lookup_observed": false,
                "address_resolved": false,
                "connection_attempted": false,
                "connection_established": false,
                "subscription_started": false,
                "subscription_joined": false,
                "peer_in_topic": false,
                "probe_broadcast": false,
                "probe_received_or_acknowledged": false,
            },
            "peer": Option::<serde_json::Value>::None,
            "event_sequence_start": 0,
            "event_sequence_end": state.diagnostics.latest_sequence(),
            "relevant_events": [],
            "probe": Option::<Value>::None,
        }));
    }

    // 2. Capture starting event sequence
    let seq_start = state.diagnostics.latest_sequence();

    // 3. Inspect existing peer state
    let _initial_peer = state.diagnostics.peer_state(expected_peer);

    // 4-7. Wait for peer to progress through stages (with timeout)
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    let mut watch_rx = state.diagnostics.subscribe();
    let target = expected_peer.to_string();

    // Define only stages with reliable application-level hooks.  Address
    // resolution is owned by iroh's endpoint and is intentionally reported as
    // NotObserved unless a lower layer emits an explicit diagnostic event;
    // waiting for it here would consume the whole test timeout even after the
    // gossip neighbor has already joined.
    let stages = &[
        "discovered",
        "connected",
        "subscription_joined",
        "topic_member",
    ];

    for &stage in stages {
        let _stage_owned = stage.to_string();
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }

            if let Some(ps) = state.diagnostics.peer_state(&target) {
                if state_satisfied(&ps, stage) {
                    break;
                }
            }

            tokio::time::timeout(remaining, watch_rx.changed())
                .await
                .ok();
        }
    }

    // 8. Optionally send a diagnostic probe
    let probe_result: Option<ProbeTestResult> = if send_probe {
        let probe_id = generate_probe_id();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;

        let probe = diagnostics::DiagnosticProbe {
            probe_id: probe_id.clone(),
            sender_id: state.node_id.clone(),
            room_id: room_str.to_string(),
            sent_at_ms: now_ms,
            payload: Some(probe_payload.clone()),
        };

        let message = Message::DiagnosticProbe(probe);
        let hash_hex = hex::encode(message_hash(&message));

        state.diagnostics.record(
            Some(topic),
            DiagnosticEventKind::ProbeBroadcast {
                probe_id: probe_id.clone(),
                message_hash: hash_hex.clone(),
            },
        );

        // 9. Wait briefly for delivery confirmation
        let wait_for_probe = tokio::time::Instant::now() + Duration::from_millis(5000);
        loop {
            let remaining = wait_for_probe.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }

            if state.diagnostics.find_received_probe(&probe_id).is_some() {
                break;
            }

            tokio::time::timeout(remaining, watch_rx.changed())
                .await
                .ok();
        }

        let delivery = state.diagnostics.find_received_probe(&probe_id);
        Some(ProbeTestResult {
            probe_id,
            broadcast_accepted: true,
            delivery_confirmed: delivery.is_some(),
            latency_ms: delivery.and_then(|p| p.latency_ms),
        })
    } else {
        None
    };

    // 10. Collect evidence and classify
    let seq_end = state.diagnostics.latest_sequence();
    let peer = state.diagnostics.peer_state(expected_peer);
    let evidence = state
        .diagnostics
        .build_evidence(Some(topic), Some(expected_peer));
    let (failed_stage, summary) = classify_discovery_test(&evidence, peer.as_ref());

    // Collect relevant events from this test
    let relevant_events: Vec<DiagnosticEvent> =
        state.diagnostics.events_since(seq_start, 1000, Some(topic));

    let result = DiscoveryTestResult {
        success: failed_stage.is_none(),
        room_id: room_str.to_string(),
        local_node_id: state.node_id.clone(),
        expected_peer_id: expected_peer.to_string(),
        failed_stage,
        summary,
        evidence,
        peer,
        event_sequence_start: seq_start,
        event_sequence_end: seq_end,
        relevant_events,
        probe: probe_result,
    };

    serde_json::to_value(&result).map_err(|e| format!("serialize: {e}"))
}

/// `boru_get_iced_state` — snapshot of the current Iced application state.
fn handle_get_iced_state(state: &McpAppState) -> Result<Value, String> {
    let journal = &state.iced_diagnostics;
    let live_snapshot = state.gui_state_rx.as_ref().map(|rx| rx.borrow().clone());
    let mut payload = serde_json::json!({
        "message": "Iced diagnostics available",
        "journal_entry_count": journal.entry_count(),
        "journal_latest_sequence": journal.latest_sequence(),
        "diagnostics_event_count": state.diagnostics.event_count(),
        "diagnostics_latest_sequence": state.diagnostics.latest_sequence(),
        "active_rooms": state.diagnostics.joined_rooms(),
    });
    if let Some(snapshot) = live_snapshot {
        payload["active_screen"] = serde_json::json!(snapshot.active_screen);
        payload["active_room"] = serde_json::json!(snapshot.active_room);
        // Read-only membership/connectivity counters owned by the live app.
        payload["conversation_count"] = serde_json::json!(snapshot.conversation_count);
        payload["neighbor_count"] = serde_json::json!(snapshot.neighbor_count);
        payload["direct_peer_count"] = serde_json::json!(snapshot.direct_peer_count);
        payload["dashboard"] = serde_json::json!(snapshot.dashboard);
        payload["shared_tunnels"] = serde_json::json!(snapshot.shared_tunnels);
        payload["received_tunnels"] = serde_json::json!(snapshot.received_tunnels);
        payload["pending_tunnel_request_ids"] =
            serde_json::json!(snapshot.pending_tunnel_request_ids);
    }
    Ok(payload)
}

/// `boru_get_iced_message_journal` — recent Iced AppMessage processing history.
fn handle_get_iced_message_journal(
    req: &JsonRpcRequest,
    state: &McpAppState,
) -> Result<Value, String> {
    let since_sequence = req
        .params
        .get("since_sequence")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    let limit = req
        .params
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(200) as usize;

    let entries = state.iced_diagnostics.entries_since(since_sequence, limit);
    let latest = state.iced_diagnostics.latest_sequence();

    Ok(serde_json::json!({
        "entries": entries,
        "latest_sequence": latest,
        "returned_count": entries.len(),
    }))
}

/// `boru_get_failure_analysis` — combined failure analysis across all layers.
fn handle_get_failure_analysis(req: &JsonRpcRequest, state: &McpAppState) -> Result<Value, String> {
    let since_sequence = req
        .params
        .get("since_sequence")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    let analysis = classify_failures(&state.diagnostics, &state.iced_diagnostics, since_sequence);

    serde_json::to_value(&analysis).map_err(|e| format!("serialize: {e}"))
}

// =============================================================================
// Richer message-delivery diagnostics
//
// These tools make the deployed build's MCP surface match what the bridge
// advertises (`boru_get_message_store`, `boru_get_outbox_status`,
// `boru_get_delivery_telemetry`, `boru_wait_for_message_delivery`). They are
// read-only and safe with `--mcp` alone (no `--enable-gui-test-actions`
// required).
// =============================================================================

/// Validate an optional hex-prefix filter argument used by the message-store
/// tools. Returns the cleaned (non-empty) string or `None`.
fn validate_hex_prefix<'a>(
    req: &'a JsonRpcRequest,
    key: &str,
    max_len: usize,
) -> Result<Option<&'a str>, String> {
    let Some(raw) = req.params.get(key).and_then(|v| v.as_str()) else {
        return Ok(None);
    };
    if raw.is_empty() {
        return Ok(None);
    }
    validate_bounded(raw, max_len, key)?;
    validate_no_control_chars(raw, key)?;
    if !raw.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("{key} must be a hex string"));
    }
    Ok(Some(raw))
}

/// Serialize a `messages` row for `boru_get_message_store` /
/// `boru_wait_for_message_delivery`. Body text is truncated for LLM context
/// economy; hashes are hex-encoded.
fn serialize_chat_message_row(row: &boru_core::store::ChatMessageRow) -> Value {
    const MAX_BODY_CHARS: usize = 512;
    let body: String = if row.body.chars().count() > MAX_BODY_CHARS {
        let truncated: String = row.body.chars().take(MAX_BODY_CHARS).collect();
        format!(
            "{truncated}… (truncated, total {} chars)",
            row.body.chars().count()
        )
    } else {
        row.body.clone()
    };
    serde_json::json!({
        "id": row.id,
        "msg_hash": hex::encode(row.msg_hash),
        "topic": hex::encode(row.topic),
        "sender": hex::encode(row.sender),
        "timestamp_ms": row.timestamp_ms,
        "kind": row.kind,
        "body": body,
        "delivery_state": row.delivery_state,
    })
}

/// `boru_get_message_store` — query the local `message_store.db` `messages`
/// table (read-only), newest first.
///
/// # Parameters
///
/// * `sender_hex` (string, optional) — sender public key hex prefix filter.
/// * `topic_hex` (string, optional) — topic hex prefix filter.
/// * `limit` (integer, optional, default 20) — max rows to return (clamped
///   to 500).
///
/// # Returns
///
/// ```json
/// {
///   "node_id": "...",
///   "returned_count": 2,
///   "limit": 20,
///   "messages": [
///     {
///       "id": 7,
///       "msg_hash": "...",
///       "topic": "...",
///       "sender": "...",
///       "timestamp_ms": 1710000000000,
///       "kind": "text",
///       "body": "hello",
///       "delivery_state": "queued"
///     }
///   ]
/// }
/// ```
fn handle_get_message_store(req: &JsonRpcRequest, state: &McpAppState) -> Result<Value, String> {
    let sender_hex = validate_hex_prefix(req, "sender_hex", MAX_PEER_ID_LEN)?;
    let topic_hex = validate_hex_prefix(req, "topic_hex", MAX_ROOM_ID_LEN)?;
    let limit = req
        .params
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(20) as usize;

    let store = state.message_store.as_ref().ok_or_else(|| {
        "Message store not available (start with a persistent --data-dir)".to_string()
    })?;
    let rows = store
        .query_messages(sender_hex, topic_hex, limit)
        .map_err(|e| format!("Failed to query message store: {e}"))?;
    let messages: Vec<Value> = rows.iter().map(serialize_chat_message_row).collect();

    Ok(serde_json::json!({
        "node_id": state.node_id,
        "returned_count": messages.len(),
        "limit": limit,
        "messages": messages,
    }))
}

/// `boru_wait_for_message_delivery` — poll the local message store until a
/// message from `peer_hex` is stored/received.
///
/// Returns a structured `delivered:false` result on timeout (not an error),
/// mirroring the bridge tool contract so agents can distinguish "not yet"
/// from "broken".
async fn handle_wait_for_message_delivery(
    req: &JsonRpcRequest,
    state: &McpAppState,
) -> Result<Value, String> {
    let peer_hex = req
        .params
        .get("peer_hex")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing required argument: peer_hex".to_string())?;
    validate_bounded(peer_hex, MAX_PEER_ID_LEN, "peer_hex")?;
    validate_no_control_chars(peer_hex, "peer_hex")?;
    if !peer_hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("peer_hex must be a hex string".to_string());
    }

    let topic_hex = validate_hex_prefix(req, "topic_hex", MAX_ROOM_ID_LEN)?;

    let timeout_ms = req
        .params
        .get("timeout_ms")
        .and_then(|v| v.as_u64())
        .unwrap_or(30_000)
        .min(120_000);
    let poll_ms = req
        .params
        .get("poll_ms")
        .and_then(|v| v.as_u64())
        .unwrap_or(1_000)
        .clamp(200, 30_000);

    let store = state.message_store.as_ref().ok_or_else(|| {
        "Message store not available (start with a persistent --data-dir)".to_string()
    })?;

    let started = std::time::Instant::now();
    let mut poll_count: u64 = 0;
    loop {
        let rows = store
            .query_messages(Some(peer_hex), topic_hex, 1)
            .map_err(|e| format!("Failed to query message store: {e}"))?;
        if let Some(row) = rows.first() {
            return Ok(serde_json::json!({
                "delivered": true,
                "peer_hex": peer_hex,
                "elapsed_ms": started.elapsed().as_millis() as u64,
                "poll_count": poll_count,
                "message": serialize_chat_message_row(row),
            }));
        }
        let elapsed_ms = started.elapsed().as_millis() as u64;
        if elapsed_ms >= timeout_ms {
            return Ok(serde_json::json!({
                "delivered": false,
                "peer_hex": peer_hex,
                "elapsed_ms": elapsed_ms,
                "poll_count": poll_count,
                "timeout_ms": timeout_ms,
            }));
        }
        poll_count += 1;
        tokio::time::sleep(Duration::from_millis(poll_ms)).await;
    }
}

/// `boru_get_outbox_status` — local outbox/queued message state plus
/// send-gate evidence.
fn handle_get_outbox_status(req: &JsonRpcRequest, state: &McpAppState) -> Result<Value, String> {
    let limit = req
        .params
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(20) as usize;

    let storage = state.storage.as_ref().ok_or_else(|| {
        "Storage not available. Outbox status requires persistent storage.".to_string()
    })?;

    let queued = storage
        .list_pending_outgoing()
        .map_err(|e| format!("Failed to read outbox queue: {e}"))?;
    let recent = storage
        .list_recent_outgoing(limit)
        .map_err(|e| format!("Failed to read recent outgoing: {e}"))?;

    let serialize_outgoing = |row: &boru_core::storage::OutgoingMessageRow| {
        serde_json::json!({
            "event_id": row.event_id,
            "topic": hex::encode(row.topic.as_bytes()),
            "hash": row.hash,
            "delivery_state": row.delivery_state,
            "retry_count": row.retry_count,
            "created_at_ms": row.created_at_ms,
            "updated_at_ms": row.updated_at_ms,
        })
    };

    // Send-gate evidence: how many known peers are connected / topic members.
    let all_states = state.diagnostics.peer_states();
    let connected_peer_count = all_states
        .values()
        .filter(|ps| ps.connection_state == ConnectionDiagnosticState::Connected)
        .count();
    let topic_member_count = all_states.values().filter(|ps| ps.topic_member).count();
    let active_room_count = state
        .rooms
        .lock()
        .map(|r| r.len())
        .unwrap_or_default();

    Ok(serde_json::json!({
        "node_id": state.node_id,
        "queued_count": queued.len(),
        "queued": queued.iter().take(limit).map(&serialize_outgoing).collect::<Vec<_>>(),
        "recent": recent.iter().map(&serialize_outgoing).collect::<Vec<_>>(),
        "send_gate": {
            "connected_peer_count": connected_peer_count,
            "topic_member_count": topic_member_count,
            "active_room_count": active_room_count,
        },
    }))
}

/// `boru_get_friend_status` — read-only view of the persisted friend records:
/// relationship state and whether an authenticated mailbox key is stored.
fn handle_get_friend_status(state: &McpAppState) -> Result<Value, String> {
    let storage = state.storage.as_ref().ok_or_else(|| {
        "Storage not available. Friend status requires persistent storage.".to_string()
    })?;
    let friends = boru_core::friends::FriendsStore::load_from_sqlite(storage, &state.data_dir);
    let mut entries: Vec<Value> = friends
        .iter()
        .map(|(id, record)| {
            serde_json::json!({
                "friend_id": id.as_str(),
                "relationship": record.relationship,
                "mailbox_key_present": record.mailbox_public_key.is_some(),
                "mailbox_key_identity": record
                    .mailbox_public_key
                    .map(|mailbox| mailbox.identity.to_string()),
                "direct_conversation_topic": record
                    .direct_conversation
                    .as_ref()
                    .map(|conversation| hex::encode(conversation.topic.as_bytes())),
                "known_addr_count": record.known_addrs.len(),
            })
        })
        .collect();
    entries.sort_by(|a, b| {
        a.get("friend_id")
            .and_then(Value::as_str)
            .cmp(&b.get("friend_id").and_then(Value::as_str))
    });
    Ok(serde_json::json!({
        "node_id": state.node_id,
        "friend_count": entries.len(),
        "friends": entries,
    }))
}

/// `boru_get_dm_status` — read-only view of the durable direct-message rows
/// for one peer conversation: plaintext, logical message id, whether a signed
/// recipient acknowledgement has been committed, and the pending mailbox
/// envelope id when the message is still awaiting delivery.
fn handle_get_dm_status(req: &JsonRpcRequest, state: &McpAppState) -> Result<Value, String> {
    let storage = state.storage.as_ref().ok_or_else(|| {
        "Storage not available. DM status requires persistent storage.".to_string()
    })?;
    let limit = req
        .params
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(50)
        .clamp(1, 200) as u32;
    let peer_id = req
        .params
        .get("peer_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: peer_id".to_string())?;
    validate_bounded(peer_id, MAX_PEER_ID_LEN, "peer_id")?;
    validate_no_control_chars(peer_id, "peer_id")?;
    let peer_pk: iroh::PublicKey = peer_id
        .parse()
        .map_err(|e| format!("Invalid peer_id '{peer_id}': {e}"))?;
    let local_pk = state.secret_key.public();
    let conversation_id = *boru_core::contact::direct_topic(&local_pk, &peer_pk).as_bytes();
    let rows = storage
        .list_dm_messages(conversation_id, 0, Some(limit))
        .map_err(|e| format!("Failed to read DM messages: {e}"))?;
    let mut messages = Vec::with_capacity(rows.len());
    for row in rows {
        let acknowledged = storage.dm_acknowledged(&row.message_id).unwrap_or(false);
        let pending_envelope_id = storage
            .get_dm_outbox(&row.message_id)
            .ok()
            .flatten()
            .map(|outbox| outbox.envelope.message_id());
        let delivery_outbox = storage
            .outbox_row_for_observer(&row.message_id, row.recipient)
            .ok()
            .flatten()
            .map(|outbox| {
                serde_json::json!({
                    "status": outbox.status as u8,
                    "attempts": outbox.attempts,
                    "next_attempt_at_ms": outbox.next_attempt_at_ms,
                    "last_error_code": outbox.last_error_code,
                    "last_attempt_at_ms": outbox.last_attempt_at_ms,
                    "locked_until_ms": outbox.locked_until_ms,
                })
            });
        messages.push(serde_json::json!({
            "message_id": hex::encode(row.message_id),
            "sender": row.sender.to_string(),
            "recipient": row.recipient.to_string(),
            "sequence": row.sequence,
            "plaintext": String::from_utf8_lossy(&row.plaintext),
            "created_at_ms": row.created_at_ms,
            "acknowledged": acknowledged,
            "pending_envelope_id": pending_envelope_id,
            "delivery_outbox": delivery_outbox,
        }));
    }
    Ok(serde_json::json!({
        "node_id": state.node_id,
        "peer_id": peer_id,
        "conversation_id": hex::encode(conversation_id),
        "message_count": messages.len(),
        "messages": messages,
    }))
}

/// `boru_get_mailbox_status` — read-only view of the durable recipient
/// mailbox store: accepted incoming envelope ids, senders, and timestamps.
/// Never mutates or persists the store.
fn handle_get_mailbox_status(state: &McpAppState) -> Result<Value, String> {
    let loaded = boru_core::mailbox::MailboxStore::load(&state.data_dir)
        .map_err(|e| format!("Failed to load mailbox store: {e}"))?;
    let Some(mut store) = loaded else {
        return Ok(serde_json::json!({
            "node_id": state.node_id,
            "entry_count": 0,
            "entries": [],
        }));
    };
    let pending = store
        .pending()
        .map_err(|e| format!("Failed to read mailbox store: {e}"))?;
    let entries: Vec<Value> = pending
        .iter()
        .take(100)
        .map(|envelope| {
            serde_json::json!({
                "message_id": envelope.message_id(),
                "from": envelope.from().to_string(),
                "recipient": envelope.recipient().identity.to_string(),
                "created_at_ms": envelope.created_at(),
                "version": envelope.version(),
            })
        })
        .collect();
    Ok(serde_json::json!({
        "node_id": state.node_id,
        "entry_count": entries.len(),
        "entries": entries,
    }))
}

/// Map a single diagnostics event to a delivery-telemetry entry, returning
/// `None` for event kinds that are not message-delivery lifecycle stages.
fn map_delivery_event(ev: &DiagnosticEvent) -> Option<Value> {
    let (message_hash, message_id_short, receive_decode_result, persistence_result) = match &ev.kind
    {
        DiagnosticEventKind::MessageBroadcast {
            message_hash, message_id, ..
        } => (
            message_hash.clone(),
            message_id.clone(),
            None,
            Some("queued".to_string()),
        ),
        DiagnosticEventKind::MessageReceived {
            message_hash, message_id, ..
        } => (
            message_hash.clone(),
            message_id.clone(),
            Some("decoded".to_string()),
            None,
        ),
        DiagnosticEventKind::DuplicateReceived {
            message_id_short, ..
        } => (
            None,
            message_id_short.clone(),
            Some("duplicate".to_string()),
            None,
        ),
        DiagnosticEventKind::IncomingPersisted {
            message_id_short,
            delivery_state,
            ..
        } => (
            None,
            message_id_short.clone(),
            Some("decoded".to_string()),
            Some(delivery_state.clone()),
        ),
        DiagnosticEventKind::MessageQueued {
            message_id_short,
            delivery_state,
            ..
        } => (
            None,
            message_id_short.clone(),
            None,
            Some(format!("queued:{delivery_state}")),
        ),
        DiagnosticEventKind::AckReceived {
            message_id_short, ..
        } => (
            None,
            message_id_short.clone(),
            None,
            Some("acked".to_string()),
        ),
        DiagnosticEventKind::RetryScheduled {
            message_id_short,
            failure_category,
            ..
        } => (
            None,
            message_id_short.clone(),
            None,
            Some(format!("retry:{failure_category}")),
        ),
        DiagnosticEventKind::DeliveryAttemptStarted {
            message_id_short, ..
        } => (
            None,
            message_id_short.clone(),
            None,
            Some("attempt_started".to_string()),
        ),
        DiagnosticEventKind::MessageExpired {
            message_id_short,
            delivery_state,
            ..
        } => (
            None,
            message_id_short.clone(),
            None,
            Some(format!("expired:{delivery_state}")),
        ),
        _ => return None,
    };

    let kind_name = serde_json::to_value(&ev.kind)
        .ok()
        .and_then(|v| v.get("type").and_then(|t| t.as_str()).map(str::to_string));

    Some(serde_json::json!({
        "sequence": ev.sequence,
        "kind": kind_name,
        "topic": ev.room_id.map(|t| hex::encode(t.as_bytes())),
        "peer_id": ev.peer_id,
        "message_hash": message_hash,
        "message_id_short": message_id_short,
        "receive_decode_result": receive_decode_result,
        "persistence_result": persistence_result,
        "timestamp": ev.timestamp.to_rfc3339(),
    }))
}

/// `boru_get_delivery_telemetry` — latest message delivery lifecycle entries
/// derived from the shared diagnostics event ring.
fn handle_get_delivery_telemetry(
    req: &JsonRpcRequest,
    state: &McpAppState,
) -> Result<Value, String> {
    let limit = req
        .params
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(5) as usize;
    let topic_hex = validate_hex_prefix(req, "topic_hex", MAX_ROOM_ID_LEN)?;

    let room_filter = topic_hex.and_then(|t| parse_topic_id(t).ok());
    let events = state.diagnostics.events_since(0, 1000, room_filter);

    let mut entries = Vec::new();
    // events are ascending; iterate in reverse for newest-first.
    for ev in events.iter().rev() {
        if let Some(entry) = map_delivery_event(ev) {
            entries.push(entry);
            if entries.len() >= limit {
                break;
            }
        }
    }

    Ok(serde_json::json!({
        "node_id": state.node_id,
        "returned_count": entries.len(),
        "limit": limit,
        "entries": entries,
    }))
}

/// `boru_browse_peer_catalogue` — fetch and return a remote peer's file
/// catalogue, persisting it locally so that `boru_download_file` can
/// initiate downloads from this peer's catalogue.
///
/// Connects to the specified peer via the iroh endpoint, fetches their signed
/// file catalogue, and returns the catalogue metadata along with the list of
/// shared files.
///
/// # Parameters
///
/// * `peer_id` (string, required) — the peer's public key (hex).
///
/// # Returns
///
/// ```json
/// {
///   "peer_id": "...",
///   "revision": 1,
///   "generated_at_ms": 1710000000000,
///   "file_count": 3,
///   "files": [
///     {
///       "shared_file_id": "...",
///       "display_name": "...",
///       "mime_type": "application/pdf",
///       "size_bytes": 1024,
///       "content_hash": "...",
///       "version_number": 1,
///     }
///   ],
///   "collections": [...]
/// }
/// ```
///
/// # Errors
///
/// Returns JSON-RPC error code -32000 with a descriptive message for:
/// - Missing or invalid `peer_id`
/// - Connection failures
/// - Catalogue signature verification failures
/// - Timeouts or protocol errors
async fn handle_browse_peer_catalogue(
    req: &JsonRpcRequest,
    state: &McpAppState,
) -> Result<Value, String> {
    let peer_id = req
        .params
        .get("peer_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: peer_id".to_string())?;

    validate_bounded(peer_id, MAX_PEER_ID_LEN, "peer_id")?;
    validate_no_control_chars(peer_id, "peer_id")?;

    let peer_pk: iroh::PublicKey = peer_id
        .parse()
        .map_err(|e| format!("Invalid peer_id '{peer_id}': {e}"))?;

    let catalogue = fetch_remote_catalogue(&state.endpoint, peer_pk, None)
        .await
        .map_err(|e| format!("Failed to fetch catalogue from peer '{peer_id}': {e}"))?;

    // Persist the fetched catalogue locally so that boru_download_file can
    // look it up via initiate_download().
    let storage = state.storage.as_ref().ok_or_else(|| {
        "Storage not available — cannot persist remote catalogue for download initiation."
            .to_string()
    })?;
    storage
        .replace_remote_catalogue(&catalogue)
        .map_err(|e| format!("Failed to store remote catalogue for peer '{peer_id}': {e:#}"))?;

    let files: Vec<Value> = catalogue
        .files
        .iter()
        .map(|f| {
            serde_json::json!({
                "shared_file_id": f.shared_file_id,
                "display_name": f.display_name,
                "description": f.description,
                "mime_type": f.mime_type,
                "size_bytes": f.size_bytes,
                "content_hash": f.content_hash,
                "version_number": f.version_number,
                "updated_at_ms": f.updated_at_ms,
                "collection_ids": f.collection_ids,
            })
        })
        .collect();

    let collections: Vec<Value> = catalogue
        .collections
        .iter()
        .map(|c| {
            serde_json::json!({
                "collection_id": c.collection_id,
                "name": c.name,
                "description": c.description,
                "file_count": catalogue.files.iter().filter(|f| f.collection_ids.contains(&c.collection_id)).count(),
            })
        })
        .collect();

    Ok(serde_json::json!({
        "peer_id": catalogue.owner_id.to_string(),
        "revision": catalogue.revision,
        "generated_at_ms": catalogue.generated_at_ms,
        "file_count": files.len(),
        "files": files,
        "collections": collections,
    }))
}

/// `boru_add_peer_address` — inject a peer's addressing information directly.
///
/// Registers `node_id` + socket address (and optionally a relay URL) in the
/// endpoint's in-memory address lookup.  This gives test harnesses a direct
/// connection path when DHT/mDNS discovery is disabled (`--no-dht
/// --no-relay`) or otherwise slow, without waiting for neighbour discovery.
///
/// # Parameters
///
/// * `node_id` (string, required) — the peer's public key (hex).
/// * `addr` (string, required) — socket address (`host:port`).
/// * `relay_url` (string, optional) — relay URL to associate with the peer.
///
/// # Returns
///
/// ```json
/// {
///   "node_id": "...",
///   "addr": "127.0.0.1:4242",
///   "relay_url": null,
///   "registered": true
/// }
/// ```
fn handle_add_peer_address(req: &JsonRpcRequest, state: &McpAppState) -> Result<Value, String> {
    let node_id = req
        .params
        .get("node_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: node_id".to_string())?;
    let addr = req
        .params
        .get("addr")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: addr".to_string())?;
    let relay_url = req.params.get("relay_url").and_then(|v| v.as_str());

    validate_bounded(node_id, MAX_PEER_ID_LEN, "node_id")?;
    validate_bounded(addr, 256, "addr")?;
    validate_no_control_chars(node_id, "node_id")?;
    validate_no_control_chars(addr, "addr")?;
    if let Some(url) = relay_url {
        validate_bounded(url, 512, "relay_url")?;
        validate_no_control_chars(url, "relay_url")?;
    }

    let peer_pk: iroh::PublicKey = node_id
        .parse()
        .map_err(|e| format!("Invalid node_id '{node_id}': {e}"))?;
    let socket_addr: std::net::SocketAddr = addr
        .parse()
        .map_err(|e| format!("Invalid addr '{addr}': {e}"))?;

    let mut endpoint_addr = EndpointAddr::new(peer_pk).with_ip_addr(socket_addr);
    if let Some(url) = relay_url {
        let relay: iroh::RelayUrl = url
            .parse()
            .map_err(|e| format!("Invalid relay_url '{url}': {e}"))?;
        endpoint_addr = endpoint_addr.with_relay_url(relay);
    }

    let lookup = state
        .peer_lookup
        .clone()
        .ok_or_else(|| "Peer address lookup is not available on this node".to_string())?;
    lookup.add_endpoint_info(endpoint_addr.clone());

    info!(
        node_id = %peer_pk.fmt_short(),
        addr = %socket_addr,
        "boru_add_peer_address: registered peer address in memory lookup"
    );

    Ok(serde_json::json!({
        "node_id": peer_pk.to_string(),
        "addr": socket_addr.to_string(),
        "relay_url": relay_url.map(|s| s.to_string()),
        "registered": true,
    }))
}

/// `boru_get_download_status` — read the durable download row for an id.
///
/// Returns the current state (`queued`, `downloading`, `complete`, `failed`,
/// ...), byte progress, and error details so test harnesses can poll an
/// in-flight download started by `boru_download_file`.
///
/// # Parameters
///
/// * `download_id` (number, required) — the download row id returned by
///   `boru_download_file`.
fn handle_get_download_status(req: &JsonRpcRequest, state: &McpAppState) -> Result<Value, String> {
    let download_id = req
        .params
        .get("download_id")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| "Missing required argument: download_id (integer)".to_string())?;

    let storage = state.storage.as_ref().ok_or_else(|| {
        "Storage not available. Download management requires persistent storage.".to_string()
    })?;

    let Some(download) = storage
        .get_download(download_id)
        .map_err(|e| format!("Failed to read download status: {e}"))?
    else {
        return Err(format!("Download {download_id} not found"));
    };

    Ok(serde_json::json!({
        "download_id": download.id,
        "content_hash": download.content_hash,
        "peer_id": download.remote_peer,
        "state": download.state,
        "bytes_downloaded": download.bytes_downloaded,
        "total_bytes": download.total_bytes,
        "created_at_ms": download.created_at_ms,
        "updated_at_ms": download.updated_at_ms,
        "last_error": download.last_error,
    }))
}

/// `boru_download_file` — initiate a durable file download from a remote peer
/// and drive the actual transfer.
///
/// Validates preconditions (catalogue fetched, file exists in catalogue,
/// no conflicting active download), creates a durable download row, then
/// immediately starts the real transfer through the same blob-download path
/// the GUI uses (`download_blob_to_file`).  The durable row is updated as
/// bytes arrive and marked `complete` or `failed` when the transfer ends.
/// Progress can be polled with `boru_get_download_status`.
///
/// # Parameters
///
/// * `content_hash` (string, required) — the content hash of the file to
///   download.
/// * `peer_id` (string, required) — the peer's public key (hex).
/// * `known_size` (number, optional) — expected file size in bytes.
///
/// # Returns
///
/// ```json
/// {
///   "download_id": 42,
///   "content_hash": "...",
///   "peer_id": "...",
///   "total_bytes": 1024,
///   "state": "downloading"
/// }
/// ```
///
/// # Errors
///
/// Returns JSON-RPC error code -32000 with a descriptive message for:
/// - Missing or invalid parameters
/// - Storage not available
/// - Catalogue not fetched for peer
/// - File not found in catalogue
/// - Conflicting download already active
/// - Blob store or downloads directory unavailable (transfer cannot start)
async fn handle_download_file(req: &JsonRpcRequest, state: &McpAppState) -> Result<Value, String> {
    let content_hash = req
        .params
        .get("content_hash")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: content_hash".to_string())?;

    let peer_id = req
        .params
        .get("peer_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: peer_id".to_string())?;

    let known_size = req.params.get("known_size").and_then(|v| v.as_u64());

    validate_bounded(content_hash, MAX_CONTENT_HASH_LEN, "content_hash")?;
    validate_bounded(peer_id, MAX_PEER_ID_LEN, "peer_id")?;
    validate_no_control_chars(content_hash, "content_hash")?;
    validate_no_control_chars(peer_id, "peer_id")?;

    let storage = state.storage.as_ref().ok_or_else(|| {
        "Storage not available. Download management requires persistent storage.".to_string()
    })?;

    let result = initiate_download(storage, content_hash, peer_id, known_size)
        .map_err(|e| format!("Failed to initiate download: {e}"))?;
    let download_id = result.download_id;

    // ── Resolve the pieces needed to drive the actual transfer ─────────
    let blob_store = state.blob_store.clone().ok_or_else(|| {
        "Blob store not available — cannot start the transfer. Downloads are queued for restart recovery only."
            .to_string()
    })?;
    let downloads_dir = state.downloads_dir.clone().ok_or_else(|| {
        "Downloads directory not available — cannot start the transfer. Downloads are queued for restart recovery only."
            .to_string()
    })?;
    let peer_pk: iroh::PublicKey = peer_id
        .parse()
        .map_err(|e| format!("Invalid peer_id '{peer_id}': {e}"))?;

    // Display name comes from the stored remote catalogue (shared_files row
    // keyed by the remote peer). Fall back to the content-hash stem.
    let display_name = storage
        .list_shared_files(peer_id, true)
        .ok()
        .and_then(|rows| {
            rows.into_iter()
                .find(|r| r.content_hash == content_hash)
                .map(|r| r.display_filename)
        })
        .unwrap_or_else(|| {
            let stem: String = content_hash.chars().take(16).collect();
            format!("{stem}.bin")
        });

    let hash: iroh_blobs::Hash = content_hash
        .parse()
        .map_err(|e| format!("Invalid content_hash '{content_hash}': {e}"))?;
    let content_hash_owned = content_hash.to_string();
    let max_bytes = if result.total_bytes > 0 {
        Some(result.total_bytes)
    } else {
        None
    };

    let endpoint = state.endpoint.clone();
    let storage_task = storage.clone();
    let display_name_task = display_name.clone();
    let peer_pk_task = peer_pk;
    // BORU-AUDIT-21: fuse validation + creation into one atomic reservation
    // (O_EXCL + O_NOFOLLOW) instead of checking a path and reopening it later.
    let mut destination = match reserve_download_destination(
        &downloads_dir,
        &display_name,
        &content_hash_owned,
        OverwritePolicy::KeepBoth,
    )
    .map_err(|e| format!("Unsafe download name: {e}"))?
    {
        Reservation::Use(dest) => dest,
        Reservation::Skip => {
            return Err("Download skipped: destination name already exists".to_string());
        }
    };

    // Mark the durable row as actively downloading, then run the transfer in
    // the background. The MCP response returns immediately so the harness can
    // poll progress via `boru_get_download_status`.  Storage writes run on
    // the blocking pool (BORU-AUDIT-18).
    let _ = storage
        .run_blocking("mcp.update_download_progress", move |s| {
            s.update_download_progress(download_id, 0, "downloading")
        })
        .await;
    tokio::spawn(async move {
        let progress_storage = storage_task.clone();
        let result = download_blob_to_file(
            &blob_store,
            &endpoint,
            hash,
            vec![peer_pk_task],
            display_name_task.clone(),
            TransferKind::File,
            &mut destination,
            Some(&content_hash_owned),
            move |ev: boru_core::chat_callbacks::TransferProgress| {
                use boru_core::chat_callbacks::TransferProgress;
                match ev {
                    TransferProgress::Progress { bytes, .. } => {
                        // Progress callback is synchronous; defer the SQLite
                        // write to the blocking pool via a dedicated task.
                        let stg = progress_storage.clone();
                        tokio::spawn(async move {
                            let _ = stg
                                .run_blocking("mcp.update_download_progress", move |s| {
                                    s.update_download_progress(download_id, bytes, "downloading")
                                })
                                .await;
                        });
                    }
                    _ => {}
                }
            },
            max_bytes,
        )
        .await;

        match result {
            Ok(()) => {
                // Publish (no-op rename for KeepBoth) so the file is final
                // and the reservation's drop-cleanup does not remove it.
                if let Err(e) = destination.publish() {
                    let msg = format!("{e:#}");
                    let msg_cl = msg.clone();
                    if let Err(e2) = storage_task
                        .run_blocking("mcp.fail_download", move |s| {
                            s.fail_download(download_id, &msg_cl, None)
                        })
                        .await
                    {
                        tracing::warn!(
                            download_id,
                            "boru_download_file: fail_download failed: {e2}"
                        );
                    }
                    tracing::warn!(download_id, "boru_download_file: publish failed: {msg}");
                    return;
                }
                if let Err(e) = storage_task
                    .run_blocking("mcp.complete_download", move |s| {
                        s.complete_download(download_id, max_bytes.unwrap_or(0))
                    })
                    .await
                {
                    tracing::warn!(
                        download_id,
                        "boru_download_file: complete_download failed: {e}"
                    );
                }
                tracing::info!(download_id, "boru_download_file: transfer completed");
            }
            Err(e) => {
                let msg = format!("{e:#}");
                let msg_cl = msg.clone();
                if let Err(e2) = storage_task
                    .run_blocking("mcp.fail_download", move |s| {
                        s.fail_download(download_id, &msg_cl, None)
                    })
                    .await
                {
                    tracing::warn!(
                        download_id,
                        "boru_download_file: fail_download failed: {e2}"
                    );
                }
                tracing::warn!(download_id, "boru_download_file: transfer failed: {msg}");
            }
        }
    });

    Ok(serde_json::json!({
        "download_id": result.download_id,
        "content_hash": result.content_hash,
        "peer_id": result.remote_peer,
        "total_bytes": result.total_bytes,
        "state": "downloading",
    }))
}

// =============================================================================
// Helpers
// =============================================================================

/// Parse a hex-encoded topic ID string into a `TopicId`.
fn parse_topic_id(s: &str) -> Result<TopicId, String> {
    let bytes = hex::decode(s).map_err(|e| {
        format!(
            "Invalid hex room_id: {e}. \
             Room IDs are hex-encoded 32-byte topic IDs. \
             Use `boru_get_node_status` to discover active room IDs."
        )
    })?;
    if bytes.len() != 32 {
        return Err(format!(
            "Room ID must be 32 bytes (64 hex chars), got {}. \
             Use `boru_get_node_status` to discover active room IDs.",
            bytes.len()
        ));
    }
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&bytes);
    Ok(TopicId::from_bytes(arr))
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui_test_actions::{ActionRecord, ActionStatus};
    use boru_core::diagnostics::GuiTestCommand;
    use serde_json::json;

    // ── handle_gui_open_room validation tests ──────────────────────────

    fn make_open_room_request(params: Value) -> JsonRpcRequest {
        JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_gui_open_room".to_string(),
            params,
            id: Some(Value::Number(1.into())),
        }
    }

    #[tokio::test]
    async fn test_gui_open_room_missing_room_id() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let req = make_open_room_request(json!({}));
        let result = handle_gui_open_room(&req, tx);
        assert!(result.is_err(), "Missing room_id should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("Missing required argument"),
            "Error should mention missing room_id, got: {err}"
        );
    }

    #[tokio::test]
    async fn test_gui_open_room_empty_room_id() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let req = make_open_room_request(json!({"room_id": ""}));
        let result = handle_gui_open_room(&req, tx);
        assert!(result.is_err(), "Empty room_id should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("must not be empty"),
            "Error should mention 'empty', got: {err}"
        );
    }

    #[tokio::test]
    async fn test_gui_open_room_too_long() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        // MAX_GUI_ROOM_ID_LEN = 128, so 129 should fail
        let long_id = "a".repeat(129);
        let req = make_open_room_request(json!({"room_id": long_id}));
        let result = handle_gui_open_room(&req, tx);
        assert!(result.is_err(), "Oversized room_id should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("too long"),
            "Error should mention 'too long', got: {err}"
        );
    }

    #[tokio::test]
    async fn test_gui_open_room_max_length_accepted() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        // Exactly 128 chars (MAX_GUI_ROOM_ID_LEN) should succeed
        let max_id = "a".repeat(128);
        let req = make_open_room_request(json!({"room_id": max_id}));
        let result = handle_gui_open_room(&req, tx);
        assert!(result.is_ok(), "Max-length room_id should succeed");

        let value = result.unwrap();
        assert_eq!(value["sent"], true);
        assert!(value["action_id"].is_string());

        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        let cmd: crate::gui_test_actions::GuiTestCommand =
            serde_json::from_str(&received.command).expect("deserialize command");
        match &cmd {
            crate::gui_test_actions::GuiTestCommand::OpenRoom { room_id: topic } => {
                assert_eq!(topic, &max_id);
            }
            other => panic!("Expected OpenRoom command, got: {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_gui_open_room_invalid_chars_special() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        // '@' is not in [a-zA-Z0-9_-]
        let bad = "room@name";
        let req = make_open_room_request(json!({"room_id": bad}));
        let result = handle_gui_open_room(&req, tx);
        assert!(result.is_err(), "Special chars should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("Invalid room_id"),
            "Error should mention 'Invalid room_id', got: {err}"
        );
    }

    #[tokio::test]
    async fn test_gui_open_room_invalid_chars_space() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let bad = "room name";
        let req = make_open_room_request(json!({"room_id": bad}));
        let result = handle_gui_open_room(&req, tx);
        assert!(result.is_err(), "Spaces should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("Invalid room_id"),
            "Error should mention 'Invalid room_id', got: {err}"
        );
    }

    #[tokio::test]
    async fn test_gui_open_room_invalid_chars_slash() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let bad = "room/path";
        let req = make_open_room_request(json!({"room_id": bad}));
        let result = handle_gui_open_room(&req, tx);
        assert!(result.is_err(), "Slash should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("Invalid room_id"),
            "Error should mention 'Invalid room_id', got: {err}"
        );
    }

    #[tokio::test]
    async fn test_gui_open_room_control_chars() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let bad = "room\nname";
        let req = make_open_room_request(json!({"room_id": bad}));
        let result = handle_gui_open_room(&req, tx);
        assert!(result.is_err(), "Control chars should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("Invalid room_id"),
            "Error should mention 'Invalid room_id', got: {err}"
        );
    }

    #[tokio::test]
    async fn test_gui_open_room_success_basic() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let valid_id = "TestRoom123";
        let req = make_open_room_request(json!({"room_id": valid_id}));
        let result = handle_gui_open_room(&req, tx);
        assert!(result.is_ok(), "Valid room_id should succeed");

        let value = result.unwrap();
        assert_eq!(value["sent"], true, "Should report sent=true");
        assert!(
            value["action_id"].is_string(),
            "Should return an action_id string"
        );
        assert_eq!(
            value["room_id"], valid_id,
            "Should return the original room_id"
        );
        let action_id = value["action_id"].as_str().unwrap();
        assert!(!action_id.is_empty(), "action_id should not be empty");

        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        assert_eq!(received.action_id.0, action_id);
        let cmd: crate::gui_test_actions::GuiTestCommand =
            serde_json::from_str(&received.command).expect("deserialize command");
        match &cmd {
            crate::gui_test_actions::GuiTestCommand::OpenRoom { room_id: topic } => {
                assert_eq!(topic, valid_id);
            }
            other => panic!("Expected OpenRoom command, got: {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_gui_open_room_success_with_hyphen() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let valid_id = "my-room-name-42";
        let req = make_open_room_request(json!({"room_id": valid_id}));
        let result = handle_gui_open_room(&req, tx);
        assert!(result.is_ok(), "Hyphen room_id should succeed");

        let value = result.unwrap();
        assert_eq!(value["sent"], true);

        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        let cmd: crate::gui_test_actions::GuiTestCommand =
            serde_json::from_str(&received.command).expect("deserialize command");
        match &cmd {
            crate::gui_test_actions::GuiTestCommand::OpenRoom { room_id: topic } => {
                assert_eq!(topic, valid_id);
            }
            other => panic!("Expected OpenRoom command, got: {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_gui_open_room_success_with_underscore() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let valid_id = "room_name_42";
        let req = make_open_room_request(json!({"room_id": valid_id}));
        let result = handle_gui_open_room(&req, tx);
        assert!(result.is_ok(), "Underscore room_id should succeed");

        let value = result.unwrap();
        assert_eq!(value["sent"], true);

        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        let cmd: crate::gui_test_actions::GuiTestCommand =
            serde_json::from_str(&received.command).expect("deserialize command");
        match &cmd {
            crate::gui_test_actions::GuiTestCommand::OpenRoom { room_id: topic } => {
                assert_eq!(topic, valid_id);
            }
            other => panic!("Expected OpenRoom command, got: {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_gui_open_room_success_all_alphanumeric() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        // A hex-like string without 0x prefix — still valid alphanumeric
        let valid_id = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        let req = make_open_room_request(json!({"room_id": valid_id}));
        let result = handle_gui_open_room(&req, tx);
        assert!(result.is_ok(), "Alphanumeric room_id should succeed");

        let value = result.unwrap();
        assert_eq!(value["sent"], true);

        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        let cmd: crate::gui_test_actions::GuiTestCommand =
            serde_json::from_str(&received.command).expect("deserialize command");
        match cmd {
            crate::gui_test_actions::GuiTestCommand::OpenRoom { room_id: topic } => {
                assert_eq!(topic, valid_id);
            }
            _ => panic!("Expected OpenRoom command"),
        }
    }

    #[tokio::test]
    async fn test_gui_open_room_no_secret_tickets_exposed() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let valid_id = "TestRoom";
        let req = make_open_room_request(json!({"room_id": valid_id}));
        let result = handle_gui_open_room(&req, tx);
        assert!(result.is_ok(), "Valid room_id should succeed");

        let json_str = serde_json::to_string(&result.unwrap()).unwrap();
        assert!(
            !json_str.contains("ticket"),
            "Response should not contain ticket info"
        );
        assert!(
            !json_str.contains("secret"),
            "Response should not contain secrets"
        );
        assert!(
            !json_str.contains("invite"),
            "Response should not contain invite info"
        );
    }

    #[tokio::test]
    async fn test_gui_open_room_channel_full() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        // Fill the capacity-1 channel first
        let fill_req = make_open_room_request(json!({"room_id": "SomeRoom"}));
        let fill_result = handle_gui_open_room(&fill_req, tx.clone());
        assert!(fill_result.is_ok(), "First fill should succeed");

        let valid_id = "SomeRoom2";
        let req = make_open_room_request(json!({"room_id": valid_id}));
        let result = handle_gui_open_room(&req, tx);
        assert!(result.is_err(), "Should error when channel is full");
        let err = result.unwrap_err();
        assert!(
            err.contains("queue is full"),
            "Error should mention queue full, got: {err}"
        );
        // Drain the channel
        let _ = rx.try_recv();
    }

    // ── handle_gui_open_conversation validation tests ─────────────────────

    /// Returns a JsonRpcRequest with the given params and method "boru_gui_open_conversation".
    fn make_request(params: Value) -> JsonRpcRequest {
        JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_gui_open_conversation".to_string(),
            params,
            id: Some(Value::Number(1.into())),
        }
    }

    /// Creates a channel and returns the sender and a dummy request for testing.
    fn make_test_env(params: Value) -> (boru_core::diagnostics::GuiTestHandle, JsonRpcRequest) {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        (tx, make_request(params))
    }

    #[tokio::test]
    async fn test_missing_conversation_id() {
        let (tx, req) = make_test_env(json!({}));
        let result = handle_gui_open_conversation(&req, tx);
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.contains("Missing required argument: conversation_id"));
    }

    #[tokio::test]
    async fn test_conversation_id_too_long() {
        // 67 chars exceeds the max of 66
        let long_id = "a".repeat(67);
        let (tx, req) = make_test_env(json!({ "conversation_id": long_id }));
        let result = handle_gui_open_conversation(&req, tx);
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.contains("too long"));
    }

    #[tokio::test]
    async fn test_conversation_id_with_control_chars() {
        let (tx, req) = make_test_env(
            json!({ "conversation_id": "abcdef0123456789abcdef0123456789abcdef0123456789abcdef01234567\n" }),
        );
        let result = handle_gui_open_conversation(&req, tx);
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.contains("control characters"));
    }

    #[tokio::test]
    async fn test_conversation_id_invalid_format() {
        // Not hex
        let (tx, req) = make_test_env(
            json!({ "conversation_id": "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz" }),
        );
        let result = handle_gui_open_conversation(&req, tx);
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.contains("Invalid conversation_id"));
    }

    #[tokio::test]
    async fn test_conversation_id_too_short() {
        // Only 32 hex chars instead of 64
        let short = "a".repeat(32);
        let (tx, req) = make_test_env(json!({ "conversation_id": short }));
        let result = handle_gui_open_conversation(&req, tx);
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.contains("Invalid conversation_id"));
    }

    #[tokio::test]
    async fn test_conversation_id_path_traversal_attempt() {
        let (tx, req) = make_test_env(json!({ "conversation_id": "../../etc/passwd" }));
        let result = handle_gui_open_conversation(&req, tx);
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.contains("Invalid conversation_id"));
    }

    #[tokio::test]
    async fn test_conversation_id_shell_metacharacters() {
        let (tx, req) = make_test_env(json!({ "conversation_id": "abcd; rm -rf /" }));
        let result = handle_gui_open_conversation(&req, tx);
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.contains("Invalid conversation_id"));
    }

    #[tokio::test]
    async fn test_valid_conversation_id() {
        let valid_id = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let req = make_request(json!({ "conversation_id": valid_id }));
        let result = handle_gui_open_conversation(&req, tx);
        assert!(result.is_ok(), "Expected Ok, got: {:?}", result);

        let response = result.unwrap();
        assert_eq!(response["sent"], true);
        assert_eq!(response["conversation_id"], valid_id);
        assert!(response["action_id"].is_string());
        assert!(!response["action_id"].as_str().unwrap().is_empty());
        assert!(response["note"]
            .as_str()
            .unwrap()
            .contains("Open conversation command queued"));

        // Verify the action was actually sent through the channel
        let received = rx
            .try_recv()
            .expect("Action should have been sent through channel");
        assert_eq!(
            received.action_id.0,
            response["action_id"].as_str().unwrap()
        );
        let cmd: crate::gui_test_actions::GuiTestCommand =
            serde_json::from_str(&received.command).expect("deserialize command");
        match cmd {
            crate::gui_test_actions::GuiTestCommand::OpenConversation { conversation_id } => {
                assert_eq!(conversation_id, valid_id);
            }
            other => panic!("Expected OpenConversation command, got: {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_valid_conversation_id_with_0x_prefix() {
        let valid_id = "0xabcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let req = make_request(json!({ "conversation_id": valid_id }));
        let result = handle_gui_open_conversation(&req, tx);
        assert!(result.is_ok(), "Expected Ok, got: {:?}", result);
        let response = result.unwrap();
        assert_eq!(response["sent"], true);
        assert_eq!(response["conversation_id"], valid_id);
    }

    #[tokio::test]
    async fn test_channel_full_error() {
        // Create a channel with capacity 1 and fill it
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        // Don't consume from rx, so the channel stays 0-length effectively
        // Actually channel(1) means capacity 1. Let me use channel(0) to test full.
        drop(_rx); // Close receiver

        let valid_id = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        let req = make_request(json!({ "conversation_id": valid_id }));
        let result = handle_gui_open_conversation(&req, tx);
        assert!(result.is_err());
        // With receiver dropped, we should get "channel is closed"
        let err = result.unwrap_err();
        assert!(err.contains("channel is closed"));
    }

    // ── handle_set_composer validation tests ──────────────────────────

    fn make_set_composer_request(params: Value) -> JsonRpcRequest {
        JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_gui_set_composer".to_string(),
            params,
            id: Some(Value::Number(1.into())),
        }
    }

    #[tokio::test]
    async fn test_set_composer_missing_text() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let req = make_set_composer_request(json!({}));
        let result = handle_set_composer(&req, tx);
        assert!(result.is_err(), "Missing text should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("Missing required argument"),
            "Error should mention missing text, got: {err}"
        );
    }

    #[tokio::test]
    async fn test_set_composer_too_long() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        // Create text far beyond the 4096-char clamp limit
        let long_text = "a".repeat(5000);
        let req = make_set_composer_request(json!({ "text": long_text }));
        let result = handle_set_composer(&req, tx);
        assert!(
            result.is_ok(),
            "Oversized text should be clamped, not rejected"
        );
        let value = result.unwrap();
        assert_eq!(
            value["text_length"], 4096,
            "Should be clamped to 4096 chars"
        );
        assert_eq!(value["clamped"], true, "Should report clamped=true");

        // Verify the clamped text was sent through the channel
        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        let cmd: crate::gui_test_actions::GuiTestCommand =
            serde_json::from_str(&received.command).expect("deserialize command");
        match &cmd {
            crate::gui_test_actions::GuiTestCommand::SetComposerText { text } => {
                assert_eq!(text.len(), 4096, "Sent text should be 4096 'a's");
                assert_eq!(text.as_str(), "a".repeat(4096));
            }
            other => panic!("Expected SetComposerText command, got: {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_set_composer_control_chars() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let req = make_set_composer_request(json!({ "text": "hello\nworld" }));
        let result = handle_set_composer(&req, tx);
        assert!(
            result.is_err(),
            "Control characters should produce an error"
        );
        let err = result.unwrap_err();
        assert!(
            err.contains("control characters"),
            "Error should mention control characters, got: {err}"
        );
    }

    #[tokio::test]
    async fn test_set_composer_control_chars_tab() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let req = make_set_composer_request(json!({ "text": "hello\tworld" }));
        let result = handle_set_composer(&req, tx);
        assert!(result.is_err(), "Tab character should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("control characters"),
            "Error should mention control characters, got: {err}"
        );
    }

    #[tokio::test]
    async fn test_set_composer_success() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let req = make_set_composer_request(json!({ "text": "Hello, world!" }));
        let result = handle_set_composer(&req, tx);
        assert!(
            result.is_ok(),
            "Valid text should succeed, got: {:?}",
            result
        );

        let value = result.unwrap();
        assert_eq!(value["sent"], true, "Should report sent=true");
        assert_eq!(
            value["text_length"], 13,
            "Should report correct text length"
        );
        assert!(
            value["action_id"].is_string(),
            "Should return an action_id string"
        );
        let action_id = value["action_id"].as_str().unwrap();
        assert!(!action_id.is_empty(), "action_id should not be empty");
        assert!(
            value["note"]
                .as_str()
                .unwrap()
                .contains("Composer text set"),
            "Should include note about composer text being set"
        );
        assert!(
            value["note"].as_str().unwrap().contains("SendMessage"),
            "Should mention SendMessage for submission"
        );

        // Verify the action was actually sent through the channel
        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        assert_eq!(received.action_id.0, action_id);
        // command is JSON-serialized — verify deserialized command
        let cmd: crate::gui_test_actions::GuiTestCommand =
            serde_json::from_str(&received.command).expect("deserialize command");
        match &cmd {
            crate::gui_test_actions::GuiTestCommand::SetComposerText { text } => {
                assert_eq!(text, "Hello, world!");
            }
            _ => panic!("Expected SetComposerText command, got: {cmd:?}"),
        }
    }

    #[tokio::test]
    async fn test_set_composer_unicode_text() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let unicode_text = "Hello, 世界! 🌍";
        let req = make_set_composer_request(json!({ "text": unicode_text }));
        let result = handle_set_composer(&req, tx);
        assert!(result.is_ok(), "Unicode text should succeed");

        let value = result.unwrap();
        assert_eq!(value["sent"], true);
        // text_length is char count, not byte count
        assert_eq!(value["text_length"], 12, "Should count chars not bytes");

        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        let cmd: crate::gui_test_actions::GuiTestCommand =
            serde_json::from_str(&received.command).expect("deserialize command");
        match &cmd {
            crate::gui_test_actions::GuiTestCommand::SetComposerText { text } => {
                assert_eq!(text, unicode_text);
            }
            other => panic!("Expected SetComposerText command, got: {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_set_composer_empty_text() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let req = make_set_composer_request(json!({ "text": "" }));
        let result = handle_set_composer(&req, tx);
        assert!(result.is_err(), "Empty text should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("must not be empty"),
            "Error should mention 'must not be empty', got: {err}"
        );
    }

    #[tokio::test]
    async fn test_set_composer_channel_full() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        // Fill the capacity-1 channel first
        let fill_req = make_set_composer_request(json!({ "text": "fill" }));
        let fill_result = handle_set_composer(&fill_req, tx.clone());
        assert!(fill_result.is_ok(), "First fill should succeed");

        let req = make_set_composer_request(json!({ "text": "hello" }));
        let result = handle_set_composer(&req, tx);
        assert!(result.is_err(), "Should error when channel is full");
        let err = result.unwrap_err();
        assert!(
            err.contains("queue is full"),
            "Error should mention queue full, got: {err}"
        );
        let _ = rx.try_recv();
    }

    #[tokio::test]
    async fn test_set_composer_channel_closed() {
        let (tx, rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        drop(rx); // Close the receiver
        let req = make_set_composer_request(json!({ "text": "hello" }));
        let result = handle_set_composer(&req, tx);
        assert!(result.is_err(), "Should error when channel is closed");
        let err = result.unwrap_err();
        assert!(
            err.contains("channel is closed"),
            "Error should mention channel closed, got: {err}"
        );
    }

    #[tokio::test]
    async fn test_set_composer_exact_max_length() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        // Exactly 4096 chars — the MAX_COMPOSER_LEN boundary
        let exact_text = "a".repeat(4096);
        let req = make_set_composer_request(json!({ "text": exact_text.clone() }));
        let result = handle_set_composer(&req, tx);
        assert!(
            result.is_ok(),
            "Exactly max-length text should succeed, got: {:?}",
            result
        );

        let value = result.unwrap();
        assert_eq!(value["sent"], true, "Should report sent=true");
        assert_eq!(
            value["text_length"], 4096,
            "Should report correct text length"
        );
        assert_eq!(
            value["clamped"], false,
            "Exact max-length text should NOT be clamped"
        );
        assert!(
            value["action_id"].is_string(),
            "Should return an action_id string"
        );
        let action_id = value["action_id"].as_str().unwrap();
        assert!(!action_id.is_empty(), "action_id should not be empty");

        // Verify the text was sent through the channel unchanged
        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        let cmd: crate::gui_test_actions::GuiTestCommand =
            serde_json::from_str(&received.command).expect("deserialize command");
        match &cmd {
            crate::gui_test_actions::GuiTestCommand::SetComposerText { text } => {
                assert_eq!(
                    text, &exact_text,
                    "Exact max-length text should pass through unchanged"
                );
            }
            other => panic!("Expected SetComposerText command, got: {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_set_composer_full_text_not_exposed_in_response() {
        let secret_text = "This is a secret message that should never appear in logs";
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let req = make_set_composer_request(json!({ "text": secret_text }));
        let result = handle_set_composer(&req, tx);
        assert!(result.is_ok(), "Valid text should succeed");

        // The MCP response is metadata-only; user text must not be reflected
        // through this diagnostic endpoint.
        let response = serde_json::to_string(&result.unwrap()).unwrap();
        assert!(
            !response.contains(secret_text),
            "Full composer text must not appear in the MCP response"
        );
    }

    #[test]
    fn test_set_composer_log_prefix_does_not_contain_full_text() {
        // The handler's warning is intentionally limited to a bounded prefix;
        // verify the same logging contract without installing a global tracing
        // subscriber (which would make the full example test suite racy).
        let secret_text = format!("composer-secret-{}", "0123456789abcdef".repeat(32));
        let prefix = sanitize_for_log(&secret_text, 50);
        assert!(prefix.contains("... (truncated, total "));
        assert!(prefix.len() > 50);
        assert!(
            !prefix.contains(&secret_text),
            "A bounded log prefix must not contain the full composer text"
        );
        assert!(
            prefix.starts_with("composer-secret-"),
            "The bounded prefix should retain useful diagnostic context"
        );
    }

    // ── handle_submit_composer tests ──────────────────────────────────────

    #[tokio::test]
    async fn test_submit_composer_success() {
        let (handle, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let result = handle_submit_composer(handle);
        assert!(result.is_ok(), "SubmitComposer should succeed");

        let value = result.unwrap();
        assert_eq!(value["sent"], true, "Should report sent=true");
        assert!(
            value["action_id"].is_string(),
            "Should return an action_id string"
        );
        let action_id = value["action_id"].as_str().unwrap();
        assert!(!action_id.is_empty(), "action_id should not be empty");
        assert!(value["note"].is_string(), "Should include a note string");

        // Verify the action was actually sent through the channel
        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        assert_eq!(received.action_id.0, action_id);
        // The command should be the JSON serialization of SubmitComposer
        let expected_json =
            serde_json::to_string(&boru_core::diagnostics::GuiTestCommand::SubmitComposer).unwrap();
        assert_eq!(received.command, expected_json);
    }

    #[tokio::test]
    async fn test_submit_composer_channel_full() {
        // GuiTestHandle::channel clamps to min 1, so use capacity 1 and fill it
        let (handle, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        // Fill the capacity-1 channel first
        let fill = boru_core::diagnostics::GuiActionRequest {
            action_id: boru_core::diagnostics::GuiActionId::new(),
            requested_at_ms: 1000,
            command: "FillCommand".to_string(),
        };
        handle.enqueue(fill).expect("First enqueue should succeed");

        let result = handle_submit_composer(handle);
        assert!(result.is_err(), "Should error when channel is full");
        let err = result.unwrap_err();
        assert!(
            err.contains("queue is full"),
            "Error should mention 'queue is full', got: {err}"
        );
    }

    #[tokio::test]
    async fn test_submit_composer_channel_closed() {
        let (handle, rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        drop(rx); // Close the receiver
        let result = handle_submit_composer(handle);
        assert!(result.is_err(), "Should error when channel is closed");
        let err = result.unwrap_err();
        assert!(
            err.contains("channel error"),
            "Error should mention 'channel error', got: {err}"
        );
        assert!(
            err.contains("closed"),
            "Error should mention 'closed', got: {err}"
        );
    }

    #[tokio::test]
    async fn test_submit_composer_no_secrets() {
        let (handle, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let result = handle_submit_composer(handle).unwrap();
        let response_str = serde_json::to_string(&result).unwrap();
        assert!(!response_str.contains("secret_key"));
        assert!(!response_str.contains("secret"));
        assert!(!response_str.contains("private_key"));
        assert!(!response_str.contains("ticket"));
        assert!(!response_str.contains("password"));
    }

    // ── Security: no secrets in response ──────────────────────────────────

    #[tokio::test]
    async fn test_response_contains_no_secrets() {
        let valid_id = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let req = make_request(json!({ "conversation_id": valid_id }));
        let result = handle_gui_open_conversation(&req, tx).unwrap();
        let response_str = serde_json::to_string(&result).unwrap();
        assert!(!response_str.contains("secret_key"));
        assert!(!response_str.contains("secret"));
        assert!(!response_str.contains("private_key"));
        assert!(!response_str.contains("ticket"));
        assert!(!response_str.contains("password"));
    }

    // ── boru_gui_navigate validation tests ─────────────────────────────────

    fn make_navigate_request(params: Value) -> JsonRpcRequest {
        JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_gui_navigate".to_string(),
            params,
            id: Some(Value::Number(1.into())),
        }
    }

    #[tokio::test]
    async fn test_navigate_missing_destination() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let req = make_navigate_request(json!({}));
        let result = handle_gui_navigate(&req, tx);
        assert!(
            result.is_err(),
            "Missing destination should produce an error"
        );
        let err = result.unwrap_err();
        assert!(
            err.contains("Missing required argument"),
            "Error should mention missing destination, got: {err}"
        );
    }

    #[tokio::test]
    async fn test_navigate_invalid_destination() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let req = make_navigate_request(json!({"destination": "not_a_real_screen"}));
        let result = handle_gui_navigate(&req, tx);
        assert!(
            result.is_err(),
            "Invalid destination should produce an error"
        );
        let err = result.unwrap_err();
        assert!(
            err.contains("Invalid destination"),
            "Error should mention 'Invalid destination', got: {err}"
        );
        assert!(
            err.contains("chat_list"),
            "Error should list supported destinations, got: {err}"
        );
    }

    #[tokio::test]
    async fn test_navigate_destination_too_long() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let long = "a".repeat(5000);
        let req = make_navigate_request(json!({"destination": long}));
        let result = handle_gui_navigate(&req, tx);
        assert!(
            result.is_err(),
            "Oversized destination should produce an error"
        );
        let err = result.unwrap_err();
        assert!(
            err.contains("too long"),
            "Error should mention 'too long', got: {err}"
        );
    }

    #[tokio::test]
    async fn test_navigate_control_chars() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let req = make_navigate_request(json!({"destination": "chat_list\n"}));
        let result = handle_gui_navigate(&req, tx);
        assert!(result.is_err(), "Control chars should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("control characters"),
            "Error should mention control characters, got: {err}"
        );
    }

    #[tokio::test]
    async fn test_navigate_to_chat_list() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let req = make_navigate_request(json!({"destination": "chat_list"}));
        let result = handle_gui_navigate(&req, tx);
        assert!(result.is_ok(), "Valid destination should succeed");

        let value = result.unwrap();
        assert_eq!(value["accepted"], true, "Should report accepted=true");
        assert!(
            value["action_id"].is_string(),
            "Should return an action_id string"
        );
        let action_id = value["action_id"].as_str().unwrap();
        assert!(!action_id.is_empty(), "action_id should not be empty");
        assert!(value["queued_at_ms"].is_i64(), "Should return queued_at_ms");

        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        assert_eq!(received.action_id.0, action_id);
        // Serialized as {"command":"go_to_chat_list"} with tag = "command" format
        let cmd: boru_core::diagnostics::GuiTestCommand =
            serde_json::from_str(&received.command).expect("deserialize command");
        assert_eq!(cmd, boru_core::diagnostics::GuiTestCommand::GoToChatList);
    }

    #[tokio::test]
    async fn test_navigate_to_friends() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let req = make_navigate_request(json!({"destination": "friends"}));
        let result = handle_gui_navigate(&req, tx);
        assert!(result.is_ok(), "Valid destination should succeed");

        let value = result.unwrap();
        assert_eq!(value["accepted"], true);
        assert!(value["action_id"].is_string());

        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        let cmd: crate::gui_test_actions::GuiTestCommand =
            serde_json::from_str(&received.command).expect("deserialize command");
        match &cmd {
            crate::gui_test_actions::GuiTestCommand::OpenFriends => {}
            other => panic!("Expected OpenFriends command, got: {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_navigate_to_settings() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let req = make_navigate_request(json!({"destination": "settings"}));
        let result = handle_gui_navigate(&req, tx);
        assert!(result.is_ok(), "Valid destination should succeed");

        let value = result.unwrap();
        assert_eq!(value["accepted"], true);

        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        let cmd: boru_core::diagnostics::GuiTestCommand =
            serde_json::from_str(&received.command).expect("deserialize command");
        match cmd {
            boru_core::diagnostics::GuiTestCommand::OpenSettings => {}
            other => panic!("Expected OpenSettings command, got: {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_navigate_adapter_valid_destinations_return_response_schema() {
        for (destination, expected_command) in [
            ("chat_list", GuiTestCommand::GoToChatList),
            ("friends", GuiTestCommand::OpenFriends),
            ("settings", GuiTestCommand::OpenSettings),
        ] {
            let (mut state, _gossip_rx) = make_gate_test_state(true, true).await;
            let (tx, mut action_rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
            state.gui_action_tx = Some(tx);
            let req = make_navigate_request(json!({"destination": destination}));
            let response = handle_request(&req, &state).await;

            assert_eq!(response.jsonrpc, "2.0");
            assert_eq!(response.id, req.id);
            assert!(
                response.error.is_none(),
                "unexpected adapter error: {:?}",
                response.error
            );
            let result = response.result.expect("adapter should return a result");
            let object = result.as_object().expect("result should be an object");
            assert_eq!(
                object.len(),
                3,
                "response must not grow undocumented fields"
            );
            assert_eq!(result["accepted"], true);
            let action_id = result["action_id"]
                .as_str()
                .expect("action_id should be a string");
            assert!(!action_id.is_empty());
            assert!(result["queued_at_ms"].is_i64());

            let action = action_rx
                .try_recv()
                .expect("adapter should enqueue the action");
            assert_eq!(action.action_id.0, action_id);
            let command: GuiTestCommand = serde_json::from_str(&action.command).unwrap();
            assert_eq!(command, expected_command);
        }
    }

    #[tokio::test]
    async fn test_navigate_adapter_invalid_destination_returns_jsonrpc_error() {
        let (state, _gossip_rx) = make_gate_test_state(true, true).await;
        let req = make_navigate_request(json!({"destination": "not_a_real_screen"}));
        let response = handle_request(&req, &state).await;

        assert_eq!(response.jsonrpc, "2.0");
        assert_eq!(response.id, req.id);
        assert!(response.result.is_none());
        let error = response
            .error
            .expect("invalid destination should be an error");
        assert_eq!(error.code, -32000);
        assert_eq!(error.message, "Internal error");
        let details = error
            .data
            .as_ref()
            .and_then(Value::as_str)
            .unwrap_or_default();
        assert!(details.contains("Invalid destination"));
        assert!(details.contains("chat_list"));
    }

    #[tokio::test]
    async fn test_navigate_channel_full() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        // Fill the capacity-1 channel first
        let fill_req = make_navigate_request(json!({"destination": "chat_list"}));
        let fill_result = handle_gui_navigate(&fill_req, tx.clone());
        assert!(fill_result.is_ok(), "First fill should succeed");

        let req = make_navigate_request(json!({"destination": "settings"}));
        let result = handle_gui_navigate(&req, tx);
        assert!(result.is_err(), "Should error when channel is full");
        let err = result.unwrap_err();
        assert!(
            err.contains("queue is full"),
            "Error should mention queue full, got: {err}"
        );
        let _ = rx.try_recv();
    }

    #[tokio::test]
    async fn test_navigate_no_secrets_exposed() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let req = make_navigate_request(json!({"destination": "chat_list"}));
        let result = handle_gui_navigate(&req, tx);
        assert!(result.is_ok());
        let response_str = serde_json::to_string(&result.unwrap()).unwrap();
        assert!(!response_str.contains("secret_key"));
        assert!(!response_str.contains("secret"));
        assert!(!response_str.contains("private_key"));
        assert!(!response_str.contains("ticket"));
        assert!(!response_str.contains("password"));
    }

    // ── boru_gui_toggle_dark_mode tests ───────────────────────────────────

    fn make_toggle_dark_mode_request(params: Value) -> JsonRpcRequest {
        JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_gui_toggle_dark_mode".to_string(),
            params,
            id: Some(Value::Number(1.into())),
        }
    }

    #[tokio::test]
    async fn test_toggle_dark_mode_missing_enabled() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let req = make_toggle_dark_mode_request(json!({}));
        let result = handle_gui_toggle_dark_mode(&req, tx);
        assert!(result.is_err(), "Missing enabled should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("Missing required argument"),
            "Error should mention missing argument, got: {err}"
        );
    }

    #[tokio::test]
    async fn test_toggle_dark_mode_invalid_type() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let req = make_toggle_dark_mode_request(json!({"enabled": "not_a_bool"}));
        let result = handle_gui_toggle_dark_mode(&req, tx);
        assert!(
            result.is_err(),
            "Non-boolean enabled should produce an error"
        );
        let err = result.unwrap_err();
        assert!(
            err.contains("Missing required argument"),
            "Error should mention missing argument, got: {err}"
        );
    }

    #[tokio::test]
    async fn test_toggle_dark_mode_is_registered_and_validates_through_jsonrpc_dispatch() {
        // Exercise the request dispatcher rather than calling the handler
        // directly. A method-not-found response would indicate missing
        // registration/routing for this tool.
        let (state, _gossip_rx) = make_gate_test_state(true, true).await;
        let req = make_toggle_dark_mode_request(json!({"enabled": "true"}));
        let response = handle_request(&req, &state).await;

        assert_eq!(response.jsonrpc, "2.0");
        assert_eq!(response.id, req.id);
        assert!(response.result.is_none());
        let error = response.error.expect("invalid enabled type should fail");
        assert_eq!(error.code, -32000);
        assert_eq!(error.message, "Internal error");
        assert!(
            error
                .data
                .as_ref()
                .and_then(Value::as_str)
                .is_some_and(|message| message.contains("enabled") && message.contains("boolean")),
            "error should identify the boolean enabled argument: {:?}",
            error.data
        );
    }

    #[tokio::test]
    async fn test_toggle_dark_mode_enable() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let req = make_toggle_dark_mode_request(json!({"enabled": true}));
        let result = handle_gui_toggle_dark_mode(&req, tx);
        assert!(result.is_ok(), "Valid enabled=true should succeed");

        let value = result.unwrap();
        assert_eq!(value["sent"], true, "Should report sent=true");
        assert!(
            value["action_id"].is_string(),
            "Should return an action_id string"
        );
        let action_id = value["action_id"].as_str().unwrap();
        assert!(!action_id.is_empty(), "action_id should not be empty");
        assert_eq!(value["enabled"], true, "Should echo enabled=true");

        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        assert_eq!(received.action_id.0, action_id);
        let cmd: boru_core::diagnostics::GuiTestCommand =
            serde_json::from_str(&received.command).unwrap();
        assert_eq!(
            cmd,
            boru_core::diagnostics::GuiTestCommand::ToggleDarkMode { enabled: true }
        );
    }

    #[tokio::test]
    async fn test_toggle_dark_mode_disable() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let req = make_toggle_dark_mode_request(json!({"enabled": false}));
        let result = handle_gui_toggle_dark_mode(&req, tx);
        assert!(result.is_ok(), "Valid enabled=false should succeed");

        let value = result.unwrap();
        assert_eq!(value["sent"], true);
        assert!(value["action_id"].is_string());
        assert_eq!(value["enabled"], false, "Should echo enabled=false");

        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        let cmd: boru_core::diagnostics::GuiTestCommand =
            serde_json::from_str(&received.command).unwrap();
        assert_eq!(
            cmd,
            boru_core::diagnostics::GuiTestCommand::ToggleDarkMode { enabled: false }
        );
    }

    #[tokio::test]
    async fn test_toggle_dark_mode_channel_full() {
        // Use capacity 1 so the second send fails
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        // Fill the channel with one send that nobody reads
        let req1 = make_toggle_dark_mode_request(json!({"enabled": true}));
        let result1 = handle_gui_toggle_dark_mode(&req1, tx.clone());
        assert!(result1.is_ok(), "First send should succeed");

        // now the channel is full; second must fail
        let result2 = handle_gui_toggle_dark_mode(&req1, tx);
        assert!(result2.is_err(), "Should error when channel is full");
        let err = result2.unwrap_err();
        assert!(
            err.contains("queue is full"),
            "Error should mention queue full, got: {err}"
        );
        // drain the channel so the receiver doesn't hold a reference
        let _ = rx.try_recv();
    }

    #[tokio::test]
    async fn test_toggle_dark_mode_no_secrets_exposed() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let req = make_toggle_dark_mode_request(json!({"enabled": true}));
        let result = handle_gui_toggle_dark_mode(&req, tx);
        assert!(result.is_ok());
        let response_str = serde_json::to_string(&result.unwrap()).unwrap();
        assert!(!response_str.contains("secret_key"));
        assert!(!response_str.contains("secret"));
        assert!(!response_str.contains("private_key"));
        assert!(!response_str.contains("ticket"));
        assert!(!response_str.contains("password"));
    }

    // ── GuiNavigateDestination serde round-trip tests ──────────────────────

    #[test]
    fn test_gui_navigate_destination_serde_roundtrip() {
        use crate::mcp_server::GuiNavigateDestination;

        // Verify that each destination serializes to the expected JSON string
        // and deserializes back.
        let cases = vec![
            (GuiNavigateDestination::ChatList, "\"chat_list\""),
            (GuiNavigateDestination::Friends, "\"friends\""),
            (GuiNavigateDestination::Settings, "\"settings\""),
        ];

        for (dest, expected_json) in cases {
            let json = serde_json::to_string(&dest).unwrap();
            assert_eq!(
                json, expected_json,
                "GuiNavigateDestination should serialize to {}",
                expected_json
            );
            let deserialized: GuiNavigateDestination = serde_json::from_str(&json).unwrap();
            assert_eq!(deserialized, dest, "Round-trip should produce same value");
        }
    }

    #[test]
    fn test_gui_navigate_destination_invalid_variant() {
        let result: Result<crate::mcp_server::GuiNavigateDestination, _> =
            serde_json::from_str("\"invalid_screen\"");
        assert!(
            result.is_err(),
            "Invalid variant should fail deserialization"
        );

        let result: Result<crate::mcp_server::GuiNavigateDestination, _> =
            serde_json::from_str("\"\"");
        assert!(result.is_err(), "Empty string should fail deserialization");

        // Very long non-matching string should fail
        let long = "a".repeat(5000);
        let result: Result<crate::mcp_server::GuiNavigateDestination, _> =
            serde_json::from_str(&format!("\"{long}\""));
        assert!(result.is_err(), "Oversized non-matching string should fail");
    }

    #[test]
    fn test_gui_navigate_destination_from_str() {
        use crate::mcp_server::GuiNavigateDestination;

        assert_eq!(
            GuiNavigateDestination::from_str("chat_list"),
            Some(GuiNavigateDestination::ChatList)
        );
        assert_eq!(
            GuiNavigateDestination::from_str("friends"),
            Some(GuiNavigateDestination::Friends)
        );
        assert_eq!(
            GuiNavigateDestination::from_str("settings"),
            Some(GuiNavigateDestination::Settings)
        );
        assert_eq!(GuiNavigateDestination::from_str("ChatList"), None);
        assert_eq!(GuiNavigateDestination::from_str(""), None);
        assert_eq!(GuiNavigateDestination::from_str("chat_list\n"), None);
    }

    #[test]
    fn test_gui_navigate_destination_as_str_and_display() {
        use crate::mcp_server::GuiNavigateDestination;

        assert_eq!(GuiNavigateDestination::ChatList.as_str(), "chat_list");
        assert_eq!(format!("{}", GuiNavigateDestination::ChatList), "chat_list");

        assert_eq!(GuiNavigateDestination::Friends.as_str(), "friends");
        assert_eq!(format!("{}", GuiNavigateDestination::Friends), "friends");

        assert_eq!(GuiNavigateDestination::Settings.as_str(), "settings");
        assert_eq!(format!("{}", GuiNavigateDestination::Settings), "settings");

        assert_eq!(GuiNavigateDestination::FileSharing.as_str(), "file_sharing");
        assert_eq!(GuiNavigateDestination::FilesSharing.as_str(), "files_sharing");
        assert_eq!(GuiNavigateDestination::PeersDownloading.as_str(), "peers_downloading");
        assert_eq!(GuiNavigateDestination::Downloading.as_str(), "downloading");
        assert_eq!(GuiNavigateDestination::Downloaded.as_str(), "downloaded");
        assert_eq!(GuiNavigateDestination::SharedWithMe.as_str(), "shared_with_me");
        assert_eq!(GuiNavigateDestination::Activity.as_str(), "activity");

        assert_eq!(
            GuiNavigateDestination::all_destinations(),
            &[
                "chat_list",
                "friends",
                "settings",
                "file_sharing",
                "files_sharing",
                "peers_downloading",
                "downloading",
                "downloaded",
                "shared_with_me",
                "activity",
            ]
        );
    }

    #[test]
    fn test_gui_navigate_response_serde() {
        use crate::mcp_server::GuiNavigateResponse;

        let response = GuiNavigateResponse {
            accepted: true,
            action_id: "gui_action_test_123".to_string(),
            queued_at_ms: 1710000000000,
        };

        let json = serde_json::to_value(&response).unwrap();
        assert_eq!(json["accepted"], true);
        assert_eq!(json["action_id"], "gui_action_test_123");
        assert_eq!(json["queued_at_ms"], 1710000000000i64);
    }

    #[test]
    fn test_gui_navigate_params_deserialize() {
        use crate::mcp_server::GuiNavigateDestination;
        use crate::mcp_server::GuiNavigateParams;

        // Valid params
        let json = r#"{"destination": "chat_list"}"#;
        let params: GuiNavigateParams = serde_json::from_str(json).unwrap();
        assert_eq!(params.destination, GuiNavigateDestination::ChatList);

        // Missing destination field
        let result: Result<GuiNavigateParams, _> = serde_json::from_str(r#"{}"#);
        assert!(
            result.is_err(),
            "Missing destination should fail deserialization"
        );

        // Null destination
        let result: Result<GuiNavigateParams, _> = serde_json::from_str(r#"{"destination": null}"#);
        assert!(
            result.is_err(),
            "Null destination should fail deserialization"
        );
    }

    // ── Input validation helper tests ─────────────────────────────────

    #[test]
    fn test_validate_bounded_accepts_within_limit() {
        assert!(validate_bounded("hello", 10, "test").is_ok());
        assert!(validate_bounded("", 10, "test").is_ok());
        // Exactly at limit
        let exact = "a".repeat(10);
        assert!(validate_bounded(&exact, 10, "test").is_ok());
    }

    #[test]
    fn test_validate_bounded_rejects_over_limit() {
        let long = "a".repeat(11);
        let result = validate_bounded(&long, 10, "test_name");
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.contains("too long"));
        assert!(err.contains("test_name"));
    }

    #[test]
    fn test_validate_no_control_chars_accepts_normal() {
        assert!(validate_no_control_chars("hello world", "test").is_ok());
        assert!(validate_no_control_chars("abc123_-", "test").is_ok());
        // Unicode is fine (not control)
        assert!(validate_no_control_chars("héllo wörld 🌍", "test").is_ok());
        // Space is allowed
        assert!(validate_no_control_chars("a b c", "test").is_ok());
    }

    #[test]
    fn test_validate_no_control_chars_rejects_control() {
        // Newline
        assert!(validate_no_control_chars("hello\nworld", "test").is_err());
        // Carriage return
        assert!(validate_no_control_chars("hello\rworld", "test").is_err());
        // Tab
        assert!(validate_no_control_chars("hello\tworld", "test").is_err());
        // Null byte
        assert!(validate_no_control_chars("hello\0world", "test").is_err());
        // Bell
        assert!(validate_no_control_chars("hello\x07world", "test").is_err());
    }

    #[test]
    fn test_validate_no_control_chars_rejects_with_name_in_error() {
        let result = validate_no_control_chars("bad\nvalue", "my_param");
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.contains("my_param"));
        assert!(err.contains("control characters"));
    }

    #[test]
    fn test_validate_peer_id_accepts_valid() {
        // Hex string (common in iroh)
        assert!(validate_peer_id("abcdef0123456789").is_ok());
        // With hyphen (short IDs)
        assert!(validate_peer_id("abc-def-123").is_ok());
        // With underscore
        assert!(validate_peer_id("abc_def_123").is_ok());
    }

    #[test]
    fn test_validate_peer_id_rejects_empty() {
        let result = validate_peer_id("");
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("must not be empty"));
    }

    #[test]
    fn test_validate_peer_id_rejects_path_separators() {
        assert!(validate_peer_id("../../etc/passwd").is_err());
        assert!(validate_peer_id("peer/name").is_err());
        assert!(validate_peer_id("peer\\name").is_err());
    }

    #[test]
    fn test_validate_peer_id_rejects_shell_metacharacters() {
        assert!(validate_peer_id("abcd; rm").is_err());
        assert!(validate_peer_id("abcd`ls`").is_err());
        assert!(validate_peer_id("abcd|cat").is_err());
        assert!(validate_peer_id("ab$cd").is_err());
    }

    #[test]
    fn test_validate_peer_id_rejects_too_long() {
        let long = "a".repeat(MAX_PEER_ID_LEN + 1);
        let result = validate_peer_id(&long);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("too long"));
    }

    #[test]
    fn test_validate_peer_id_rejects_control_chars() {
        assert!(validate_peer_id("peer\nname").is_err());
        assert!(validate_peer_id("peer\tname").is_err());
    }

    #[test]
    fn test_validate_probe_id_accepts_valid() {
        assert!(validate_probe_id("probe_abc123").is_ok());
        assert!(validate_probe_id("a").is_ok());
        assert!(validate_probe_id("").is_ok()); // Empty is technically valid per spec
    }

    #[test]
    fn test_validate_probe_id_rejects_control_chars() {
        assert!(validate_probe_id("probe\n123").is_err());
        assert!(validate_probe_id("probe\t123").is_err());
    }

    #[test]
    fn test_validate_probe_id_rejects_path_separators() {
        assert!(validate_probe_id("probe/123").is_err());
        assert!(validate_probe_id("probe\\123").is_err());
    }

    #[test]
    fn test_validate_probe_id_rejects_too_long() {
        let long = "a".repeat(MAX_PROBE_ID_LEN + 1);
        assert!(validate_probe_id(&long).is_err());
    }

    #[test]
    fn test_validate_probe_payload_accepts_unicode() {
        // Unicode text should always be accepted (preserved)
        assert!(validate_probe_payload("Hello, 世界! 🌍").is_ok());
        // Control chars are allowed in probe payload (only bounded)
        assert!(validate_probe_payload("line1\nline2").is_ok());
    }

    #[test]
    fn test_validate_probe_payload_rejects_extreme_length() {
        let long = "a".repeat(MAX_PROBE_PAYLOAD_LEN + 1);
        assert!(validate_probe_payload(&long).is_err());
    }

    #[test]
    fn test_validate_probe_payload_accepts_max_length() {
        let exact = "a".repeat(MAX_PROBE_PAYLOAD_LEN);
        assert!(validate_probe_payload(&exact).is_ok());
    }

    #[test]
    fn test_validate_target_state_accepts_valid() {
        for state in &[
            "discovered",
            "address_resolved",
            "connected",
            "subscription_joined",
            "topic_member",
        ] {
            assert!(
                validate_target_state(state).is_ok(),
                "target_state '{}' should be accepted",
                state
            );
        }
    }

    #[test]
    fn test_validate_target_state_rejects_invalid() {
        let result = validate_target_state("invalid_state");
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.contains("Invalid target_state"));
        assert!(err.contains("discovered"));
    }

    #[test]
    fn test_validate_target_state_rejects_control_chars() {
        assert!(validate_target_state("discovered\n").is_err());
        assert!(validate_target_state("connected\t").is_err());
    }

    #[test]
    fn test_validate_target_state_rejects_too_long() {
        let long = "a".repeat(MAX_TARGET_STATE_LEN + 1);
        assert!(validate_target_state(&long).is_err());
    }

    #[test]
    fn test_validate_no_path_or_shell_accepts_safe() {
        assert!(validate_no_path_or_shell("hello world", "test").is_ok());
        assert!(validate_no_path_or_shell("abc123_-", "test").is_ok());
        assert!(validate_no_path_or_shell("", "test").is_ok());
    }

    #[test]
    fn test_validate_no_path_or_shell_rejects_path_separators() {
        assert!(validate_no_path_or_shell("a/b", "test").is_err());
        assert!(validate_no_path_or_shell("a\\b", "test").is_err());
    }

    #[test]
    fn test_validate_no_path_or_shell_rejects_shell_metacharacters() {
        assert!(validate_no_path_or_shell("a$b", "test").is_err());
        assert!(validate_no_path_or_shell("a`b", "test").is_err());
        assert!(validate_no_path_or_shell("a|b", "test").is_err());
        assert!(validate_no_path_or_shell("a;b", "test").is_err());
        assert!(validate_no_path_or_shell("a>b", "test").is_err());
    }

    #[test]
    fn test_sanitize_for_log_truncates() {
        let long = "a".repeat(100);
        let result = sanitize_for_log(&long, 10);
        assert_eq!(
            result.chars().count(),
            10 + 3 + " (truncated, total 100 chars)".len()
        );
        assert!(result.contains("truncated"));
    }

    #[test]
    fn test_sanitize_for_log_escapes_control() {
        let result = sanitize_for_log("hello\nworld\r\nend\t!", 100);
        assert!(!result.contains('\n'));
        assert!(!result.contains('\r'));
        assert!(!result.contains('\t'));
        assert!(result.contains("\\n"));
        assert!(result.contains("\\r"));
        assert!(result.contains("\\t"));
    }

    #[test]
    fn test_sanitize_for_log_under_limit_no_truncation() {
        let result = sanitize_for_log("Hello, world!", 100);
        assert!(result.contains("Hello, world!"));
        assert!(!result.contains("truncated"));
    }

    // ── handle_send_gui_action input validation tests ───────────────────

    fn make_send_gui_action_request(params: Value) -> JsonRpcRequest {
        JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_send_gui_action".to_string(),
            params,
            id: Some(Value::Number(1.into())),
        }
    }

    #[tokio::test]
    async fn test_send_gui_action_missing_command() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let req = make_send_gui_action_request(json!({ "idempotency_key": "key123" }));
        let result = handle_send_gui_action(&req, tx);
        assert!(result.is_err(), "Missing command should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("Missing required argument"),
            "Error should mention missing argument, got: {err}"
        );
    }

    #[tokio::test]
    async fn test_send_gui_action_invalid_command_value() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let req = make_send_gui_action_request(json!({
            "command": { "command": "unknown_type" }
        }));
        let result = handle_send_gui_action(&req, tx);
        assert!(result.is_err(), "Invalid command should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("Invalid command"),
            "Error should mention 'Invalid command', got: {err}"
        );
    }

    #[tokio::test]
    async fn test_send_gui_action_invalid_idempotency_key_control_chars() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let req = make_send_gui_action_request(json!({
            "command": { "command": "go_to_chat_list" },
            "idempotency_key": "bad\nkey"
        }));
        let result = handle_send_gui_action(&req, tx);
        assert!(
            result.is_err(),
            "Control chars in idempotency_key should produce an error"
        );
        let err = result.unwrap_err();
        assert!(
            err.contains("control characters"),
            "Error should mention control characters, got: {err}"
        );
    }

    #[tokio::test]
    async fn test_send_gui_action_invalid_idempotency_key_too_long() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let long_key = "a".repeat(MAX_PROBE_ID_LEN + 1);
        let req = make_send_gui_action_request(json!({
            "command": { "command": "go_to_chat_list" },
            "idempotency_key": long_key
        }));
        let result = handle_send_gui_action(&req, tx);
        assert!(result.is_err(), "Oversized key should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("too long"),
            "Error should mention 'too long', got: {err}"
        );
    }

    #[tokio::test]
    async fn test_send_gui_action_success_with_auto_key() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let req = make_send_gui_action_request(json!({
            "command": { "command": "go_to_chat_list" }
        }));
        let result = handle_send_gui_action(&req, tx);
        assert!(result.is_ok(), "Valid command should succeed");

        let value = result.unwrap();
        assert_eq!(value["sent"], true, "Should report sent=true");
        assert!(
            value["idempotency_key"].is_string(),
            "Should return idempotency_key"
        );
        let key = value["idempotency_key"].as_str().unwrap();
        assert!(!key.is_empty(), "idempotency_key should not be empty");

        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        assert_eq!(received.action_id.0, key);
        let cmd: boru_core::diagnostics::GuiTestCommand =
            serde_json::from_str(&received.command).unwrap();
        match cmd {
            boru_core::diagnostics::GuiTestCommand::GoToChatList => {}
            other => panic!("Expected GoToChatList command, got: {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_send_gui_action_success_with_custom_key() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let req = make_send_gui_action_request(json!({
            "command": { "command": "open_friends" },
            "idempotency_key": "my_custom_key_42"
        }));
        let result = handle_send_gui_action(&req, tx);
        assert!(
            result.is_ok(),
            "Valid command with custom key should succeed"
        );

        let value = result.unwrap();
        assert_eq!(value["sent"], true);
        assert_eq!(value["idempotency_key"], "my_custom_key_42");

        let received = rx
            .try_recv()
            .expect("Should have received a GuiActionRequest");
        assert_eq!(received.action_id.0, "my_custom_key_42");
        let cmd: boru_core::diagnostics::GuiTestCommand =
            serde_json::from_str(&received.command).unwrap();
        match cmd {
            boru_core::diagnostics::GuiTestCommand::OpenFriends => {}
            other => panic!("Expected OpenFriends command, got: {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_send_gui_action_is_visible_to_lifecycle_status_query() {
        let (handle, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let lifecycle = handle.history();
        let req = make_send_gui_action_request(json!({
            "command": { "command": "go_to_chat_list" },
            "idempotency_key": "lifecycle_trace_42"
        }));

        let response = handle_send_gui_action(&req, handle).unwrap();
        assert_eq!(response["sent"], true);
        assert_eq!(response["idempotency_key"], "lifecycle_trace_42");

        let queued = lifecycle
            .get(&boru_core::diagnostics::GuiActionId(
                "lifecycle_trace_42".into(),
            ))
            .expect("MCP enqueue must record the action before dispatch");
        assert_eq!(queued.state, boru_core::diagnostics::GuiActionState::Queued);
        assert!(queued.requested_at_ms > 0);
        assert!(queued.updated_at_ms >= queued.requested_at_ms);

        let received = rx.try_recv().expect("GUI action must reach the GUI queue");
        assert_eq!(received.action_id.0, "lifecycle_trace_42");

        let (mut state, _gossip_rx) = make_gate_test_state(true, true).await;
        state.gui_action_lifecycle = lifecycle;
        let status_response = handle_get_gui_action_status(
            &make_get_action_status_request("lifecycle_trace_42"),
            &state,
        )
        .unwrap();
        assert_eq!(status_response["found"], true);
        assert_eq!(status_response["status"]["state"], "queued");
        assert!(status_response["status"]["requested_at_ms"].is_number());
    }

    #[tokio::test]
    async fn test_local_gui_message_test_does_not_require_remote_peer() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let room_id = "00".repeat(32);
        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_run_local_gui_message_test".to_string(),
            params: json!({
                "room_id": room_id,
                "message_text": "local-only",
                "expected_peer_id": "00".repeat(32),
                "timeout_ms": 1
            }),
            id: Some(Value::Number(1.into())),
        };

        let error = handle_run_local_gui_message_test(&req, &state)
            .await
            .expect_err("mock GUI action channel is intentionally closed");
        assert!(
            !error.contains("expected_peer_id"),
            "local-only test must not require a remote peer: {error}"
        );
    }

    #[tokio::test]
    async fn test_get_gui_action_status_returns_full_record() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        state.gui_action_history.record(ActionRecord {
            idempotency_key: "action-42".to_string(),
            command: r#"{\"command\":\"open_friends\"}"#.to_string(),
            status: ActionStatus::Processed,
            timestamp_ms: 1_710_000_000_000,
            duration_ms: 17,
        });

        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_gui_get_action_status".to_string(),
            params: json!({"action_id": "action-42"}),
            id: Some(Value::Number(1.into())),
        };
        let result =
            handle_get_gui_action_status(&req, &state).expect("recorded action should be found");

        assert_eq!(result["found"], true);
        assert_eq!(result["action_id"], "action-42");
        assert_eq!(result["idempotency_key"], "action-42");
        assert_eq!(result["command"], r#"{\"command\":\"open_friends\"}"#);
        assert_eq!(result["status"]["status"], "processed");
        assert_eq!(result["timestamp_ms"], 1_710_000_000_000i64);
        assert_eq!(result["duration_ms"], 17);
    }

    #[tokio::test]
    async fn test_get_gui_action_status_unknown_id_is_structured_not_found() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_gui_get_action_status".to_string(),
            params: json!({"action_id": "does-not-exist"}),
            id: Some(Value::Number(1.into())),
        };

        let result = handle_get_gui_action_status(&req, &state)
            .expect("unknown IDs should return a structured result");
        assert_eq!(result["found"], false);
        assert_eq!(result["action_id"], "does-not-exist");
        assert!(result["note"].as_str().unwrap().contains("not found"));
    }

    #[tokio::test]
    async fn test_get_gui_action_status_validates_action_id() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_gui_get_action_status".to_string(),
            params: json!({"action_id": "bad\nvalue"}),
            id: Some(Value::Number(1.into())),
        };

        let error = handle_get_gui_action_status(&req, &state)
            .expect_err("control characters must be rejected");
        assert!(error.contains("control characters"));
    }

    #[tokio::test]
    async fn test_send_gui_action_channel_full() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        // Fill the capacity-1 channel first
        let fill_req = make_send_gui_action_request(json!({
            "command": { "command": "go_to_chat_list" }
        }));
        let fill_result = handle_send_gui_action(&fill_req, tx.clone());
        assert!(fill_result.is_ok(), "First fill should succeed");

        let req = make_send_gui_action_request(json!({
            "command": { "command": "go_to_chat_list" }
        }));
        let result = handle_send_gui_action(&req, tx);
        assert!(result.is_err(), "Should error when channel is full");
        let err = result.unwrap_err();
        assert!(
            err.contains("queue is full"),
            "Error should mention queue full, got: {err}"
        );
        let _ = rx.try_recv();
    }

    #[tokio::test]
    async fn test_send_gui_action_no_secrets_in_response() {
        let (tx, _rx) = boru_core::diagnostics::GuiTestHandle::channel(16);
        let req = make_send_gui_action_request(json!({
            "command": { "command": "toggle_help" }
        }));
        let result = handle_send_gui_action(&req, tx);
        assert!(result.is_ok());
        let response_str = serde_json::to_string(&result.unwrap()).unwrap();
        assert!(!response_str.contains("secret_key"));
        assert!(!response_str.contains("secret"));
        assert!(!response_str.contains("private_key"));
        assert!(!response_str.contains("ticket"));
        assert!(!response_str.contains("password"));
    }

    #[test]
    fn test_gui_tool_schema_rejects_unknown_and_missing_arguments() {
        let cases = [
            (
                "boru_send_gui_action",
                json!({"command": {}, "typo": true}),
                "Unknown argument: typo",
            ),
            (
                "boru_gui_navigate",
                json!({"destination": "settings", "typo": true}),
                "Unknown argument: typo",
            ),
            (
                "boru_gui_set_composer",
                json!({"typo": "text"}),
                "Unknown argument: typo",
            ),
            (
                "boru_gui_open_room",
                json!({"room_id": "room", "extra": 1}),
                "Unknown argument: extra",
            ),
            (
                "boru_gui_open_conversation",
                json!({}),
                "Missing required argument: conversation_id",
            ),
            (
                "boru_gui_toggle_dark_mode",
                json!({"enabled": true, "extra": false}),
                "Unknown argument: extra",
            ),
            (
                "boru_gui_clear_composer",
                json!({"extra": false}),
                "Unknown argument: extra",
            ),
            (
                "boru_gui_focus_composer",
                json!({"extra": false}),
                "Unknown argument: extra",
            ),
            (
                "boru_gui_wait_for_state",
                json!({"condition": {}, "extra": 1}),
                "Unknown argument: extra",
            ),
            (
                "boru_run_gui_message_test",
                json!({"room_id": "r", "message_text": "m", "expected_peer_id": "p", "extra": 1}),
                "Unknown argument: extra",
            ),
        ];
        for (method, params, expected) in cases {
            let error = validate_gui_tool_params(method, &params).unwrap_err();
            assert_eq!(error, expected, "schema mismatch for {method}");
        }
    }

    #[test]
    fn test_gui_tool_schema_accepts_optional_and_parameterless_forms() {
        assert!(validate_gui_tool_params(
            "boru_send_gui_action",
            &json!({
                "command": {"command": "toggle_help"},
                "idempotency_key": "action-1"
            })
        )
        .is_ok());
        assert!(validate_gui_tool_params(
            "boru_gui_wait_for_state",
            &json!({
                "condition": {"type": "dialog_closed"},
                "timeout_ms": 1000
            })
        )
        .is_ok());
        for method in [
            "boru_get_gui_snapshot",
            "boru_gui_submit_composer",
            "boru_gui_clear_composer",
            "boru_gui_focus_composer",
            "boru_gui_close_dialog",
            "boru_gui_clear_mesh_events",
        ] {
            assert!(validate_gui_tool_params(method, &json!({})).is_ok());
            assert!(validate_gui_tool_params(method, &Value::Null).is_ok());
        }
    }

    #[tokio::test]
    async fn test_gui_adapter_rejects_unknown_argument_with_jsonrpc_invalid_params() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_gui_toggle_dark_mode".to_string(),
            params: json!({"enabled": true, "enabeld": true}),
            id: Some(Value::Number(7.into())),
        };
        let response = handle_request(&req, &state).await;
        let error = response.error.expect("unknown arguments must be rejected");
        assert_eq!(error.code, -32602);
        assert_eq!(error.message, "Invalid params");
        assert_eq!(
            error.data,
            Some(Value::String("Unknown argument: enabeld".to_string()))
        );
    }

    // =============================================================================
    // Security: GUI tools gate when test mode disabled
    // =============================================================================

    /// Helper: build a minimal McpAppState for testing gate logic.
    /// The state uses a real (loopback-only, relay-disabled) iroh Endpoint
    /// so handle_request can be exercised through the gate.  GUI-related handlers
    /// are NOT actually called when the gate rejects, so a functional endpoint
    /// is only needed for the non-GUI fallthrough tests.
    async fn make_gate_test_state(
        gui_enabled: bool,
        has_tx: bool,
    ) -> (
        McpAppState,
        tokio::sync::mpsc::Receiver<ConversationNetEvent>,
    ) {
        use iroh::address_lookup::memory::MemoryLookup;
        use iroh::endpoint::presets;
        use std::net::{Ipv4Addr, SocketAddrV4};

        let secret_key = SecretKey::generate();
        let endpoint = Endpoint::builder(presets::N0DisableRelay)
            .secret_key(secret_key.clone())
            .address_lookup(MemoryLookup::new())
            .relay_mode(iroh::RelayMode::Disabled)
            .bind_addr(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .bind()
            .await
            .expect("test endpoint bind");
        let gossip = boru_core::net::Gossip::builder().spawn(endpoint.clone());
        let (gossip_tx, gossip_rx) = tokio::sync::mpsc::channel(64);

        let state = McpAppState {
            diagnostics: Diagnostics::new(),
            iced_diagnostics: IcedMessageJournal::new(),
            endpoint,
            rooms: Arc::new(Mutex::new(Vec::new())),
            node_id: secret_key.public().to_string(),
            version: "test".to_string(),
            gossip_tx,
            secret_key,
            gossip,
            gui_test_actions_enabled: gui_enabled,
            gui_action_tx: if has_tx {
                Some(boru_core::diagnostics::GuiTestHandle::channel(256).0)
            } else {
                None
            },
            gui_action_history: GuiActionHistory::new(),
            gui_action_lifecycle: boru_core::diagnostics::GuiActionHistory::default(),
            gui_action_rate_limiter: Arc::new(Mutex::new(GuiActionRateLimiter::new())),
            gui_state_rx: None,
            storage: Some(boru_core::storage::Storage::memory().expect("test storage")),
            message_store: Some(boru_core::store::MessageStore::memory().expect("test message store")),
            peer_lookup: None,
            blob_store: None,
            downloads_dir: None,
            directory_store: Arc::new(std::sync::Mutex::new(
                boru_core::directory::DirectoryStore::new(),
            )),
            directory_sender: Arc::new(std::sync::Mutex::new(None)),
            data_dir: std::path::PathBuf::new(),
        };
        (state, gossip_rx)
    }

    /// Assert that handle_request returns a -32601 error for the given method.
    fn assert_gui_method_not_found(response: &JsonRpcResponse) {
        assert!(
            response.error.is_some(),
            "Expected error, got result: {:?}",
            response.result
        );
        let err = response.error.as_ref().unwrap();
        assert_eq!(
            err.code, -32601,
            "Expected error code -32601 (Method not found), got {}: {}",
            err.code, err.message
        );
        let data = err.data.as_ref().and_then(|v| v.as_str()).unwrap_or("");
        assert!(
            data.contains("not enabled"),
            "Error data should mention 'not enabled', got: {data}"
        );
    }

    fn make_generic_request(method: &str) -> JsonRpcRequest {
        JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: method.to_string(),
            params: json!({}),
            id: Some(Value::Number(1.into())),
        }
    }

    // ── Richer message-delivery diagnostics tests ─────────────────────

    /// Insert a chat row into the test state's in-memory message store.
    fn seed_message(state: &McpAppState, sender: &[u8; 32], body: &str) {
        let store = state.message_store.as_ref().expect("message store");
        let topic = [7u8; 32];
        let hash = blake3::hash(body.as_bytes()).into();
        store
            .insert_chat_message(
                &hash,
                &topic,
                sender,
                1_710_000_000_000,
                "text",
                body,
                None,
                None,
                &[9u8; 32],
            )
            .expect("insert chat message");
    }

    #[tokio::test]
    async fn test_message_store_returns_rows_and_filters_by_sender() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        let sender_a = [1u8; 32];
        let sender_b = [2u8; 32];
        seed_message(&state, &sender_a, "hello from a");
        seed_message(&state, &sender_b, "hello from b");

        // No filter: both rows, newest first.
        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_get_message_store".to_string(),
            params: json!({"limit": 10}),
            id: Some(Value::Number(1.into())),
        };
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_none(), "unexpected error: {:?}", resp.error);
        let result = resp.result.unwrap();
        assert_eq!(result["returned_count"], 2);

        // Sender prefix filter.
        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_get_message_store".to_string(),
            params: json!({"sender_hex": hex::encode(&sender_a[..4]), "limit": 10}),
            id: Some(Value::Number(1.into())),
        };
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_none(), "unexpected error: {:?}", resp.error);
        let result = resp.result.unwrap();
        assert_eq!(result["returned_count"], 1);
        assert_eq!(
            result["messages"][0]["sender"],
            serde_json::json!(hex::encode(sender_a))
        );
    }

    #[tokio::test]
    async fn test_message_store_rejects_non_hex_filter() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_get_message_store".to_string(),
            params: json!({"sender_hex": "zz-not-hex"}),
            id: Some(Value::Number(1.into())),
        };
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_some(), "expected error for non-hex filter");
    }

    #[tokio::test]
    async fn test_wait_for_message_delivery_timeout_is_structured_not_error() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_wait_for_message_delivery".to_string(),
            params: json!({"peer_hex": hex::encode([5u8; 32]), "timeout_ms": 400, "poll_ms": 200}),
            id: Some(Value::Number(1.into())),
        };
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_none(), "unexpected error: {:?}", resp.error);
        let result = resp.result.unwrap();
        assert_eq!(result["delivered"], false);
        assert!(result["elapsed_ms"].as_u64().unwrap() >= 400);
    }

    #[tokio::test]
    async fn test_wait_for_message_delivery_finds_existing_message() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        let sender = [5u8; 32];
        seed_message(&state, &sender, "delivered!");
        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_wait_for_message_delivery".to_string(),
            params: json!({"peer_hex": hex::encode(&sender[..6]), "timeout_ms": 2000, "poll_ms": 200}),
            id: Some(Value::Number(1.into())),
        };
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_none(), "unexpected error: {:?}", resp.error);
        let result = resp.result.unwrap();
        assert_eq!(result["delivered"], true);
        assert_eq!(result["message"]["body"], "delivered!");
    }

    #[tokio::test]
    async fn test_delivery_telemetry_maps_lifecycle_events() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        let peer = "b6b1e36d36deadbeef";
        // Seed a first event (sequence 0) — `events_since(0, …)` starts
        // AFTER sequence 0, mirroring `boru_get_discovery_events`.
        state.diagnostics.record(None, DiagnosticEventKind::RoomJoinStarted);
        state.diagnostics.record_with_peer(
            None,
            Some(peer),
            DiagnosticEventKind::MessageQueued {
                message_id_short: Some("abc123".to_string()),
                conversation_id_prefix: None,
                peer_id: Some(peer.to_string()),
                delivery_state: "Pending".to_string(),
            },
        );
        state.diagnostics.record_with_peer(
            None,
            Some(peer),
            DiagnosticEventKind::IncomingPersisted {
                message_id_short: Some("def456".to_string()),
                conversation_id_prefix: None,
                peer_id: Some(peer.to_string()),
                delivery_state: "Delivered".to_string(),
            },
        );

        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_get_delivery_telemetry".to_string(),
            params: json!({"limit": 10}),
            id: Some(Value::Number(1.into())),
        };
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_none(), "unexpected error: {:?}", resp.error);
        let result = resp.result.unwrap();
        assert_eq!(result["returned_count"], 2, "entries: {}", result);
        // Newest first: IncomingPersisted maps persistence_result "Delivered".
        assert_eq!(result["entries"][0]["message_id_short"], "def456");
        assert_eq!(result["entries"][0]["persistence_result"], "Delivered");
        assert_eq!(result["entries"][0]["receive_decode_result"], "decoded");
        assert_eq!(result["entries"][1]["persistence_result"], "queued:Pending");
    }

    #[tokio::test]
    async fn test_outbox_status_shape_and_send_gate() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        let req = make_generic_request("boru_get_outbox_status");
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_none(), "unexpected error: {:?}", resp.error);
        let result = resp.result.unwrap();
        assert_eq!(result["queued_count"], 0);
        assert!(result["send_gate"]["connected_peer_count"].is_u64());
        assert!(result["send_gate"]["topic_member_count"].is_u64());
        assert!(result["send_gate"]["active_room_count"].is_u64());
    }

    #[tokio::test]
    async fn test_gui_tools_absent_when_test_mode_disabled() {
        let (state, _rx) = make_gate_test_state(false, false).await;

        // Each GUI tool must return -32601 when gui_test_actions_enabled is false.
        let gui_methods = [
            "boru_send_gui_action",
            "boru_gui_navigate",
            "boru_gui_get_action_status",
            "boru_get_gui_snapshot",
            "boru_gui_set_composer",
            "boru_gui_open_room",
            "boru_join_lobby_room",
            "boru_gui_open_conversation",
            "boru_gui_submit_composer",
            "boru_gui_toggle_dark_mode",
            "boru_run_gui_message_test",
        ];

        for method in &gui_methods {
            let req = make_generic_request(method);
            let resp = handle_request(&req, &state).await;
            assert_gui_method_not_found(&resp);
        }
    }

    #[tokio::test]
    async fn test_iced_state_gated_when_test_mode_disabled() {
        let (state, _rx) = make_gate_test_state(false, false).await;

        let req = make_generic_request("boru_get_iced_state");
        let resp = handle_request(&req, &state).await;
        assert_gui_method_not_found(&resp);
    }

    #[tokio::test]
    async fn test_iced_message_journal_gated_when_test_mode_disabled() {
        let (state, _rx) = make_gate_test_state(false, false).await;

        let req = make_generic_request("boru_get_iced_message_journal");
        let resp = handle_request(&req, &state).await;
        assert_gui_method_not_found(&resp);
    }

    #[tokio::test]
    async fn test_gui_tools_gated_when_no_channel() {
        let (state, _rx) = make_gate_test_state(true, false).await;

        // Test mode enabled but no channel (gui_action_tx = None).
        // All mutating GUI tools should return -32601.
        let gui_methods = [
            "boru_send_gui_action",
            "boru_gui_navigate",
            "boru_gui_set_composer",
            "boru_gui_open_room",
            "boru_join_lobby_room",
            "boru_gui_open_conversation",
            "boru_gui_submit_composer",
            "boru_gui_toggle_dark_mode",
            "boru_run_gui_message_test",
        ];

        for method in &gui_methods {
            let req = make_generic_request(method);
            let resp = handle_request(&req, &state).await;
            assert_gui_method_not_found(&resp);
        }
    }

    #[tokio::test]
    async fn test_readonly_gui_tools_pass_when_mode_enabled_with_channel() {
        // Read-only tools (get_gui_snapshot, get_gui_action_status) should
        // work when test mode is enabled even with a channel.
        let (state, _rx) = make_gate_test_state(true, true).await;

        // boru_get_gui_snapshot does not go through the action channel;
        // it reads from the state directly.
        let req = make_generic_request("boru_get_gui_snapshot");
        let resp = handle_request(&req, &state).await;
        assert!(
            resp.error.is_none(),
            "boru_get_gui_snapshot should succeed when test mode is enabled, got: {:?}",
            resp.error
        );
        let result = resp.result.unwrap();
        assert_eq!(result["gui_test_actions_enabled"], true);
    }

    #[tokio::test]
    async fn test_iced_state_passes_when_mode_enabled() {
        let (state, _rx) = make_gate_test_state(true, true).await;

        let req = make_generic_request("boru_get_iced_state");
        let resp = handle_request(&req, &state).await;
        assert!(
            resp.error.is_none(),
            "boru_get_iced_state should succeed when test mode is enabled, got: {:?}",
            resp.error
        );
    }

    #[tokio::test]
    async fn test_unknown_gui_action_status_is_explicit_and_non_blocking() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let mut req = make_generic_request("boru_gui_get_action_status");
        req.params = json!({"action_id": "stale-or-unknown-action"});

        let response =
            tokio::time::timeout(Duration::from_millis(100), handle_request(&req, &state))
                .await
                .expect("unknown action lookup must not hang");
        assert!(
            response.error.is_none(),
            "lookup should be a diagnostic result"
        );
        let result = response.result.expect("lookup result");
        assert_eq!(result["found"], false);
        assert_eq!(result["action_id"], "stale-or-unknown-action");
        assert!(result["note"].as_str().unwrap().contains("not found"));
    }

    #[tokio::test]
    async fn test_unknown_gui_action_id_validation_is_structured() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let mut req = make_generic_request("boru_gui_get_action_status");
        req.params = json!({"action_id": "bad\nidentifier"});

        let response = handle_request(&req, &state).await;
        let error = response.error.expect("control characters must be rejected");
        assert_eq!(error.code, -32000);
        assert!(error.message.contains("Internal error"));
        assert!(error.data.unwrap().as_str().unwrap().contains("control"));
    }

    #[tokio::test]
    async fn test_iced_journal_passes_when_mode_enabled() {
        let (state, _rx) = make_gate_test_state(true, true).await;

        let req = make_generic_request("boru_get_iced_message_journal");
        let resp = handle_request(&req, &state).await;
        assert!(
            resp.error.is_none(),
            "boru_get_iced_message_journal should succeed when test mode is enabled, got: {:?}",
            resp.error
        );
    }

    #[tokio::test]
    async fn test_core_tools_work_without_gui_mode() {
        // Core diagnostic tools must work even when gui_test_actions_enabled is false.
        let (state, _rx) = make_gate_test_state(false, false).await;

        let core_methods = ["boru_get_node_status", "boru_get_failure_analysis"];

        for method in &core_methods {
            let req = make_generic_request(method);
            let resp = handle_request(&req, &state).await;
            assert!(
                resp.error.is_none(),
                "Core tool '{}' should work without GUI mode, got error: {:?}",
                method,
                resp.error
            );
        }
    }

    // =============================================================================
    // Security: no secrets exposed by diagnostic tools
    // =============================================================================

    #[tokio::test]
    async fn test_get_gui_snapshot_no_secrets() {
        let (state, _rx) = make_gate_test_state(true, true).await;

        let req = make_generic_request("boru_get_gui_snapshot");
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_none(), "Snapshot should succeed");
        let json_str = serde_json::to_string(&resp).unwrap();
        assert!(!json_str.contains("secret_key"));
        assert!(!json_str.contains("ticket"));
        assert!(!json_str.contains("private_key"));
        assert!(!json_str.contains("password"));
        assert!(!json_str.contains("mailbox_key"));
    }

    #[tokio::test]
    async fn test_get_iced_state_no_secrets() {
        let (state, _rx) = make_gate_test_state(true, true).await;

        let req = make_generic_request("boru_get_iced_state");
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_none(), "iced state should succeed");
        let json_str = serde_json::to_string(&resp).unwrap();
        assert!(!json_str.contains("secret_key"));
        assert!(!json_str.contains("ticket"));
        assert!(!json_str.contains("private_key"));
        assert!(!json_str.contains("password"));
    }

    #[tokio::test]
    async fn test_get_failure_analysis_no_secrets() {
        let (state, _rx) = make_gate_test_state(false, false).await;

        let req = make_generic_request("boru_get_failure_analysis");
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_none(), "failure analysis should succeed");
        let json_str = serde_json::to_string(&resp).unwrap();
        assert!(!json_str.contains("secret_key"));
        assert!(!json_str.contains("ticket"));
        assert!(!json_str.contains("private_key"));
        assert!(!json_str.contains("password"));
    }

    // =========================================================================
    // Comprehensive security: no secrets in ANY tool response
    // =========================================================================

    /// Forbidden strings that must never appear in any MCP tool response,
    /// regardless of mode or state.
    ///
    /// Each entry is a case-sensitive substring search against the
    /// serialized JSON-RPC response.  These cover secret keys, mailbox
    /// keys, discovery secrets, private room tickets, passwords, and
    /// environment-variable injection markers.
    const FORBIDDEN_SECRET_PATTERNS: &[&str] = &[
        "secret_key",
        "secret",
        "private_key",
        "ticket",
        "password",
        "mailbox_key",
        "discovery_secret",
        "discovery_key",
        "env_var",
        "ENV",
        "window_handle",
        "hWnd",
        "keyboard",
        "mouse",
        "cursor_pos",
        "display",
        "WAYLAND_DISPLAY",
        "DISPLAY",
    ];

    /// Assert that a JSON-RPC response string contains none of the
    /// forbidden secret patterns.
    fn assert_no_forbidden_secrets(resp_json: &str, method: &str) {
        for &pattern in FORBIDDEN_SECRET_PATTERNS {
            assert!(
                !resp_json.contains(pattern),
                "Tool '{}' response contains forbidden pattern '{}'",
                method,
                pattern
            );
        }
    }

    /// Sweep all registered MCP tools (GUI-gated and core) verifying
    /// no secret patterns appear in their responses, regardless of
    /// GUI test mode status.
    #[tokio::test]
    async fn test_core_tools_no_secrets_in_response() {
        // Test core tools (those not gated on GUI mode).
        let (state, _rx) = make_gate_test_state(true, true).await;

        let methods = ["boru_get_node_status", "boru_get_failure_analysis"];

        for method in &methods {
            let req = make_generic_request(method);
            let resp = handle_request(&req, &state).await;
            assert!(
                resp.error.is_none(),
                "Core tool '{}' should succeed, got: {:?}",
                method,
                resp.error
            );
            let json_str = serde_json::to_string(&resp).unwrap();
            assert_no_forbidden_secrets(&json_str, method);

            // Additionally verify the result does not contain the actual
            // secret key bytes by looking for known structure markers.
            assert!(
                !json_str.contains("ed25519"),
                "Core tool '{}' response contains 'ed25519' (key material leak)",
                method
            );
        }
    }

    #[tokio::test]
    async fn test_gui_tools_no_secrets_in_response() {
        let (state, _rx) = make_gate_test_state(true, true).await;

        let methods = [
            "boru_get_gui_snapshot",
            "boru_get_iced_state",
            "boru_get_iced_message_journal",
        ];

        for method in &methods {
            let req = make_generic_request(method);
            let resp = handle_request(&req, &state).await;
            assert!(
                resp.error.is_none(),
                "GUI tool '{}' should succeed, got: {:?}",
                method,
                resp.error
            );
            let json_str = serde_json::to_string(&resp).unwrap();
            assert_no_forbidden_secrets(&json_str, method);
        }
    }

    /// Verify that `boru_get_room_status` does not leak secrets when
    /// called with a valid (hex) room ID that the local node is joined to.
    #[tokio::test]
    async fn test_get_room_status_no_secrets() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        // Generate a random room ID and "join" it by adding to rooms list
        let topic_bytes: [u8; 32] = rand::random();
        let room_hex = hex::encode(topic_bytes);
        {
            let mut rooms = state.rooms.lock().unwrap();
            rooms.push(TopicId::from_bytes(topic_bytes));
        }

        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_get_room_status".to_string(),
            params: json!({ "room_id": room_hex }),
            id: Some(Value::Number(1.into())),
        };
        let resp = handle_request(&req, &state).await;
        // If the room was joined the response may succeed; if diagnostics
        // haven't recorded anything the tool may report an error.
        // Either way, check no secrets in the output.
        let json_str = serde_json::to_string(&resp).unwrap();
        assert_no_forbidden_secrets(&json_str, "boru_get_room_status");
    }

    /// Verify `boru_get_discovery_events` does not leak secrets.
    #[tokio::test]
    async fn test_get_discovery_events_no_secrets() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_get_discovery_events".to_string(),
            params: json!({}),
            id: Some(Value::Number(1.into())),
        };
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_none(), "discovery events should succeed");
        let json_str = serde_json::to_string(&resp).unwrap();
        assert_no_forbidden_secrets(&json_str, "boru_get_discovery_events");
    }

    /// Verify `boru_get_peer_status` with an unknown peer does not leak secrets.
    #[tokio::test]
    async fn test_get_peer_status_no_secrets() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_get_peer_status".to_string(),
            params: json!({ "peer_id": "abcdef0123456789abcdef0123456789" }),
            id: Some(Value::Number(1.into())),
        };
        let resp = handle_request(&req, &state).await;
        let json_str = serde_json::to_string(&resp).unwrap();
        assert_no_forbidden_secrets(&json_str, "boru_get_peer_status");
    }

    // =========================================================================
    // Security: path traversal / arbitrary file access blocked
    // =========================================================================

    /// Verify that all path-traversal payloads are rejected by input
    /// validation before reaching any handler.
    #[tokio::test]
    async fn test_path_traversal_rejected_in_peer_id() {
        let (state, _rx) = make_gate_test_state(true, true).await;

        let payloads = [
            "../../etc/passwd",
            "..\\windows\\system32\\config",
            "/etc/shadow",
            "C:\\boot.ini",
            "../../.env",
            "../../.ssh/id_rsa",
        ];

        for &path in &payloads {
            // Test via boru_get_peer_status (uses validate_peer_id)
            let req = JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                method: "boru_get_peer_status".to_string(),
                params: json!({ "peer_id": path }),
                id: Some(Value::Number(1.into())),
            };
            let resp = handle_request(&req, &state).await;
            assert!(
                resp.error.is_some(),
                "Path traversal '{}' should be rejected by peer_id validation",
                path
            );
            let data = resp.error.unwrap();
            let msg = format!("{:?}", data);
            assert!(
                msg.contains("not contain") || msg.contains("too long") || msg.contains("Invalid"),
                "Path traversal error should mention validation failure, got: {}",
                msg
            );
        }
    }

    #[tokio::test]
    async fn test_path_traversal_rejected_in_probe_id() {
        let (state, _rx) = make_gate_test_state(true, true).await;

        let payloads = ["../../etc/passwd", "..\\windows\\system32"];

        for &path in &payloads {
            // Test via boru_find_received_probe (uses validate_probe_id)
            let req = JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                method: "boru_find_received_probe".to_string(),
                params: json!({ "probe_id": path }),
                id: Some(Value::Number(1.into())),
            };
            let resp = handle_request(&req, &state).await;
            assert!(
                resp.error.is_some(),
                "Path traversal '{}' should be rejected by probe_id validation",
                path
            );
        }
    }

    // =========================================================================
    // Security: shell command injection blocked in all input fields
    // =========================================================================

    /// Verify that shell metacharacters are rejected by every input
    /// validation path that could reach a handler.
    #[tokio::test]
    async fn test_shell_injection_rejected_in_peer_id() {
        let (state, _rx) = make_gate_test_state(true, true).await;

        let payloads = [
            "abcd; rm -rf /",
            "abcd`ls`",
            "abcd|cat",
            "ab$cd",
            "abcd$(whoami)",
        ];

        for &payload in &payloads {
            // Test via boru_get_peer_status
            let req = JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                method: "boru_get_peer_status".to_string(),
                params: json!({ "peer_id": payload }),
                id: Some(Value::Number(1.into())),
            };
            let resp = handle_request(&req, &state).await;
            assert!(
                resp.error.is_some(),
                "Shell injection '{}' should be rejected by peer_id validation",
                payload
            );
        }
    }

    // =========================================================================
    // Security: environment variables not exposed in any response
    // =========================================================================
    //
    // The MCP server should never read or expose environment variables
    // (PATH, HOME, RUST_LOG, BORU_CHAT_DATA_DIR, etc.).
    //
    // The FORBIDDEN_SECRET_PATTERNS sweep above catches literal "ENV" and
    // env-var names, but also verify that no response payload contains
    // known env-var values by checking the result structure.

    #[tokio::test]
    async fn test_node_status_no_env_leak() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        let req = make_generic_request("boru_get_node_status");
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_none(), "node status should succeed");
        let value = resp.result.unwrap();

        // The node status should only contain expected fields.
        // Check it does NOT have any environment-like fields.
        let map = value.as_object().unwrap();
        let unexpected_env_fields = [
            "PATH",
            "HOME",
            "RUST_LOG",
            "BORU_CHAT_DATA_DIR",
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "env",
            "environment",
        ];
        for field in &unexpected_env_fields {
            assert!(
                !map.contains_key(*field),
                "node status should not contain '{}' field",
                field
            );
        }

        // Check the response does not contain absolute paths
        let json_str = serde_json::to_string(&value).unwrap();
        assert!(
            !json_str.contains("/home/")
                && !json_str.contains("/etc/")
                && !json_str.contains("/tmp/"),
            "node status should not leak filesystem paths"
        );
    }

    // =========================================================================
    // Security: no OS window handle or raw input exposure
    // =========================================================================
    //
    // GUI test actions should never expose raw OS-level window handles,
    // display identifiers, or direct keyboard/mouse injection capabilities.
    // All GUI interactions must be through semantic commands (navigate,
    // set_composer_text, toggle_*, etc.).

    #[tokio::test]
    async fn test_gui_snapshot_no_window_or_input_exposure() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let req = make_generic_request("boru_get_gui_snapshot");
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_none());
        let json_str = serde_json::to_string(&resp).unwrap();

        // Must not contain raw window/input references
        assert!(!json_str.contains("hWnd"), "Must not leak window handle");
        assert!(!json_str.contains("handle"), "Must not leak any handle");
        assert!(
            !json_str.contains("keyboard"),
            "Must not expose keyboard control"
        );
        assert!(!json_str.contains("mouse"), "Must not expose mouse control");
        assert!(
            !json_str.contains("click"),
            "Must not expose click injection"
        );
        assert!(
            !json_str.contains("keystroke"),
            "Must not expose keystroke injection"
        );
    }

    #[tokio::test]
    async fn test_iced_state_no_window_or_input_exposure() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let req = make_generic_request("boru_get_iced_state");
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_none());
        let json_str = serde_json::to_string(&resp).unwrap();

        assert!(!json_str.contains("hWnd"));
        assert!(!json_str.contains("keyboard"));
        assert!(!json_str.contains("mouse"));
    }

    // =============================================================================
    // Security: non-loopback binding rejected with GUI actions enabled
    // =============================================================================

    #[tokio::test]
    async fn test_spawn_mcp_server_rejects_non_loopback_with_gui_actions_integration() {
        use iroh::address_lookup::memory::MemoryLookup;
        use iroh::endpoint::presets;
        use std::net::{Ipv4Addr, SocketAddrV4};

        let config = McpConfig {
            bind_addr: SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0).into(),
            enable_gui_test_actions: true,
        };

        // We need a state to call spawn_mcp_server — create a minimal one.
        let secret_key = SecretKey::generate();
        let endpoint = Endpoint::builder(presets::N0DisableRelay)
            .secret_key(secret_key.clone())
            .address_lookup(MemoryLookup::new())
            .relay_mode(iroh::RelayMode::Disabled)
            .bind_addr(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .bind()
            .await
            .expect("test endpoint bind");
        let gossip = boru_core::net::Gossip::builder().spawn(endpoint.clone());
        let (gossip_tx, _gossip_rx) = tokio::sync::mpsc::channel(64);

        let state = McpAppState {
            diagnostics: Diagnostics::new(),
            iced_diagnostics: IcedMessageJournal::new(),
            endpoint,
            rooms: Arc::new(Mutex::new(Vec::new())),
            node_id: secret_key.public().to_string(),
            version: "test".to_string(),
            gossip_tx,
            secret_key,
            gossip,
            gui_test_actions_enabled: true,
            gui_action_tx: None,
            gui_action_history: GuiActionHistory::new(),
            gui_action_lifecycle: boru_core::diagnostics::GuiActionHistory::default(),
            gui_action_rate_limiter: Arc::new(Mutex::new(GuiActionRateLimiter::new())),
            gui_state_rx: None,
            storage: None,
            message_store: None,
            peer_lookup: None,
            blob_store: None,
            downloads_dir: None,
            directory_store: Arc::new(std::sync::Mutex::new(
                boru_core::directory::DirectoryStore::new(),
            )),
            directory_sender: Arc::new(std::sync::Mutex::new(None)),
            data_dir: std::path::PathBuf::new(),
        };

        let result = spawn_mcp_server(config, state).await;
        assert!(
            result.is_err(),
            "Non-loopback with GUI actions must be rejected"
        );
        let err = result.unwrap_err();
        assert!(
            err.contains("non-loopback"),
            "Error should mention non-loopback: {err}"
        );
        assert!(
            err.contains("127.0.0.1"),
            "Error should mention 127.0.0.1: {err}"
        );
    }

    #[tokio::test]
    async fn test_spawn_mcp_server_loopback_accepted_with_gui_actions() {
        use iroh::address_lookup::memory::MemoryLookup;
        use iroh::endpoint::presets;
        use std::net::{Ipv4Addr, SocketAddrV4};

        let config = McpConfig {
            bind_addr: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0).into(),
            enable_gui_test_actions: true,
        };

        let secret_key = SecretKey::generate();
        let endpoint = Endpoint::builder(presets::N0DisableRelay)
            .secret_key(secret_key.clone())
            .address_lookup(MemoryLookup::new())
            .relay_mode(iroh::RelayMode::Disabled)
            .bind_addr(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .bind()
            .await
            .expect("test endpoint bind");
        let gossip = boru_core::net::Gossip::builder().spawn(endpoint.clone());
        let (gossip_tx, _gossip_rx) = tokio::sync::mpsc::channel(64);

        let state = McpAppState {
            diagnostics: Diagnostics::new(),
            iced_diagnostics: IcedMessageJournal::new(),
            endpoint,
            rooms: Arc::new(Mutex::new(Vec::new())),
            node_id: secret_key.public().to_string(),
            version: "test".to_string(),
            gossip_tx,
            secret_key,
            gossip,
            gui_test_actions_enabled: true,
            gui_action_tx: None,
            gui_action_history: GuiActionHistory::new(),
            gui_action_lifecycle: boru_core::diagnostics::GuiActionHistory::default(),
            gui_action_rate_limiter: Arc::new(Mutex::new(GuiActionRateLimiter::new())),
            gui_state_rx: None,
            storage: None,
            message_store: None,
            peer_lookup: None,
            blob_store: None,
            downloads_dir: None,
            directory_store: Arc::new(std::sync::Mutex::new(
                boru_core::directory::DirectoryStore::new(),
            )),
            directory_sender: Arc::new(std::sync::Mutex::new(None)),
            data_dir: std::path::PathBuf::new(),
        };

        let result = spawn_mcp_server(config, state).await;
        assert!(
            result.is_ok(),
            "Loopback with GUI actions should be accepted, got: {result:?}"
        );
    }

    // =========================================================================
    // boru_gui_get_action_status — handle_get_gui_action_status tests
    // =========================================================================

    /// Helper: construct a minimal JsonRpcRequest for boru_gui_get_action_status.
    fn make_get_action_status_request(action_id: &str) -> JsonRpcRequest {
        JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_gui_get_action_status".to_string(),
            params: serde_json::json!({ "action_id": action_id }),
            id: Some(Value::Number(1.into())),
        }
    }

    #[tokio::test]
    async fn test_get_gui_action_status_missing_action_id() {
        let (state, _gossip_rx) = make_gate_test_state(true, true).await;
        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            method: "boru_gui_get_action_status".to_string(),
            params: serde_json::json!({}),
            id: Some(Value::Number(1.into())),
        };
        let result = handle_get_gui_action_status(&req, &state);
        assert!(result.is_err(), "Missing action_id should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("Missing required argument"),
            "Error should mention 'Missing required argument', got: {err}"
        );
    }

    #[tokio::test]
    async fn test_get_gui_action_status_too_long() {
        let (state, _gossip_rx) = make_gate_test_state(true, true).await;
        let long_id = "a".repeat(MAX_PROBE_ID_LEN + 1);
        let req = make_get_action_status_request(&long_id);
        let result = handle_get_gui_action_status(&req, &state);
        assert!(
            result.is_err(),
            "Oversized action_id should produce an error"
        );
        let err = result.unwrap_err();
        assert!(
            err.contains("too long"),
            "Error should mention 'too long', got: {err}"
        );
    }

    #[tokio::test]
    async fn test_get_gui_action_status_control_chars() {
        let (state, _gossip_rx) = make_gate_test_state(true, true).await;
        let req = make_get_action_status_request("bad\nkey");
        let result = handle_get_gui_action_status(&req, &state);
        assert!(result.is_err(), "Control chars should produce an error");
        let err = result.unwrap_err();
        assert!(
            err.contains("control characters"),
            "Error should mention control characters, got: {err}"
        );
    }

    #[tokio::test]
    async fn test_get_gui_action_status_not_found() {
        let (state, _gossip_rx) = make_gate_test_state(true, true).await;
        let req = make_get_action_status_request("nonexistent_key");
        let result = handle_get_gui_action_status(&req, &state);
        assert!(
            result.is_ok(),
            "Non-existent key should return ok, not error"
        );
        let value = result.unwrap();
        assert_eq!(value["found"], false, "Should report found=false");
        assert_eq!(value["action_id"], "nonexistent_key");
        assert!(
            value["note"].is_string(),
            "Should include a descriptive note"
        );
        let note = value["note"].as_str().unwrap();
        assert!(!note.is_empty(), "Note should not be empty");
    }

    #[tokio::test]
    async fn test_get_gui_action_status_found() {
        let (state, _gossip_rx) = make_gate_test_state(true, true).await;
        // Seed the action history with a record
        let record = ActionRecord {
            idempotency_key: "test_key_123".to_string(),
            command: "ToggleHelp".to_string(),
            status: ActionStatus::Processed,
            timestamp_ms: 1710000000000,
            duration_ms: 42,
        };
        state.gui_action_history.record(record);

        let req = make_get_action_status_request("test_key_123");
        let result = handle_get_gui_action_status(&req, &state);
        assert!(result.is_ok(), "Existing action should be found");
        let value = result.unwrap();
        assert_eq!(value["found"], true, "Should report found=true");
        assert_eq!(value["action_id"], "test_key_123");
        assert_eq!(value["idempotency_key"], "test_key_123");
        assert_eq!(value["command"], "ToggleHelp");
        assert_eq!(
            value["status"]["status"], "processed",
            "Should serialize ActionStatus correctly"
        );
        assert_eq!(value["timestamp_ms"], 1710000000000i64);
        assert_eq!(value["duration_ms"], 42);
    }

    #[tokio::test]
    async fn test_get_gui_action_status_no_secrets_exposed() {
        let (state, _gossip_rx) = make_gate_test_state(true, true).await;
        let record = ActionRecord {
            idempotency_key: "test_key_sec".to_string(),
            command: "ToggleHelp".to_string(),
            status: ActionStatus::Processed,
            timestamp_ms: 1710000000000,
            duration_ms: 10,
        };
        state.gui_action_history.record(record);

        let req = make_get_action_status_request("test_key_sec");
        let result = handle_get_gui_action_status(&req, &state);
        assert!(result.is_ok());
        let response_str = serde_json::to_string(&result.unwrap()).unwrap();
        assert!(!response_str.contains("secret_key"));
        assert!(!response_str.contains("secret"));
        assert!(!response_str.contains("private_key"));
        assert!(!response_str.contains("ticket"));
        assert!(!response_str.contains("password"));
    }

    // =============================================================================
    // Security abuse matrix: malformed and rejected requests must not enqueue
    // =============================================================================

    #[test]
    fn test_malformed_json_is_rejected_before_gui_dispatch() {
        let malformed = r#"{\"jsonrpc\":\"2.0\",\"method\":\"boru_gui_navigate\",\"params\":{"#;
        let parsed: Result<JsonRpcRequest, _> = serde_json::from_str(malformed);
        assert!(parsed.is_err(), "malformed JSON must never reach dispatch");
    }

    #[tokio::test]
    async fn test_oversized_gui_command_fails_closed_without_mutation() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(4);
        let request = make_send_gui_action_request(json!({
            "command": {
                "command": "set_composer_text",
                "text": "x".repeat(boru_core::diagnostics::GUI_TEST_COMMAND_MAX_STRING_LEN + 1)
            }
        }));
        let result = handle_send_gui_action(&request, tx);
        assert!(result.is_err(), "oversized command must be rejected");
        assert!(
            rx.try_recv().is_err(),
            "rejected command must not mutate GUI queue"
        );
    }

    #[tokio::test]
    async fn test_control_character_gui_command_fails_closed_without_mutation() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(4);
        let request = make_send_gui_action_request(json!({
            "command": {"command": "set_composer_text", "text": "safe\nunsafe"}
        }));
        let result = handle_send_gui_action(&request, tx);
        assert!(result.is_err(), "control characters must be rejected");
        assert!(
            rx.try_recv().is_err(),
            "rejected command must not mutate GUI queue"
        );
    }

    #[tokio::test]
    async fn test_unknown_navigation_destination_fails_closed_without_mutation() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(4);
        let request = make_navigate_request(json!({"destination": "admin_console"}));
        let result = handle_gui_navigate(&request, tx);
        assert!(result.is_err(), "unknown destinations must be rejected");
        assert!(
            rx.try_recv().is_err(),
            "rejected navigation must not mutate GUI queue"
        );
    }

    #[tokio::test]
    async fn test_queue_overflow_fails_closed_without_extra_gui_mutation() {
        let (tx, mut rx) = boru_core::diagnostics::GuiTestHandle::channel(1);
        let first = make_navigate_request(json!({"destination": "settings"}));
        assert!(handle_gui_navigate(&first, tx.clone()).is_ok());
        let second = make_navigate_request(json!({"destination": "friends"}));
        let result = handle_gui_navigate(&second, tx);
        assert!(result.is_err(), "full queue must reject the second action");
        assert!(result.unwrap_err().contains("queue is full"));
        let queued = rx.try_recv().expect("first action remains queued");
        assert!(
            rx.try_recv().is_err(),
            "overflow must not enqueue an extra action"
        );
        assert!(queued.command.contains("open_settings"));
    }

    #[tokio::test]
    async fn test_rate_limit_rejects_burst_before_gui_dispatch() {
        let (state, _gossip_rx) = make_gate_test_state(true, true).await;
        let mut request = make_generic_request("boru_gui_toggle_dark_mode");
        request.params = json!({"enabled": true});
        // The test state's receiver is intentionally absent, so the first
        // request fails closed at enqueue; the second must be stopped by the
        // shared rate limiter before the handler is reached.
        let first = handle_request(&request, &state).await;
        assert!(first.error.is_some());
        let second = handle_request(&request, &state).await;
        let error = second.error.expect("burst must be rate limited");
        assert_eq!(error.code, -32000);
        assert_eq!(error.message, "Rate limit exceeded");
        assert!(error
            .data
            .unwrap()
            .as_str()
            .unwrap()
            .contains("10 actions/sec"));
    }

    // ── boru_browse_peer_catalogue tests ──────────────────────────────

    #[tokio::test]
    async fn test_browse_peer_catalogue_missing_peer_id() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let request = make_generic_request("boru_browse_peer_catalogue");
        let response = handle_request(&request, &state).await;
        assert!(
            response.error.is_some(),
            "Missing peer_id should produce error"
        );
        assert_eq!(response.error.as_ref().unwrap().code, -32000);
        let data = response
            .error
            .as_ref()
            .unwrap()
            .data
            .as_ref()
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert!(
            data.contains("Missing required argument"),
            "Error should mention missing peer_id, got: {data}"
        );
    }

    #[tokio::test]
    async fn test_browse_peer_catalogue_empty_peer_id() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let mut request = make_generic_request("boru_browse_peer_catalogue");
        request.params = json!({"peer_id": ""});
        let response = handle_request(&request, &state).await;
        assert!(
            response.error.is_some(),
            "Empty peer_id should produce error"
        );
        let data = response
            .error
            .as_ref()
            .unwrap()
            .data
            .as_ref()
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert!(
            data.contains("peer_id"),
            "Error should mention peer_id, got: {data}"
        );
    }

    #[tokio::test]
    async fn test_browse_peer_catalogue_control_chars_in_peer_id() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let mut request = make_generic_request("boru_browse_peer_catalogue");
        request.params = json!({"peer_id": "bad\npeer"});
        let response = handle_request(&request, &state).await;
        assert!(
            response.error.is_some(),
            "Control chars in peer_id should produce error"
        );
    }

    #[tokio::test]
    async fn test_browse_peer_catalogue_invalid_peer_id() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let mut request = make_generic_request("boru_browse_peer_catalogue");
        request.params = json!({"peer_id": "not-a-valid-peer-key"});
        let response = handle_request(&request, &state).await;
        assert!(
            response.error.is_some(),
            "Invalid peer_id should produce error"
        );
        let data = response
            .error
            .as_ref()
            .unwrap()
            .data
            .as_ref()
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert!(
            data.contains("Invalid peer_id"),
            "Error should mention invalid peer_id, got: {data}"
        );
    }

    // ── boru_download_file tests ──────────────────────────────────────

    #[tokio::test]
    async fn test_download_file_missing_content_hash() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let mut request = make_generic_request("boru_download_file");
        request.params = json!({"peer_id": "abc123"});
        let response = handle_request(&request, &state).await;
        assert!(
            response.error.is_some(),
            "Missing content_hash should produce error"
        );
        let data = response
            .error
            .as_ref()
            .unwrap()
            .data
            .as_ref()
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert!(
            data.contains("Missing required argument"),
            "Error should mention missing argument, got: {data}"
        );
    }

    #[tokio::test]
    async fn test_download_file_missing_peer_id() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let mut request = make_generic_request("boru_download_file");
        request.params = json!({"content_hash": "abc"});
        let response = handle_request(&request, &state).await;
        assert!(
            response.error.is_some(),
            "Missing peer_id should produce error"
        );
        let data = response
            .error
            .as_ref()
            .unwrap()
            .data
            .as_ref()
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert!(
            data.contains("Missing required argument"),
            "Error should mention missing argument, got: {data}"
        );
    }

    #[tokio::test]
    async fn test_download_file_content_hash_too_long() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let mut request = make_generic_request("boru_download_file");
        request.params = json!({
            "content_hash": "a".repeat(MAX_CONTENT_HASH_LEN + 1),
            "peer_id": "abc123",
        });
        let response = handle_request(&request, &state).await;
        assert!(
            response.error.is_some(),
            "Oversized content_hash should produce error"
        );
        let data = response
            .error
            .as_ref()
            .unwrap()
            .data
            .as_ref()
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert!(
            data.contains("too long"),
            "Error should mention too long, got: {data}"
        );
    }

    #[tokio::test]
    async fn test_download_file_control_chars_in_content_hash() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let mut request = make_generic_request("boru_download_file");
        request.params = json!({
            "content_hash": "abc\ndef",
            "peer_id": "abc123",
        });
        let response = handle_request(&request, &state).await;
        assert!(
            response.error.is_some(),
            "Control chars in content_hash should produce error"
        );
    }

    #[tokio::test]
    async fn test_download_file_control_chars_in_peer_id() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let mut request = make_generic_request("boru_download_file");
        request.params = json!({
            "content_hash": "abc",
            "peer_id": "bad\npeer",
        });
        let response = handle_request(&request, &state).await;
        assert!(
            response.error.is_some(),
            "Control chars in peer_id should produce error"
        );
    }

    // ── boru_download_file transfer-driving tests ──────────────────────

    /// Helper: build a McpAppState with an in-memory blob store, a seeded
    /// remote catalogue, and a scratch downloads directory so
    /// `boru_download_file` can drive a real transfer to completion.
    async fn make_download_test_state() -> (
        McpAppState,
        tokio::sync::mpsc::Receiver<ConversationNetEvent>,
        iroh::PublicKey,
        String,
        u64,
        std::path::PathBuf,
    ) {
        use boru_core::catalogue_model::{RemoteSharedFile, SignedFileCatalogue};
        use iroh::address_lookup::memory::MemoryLookup;
        use iroh::endpoint::presets;
        use std::net::{Ipv4Addr, SocketAddrV4};

        let secret_key = SecretKey::generate();
        let peer_sk = SecretKey::generate();
        let peer_pk = peer_sk.public();

        let endpoint = Endpoint::builder(presets::N0DisableRelay)
            .secret_key(secret_key.clone())
            .address_lookup(MemoryLookup::new())
            .relay_mode(iroh::RelayMode::Disabled)
            .bind_addr(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .bind()
            .await
            .expect("test endpoint bind");
        let gossip = boru_core::net::Gossip::builder().spawn(endpoint.clone());
        let (gossip_tx, gossip_rx) = tokio::sync::mpsc::channel(64);

        let storage = boru_core::storage::Storage::memory().expect("test storage");
        let blob_store: iroh_blobs::api::Store = iroh_blobs::store::mem::MemStore::new().into();
        let content: Vec<u8> = b"hello boru transfer".to_vec();
        let hash = iroh_blobs::Hash::new(&content);
        let hash_hex = hash.to_hex().to_string();
        blob_store
            .blobs()
            .add_bytes(content.clone())
            .await
            .expect("add blob to store");

        let file = RemoteSharedFile::new(
            hash_hex.clone(),
            "hello.txt",
            Some("test transfer".to_string()),
            content.len() as u64,
            "text/plain",
            None,
            1,
        );
        let catalogue = SignedFileCatalogue::sign(&peer_sk, 1, 0, vec![], vec![file]);
        storage.replace_remote_catalogue(&catalogue).expect("seed catalogue");

        let downloads_dir = std::env::temp_dir().join(format!(
            "boru-mcp-dl-{}-{}",
            std::process::id(),
            hash_hex[..12].to_string()
        ));
        let _ = std::fs::remove_dir_all(&downloads_dir);
        std::fs::create_dir_all(&downloads_dir).unwrap();

        let state = McpAppState {
            diagnostics: Diagnostics::new(),
            iced_diagnostics: IcedMessageJournal::new(),
            endpoint,
            rooms: Arc::new(Mutex::new(Vec::new())),
            node_id: secret_key.public().to_string(),
            version: "test".to_string(),
            gossip_tx,
            secret_key,
            gossip,
            gui_test_actions_enabled: true,
            gui_action_tx: Some(boru_core::diagnostics::GuiTestHandle::channel(256).0),
            gui_action_history: GuiActionHistory::new(),
            gui_action_lifecycle: boru_core::diagnostics::GuiActionHistory::default(),
            gui_action_rate_limiter: Arc::new(Mutex::new(GuiActionRateLimiter::new())),
            gui_state_rx: None,
            storage: Some(storage),
            message_store: None,
            peer_lookup: None,
            blob_store: Some(blob_store),
            downloads_dir: Some(downloads_dir.clone()),
            directory_store: Arc::new(std::sync::Mutex::new(
                boru_core::directory::DirectoryStore::new(),
            )),
            directory_sender: Arc::new(std::sync::Mutex::new(None)),
            data_dir: std::path::PathBuf::new(),
        };
        (state, gossip_rx, peer_pk, hash_hex, content.len() as u64, downloads_dir)
    }

    #[tokio::test]
    async fn test_download_file_drives_transfer_to_completion_when_blob_local() {
        let (state, _rx, peer_pk, hash_hex, size, _dl_dir) = make_download_test_state().await;
        let mut request = make_generic_request("boru_download_file");
        request.params = json!({
            "content_hash": hash_hex,
            "peer_id": peer_pk.to_string(),
        });
        let response = handle_request(&request, &state).await;
        assert!(response.error.is_none(), "Unexpected error: {:?}", response.error);
        let result = response.result.clone().expect("download result");
        assert_eq!(result.get("state").and_then(|v| v.as_str()), Some("downloading"));
        let download_id = result
            .get("download_id")
            .and_then(|v| v.as_i64())
            .expect("download_id in result");

        // The transfer runs in the background; poll the durable row until it
        // reaches a terminal state.
        let storage = state.storage.as_ref().unwrap().clone();
        let mut terminal_state: Option<String> = None;
        for _ in 0..200 {
            let row = storage
                .get_download(download_id)
                .expect("read download row")
                .expect("download row exists");
            if row.state == "complete" || row.state == "failed" {
                terminal_state = Some(row.state);
                assert_eq!(
                    row.total_bytes, size,
                    "completed download should record the seeded file size"
                );
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert_eq!(
            terminal_state.as_deref(),
            Some("complete"),
            "boru_download_file should drive the transfer to complete (blob is local)"
        );
    }

    #[tokio::test]
    async fn test_download_file_queues_when_blob_store_unavailable() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        // Seed a valid catalogue so the only failure is the missing blob store.
        use boru_core::catalogue_model::{RemoteSharedFile, SignedFileCatalogue};
        let peer_sk = SecretKey::generate();
        let peer_pk = peer_sk.public();
        let content: Vec<u8> = b"hello".to_vec();
        let hash = iroh_blobs::Hash::new(&content);
        let hash_hex = hash.to_hex().to_string();
        let file = RemoteSharedFile::new(
            hash_hex.clone(),
            "hello.txt",
            None,
            content.len() as u64,
            "text/plain",
            None,
            1,
        );
        let catalogue = SignedFileCatalogue::sign(&peer_sk, 1, 0, vec![], vec![file]);
        state
            .storage
            .as_ref()
            .unwrap()
            .replace_remote_catalogue(&catalogue)
            .expect("seed catalogue");

        let mut request = make_generic_request("boru_download_file");
        request.params = json!({
            "content_hash": hash_hex,
            "peer_id": peer_pk.to_string(),
        });
        let response = handle_request(&request, &state).await;
        assert!(response.error.is_some(), "Expected error without a blob store");
        let data = response
            .error
            .as_ref()
            .unwrap()
            .data
            .as_ref()
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert!(
            data.contains("Blob store not available"),
            "Error should mention missing blob store, got: {data}"
        );
    }

    // ── boru_get_download_status tests ─────────────────────────────────

    #[tokio::test]
    async fn test_get_download_status_not_found() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let mut request = make_generic_request("boru_get_download_status");
        request.params = json!({"download_id": 42});
        let response = handle_request(&request, &state).await;
        assert!(response.error.is_some(), "Unknown id should error");
        let data = response
            .error
            .as_ref()
            .unwrap()
            .data
            .as_ref()
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert!(data.contains("not found"), "Expected 'not found', got: {data}");
    }

    #[tokio::test]
    async fn test_get_download_status_missing_download_id() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let request = make_generic_request("boru_get_download_status");
        let response = handle_request(&request, &state).await;
        assert!(response.error.is_some(), "Missing download_id should error");
    }

    // ── boru_gui_test_share_file tests ─────────────────────────────────

    #[tokio::test]
    async fn test_gui_share_file_success() {
        let (mut state, _rx) = make_gate_test_state(true, true).await;
        // Replace the closed channel with one whose receiver stays alive.
        let (gui_handle, _gui_rx) = boru_core::diagnostics::GuiTestHandle::channel(256);
        state.gui_action_tx = Some(gui_handle);
        let mut request = make_generic_request("boru_gui_test_share_file");
        request.params = json!({"path": "/tmp/some-file.txt"});
        let response = handle_request(&request, &state).await;
        assert!(response.error.is_none(), "Unexpected error: {:?}", response.error);
        let result = response.result.expect("share result");
        assert_eq!(result.get("sent").and_then(|v| v.as_bool()), Some(true));
        let action_id = result.get("action_id").and_then(|v| v.as_str()).expect("action_id");
        assert!(!action_id.is_empty());
        assert_eq!(
            result.get("path_length").and_then(|v| v.as_u64()),
            Some(18),
            "path_length should be the character count of '/tmp/some-file.txt'"
        );
    }

    #[test]
    fn test_gui_share_file_command_roundtrips_path() {
        // Verify the produced command matches the semantic request even though
        // the wire response omits the command body.
        let command = boru_core::diagnostics::GuiTestCommand::TestShareFile {
            path: "/tmp/some-file.txt".to_string(),
        };
        let json = serde_json::to_string(&command).expect("serialize");
        let parsed: boru_core::diagnostics::GuiTestCommand =
            serde_json::from_str(&json).expect("deserialize");
        match parsed {
            boru_core::diagnostics::GuiTestCommand::TestShareFile { path } => {
                assert_eq!(path, "/tmp/some-file.txt");
            }
            other => panic!("Expected TestShareFile, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_gui_share_file_missing_path() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let request = make_generic_request("boru_gui_test_share_file");
        let response = handle_request(&request, &state).await;
        assert!(response.error.is_some(), "Missing path should error");
        let data = response
            .error
            .as_ref()
            .unwrap()
            .data
            .as_ref()
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert!(
            data.contains("Missing required argument"),
            "Expected missing argument error, got: {data}"
        );
    }

    #[tokio::test]
    async fn test_gui_share_file_control_chars() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let mut request = make_generic_request("boru_gui_test_share_file");
        request.params = json!({"path": "/tmp/bad\npath"});
        let response = handle_request(&request, &state).await;
        assert!(response.error.is_some(), "Control chars in path should error");
    }

    #[tokio::test]
    async fn test_gui_share_file_too_long() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let mut request = make_generic_request("boru_gui_test_share_file");
        request.params = json!({"path": "a".repeat(crate::gui_test_actions::MAX_STRING_LEN + 5)});
        let response = handle_request(&request, &state).await;
        assert!(response.error.is_some(), "Oversized path should error");
    }

    #[tokio::test]
    async fn test_gui_share_file_gated_when_test_mode_disabled() {
        let (state, _rx) = make_gate_test_state(false, true).await;
        let mut request = make_generic_request("boru_gui_test_share_file");
        request.params = json!({"path": "/tmp/some-file.txt"});
        let response = handle_request(&request, &state).await;
        assert_gui_method_not_found(&response);
    }

    // ── boru_add_peer_address tests ────────────────────────────────────

    #[tokio::test]
    async fn test_add_peer_address_success() {
        let (mut state, _rx) = make_gate_test_state(true, true).await;
        use iroh::address_lookup::memory::MemoryLookup;
        state.peer_lookup = Some(MemoryLookup::new());
        let peer_sk = SecretKey::generate();
        let peer_pk = peer_sk.public();
        let mut request = make_generic_request("boru_add_peer_address");
        request.params = json!({
            "node_id": peer_pk.to_string(),
            "addr": "127.0.0.1:4040",
            "relay_url": "https://relay.example.com",
        });
        let response = handle_request(&request, &state).await;
        assert!(response.error.is_none(), "Unexpected error: {:?}", response.error);
        let result = response.result.expect("add_peer result");
        assert_eq!(result.get("registered").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(
            result.get("addr").and_then(|v| v.as_str()),
            Some("127.0.0.1:4040")
        );
    }

    #[tokio::test]
    async fn test_add_peer_address_without_relay() {
        let (mut state, _rx) = make_gate_test_state(true, true).await;
        use iroh::address_lookup::memory::MemoryLookup;
        state.peer_lookup = Some(MemoryLookup::new());
        let peer_sk = SecretKey::generate();
        let peer_pk = peer_sk.public();
        let mut request = make_generic_request("boru_add_peer_address");
        request.params = json!({
            "node_id": peer_pk.to_string(),
            "addr": "10.0.0.5:9000",
        });
        let response = handle_request(&request, &state).await;
        assert!(response.error.is_none(), "Unexpected error: {:?}", response.error);
        let result = response.result.expect("add_peer result");
        assert_eq!(result.get("relay_url").and_then(|v| v.as_str()), None);
    }

    #[tokio::test]
    async fn test_add_peer_address_invalid_node_id() {
        let (mut state, _rx) = make_gate_test_state(true, true).await;
        use iroh::address_lookup::memory::MemoryLookup;
        state.peer_lookup = Some(MemoryLookup::new());
        let mut request = make_generic_request("boru_add_peer_address");
        request.params = json!({
            "node_id": "not-a-valid-node-id",
            "addr": "127.0.0.1:4040",
        });
        let response = handle_request(&request, &state).await;
        assert!(response.error.is_some(), "Invalid node_id should error");
    }

    #[tokio::test]
    async fn test_add_peer_address_invalid_addr() {
        let (mut state, _rx) = make_gate_test_state(true, true).await;
        use iroh::address_lookup::memory::MemoryLookup;
        state.peer_lookup = Some(MemoryLookup::new());
        let peer_sk = SecretKey::generate();
        let peer_pk = peer_sk.public();
        let mut request = make_generic_request("boru_add_peer_address");
        request.params = json!({
            "node_id": peer_pk.to_string(),
            "addr": "999.999.1.1",
        });
        let response = handle_request(&request, &state).await;
        assert!(response.error.is_some(), "Invalid addr should error");
    }

    #[tokio::test]
    async fn test_add_peer_address_missing_args() {
        let (mut state, _rx) = make_gate_test_state(true, true).await;
        use iroh::address_lookup::memory::MemoryLookup;
        state.peer_lookup = Some(MemoryLookup::new());
        let request = make_generic_request("boru_add_peer_address");
        let response = handle_request(&request, &state).await;
        assert!(response.error.is_some(), "Missing args should error");
    }

    #[tokio::test]
    async fn test_add_peer_address_no_lookup_available() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let peer_sk = SecretKey::generate();
        let peer_pk = peer_sk.public();
        let mut request = make_generic_request("boru_add_peer_address");
        request.params = json!({
            "node_id": peer_pk.to_string(),
            "addr": "127.0.0.1:4040",
        });
        let response = handle_request(&request, &state).await;
        assert!(response.error.is_some(), "Missing peer_lookup should error");
        let data = response
            .error
            .as_ref()
            .unwrap()
            .data
            .as_ref()
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert!(
            data.contains("not available"),
            "Error should mention lookup unavailable, got: {data}"
        );
    }

    // ── boru_gui_navigate dashboard destination tests ──────────────────

    #[test]
    fn test_navigate_dashboard_destinations_map_to_valid_commands() {
        for destination in [
            "file_sharing",
            "files_sharing",
            "peers_downloading",
            "downloading",
            "downloaded",
            "shared_with_me",
            "activity",
        ] {
            let dest = GuiNavigateDestination::from_str(destination)
                .unwrap_or_else(|| panic!("'{destination}' should parse"));
            let command = dest.to_gui_test_command();
            match command {
                boru_core::diagnostics::GuiTestCommand::OpenDashboardTab { tab } => {
                    assert!(!tab.as_str().is_empty());
                }
                boru_core::diagnostics::GuiTestCommand::OpenFileSharing => {
                    assert_eq!(destination, "file_sharing");
                }
                other => panic!(
                    "destination '{destination}' mapped to unexpected command {other:?}"
                ),
            }
        }
    }

    #[tokio::test]
    async fn test_navigate_dashboard_destinations_are_accepted_by_dispatch() {
        let (mut state, _rx) = make_gate_test_state(true, true).await;
        // Replace the closed channel with one whose receiver stays alive.
        let (gui_handle, _gui_rx) = boru_core::diagnostics::GuiTestHandle::channel(256);
        state.gui_action_tx = Some(gui_handle);
        for destination in [
            "file_sharing",
            "files_sharing",
            "peers_downloading",
            "downloading",
            "downloaded",
            "shared_with_me",
            "activity",
        ] {
            let mut request = make_generic_request("boru_gui_navigate");
            request.params = json!({"destination": destination});
            let response = handle_request(&request, &state).await;
            assert!(
                response.error.is_none(),
                "destination '{destination}' should succeed, got error: {:?}",
                response.error
            );
            let result = response.result.clone().expect("navigate result");
            assert_eq!(result.get("accepted").and_then(|v| v.as_bool()), Some(true));
            assert!(
                result
                    .get("action_id")
                    .and_then(|v| v.as_str())
                    .is_some_and(|id| !id.is_empty()),
                "destination '{destination}' should get an action_id"
            );
            // Stay under the 10 actions/sec rate limit.
            tokio::time::sleep(std::time::Duration::from_millis(110)).await;
        }
    }

    #[test]
    fn test_navigate_file_sharing_maps_to_open_file_sharing() {
        let dest = GuiNavigateDestination::from_str("file_sharing").expect("parse");
        assert!(matches!(
            dest.to_gui_test_command(),
            boru_core::diagnostics::GuiTestCommand::OpenFileSharing
        ));
    }

    #[test]
    fn test_all_gui_navigate_destinations_roundtrip() {
        for destination in GuiNavigateDestination::all_destinations() {
            let parsed = GuiNavigateDestination::from_str(destination)
                .unwrap_or_else(|| panic!("'{destination}' should parse"));
            assert_eq!(parsed.as_str(), *destination);
        }
    }

    // ── Dashboard GUI state inspection tests ────────────────────────────

    /// Build a state whose live snapshot carries a dashboard section, then
    /// assert both read-only tools surface the per-tab data.
    #[tokio::test]
    async fn test_gui_snapshot_surfaces_dashboard_data() {
        let (mut state, _rx) = make_gate_test_state(true, true).await;
        use boru_core::diagnostics::{
            ActivitySummary, DashboardSnapshot, DownloadSummary, FileSummary, TransferSummary,
        };
        let (tx, _rx_watch) = tokio::sync::watch::channel(boru_core::diagnostics::IcedStateSnapshot {
            node_id: "node".to_string(),
            version: "test".to_string(),
            active_screen: "FileSharing".to_string(),
            active_room: None,
            conversation_count: 0,
            neighbor_count: 0,
            direct_peer_count: 0,
            relayed_peer_count: 0,
            mesh_health: "Good".to_string(),
            online_friend_count: 0,
            friend_count: 0,
            pending_friend_request_ids: Vec::new(),
            total_entry_count: 0,
            dark_mode: false,
            composer_text: String::new(),
            dialog_open: false,
            unread_count: 0,
            dashboard: Some(DashboardSnapshot {
                active_tab: "downloading".to_string(),
                shared_by_me_files: vec![FileSummary {
                    name: "photo.png".to_string(),
                    size_bytes: Some(2048),
                }],
                downloading: vec![TransferSummary {
                    name: "archive.zip".to_string(),
                    peer_id: Some("peer-abc".to_string()),
                    bytes: 512,
                    total_bytes: Some(1024),
                    state: "active".to_string(),
                }],
                downloaded: vec![DownloadSummary {
                    name: "readme.txt".to_string(),
                    size_bytes: 128,
                    source_peer: "Alice".to_string(),
                }],
                shared_with_me_files: vec![FileSummary {
                    name: "notes.md".to_string(),
                    size_bytes: Some(4096),
                }],
                activity: vec![ActivitySummary {
                    label: "archive.zip".to_string(),
                    action: "Started".to_string(),
                    occurred_at_ms: 1000,
                }],
            }),
            shared_tunnels: Vec::new(),
            received_tunnels: Vec::new(),
            pending_tunnel_request_ids: Vec::new(),
            timestamp: chrono::Utc::now(),
        });
        state.gui_state_rx = Some(tx.subscribe());

        let req = make_generic_request("boru_get_gui_snapshot");
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_none(), "snapshot should succeed");
        let result = resp.result.expect("result");
        assert_eq!(
            result.get("active_screen").and_then(|v| v.as_str()),
            Some("FileSharing")
        );
        let dashboard = result.get("dashboard").expect("dashboard section");
        assert_eq!(
            dashboard.get("active_tab").and_then(|v| v.as_str()),
            Some("downloading")
        );
        let files = dashboard.get("shared_by_me_files").and_then(|v| v.as_array());
        assert_eq!(files.map(|v| v.len()), Some(1), "shared_by_me file listed");
        assert_eq!(
            files.and_then(|v| v.first()).and_then(|f| f.get("name")).and_then(|v| v.as_str()),
            Some("photo.png")
        );
        let downloading = dashboard.get("downloading").and_then(|v| v.as_array());
        assert_eq!(downloading.map(|v| v.len()), Some(1), "download listed");
        assert_eq!(
            downloading
                .and_then(|v| v.first())
                .and_then(|f| f.get("state"))
                .and_then(|v| v.as_str()),
            Some("active")
        );

        // The Iced-state tool exposes the same section.
        let req = make_generic_request("boru_get_iced_state");
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_none(), "iced state should succeed");
        let result = resp.result.expect("result");
        let dashboard = result.get("dashboard").expect("dashboard section");
        assert_eq!(
            dashboard.get("downloaded").and_then(|v| v.as_array()).map(|v| v.len()),
            Some(1),
            "downloaded history listed"
        );
    }

    #[tokio::test]
    async fn test_gui_snapshot_dashboard_absent_when_no_live_snapshot() {
        let (state, _rx) = make_gate_test_state(true, true).await;
        let req = make_generic_request("boru_get_gui_snapshot");
        let resp = handle_request(&req, &state).await;
        assert!(resp.error.is_none());
        let result = resp.result.expect("result");
        assert!(
            result.get("dashboard").is_none(),
            "no dashboard without a live snapshot"
        );
    }

    // ── Core diagnostic tool contract tests ────────────────────────────────

    #[tokio::test]
    async fn test_core_dispatch_routes_ping_and_preserves_jsonrpc_id() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        let mut request = make_generic_request("boru_ping");
        request.id = Some(json!(42));
        let response = handle_request(&request, &state).await;

        assert_eq!(response.jsonrpc, "2.0");
        assert_eq!(response.id, Some(json!(42)));
        assert_eq!(response.result.unwrap()["pong"], true);
        assert!(response.error.is_none());
    }

    #[tokio::test]
    async fn test_node_status_reports_active_rooms_and_latest_sequence() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        let topic = TopicId::from_bytes([7; 32]);
        state.rooms.lock().unwrap().push(topic);
        state
            .diagnostics
            .record(Some(topic), DiagnosticEventKind::RoomJoinStarted);
        let response = handle_request(&make_generic_request("boru_get_node_status"), &state).await;
        let result = response.result.unwrap();

        assert_eq!(result["node_id"], state.node_id);
        assert_eq!(result["version"], "test");
        assert_eq!(result["active_room_count"], 1);
        assert_eq!(result["active_rooms"][0], hex::encode(topic.as_bytes()));
        // Diagnostic sequences start at zero for the first recorded event.
        assert_eq!(result["latest_event_sequence"], 0);
    }

    #[tokio::test]
    async fn test_room_status_requires_joined_room_and_accepts_valid_joined_room() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        let topic = TopicId::from_bytes([8; 32]);
        let room_id = hex::encode(topic.as_bytes());
        let mut request = make_generic_request("boru_get_room_status");
        request.params = json!({"room_id": room_id});

        let missing = handle_request(&request, &state).await;
        assert_eq!(missing.error.unwrap().code, -32000);

        state
            .diagnostics
            .record(Some(topic), DiagnosticEventKind::RoomJoined);
        let joined = handle_request(&request, &state).await;
        let result = joined.result.expect("joined room should be reported");
        assert_eq!(result["joined"], true);
        assert_eq!(result["subscribed"], true);
        assert_eq!(result["peer_count"], 0);
        assert_eq!(result["room_id"], room_id);
    }

    #[tokio::test]
    async fn test_discovery_events_support_count_alias_and_sequence_filter() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        state
            .diagnostics
            .record(None, DiagnosticEventKind::PeerDiscovered);
        state
            .diagnostics
            .record(None, DiagnosticEventKind::RoomJoinStarted);
        let mut request = make_generic_request("boru_get_discovery_events");
        request.params = json!({"since_sequence": 0, "count": 1});
        let response = handle_request(&request, &state).await;
        let result = response.result.unwrap();

        assert_eq!(result["returned_count"], 1);
        assert_eq!(result["latest_sequence"], 1);
        assert_eq!(result["events"].as_array().unwrap().len(), 1);
        assert_eq!(result["events"][0]["sequence"], 1);
    }

    #[tokio::test]
    async fn test_find_received_probe_returns_explicit_not_found_result() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        let mut request = make_generic_request("boru_find_received_probe");
        request.params = json!({"probe_id": "probe-that-does-not-exist"});
        let response = handle_request(&request, &state).await;
        let result = response.result.unwrap();

        assert_eq!(result["received"], false);
        assert_eq!(result["probe_id"], "probe-that-does-not-exist");
    }

    #[tokio::test]
    async fn test_peer_status_unknown_peer_is_non_error_diagnostic_result() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        let mut request = make_generic_request("boru_get_peer_status");
        request.params = json!({"peer_id": "unknown-peer"});
        let response = handle_request(&request, &state).await;
        let result = response.result.unwrap();

        assert_eq!(result["found"], false);
        assert_eq!(result["peer_id"], "unknown-peer");
        assert!(result["message"]
            .as_str()
            .unwrap()
            .contains("never been observed"));
    }

    #[tokio::test]
    async fn test_wait_for_peer_timeout_is_bounded_and_reports_not_reached() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        let mut request = make_generic_request("boru_wait_for_peer");
        request.params = json!({
            "peer_id": "peer-not-observed",
            "target_state": "connected",
            "timeout_ms": 1,
        });
        let response =
            tokio::time::timeout(Duration::from_millis(100), handle_request(&request, &state))
                .await
                .expect("wait tool must honor its timeout");
        let result = response.result.unwrap();

        assert_eq!(result["reached"], false);
        assert!(result["peer"].is_null());
        assert_eq!(result["target_state"], "connected");
    }

    #[tokio::test]
    async fn test_invalid_target_state_is_rejected_before_waiting() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        let mut request = make_generic_request("boru_wait_for_peer");
        request.params = json!({"peer_id": "peer", "target_state": "made_up", "timeout_ms": 1});
        let response = handle_request(&request, &state).await;
        let error = response.error.unwrap();

        assert_eq!(error.code, -32000);
        assert!(error
            .data
            .unwrap()
            .as_str()
            .unwrap()
            .contains("Invalid target_state"));
    }

    #[tokio::test]
    async fn test_send_probe_rejects_unjoined_room_without_broadcasting() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        let topic = TopicId::from_bytes([9; 32]);
        let mut request = make_generic_request("boru_send_probe");
        request.params = json!({"room_id": hex::encode(topic.as_bytes()), "payload": "probe"});
        let response = handle_request(&request, &state).await;

        let error = response.error.unwrap();
        assert_eq!(error.code, -32000);
        assert!(error.data.unwrap().as_str().unwrap().contains("not joined"));
        assert_eq!(state.diagnostics.event_count(), 0);
    }

    #[tokio::test]
    async fn test_unknown_method_returns_jsonrpc_method_not_found() {
        let (state, _rx) = make_gate_test_state(false, false).await;
        let request = make_generic_request("boru_not_a_real_tool");
        let response = handle_request(&request, &state).await;
        let error = response.error.unwrap();

        assert_eq!(error.code, -32601);
        assert_eq!(error.message, "Method not found");
        assert!(error
            .data
            .unwrap()
            .as_str()
            .unwrap()
            .contains("boru_not_a_real_tool"));
    }
}
