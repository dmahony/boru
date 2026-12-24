//! Chat message history — content-addressed `messages` table accessors,
//! legacy JSON import, and group epoch-topic mapping queries.
//!
//! Each method is an `impl super::MessageStore` accessor over the shared
//! SQLite connection; no format or protocol changes live here (structural
//! split only, BORU-CORE-004).

use super::*;

impl MessageStore {
    /// Load at most one canonical latest-message projection per conversation
    /// in a single bounded database query for sidebar construction.
    pub fn latest_message_previews(
        &self,
    ) -> Result<std::collections::HashMap<[u8; 32], (String, [u8; 32], String)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT cm.conversation_id, m.body, m.sender, m.delivery_state
                 FROM conversation_meta cm
                 JOIN messages m ON m.canonical_message_id = cm.last_message_id
                 WHERE cm.last_message_id IS NOT NULL
                 ORDER BY cm.conversation_id LIMIT 10000",
            )
            .std_context("prepare latest message previews")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .std_context("query latest message previews")?;
        let mut previews = std::collections::HashMap::new();
        for row in rows {
            let (topic, body, sender, state) = row.std_context("read latest message preview")?;
            if topic.len() != 32 || sender.len() != 32 {
                continue;
            }
            let mut topic_id = [0; 32];
            topic_id.copy_from_slice(&topic);
            let mut sender_id = [0; 32];
            sender_id.copy_from_slice(&sender);
            if previews
                .insert(topic_id, (body, sender_id, state))
                .is_some()
            {
                // A duplicated canonical identity is ambiguous; do not project it.
                previews.remove(&topic_id);
            }
        }
        Ok(previews)
    }

    /// Read a sidebar preview projection only when its canonical identity is
    /// unambiguous. Legacy rows without authenticated identity are excluded.
    pub fn message_preview_by_identity(
        &self,
        message_id: &[u8; 32],
    ) -> Result<Option<(String, [u8; 32], String)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT body, sender, delivery_state FROM messages
                 WHERE canonical_message_id=?1 LIMIT 2",
            )
            .std_context("prepare canonical preview lookup")?;
        let mut rows = stmt
            .query([message_id.as_slice()])
            .std_context("query canonical preview lookup")?;
        let Some(row) = rows.next().std_context("read canonical preview row")? else {
            return Ok(None);
        };
        let body: String = row.get(0).std_context("read preview body")?;
        let sender_bytes: Vec<u8> = row.get(1).std_context("read preview sender")?;
        let delivery_state: String = row.get(2).std_context("read preview delivery state")?;
        if rows
            .next()
            .std_context("check duplicate canonical preview")?
            .is_some()
            || sender_bytes.len() != 32
        {
            return Ok(None);
        }
        let mut sender = [0u8; 32];
        sender.copy_from_slice(&sender_bytes);
        Ok(Some((body, sender, delivery_state)))
    }

    /// Update delivery state only when the stored signed envelope uniquely
    /// matches the authenticated protocol message ID.
    pub fn update_delivery_state_by_message_id(
        &self,
        topic: &[u8; 32],
        local_sender: &[u8; 32],
        message_id: &[u8; 32],
        new_state: &str,
    ) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT msg_hash, signed_bytes FROM messages WHERE topic=?1 AND sender=?2 AND signed_bytes IS NOT NULL")
            .std_context("prepare exact message delivery lookup")?;
        let rows = stmt
            .query_map(params![topic.as_slice(), local_sender.as_slice()], |row| {
                Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, Vec<u8>>(1)?))
            })
            .std_context("query exact message delivery lookup")?;
        let mut matches = Vec::new();
        for row in rows {
            let (hash, signed_bytes) = row.std_context("read exact message delivery row")?;
            if crate::chat_core::signed_message_id(&signed_bytes) == *message_id {
                matches.push(hash);
            }
        }
        if matches.len() != 1 {
            return Ok(false);
        }
        conn.execute(
            "UPDATE messages SET delivery_state=?1 WHERE topic=?2 AND msg_hash=?3 AND delivery_state<>?1",
            params![new_state, topic.as_slice(), matches[0]],
        )
        .std_context("update exact message delivery state")?;
        Ok(conn.changes() == 1)
    }

    /// Read a bounded chronological page using `(timestamp,id)` keyset state.
    pub fn get_messages_keyset(
        &self,
        topic: &[u8; 32],
        after: Option<(i64, i64)>,
        snapshot_id: i64,
        limit: usize,
    ) -> Result<Vec<ChatMessageRow>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT msg_hash,topic,sender,timestamp_ms,kind,body,signed_bytes,
                    delivery_state,image_identifier,media_metadata,id
             FROM messages WHERE topic=?1 AND deleted=0
               AND id <= ?2
               AND (?3 IS NULL OR timestamp_ms>?3 OR (timestamp_ms=?3 AND id>?4))
             ORDER BY timestamp_ms ASC,id ASC LIMIT ?5",
            )
            .std_context("prepare keyset message history")?;
        let (ts, id) = after.map(|v| (Some(v.0), v.1)).unwrap_or((None, 0));
        let mut rows = stmt
            .query(params![
                topic.as_slice(),
                snapshot_id,
                ts,
                id,
                limit.clamp(1, 200) as i64
            ])
            .std_context("query keyset message history")?;
        let mut result = Vec::new();
        while let Some(row) = rows.next().std_context("read keyset message")? {
            result.push(row_to_chat_message(row)?);
        }
        Ok(result)
    }

    /// Capture the immutable row watermark for a topic history snapshot.
    pub fn message_history_snapshot(&self, topic: &[u8; 32]) -> Result<i64> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT COALESCE(MAX(id), 0) FROM messages WHERE topic=?1 AND deleted=0",
            [topic.as_slice()],
            |row| row.get(0),
        )
        .std_context("read message history snapshot")
    }
    /// Return the completed version of a named durable migration, if present.
    pub fn migration_version(&self, name: &str) -> Result<Option<i64>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT version FROM migration_markers WHERE name = ?1",
            [name],
            |row| row.get(0),
        )
        .optional()
        .std_context("read migration marker")
    }

    /// Return up to `count` of the most recent signed chat messages for a
    /// topic, oldest first.  This is the history source shared by local
    /// replay and the backfill protocol.
    pub fn get_recent_signed_messages_for_topic(
        &self,
        topic: &[u8; 32],
        count: usize,
    ) -> Result<Vec<(u64, Vec<u8>)>> {
        if count == 0 {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT timestamp_ms, signed_bytes FROM messages
                 WHERE topic = ?1 AND signed_bytes IS NOT NULL
                 ORDER BY timestamp_ms DESC, id DESC LIMIT ?2",
            )
            .std_context("prepare recent signed messages for topic")?;
        let mut rows = stmt
            .query(params![topic.as_slice(), count as i64])
            .std_context("query recent signed messages for topic")?;
        let mut result = Vec::new();
        while let Some(row) = rows.next().std_context("read recent signed message")? {
            result.push((
                row.get::<_, i64>(0).std_context("read message timestamp")? as u64,
                row.get::<_, Vec<u8>>(1)
                    .std_context("read signed message bytes")?,
            ));
        }
        result.reverse();
        Ok(result)
    }

    /// Count signed chat messages for a topic, excluding metadata-only rows.
    pub fn count_signed_messages_for_topic(&self, topic: &[u8; 32]) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM messages
                 WHERE topic = ?1 AND signed_bytes IS NOT NULL",
                [topic.as_slice()],
                |row| row.get(0),
            )
            .std_context("count signed messages for topic")?;
        Ok(count as usize)
    }

    /// Store an optional reply target for a message. The operation is
    /// idempotent, which is important for duplicate and reordered backfill.
    pub fn insert_reply_reference(
        &self,
        message_hash: &[u8; 32],
        reply_to_message_id: &[u8; 32],
        resolved: bool,
    ) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO message_replies (message_hash, reply_to_message_id, resolved)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(message_hash) DO UPDATE SET
               reply_to_message_id = excluded.reply_to_message_id,
               resolved = MAX(message_replies.resolved, excluded.resolved)",
            params![
                message_hash.as_slice(),
                reply_to_message_id.as_slice(),
                resolved as i32
            ],
        )
        .std_context("insert reply reference")?;
        Ok(conn.changes() > 0)
    }

    /// Return the parent id for a message, if it is a reply.
    pub fn reply_target(&self, message_hash: &[u8; 32]) -> Result<Option<([u8; 32], bool)>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT reply_to_message_id, resolved FROM message_replies WHERE message_hash = ?1",
            params![message_hash.as_slice()],
            |row| {
                let id: Vec<u8> = row.get(0)?;
                let id: [u8; 32] = id.try_into().map_err(|_| rusqlite::Error::InvalidQuery)?;
                Ok((id, row.get::<_, i32>(1)? != 0))
            },
        )
        .optional()
        .std_context("read reply reference")
    }

    /// Mark references to a newly-arrived parent as resolved.
    pub fn resolve_reply_references(&self, parent_id: &[u8; 32]) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE message_replies SET resolved = 1 WHERE reply_to_message_id = ?1",
            params![parent_id.as_slice()],
        )
        .std_context("resolve reply references")?;
        Ok(conn.changes() as usize)
    }

    /// Attach thread targeting metadata after the common message insert path.
    pub fn set_thread_target(
        &self,
        msg_hash: &[u8; 32],
        target: &crate::threads::ThreadTarget,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE messages SET thread_root_id = ?1, reply_to_message_id = ?2
             WHERE msg_hash = ?3",
            params![
                target.thread_root_id.as_slice(),
                target.reply_to_message_id.map(|id| id.to_vec()),
                msg_hash.as_slice(),
            ],
        )
        .std_context("set thread target")?;
        Ok(())
    }

    /// Insert a chat message into the `messages` table with deduplication.
    ///
    /// `msg_hash` is a blake3 hash of the signed message bytes (32 bytes),
    /// and serves as the content-addressed unique key.  `topic` and `sender`
    /// are 32-byte gossip TopicId and PublicKey, respectively.
    ///
    /// Returns `true` if a new row was inserted, `false` if a duplicate
    /// was silently ignored.
    #[allow(clippy::too_many_arguments)]
    pub fn insert_chat_message(
        &self,
        msg_hash: &[u8; 32],
        topic: &[u8; 32],
        sender: &[u8; 32],
        timestamp_ms: u64,
        kind: &str,
        body: &str,
        signed_bytes: Option<&[u8]>,
        image_identifier: Option<&str>,
        local_user_id: &[u8; 32],
    ) -> Result<bool> {
        let mut conn = self.conn.lock().unwrap();
        // Row insert and the persisted unread/last-message projection must be
        // one unit of work: a failure after the row lands would otherwise leave
        // an unread count that no message explains, and a subscriber refetch
        // could observe a message with stale conversation metadata.
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .std_context("begin chat message insert")?;
        let canonical_message_id = signed_bytes.map(crate::chat_core::signed_message_id);
        tx.execute(
            "INSERT OR IGNORE INTO messages
             (msg_hash, topic, sender, timestamp_ms, kind, body, signed_bytes, delivery_state, image_identifier, canonical_message_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'queued', ?8, ?9)",
            params![
                msg_hash.as_slice(),
                topic.as_slice(),
                sender.as_slice(),
                timestamp_ms as i64,
                kind,
                body,
                signed_bytes,
                image_identifier,
                canonical_message_id.map(|id| id.to_vec()),
            ],
        )
        .std_context("insert chat message")?;
        let is_new = tx.changes() > 0;

        if !is_new {
            let existing = tx
                .query_row(
                    "SELECT topic, sender, timestamp_ms, kind, body, signed_bytes
                     FROM messages WHERE msg_hash = ?1",
                    params![msg_hash.as_slice()],
                    |row| {
                        Ok((
                            row.get::<_, Vec<u8>>(0)?,
                            row.get::<_, Vec<u8>>(1)?,
                            row.get::<_, i64>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, Option<Vec<u8>>>(5)?,
                        ))
                    },
                )
                .std_context("validate existing chat message binding")?;
            if existing.0 != topic
                || existing.1 != sender
                || matches!((existing.5.as_deref(), signed_bytes), (Some(old), Some(new)) if old != new)
            {
                return Err(anyhow!(
                    "message hash already exists with conflicting chat projection binding"
                )
                .into());
            }
        }

        // Update conversation_meta for the sidebar chat list.
        if is_new {
            let is_local = sender == local_user_id;
            let unread_increment = if is_local { 0 } else { 1 };
            tx.execute(
                "INSERT INTO conversation_meta
                 (conversation_id, last_message_id, last_activity_at_ms,
                  last_message_preview, last_author_user_id, unread_count)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(conversation_id) DO UPDATE SET
                    last_message_id = excluded.last_message_id,
                    last_activity_at_ms = excluded.last_activity_at_ms,
                    last_message_preview = excluded.last_message_preview,
                    last_author_user_id = excluded.last_author_user_id,
                    unread_count = conversation_meta.unread_count + excluded.unread_count",
                params![
                    topic.as_slice(),
                    canonical_message_id.map(|id| id.to_vec()),
                    timestamp_ms as i64,
                    body,
                    sender.as_slice(),
                    unread_increment,
                ],
            )
            .std_context("update conversation meta for chat message")?;
        }

        // Commit before returning so callers can publish UI events that are
        // guaranteed to be readable by a subscriber-triggered refetch.
        tx.commit().std_context("commit chat message insert")?;
        Ok(is_new)
    }

    /// One-time legacy import of `chat_history.json` entries into the
    /// `messages` table.
    ///
    /// This is the migration entry point used by
    /// [`ChatHistoryStore::migrate_legacy_json`](crate::chat_history::ChatHistoryStore::migrate_legacy_json)
    /// — **not** a live write path.  It runs in a single transaction so a
    /// failure mid-import rolls back and leaves the legacy JSON file intact.
    ///
    /// Merge policy (documented, deterministic):
    /// - SQLite is authoritative.  Rows are keyed by content hash
    ///   (`msg_hash` UNIQUE + `INSERT OR IGNORE`), so an entry already in
    ///   SQLite always wins; legacy entries with new hashes are added.
    /// - After a successful import the caller renames the JSON file to a
    ///   backup (`chat_history.json.imported`), which doubles as the
    ///   "migration completed" marker.
    ///
    /// Returns the number of newly-inserted rows (duplicates are not counted).
    pub fn import_legacy_history(
        &self,
        entries: &[HistoryEntry],
        local_user_id: &[u8; 32],
    ) -> Result<usize> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .std_context("begin legacy chat history import")?;
        const MIGRATION_NAME: &str = "chat_history_json_to_messages";
        const MIGRATION_VERSION: i64 = 1;
        let already_completed: Option<i64> = tx
            .query_row(
                "SELECT version FROM migration_markers WHERE name = ?1",
                [MIGRATION_NAME],
                |row| row.get(0),
            )
            .optional()
            .std_context("check legacy chat history migration marker")?;
        if already_completed == Some(MIGRATION_VERSION) {
            return Ok(0);
        }
        let mut inserted = 0usize;
        for entry in entries {
            let deleted: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM chat_history_tombstones WHERE topic = ?1)",
                    [entry.topic.as_bytes().as_slice()],
                    |row| row.get::<_, i64>(0),
                )
                .std_context("check legacy chat history tombstone")?
                != 0;
            if deleted {
                continue;
            }
            let hash_vec = hex::decode(&entry.hash).unwrap_or_default();
            let hash = if hash_vec.len() == 32 {
                let mut value = [0u8; 32];
                value.copy_from_slice(&hash_vec);
                value
            } else {
                *blake3::hash(&entry.signed_bytes).as_bytes()
            };
            // Fail closed on a malformed sender: the JSON was written by the
            // app itself, so an unparseable key means the legacy file is
            // corrupt — roll back the whole import rather than write a
            // placeholder row.
            let sender = PublicKey::from_str(&entry.sender)
                .with_std_context(|_| format!("invalid legacy sender '{}'", entry.sender))?
                .as_bytes()
                .to_owned();
            let state = match entry.delivery_state {
                DeliveryState::Queued => "queued",
                DeliveryState::Sent => "sent",
                DeliveryState::Delivered => "delivered",
                DeliveryState::Seen => "seen",
                DeliveryState::Failed => "failed",
            };
            let is_new = tx
                .execute(
                    "INSERT OR IGNORE INTO messages
                     (msg_hash, topic, sender, timestamp_ms, kind, body, signed_bytes, delivery_state, image_identifier)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    params![
                        hash.as_slice(),
                        entry.topic.as_bytes().as_slice(),
                        sender.as_slice(),
                        entry.timestamp as i64,
                        entry.kind.as_str(),
                        entry.text_preview.as_str(),
                        entry.signed_bytes.as_slice(),
                        state,
                        entry.image_identifier.as_deref(),
                    ],
                )
                .std_context("insert legacy chat message")?;
            if is_new > 0 {
                inserted += 1;
                // Mirror `insert_chat_message`: keep the sidebar chat list
                // (conversation_meta) in sync for imported history.
                let is_local = sender == *local_user_id;
                let unread_increment = if is_local { 0 } else { 1 };
                tx.execute(
                    "INSERT INTO conversation_meta
                     (conversation_id, last_message_id, last_activity_at_ms,
                      last_message_preview, last_author_user_id, unread_count)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(conversation_id) DO UPDATE SET
                        last_message_id = excluded.last_message_id,
                        last_activity_at_ms = excluded.last_activity_at_ms,
                        last_message_preview = excluded.last_message_preview,
                        last_author_user_id = excluded.last_author_user_id,
                        unread_count = conversation_meta.unread_count + excluded.unread_count",
                    params![
                        entry.topic.as_bytes().as_slice(),
                        hash.as_slice(),
                        entry.timestamp as i64,
                        entry.text_preview.as_str(),
                        sender.as_slice(),
                        unread_increment,
                    ],
                )
                .std_context("update conversation meta for legacy chat message")?;
            }
        }
        tx.execute(
            "INSERT INTO migration_markers (name, version, completed_at_ms)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(name) DO UPDATE SET version = excluded.version,
                                             completed_at_ms = excluded.completed_at_ms",
            params![MIGRATION_NAME, MIGRATION_VERSION, unix_now_ms() as i64],
        )
        .std_context("record legacy chat history migration marker")?;
        tx.commit()
            .std_context("commit legacy chat history import")?;
        Ok(inserted)
    }

    /// Register an epoch's topic for a stable group identity.
    ///
    /// This is intentionally a mapping-only operation: existing message rows
    /// retain their original topic and are never copied or rewritten.
    pub fn register_group_epoch(
        &self,
        group_id: [u8; 32],
        epoch: u64,
        topic: [u8; 32],
    ) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO group_epoch_topics (group_id, epoch, topic)
             VALUES (?1, ?2, ?3)",
            params![group_id.as_slice(), epoch as i64, topic.as_slice()],
        )
        .std_context("register group epoch")?;
        Ok(conn.changes() > 0)
    }

    /// Return the known epoch/topic mappings for a group, oldest first.
    pub fn list_group_epochs(&self, group_id: &[u8; 32]) -> Result<Vec<(u64, [u8; 32])>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT epoch, topic FROM group_epoch_topics
                 WHERE group_id = ?1 ORDER BY epoch ASC",
            )
            .std_context("prepare list group epochs")?;
        let mut rows = stmt
            .query([group_id.as_slice()])
            .std_context("query list group epochs")?;
        let mut result = Vec::new();
        while let Some(row) = rows.next().std_context("next group epoch")? {
            let topic_blob: Vec<u8> = row.get(1).std_context("get group epoch topic")?;
            let topic: [u8; 32] = topic_blob
                .try_into()
                .map_err(|_| anyhow!("invalid stored group epoch topic"))?;
            let epoch = row.get::<_, i64>(0).map_err(|error| anyhow!(error))? as u64;
            result.push((epoch, topic));
        }
        Ok(result)
    }

    /// Return chat history for every locally known epoch of a group.
    ///
    /// Results are chronological across epoch boundaries. Pagination is
    /// applied after merging the topics, so the UI can treat all epochs as a
    /// single conversation. Messages are not duplicated when an epoch mapping
    /// is registered repeatedly.
    pub fn get_messages_for_group(
        &self,
        group_id: &[u8; 32],
        offset: usize,
        limit: usize,
    ) -> Result<Vec<ChatMessageRow>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT m.msg_hash, m.topic, m.sender, m.timestamp_ms, m.kind,
                        m.body, m.signed_bytes, m.delivery_state,
                        m.image_identifier, m.media_metadata, m.id
                 FROM messages AS m
                 WHERE m.topic IN (
                     SELECT topic FROM group_epoch_topics WHERE group_id = ?1
                 )
                 ORDER BY m.timestamp_ms ASC, m.id ASC
                 LIMIT ?2 OFFSET ?3",
            )
            .std_context("prepare get messages for group")?;
        let mut rows = stmt
            .query(params![group_id.as_slice(), limit as i64, offset as i64])
            .std_context("query get messages for group")?;
        let mut result = Vec::new();
        while let Some(row) = rows.next().std_context("next group message")? {
            result.push(row_to_chat_message(row)?);
        }
        Ok(result)
    }

    /// Count all stored messages across a group's known epochs.
    pub fn count_messages_for_group(&self, group_id: &[u8; 32]) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM messages
                 WHERE topic IN (
                     SELECT topic FROM group_epoch_topics WHERE group_id = ?1
                 )",
                [group_id.as_slice()],
                |row| row.get(0),
            )
            .std_context("count messages for group")?;
        Ok(count as usize)
    }

    /// Return chat messages for a given topic, most recent first,
    /// with optional pagination (`limit` + `offset`).
    pub fn get_messages_for_topic(
        &self,
        topic: &[u8; 32],
        limit: usize,
        offset: usize,
    ) -> Result<Vec<ChatMessageRow>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT msg_hash, topic, sender, timestamp_ms, kind, body,
                        signed_bytes, delivery_state, image_identifier, media_metadata, id
                 FROM messages
                 WHERE topic = ?1
                 ORDER BY timestamp_ms ASC, id ASC
                 LIMIT ?2 OFFSET ?3",
            )
            .std_context("prepare get_messages_for_topic")?;
        let mut rows = stmt
            .query(params![topic.as_slice(), limit as i64, offset as i64])
            .std_context("query get_messages_for_topic")?;
        let mut results = Vec::new();
        while let Some(row) = rows.next().std_context("next row")? {
            results.push(row_to_chat_message(row)?);
        }
        Ok(results)
    }

    /// Return newest-first chat messages using a stable `(timestamp_ms, id)`
    /// cursor, which is the shape the desktop bridge pages backwards with.
    pub fn get_messages_for_topic_before(
        &self,
        topic: &[u8; 32],
        before: Option<(i64, i64)>,
        limit: usize,
    ) -> Result<Vec<ChatMessageRow>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT msg_hash, topic, sender, timestamp_ms, kind, body,
                        signed_bytes, delivery_state, image_identifier, media_metadata, id
                 FROM messages
                 WHERE topic = ?1
                   AND (?2 IS NULL OR timestamp_ms < ?2 OR (timestamp_ms = ?2 AND id < ?3))
                 ORDER BY timestamp_ms DESC, id DESC
                 LIMIT ?4",
            )
            .std_context("prepare get_messages_for_topic_before")?;
        let mut rows = stmt
            .query(params![
                topic.as_slice(),
                before.map(|value| value.0),
                before.map(|value| value.1),
                limit as i64
            ])
            .std_context("query get_messages_for_topic_before")?;
        let mut results = Vec::new();
        while let Some(row) = rows.next().std_context("next row")? {
            results.push(row_to_chat_message(row)?);
        }
        Ok(results)
    }

    /// Count messages for a topic.
    pub fn count_messages_for_topic(&self, topic: &[u8; 32]) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE topic = ?1",
                [topic.as_slice()],
                |row| row.get(0),
            )
            .std_context("count messages for topic")?;
        Ok(count as usize)
    }

    /// Find a message by its blake3 hash.
    pub fn find_message_by_hash(&self, msg_hash: &[u8; 32]) -> Result<Option<ChatMessageRow>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT msg_hash, topic, sender, timestamp_ms, kind, body,
                        signed_bytes, delivery_state, image_identifier, media_metadata, id
                 FROM messages WHERE msg_hash = ?1",
            )
            .std_context("prepare find_message_by_hash")?;
        let mut rows = stmt
            .query([msg_hash.as_slice()])
            .std_context("query find_message_by_hash")?;
        if let Some(row) = rows.next().std_context("next row")? {
            Ok(Some(row_to_chat_message(row)?))
        } else {
            Ok(None)
        }
    }

    fn delivery_state_rank(value: &str) -> u8 {
        match value {
            "queued" => 0,
            "host_accepted" => 1,
            "awaiting_recipient" | "retryable_failure" | "ambiguous_timeout" => 2,
            "room_published" | "recipient_acknowledged" => 3,
            "seen" => 4,
            "rejected" => 5,
            _ => 0,
        }
    }

    fn normalize_delivery_state(value: &str) -> String {
        match value {
            "sent" => "host_accepted",
            "acked" | "delivered" => "recipient_acknowledged",
            other => other,
        }
        .to_owned()
    }

    /// Advance a message's evidence-backed delivery label without allowing a
    /// late observation to regress it.
    pub fn update_message_delivery_state_monotonic(
        &self,
        msg_hash: &[u8; 32],
        new_state: &str,
    ) -> Result<bool> {
        let new_state = Self::normalize_delivery_state(new_state);
        let conn = self.conn.lock().unwrap();
        let current: Option<String> = conn
            .query_row(
                "SELECT delivery_state FROM messages WHERE msg_hash=?1",
                [msg_hash.as_slice()],
                |row| row.get(0),
            )
            .optional()
            .std_context("read message delivery state")?;
        let Some(current) = current else {
            return Ok(false);
        };
        if Self::delivery_state_rank(&new_state) < Self::delivery_state_rank(&current) {
            return Ok(false);
        }
        let changed = conn
            .execute(
                "UPDATE messages SET delivery_state=?1 WHERE msg_hash=?2 AND delivery_state != ?1",
                params![new_state, msg_hash.as_slice()],
            )
            .std_context("advance message delivery state")?;
        Ok(changed > 0)
    }

    /// Record verified recipient acknowledgement evidence.  The message is
    /// promoted only after every known recipient has acknowledged it.
    pub fn record_recipient_ack(
        &self,
        msg_hash: &[u8; 32],
        recipient_device_id: &[u8],
        observed_at_ms: u64,
    ) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO message_delivery_evidence
             (msg_hash,recipient_device_id,evidence_kind,observed_at_ms)
             VALUES (?1,?2,'recipient_ack',?3)",
            params![
                msg_hash.as_slice(),
                recipient_device_id,
                observed_at_ms as i64
            ],
        )
        .std_context("record recipient acknowledgement evidence")?;
        let changed = conn
            .execute(
                "UPDATE messages SET delivery_state='recipient_acknowledged'
                 WHERE msg_hash=?1 AND NOT EXISTS (
                   SELECT 1 FROM outbox o
                   WHERE o.msg_id=?1 AND o.status != ?2
                 ) AND delivery_state != 'recipient_acknowledged'",
                params![msg_hash.as_slice(), DeliveryStatus::Acked as u8],
            )
            .std_context("advance recipient acknowledgement state")?;
        Ok(changed > 0)
    }

    /// Record a concrete room publication observation.  Gossip send success
    /// alone must not call this method.
    pub fn record_room_publication(
        &self,
        msg_hash: &[u8; 32],
        publication_id: &[u8],
        observed_at_ms: u64,
    ) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO message_delivery_evidence
             (msg_hash,recipient_device_id,evidence_kind,observed_at_ms)
             VALUES (?1,?2,'room_publication',?3)",
            params![msg_hash.as_slice(), publication_id, observed_at_ms as i64],
        )
        .std_context("record room publication evidence")?;
        let changed = conn
            .execute(
                "UPDATE messages SET delivery_state='room_published'
                 WHERE msg_hash=?1 AND delivery_state IN ('queued','host_accepted','sent')",
                [msg_hash.as_slice()],
            )
            .std_context("advance room publication state")?;
        Ok(changed > 0)
    }

    /// Monotonically advance a conversation read watermark. Ordering is
    /// `(timestamp, message id)` so offline updates cannot move backwards.
    pub fn mark_message_read(
        &self,
        conversation_id: &[u8; 32],
        reader_id: &[u8],
        through_timestamp_ms: u64,
        through_message_id: &[u8; 32],
    ) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let current: Option<(i64, Vec<u8>)> = conn
            .query_row(
                "SELECT through_timestamp_ms,through_message_id FROM message_read_markers
                 WHERE conversation_id=?1 AND reader_id=?2",
                params![conversation_id.as_slice(), reader_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .std_context("read conversation watermark")?;
        if let Some((timestamp, id)) = current {
            if (through_timestamp_ms, through_message_id.to_vec()) <= (timestamp as u64, id) {
                return Ok(false);
            }
        }
        conn.execute(
            "INSERT INTO message_read_markers
             (conversation_id,reader_id,through_timestamp_ms,through_message_id,updated_at_ms)
             VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(conversation_id,reader_id) DO UPDATE SET
               through_timestamp_ms=excluded.through_timestamp_ms,
               through_message_id=excluded.through_message_id,
               updated_at_ms=excluded.updated_at_ms",
            params![
                conversation_id.as_slice(),
                reader_id,
                through_timestamp_ms as i64,
                through_message_id.as_slice(),
                unix_now_ms() as i64
            ],
        )
        .std_context("mark conversation read")?;
        conn.execute(
            "UPDATE conversation_meta SET unread_count=0 WHERE conversation_id=?1",
            [conversation_id.as_slice()],
        )
        .std_context("clear conversation unread count")?;
        Ok(true)
    }

    /// Return the durable read watermark for a conversation and reader.
    pub fn conversation_read_marker(
        &self,
        conversation_id: &[u8; 32],
        reader_id: &[u8],
    ) -> Result<Option<(u64, [u8; 32])>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT through_timestamp_ms,through_message_id FROM message_read_markers
             WHERE conversation_id=?1 AND reader_id=?2",
            params![conversation_id.as_slice(), reader_id],
            |row| {
                let id: Vec<u8> = row.get(1)?;
                let id: [u8; 32] = id.try_into().map_err(|_| rusqlite::Error::InvalidQuery)?;
                Ok((row.get::<_, i64>(0)? as u64, id))
            },
        )
        .optional()
        .std_context("read conversation marker")
    }

    /// Update the delivery state of a message identified by its hash.
    pub fn update_message_delivery_state(
        &self,
        msg_hash: &[u8; 32],
        new_state: &str,
    ) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let affected = conn
            .execute(
                "UPDATE messages SET delivery_state = ?1 WHERE msg_hash = ?2",
                params![new_state, msg_hash.as_slice()],
            )
            .std_context("update message delivery state")?;
        Ok(affected > 0)
    }

    /// Persist attachment metadata by content identity, not by UI row index.
    pub fn update_media_metadata(
        &self,
        msg_hash: &[u8; 32],
        metadata: &crate::video_playback::MediaMetadata,
    ) -> Result<bool> {
        let encoded = serde_json::to_string(metadata).std_context("encode media metadata")?;
        let conn = self.conn.lock().unwrap();
        let affected = conn
            .execute(
                "UPDATE messages SET media_metadata = ?1 WHERE msg_hash = ?2",
                params![encoded, msg_hash.as_slice()],
            )
            .std_context("update media metadata")?;
        Ok(affected > 0)
    }

    /// Remove all messages for a topic (used when a room is deleted).
    pub fn delete_messages_for_topic(&self, topic: &[u8; 32]) -> Result<usize> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .std_context("begin topic history deletion")?;
        tx.execute(
            "INSERT OR REPLACE INTO chat_history_tombstones (topic, deleted_at_ms)
             VALUES (?1, ?2)",
            params![topic.as_slice(), unix_now_ms() as i64],
        )
        .std_context("record topic history tombstone")?;
        tx.execute(
            "DELETE FROM direct_offer_state WHERE topic=?1",
            [topic.as_slice()],
        )
        .std_context("delete direct offer state")?;
        let deleted = tx
            .execute("DELETE FROM messages WHERE topic = ?1", [topic.as_slice()])
            .std_context("delete messages for topic")?;
        tx.commit().std_context("commit topic history deletion")?;
        Ok(deleted)
    }

    /// Return up to `count` most recent messages across all topics.
    pub fn get_recent_messages(&self, count: usize) -> Result<Vec<ChatMessageRow>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT msg_hash, topic, sender, timestamp_ms, kind, body,
                        signed_bytes, delivery_state, image_identifier, media_metadata, id
                 FROM messages
                 ORDER BY timestamp_ms DESC
                 LIMIT ?1",
            )
            .std_context("prepare get_recent_messages")?;
        let mut rows = stmt
            .query([count as i64])
            .std_context("query get_recent_messages")?;
        let mut results = Vec::new();
        while let Some(row) = rows.next().std_context("next row")? {
            results.push(row_to_chat_message(row)?);
        }
        results.reverse(); // oldest first for display
        Ok(results)
    }

    /// Return ALL messages ordered by timestamp (oldest first).
    pub fn get_all_messages(&self) -> Result<Vec<ChatMessageRow>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT msg_hash, topic, sender, timestamp_ms, kind, body,
                        signed_bytes, delivery_state, image_identifier, media_metadata, id
                 FROM messages
                 ORDER BY timestamp_ms ASC",
            )
            .std_context("prepare get_all_messages")?;
        let mut rows = stmt.query([]).std_context("query get_all_messages")?;
        let mut results = Vec::new();
        while let Some(row) = rows.next().std_context("next row")? {
            results.push(row_to_chat_message(row)?);
        }
        Ok(results)
    }

    /// Query the `messages` table with optional hex-prefix filters on the
    /// sender public key and the topic, newest first.
    ///
    /// Exposed to the MCP diagnostic server (`boru_get_message_store` /
    /// `boru_wait_for_message_delivery`).  Prefixes must contain only hex
    /// characters (callers validate); the match is case-insensitive on the
    /// uppercase `hex()` rendering of the stored blob.  The limit is clamped
    /// to `[1, 500]` rows.
    pub fn query_messages(
        &self,
        sender_hex_prefix: Option<&str>,
        topic_hex_prefix: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChatMessageRow>> {
        let conn = self.conn.lock().unwrap();
        let limit = limit.clamp(1, 500) as i64;

        let mut sql = String::from(
            "SELECT msg_hash, topic, sender, timestamp_ms, kind, body,\n\
                    signed_bytes, delivery_state, image_identifier, media_metadata, id\n\
             FROM messages",
        );
        let mut conditions: Vec<String> = Vec::new();
        if let Some(p) = sender_hex_prefix {
            if !p.is_empty() {
                conditions.push(format!("hex(sender) LIKE ?{}", conditions.len() + 1));
            }
        }
        if let Some(p) = topic_hex_prefix {
            if !p.is_empty() {
                conditions.push(format!("hex(topic) LIKE ?{}", conditions.len() + 1));
            }
        }
        if !conditions.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&conditions.join(" AND "));
        }
        sql.push_str(" ORDER BY timestamp_ms DESC LIMIT ?");
        sql.push_str(&(conditions.len() + 1).to_string());

        let mut stmt = conn.prepare(&sql).std_context("prepare query_messages")?;
        let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        if let Some(p) = sender_hex_prefix {
            if !p.is_empty() {
                params.push(Box::new(format!("{}%", p.to_ascii_uppercase())));
            }
        }
        if let Some(p) = topic_hex_prefix {
            if !p.is_empty() {
                params.push(Box::new(format!("{}%", p.to_ascii_uppercase())));
            }
        }
        params.push(Box::new(limit));

        let mut rows = stmt
            .query(
                params
                    .iter()
                    .map(|p| p.as_ref())
                    .collect::<Vec<_>>()
                    .as_slice(),
            )
            .std_context("query query_messages")?;
        let mut results = Vec::new();
        while let Some(row) = rows.next().std_context("next row")? {
            results.push(row_to_chat_message(row)?);
        }
        Ok(results)
    }
}

