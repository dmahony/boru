#![cfg(feature = "net")]

//! Minimal reproduction: two peers using the exact same pattern as iced_chat.
//! Subscribes via `gossip.subscribe()`, spawns `forward_gossip_events`,
//! sends broadcast via `sender.broadcast()`, receives via NetEvent channel
//! processed through `handle_net_event`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use boru_core::authorization::{AuthorizationState, Permission, Role};
use boru_core::chat_callbacks::ChatCallbacks;
use boru_core::chat_core::{
    forward_gossip_events, handle_net_event_for_topic, ChatEntry, Message, MessageHash, NetEvent,
    SignedMessage,
};
use boru_core::friends::FriendId;
use boru_core::net::{Gossip, GOSSIP_ALPN};
use boru_core::proto::TopicId;
use iroh::{
    address_lookup::memory::MemoryLookup, endpoint::presets, protocol::Router, PublicKey,
    RelayMode, SecretKey,
};
use n0_error::Result;
use n0_future::{task, time::sleep};
use rand::{RngExt, SeedableRng};
use tokio::sync::Mutex;

struct TestChat {
    local_public: PublicKey,
    entries: Vec<ChatEntry>,
    names: HashMap<PublicKey, String>,
    neighbors: std::collections::HashSet<PublicKey>,
    received_messages: Vec<String>,
    managed_topic: Option<TopicId>,
    managed_policy: Option<AuthorizationState>,
}

impl ChatCallbacks for TestChat {
    fn room_allows(
        &self,
        topic: Option<TopicId>,
        peer: &PublicKey,
        permission: Permission,
    ) -> bool {
        match (topic, self.managed_topic, self.managed_policy.as_ref()) {
            (Some(topic), Some(managed), Some(policy)) if topic == managed => {
                policy.allows(peer, permission)
            }
            (Some(topic), Some(managed), _) if topic == managed => false,
            (None, _, _) => true,
            _ => false,
        }
    }
    fn local_public(&self) -> PublicKey {
        self.local_public
    }
    fn set_name(&mut self, peer: PublicKey, name: String) -> Option<String> {
        self.names.insert(peer, name)
    }
    fn is_friend(&self, _peer: &PublicKey) -> bool {
        false
    }
    fn friend_mark_online(&mut self, _fid: FriendId) {}
    fn friend_mark_offline(&mut self, _fid: FriendId) {}
    fn friend_set_name(&mut self, _fid: FriendId, _name: String) {}
    fn mark_friends_dirty(&mut self) {}
    fn push_system(&mut self, text: String) {
        self.received_messages.push(format!("[sys] {text}"));
        self.entries.push(ChatEntry::system(text));
    }
    fn push_remote(
        &mut self,
        _peer: PublicKey,
        label: String,
        text: String,
        _hash: Option<MessageHash>,
        _sent_at: Option<u64>,
    ) {
        self.received_messages.push(format!("[{label}] {text}"));
        self.entries.push(ChatEntry::remote(label, text));
    }
    fn set_pending_file(
        &mut self,
        _name: String,
        _ticket: String,
        _size: u64,
        _thumbnail: Option<[u8; 32]>,
        _sender_label: Option<String>,
    ) {
    }
    fn set_pending_image(&mut self, _name: String, _hash: MessageHash, _from: PublicKey) {}
    fn has_message(&self, _hash: &MessageHash) -> bool {
        false
    }
    fn edit_message(&mut self, _hash: &MessageHash, _new_text: String) {}
    fn delete_message(&mut self, _hash: &MessageHash) {}
    fn add_reaction(&mut self, _hash: &MessageHash, _emoji: String) {}
    fn on_neighbor_up(&mut self, peer: PublicKey) {
        self.neighbors.insert(peer);
    }
    fn on_neighbor_down(&mut self, peer: PublicKey) {
        self.neighbors.remove(&peer);
    }
    fn record_activity(&mut self, _peer: PublicKey) {}
    fn request_quit(&mut self) {}
}

async fn spawn_peer(
    rng: &mut impl rand::Rng,
    relay_map: iroh::RelayMap,
) -> Result<(Router, iroh::Endpoint, SecretKey, Gossip, PublicKey)> {
    let ep = iroh::Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::from_bytes(&rng.random()))
        .address_lookup(MemoryLookup::new())
        .relay_mode(RelayMode::Custom(relay_map))
        .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify())
        .bind_addr("127.0.0.1:0".parse::<std::net::SocketAddr>().unwrap())?
        .bind()
        .await?;
    ep.online().await;
    let pk = ep.secret_key().public();
    let gossip = Gossip::builder().spawn(ep.clone());
    let router = Router::builder(ep.clone())
        .accept(GOSSIP_ALPN, gossip.clone())
        .spawn();
    Ok((router, ep.clone(), ep.secret_key().clone(), gossip, pk))
}

