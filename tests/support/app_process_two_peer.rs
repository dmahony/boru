//! MCP operations used by the two-peer acceptance test target.
use super::app_process::McpClient;
use serde_json::{json, Value};
use std::{net::SocketAddr, path::Path};

pub trait TwoPeerMcpClientExt {
    fn add_peer_address(&self, node_id: &str, addr: SocketAddr) -> Result<Value, String>;
    fn open_conversation(&self, peer_id: &str) -> Result<Value, String>;
    fn set_composer(&self, text: &str) -> Result<Value, String>;
    fn submit_composer(&self, key: &str) -> Result<Value, String>;
    fn browse_catalogue(&self, peer_id: &str) -> Result<Value, String>;
    fn download_file(&self, peer_id: &str, content_hash: &str) -> Result<Value, String>;
    fn grant_file_access(&self, content_hash: &str, grantee_id: &str) -> Result<Value, String>;
    fn local_shared_files(&self) -> Result<Value, String>;
    fn share_file(&self, path: &Path, key: &str) -> Result<Value, String>;
    fn node_status(&self) -> Result<Value, String>;
    fn received_messages(
        &self,
        sender_hex: &str,
        topic_hex: &str,
        limit: u64,
    ) -> Result<Value, String>;
    fn download_status(&self, download_id: i64) -> Result<Value, String>;
}

impl TwoPeerMcpClientExt for McpClient {
    fn add_peer_address(&self, node_id: &str, addr: SocketAddr) -> Result<Value, String> {
        if !addr.ip().is_loopback() {
            return Err("peer address must be loopback".into());
        }
        self.call(
            "boru_add_peer_address",
            json!({"node_id":node_id,"addr":addr.to_string()}),
        )
    }

    fn open_conversation(&self, peer_id: &str) -> Result<Value, String> {
        self.call(
            "boru_gui_open_conversation",
            json!({"conversation_id":peer_id}),
        )
    }

    fn set_composer(&self, text: &str) -> Result<Value, String> {
        self.call("boru_gui_set_composer", json!({"text":text}))
    }

    fn submit_composer(&self, key: &str) -> Result<Value, String> {
        self.action(json!({"command":"submit_composer"}), key)
    }

    fn browse_catalogue(&self, peer_id: &str) -> Result<Value, String> {
        self.call("boru_browse_peer_catalogue", json!({"peer_id":peer_id}))
    }

    fn download_file(&self, peer_id: &str, content_hash: &str) -> Result<Value, String> {
        self.call(
            "boru_download_file",
            json!({"peer_id":peer_id,"content_hash":content_hash}),
        )
    }

    fn grant_file_access(&self, content_hash: &str, grantee_id: &str) -> Result<Value, String> {
        self.call(
            "boru_grant_file_read_access",
            json!({"content_hash":content_hash,"grantee_id":grantee_id}),
        )
    }

    /// Read-only listing of files this node shares.
    fn local_shared_files(&self) -> Result<Value, String> {
        self.call("boru_get_local_shared_files", json!({}))
    }

    fn share_file(&self, path: &Path, key: &str) -> Result<Value, String> {
        self.action(
            json!({"command":"test_share_file","path":path.to_string_lossy()}),
            key,
        )
    }

    fn node_status(&self) -> Result<Value, String> {
        self.call("boru_get_node_status", json!({}))
    }

    fn received_messages(
        &self,
        sender_hex: &str,
        topic_hex: &str,
        limit: u64,
    ) -> Result<Value, String> {
        self.call(
            "boru_get_message_store",
            json!({"sender_hex":sender_hex,"topic_hex":topic_hex,"limit":limit}),
        )
    }

    fn download_status(&self, download_id: i64) -> Result<Value, String> {
        self.call(
            "boru_get_download_status",
            json!({"download_id": download_id}),
        )
    }
}