#[cfg(test)]
mod reply_tests {
    use super::*;

    #[test]
    fn reply_reference_is_idempotent_and_resolves() {
        let store = MessageStore::memory().unwrap();
        let hash = [1u8; 32];
        let parent = [2u8; 32];
        assert!(store.insert_reply_reference(&hash, &parent, false).unwrap());
        assert!(store.insert_reply_reference(&hash, &parent, false).unwrap());
        assert_eq!(store.reply_target(&hash).unwrap(), Some((parent, false)));
        assert_eq!(store.resolve_reply_references(&parent).unwrap(), 1);
        assert_eq!(store.reply_target(&hash).unwrap(), Some((parent, true)));
    }

    #[test]
    fn media_metadata_round_trips_through_message_store() {
        let store = MessageStore::memory().unwrap();
        let hash = [3u8; 32];
        let topic = [4u8; 32];
        let sender = [5u8; 32];
        assert!(store
            .insert_chat_message(
                &hash, &topic, &sender, 123, "file", "clip.mp4", None, None, &sender,
            )
            .unwrap());
        let metadata = crate::video_playback::MediaMetadata {
            duration_ms: Some(2_500),
            width: Some(1080),
            height: Some(1920),
            rotation_degrees: Some(90),
            pixel_aspect_ratio: Some((4, 3)),
            media_type: crate::video_playback::MediaType::Video,
            probe_status: crate::video_playback::ProbeStatus::Ready,
            poster_reference: None,
        };
        assert!(store.update_media_metadata(&hash, &metadata).unwrap());
        let row = store.find_message_by_hash(&hash).unwrap().unwrap();
        assert_eq!(
            serde_json::from_str::<crate::video_playback::MediaMetadata>(
                row.media_metadata.as_deref().unwrap()
            )
            .unwrap(),
            metadata
        );
    }
}