fn drain_net(
    rx: &Arc<Mutex<tokio::sync::mpsc::Receiver<NetEvent>>>,
    sim: &mut TestChat,
    topic: Option<TopicId>,
) -> usize {
    let mut count = 0;
    while let Ok(event) = rx.try_lock().unwrap().try_recv() {
        count += 1;
        let _ = handle_net_event_for_topic(event, sim, topic);
    }
    count
}

#[tokio::test]
async fn test_two_peers_transfer_messages_iced_style() -> Result<()> {
    let _ = tracing_subscriber::fmt::try_init();
    let mut rng = rand::rngs::ChaCha12Rng::seed_from_u64(42);

    // Local in-process relay: keeps probes/`online()` deterministic and off the
    // public n0 relays (the loopback-bound endpoints below cannot send UDP to
    // external addresses — see skill note "debsrv relay hang is NOT IPv6").
    let (relay_map, _relay_url, _relay_guard) = iroh::test_utils::run_relay_server().await?;

    let (router_a, ep_a, sk_a, gossip_a, pk_a) = spawn_peer(&mut rng, relay_map.clone()).await?;
    let (router_b, ep_b, sk_b, gossip_b, pk_b) = spawn_peer(&mut rng, relay_map.clone()).await?;

    println!("A: {}", pk_a.fmt_short());
    println!("B: {}", pk_b.fmt_short());

    let topic = TopicId::from_bytes(rng.random());
    println!("Topic: {topic}");

    // ── Share A's address info with B (like iced_chat JoinFromTicket does) ──
    let mem_b = MemoryLookup::new();
    if let Ok(addr_lookup) = ep_b.address_lookup() {
        addr_lookup.add(mem_b.clone());
    }
    let addr_a = ep_a.addr();
    mem_b.set_endpoint_info(addr_a);

    // ── Peer A: subscribe (like iced_chat CreateNewRoom/OpenRoom) ──
    println!("\n--- A: subscribing (empty bootstrap, no join wait) ---");
    let sub_a = gossip_a.subscribe(topic, vec![]).await?;
    let (sender_a, receiver_a) = sub_a.split();
    let (net_tx_a, net_rx_a) = tokio::sync::mpsc::channel(64);
    let net_rx_a = Arc::new(Mutex::new(net_rx_a));
    task::spawn(forward_gossip_events(receiver_a, net_tx_a));

    // Broadcast AboutMe as iced_chat does
    let about_me = SignedMessage::sign_and_encode(
        &sk_a,
        &Message::AboutMe {
            name: "Alice".into(),
            profile_image_ticket: None,
        },
    )
    .unwrap();
    sender_a.broadcast(about_me).await?;

    // ── Peer B: subscribe with A as bootstrap (like iced_chat JoinFromTicket) ──
    sleep(Duration::from_millis(500)).await;
    println!("\n--- B: subscribing (with A as bootstrap) ---");
    let sub_b = gossip_b.subscribe(topic, vec![pk_a]).await?;
    let (sender_b, receiver_b) = sub_b.split();
    let (net_tx_b, net_rx_b) = tokio::sync::mpsc::channel(64);
    let net_rx_b = Arc::new(Mutex::new(net_rx_b));
    task::spawn(forward_gossip_events(receiver_b, net_tx_b));

    let about_me_b = SignedMessage::sign_and_encode(
        &sk_b,
        &Message::AboutMe {
            name: "Bob".into(),
            profile_image_ticket: None,
        },
    )
    .unwrap();
    sender_b.broadcast(about_me_b).await?;

    // ── Wait for both to connect ──
    let mut sim_a = TestChat {
        local_public: pk_a,
        entries: vec![],
        names: HashMap::new(),
        neighbors: std::collections::HashSet::new(),
        received_messages: vec![],
        managed_topic: None,
        managed_policy: None,
    };
    let mut sim_b = TestChat {
        local_public: pk_b,
        entries: vec![],
        names: HashMap::new(),
        neighbors: std::collections::HashSet::new(),
        received_messages: vec![],
        managed_topic: None,
        managed_policy: None,
    };

    for i in 0..60 {
        sleep(Duration::from_millis(200)).await;
        drain_net(&net_rx_a, &mut sim_a, None);
        drain_net(&net_rx_b, &mut sim_b, None);
        if !sim_a.neighbors.is_empty() && !sim_b.neighbors.is_empty() {
            println!("  Both connected at tick {i}");
            break;
        }
        if i % 10 == 9 {
            println!(
                "  tick {}: A neighbors={}, B neighbors={}",
                i,
                sim_a.neighbors.len(),
                sim_b.neighbors.len()
            );
        }
    }

    assert!(
        !sim_a.neighbors.is_empty(),
        "A has no neighbors after waiting"
    );
    assert!(
        !sim_b.neighbors.is_empty(),
        "B has no neighbors after waiting"
    );
    println!("✓ Both peers connected");

    // Drain stale events
    drain_net(&net_rx_a, &mut sim_a, None);
    drain_net(&net_rx_b, &mut sim_b, None);

    // Clear accumulated messages from AboutMe processing
    sim_a.received_messages.clear();
    sim_b.received_messages.clear();
    sim_a.entries.clear();
    sim_b.entries.clear();

    // ── A sends a text message (exact iced_chat SendPressed path) ──
    println!("\n--- A broadcasts message ---");
    let text_a = "hello from Alice!".to_string();
    let encoded_a =
        SignedMessage::sign_and_encode(&sk_a, &Message::Message { text: text_a }).unwrap();
    sender_a.broadcast(encoded_a).await?;

    sleep(Duration::from_secs(3)).await;
    drain_net(&net_rx_a, &mut sim_a, None);
    drain_net(&net_rx_b, &mut sim_b, None);

    println!("A received: {:?}", sim_a.received_messages);
    println!("B received: {:?}", sim_b.received_messages);

    let b_got_alice = sim_b
        .received_messages
        .iter()
        .any(|m| m.contains("hello from Alice"));
    assert!(b_got_alice, "B must receive Alice's text message!");

    // ── B sends a text message back ──
    println!("\n--- B broadcasts message ---");
    let text_b = "hey Alice, Bob here!".to_string();
    let encoded_b =
        SignedMessage::sign_and_encode(&sk_b, &Message::Message { text: text_b }).unwrap();
    sender_b.broadcast(encoded_b).await?;

    sleep(Duration::from_secs(3)).await;
    drain_net(&net_rx_a, &mut sim_a, None);
    println!("A received: {:?}", sim_a.received_messages);

    let a_got_bob = sim_a
        .received_messages
        .iter()
        .any(|m| m.contains("hey Alice"));
    assert!(a_got_bob, "A must receive Bob's message!");

    // Exercise the actual topic-aware receive handler: a managed room with a
    // valid owner policy denies an unadmitted sender, while legacy (untagged)
    // traffic remains permissive.
    sim_a.managed_topic = Some(topic);
    sim_a.managed_policy = Some(AuthorizationState::new(topic, pk_a));
    let denied_text = "managed sender denied";
    sender_b
        .broadcast(
            SignedMessage::sign_and_encode(
                &sk_b,
                &Message::Message {
                    text: denied_text.into(),
                },
            )
            .unwrap(),
        )
        .await?;
    sleep(Duration::from_secs(2)).await;
    drain_net(&net_rx_a, &mut sim_a, Some(topic));
    assert!(!sim_a
        .received_messages
        .iter()
        .any(|m| m.contains(denied_text)));

    sim_a
        .managed_policy
        .as_mut()
        .unwrap()
        .admit_member(pk_b, Role::Member)
        .unwrap();
    let managed_allowed_text = "managed member allowed";
    sender_b
        .broadcast(
            SignedMessage::sign_and_encode(
                &sk_b,
                &Message::Message {
                    text: managed_allowed_text.into(),
                },
            )
            .unwrap(),
        )
        .await?;
    sleep(Duration::from_secs(2)).await;
    drain_net(&net_rx_a, &mut sim_a, Some(topic));
    assert!(sim_a
        .received_messages
        .iter()
        .any(|m| m.contains(managed_allowed_text)));

    let legacy_text = "legacy sender allowed";
    sender_b
        .broadcast(
            SignedMessage::sign_and_encode(
                &sk_b,
                &Message::Message {
                    text: legacy_text.into(),
                },
            )
            .unwrap(),
        )
        .await?;
    sleep(Duration::from_secs(2)).await;
    drain_net(&net_rx_a, &mut sim_a, None);
    assert!(sim_a
        .received_messages
        .iter()
        .any(|m| m.contains(legacy_text)));

    // Cleanup
    drop(sender_a);
    drop(sender_b);
    drop(router_a);
    drop(router_b);

    println!("\n✓ TWO-WAY MESSAGE TRANSFER VERIFIED");
    Ok(())
}
