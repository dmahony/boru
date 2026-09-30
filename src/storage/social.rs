use super::*;

/// A live social post row returned by the local projection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocialPostRow {
    /// Durable unified insertion sequence for stable snapshot pagination.
    pub projection_seq: u64,
    /// Snapshot upper bound carried by each row for cursor construction.
    pub snapshot_max_seq: u64,
    /// Stable post identifier bytes.
    pub post_id: Vec<u8>,
    /// Author public identity bytes.
    pub author_id: Vec<u8>,
    /// Monotonic sequence allocated by the author.
    pub author_seq: u64,
    /// Signed creation timestamp in UTC milliseconds.
    pub created_at_ms: u64,
    /// Stored post body.
    pub body: String,
    /// Signed post audience.
    pub audience: crate::social_types::Audience,
    /// Signed content attachment manifest.
    pub attachments: Vec<crate::social_types::AttachmentManifest>,
    /// Whether the row is tombstoned.
    pub deleted: bool,
}

/// Durable social event projection, including deletion tombstones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocialEventRow {
    /// Stable post identifier.
    pub post_id: Vec<u8>,
    /// Author identity bytes.
    pub author_id: Vec<u8>,
    /// Author sequence.
    pub author_seq: u64,
    /// Creation timestamp.
    pub created_at_ms: u64,
    /// Deletion timestamp when tombstoned.
    pub deleted_at_ms: Option<u64>,
    /// Body, absent for a tombstone.
    pub body: Option<String>,
    /// Signed post audience.
    pub audience: crate::social_types::Audience,
    /// Signed post attachment manifest.
    pub attachments: Vec<crate::social_types::AttachmentManifest>,
    /// Create sequence referenced by a versioned Delete, if present.
    pub delete_create_author_seq: Option<u64>,
    /// Stable Create event ID referenced by a versioned Delete, if present.
    pub delete_create_event_id: Option<[u8; 32]>,
}

/// Result of an idempotent social-post write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocialPostWriteResult {
    /// Stable post identifier bytes.
    pub post_id: Vec<u8>,
    /// Sequence allocated by the author.
    pub author_seq: u64,
    /// Stable canonical event identifier.
    pub event_id: [u8; 32],
    /// Whether a new row was inserted.
    pub inserted: bool,
}

/// Durable reducer outcome for a verified remote event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifiedSocialEventOutcome {
    /// New event and projection were durably applied.
    Applied,
    /// The exact event was already durably recorded.
    Duplicate,
    /// A different valid event claims the same author sequence.
    RecoveryRequired,
}

/// A durable signed social event waiting for delivery to one accepted friend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocialSyncOutboxRow {
    /// Durable row identifier.
    pub id: i64,
    /// Accepted friend receiving the event.
    pub peer_id: Vec<u8>,
    /// Event author identity.
    pub author_id: Vec<u8>,
    /// Stable post identifier.
    pub post_id: Vec<u8>,
    /// Author sequence carried by the event.
    pub author_seq: u64,
    /// Postcard-encoded signed event.
    pub event: Vec<u8>,
    /// Queue state (`queued` or `acked`).
    pub state: String,
    /// Number of delivery attempts.
    pub attempts: u64,
    /// Earliest next delivery time.
    pub next_attempt_at_ms: u64,
}

/// Durable peer-independent local event awaiting signing and fanout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocialDispatchIntent {
    /// Local author identity bytes.
    pub author_id: Vec<u8>,
    /// Stable post identifier.
    pub post_id: Vec<u8>,
    /// Author sequence carried by the unsigned event.
    pub author_seq: u64,
    /// Postcard-encoded unsigned event, or signed bytes after fanout.
    pub event: Vec<u8>,
}

/// Durable locally-authored post draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocialDraftRow {
    /// Stable draft identifier within the author profile.
    pub draft_id: String,
    /// Idempotency key reserved for publishing this draft.
    pub request_id: String,
    /// Draft text body.
    pub body: String,
    /// Intended audience when published.
    pub audience: crate::social_types::Audience,
    /// Content attachment manifest.
    pub attachments: Vec<crate::social_types::AttachmentManifest>,
    /// Local media staging reference; never sent to peers.
    pub media_staging_ref: Option<String>,
    /// Draft creation time in UTC milliseconds.
    pub created_at_ms: u64,
    /// Most recent draft update time in UTC milliseconds.
    pub updated_at_ms: u64,
}

impl Storage {
    pub(crate) fn social_projection_max_seq(&self) -> Result<u64> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT COALESCE(MAX(id),0) FROM social_projection_sequence",
            [],
            |row| row.get::<_, i64>(0),
        )
        .std_context("read social projection snapshot")
        .map(|value| value as u64)
    }
    pub(crate) fn verify_create_reference(
        &self,
        author_id: &[u8; 32],
        post_id: &[u8; 32],
        create_author_seq: u64,
        create_event_id: &[u8; 32],
    ) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT 1 FROM social_event_log WHERE author_id=?1 AND post_id=?2
             AND author_seq=?3 AND event_id=?4 AND event_kind=0 LIMIT 1",
            params![
                author_id.as_slice(),
                post_id.as_slice(),
                create_author_seq as i64,
                create_event_id.as_slice()
            ],
            |_| Ok(()),
        )
        .optional()
        .std_context("verify referenced social Create")
        .map(|found| found.is_some())
    }

    pub(crate) fn get_local_social_create_proof(
        &self,
        author_id: &[u8; 32],
        post_id: &[u8; 32],
    ) -> Result<Option<([u8; 32], Vec<u8>)>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT l.event_id, l.signed_bytes FROM social_event_log l
             JOIN social_posts p ON p.author_id=l.author_id AND p.author_seq=l.author_seq
             WHERE l.author_id=?1 AND p.post_id=?2 AND l.event_kind=0",
            params![author_id.as_slice(), post_id.as_slice()],
            |row| {
                let bytes: Vec<u8> = row.get(0)?;
                let id: [u8; 32] = bytes
                    .try_into()
                    .map_err(|_| rusqlite::Error::InvalidQuery)?;
                Ok((id, row.get(1)?))
            },
        )
        .optional()
        .std_context("read local social Create proof")
    }
    pub(crate) fn save_social_draft(
        &self,
        author_id: &[u8; 32],
        draft: &SocialDraftRow,
    ) -> Result<()> {
        crate::social_types::validate_social_content(&draft.body, &draft.attachments)
            .map_err(|error| anyhow!("invalid social draft: {error}"))?;
        if draft.draft_id.is_empty()
            || draft.draft_id.len() > 128
            || draft.request_id.is_empty()
            || draft.request_id.len() > 128
        {
            return Err(anyhow!("invalid social draft identifier").into());
        }
        let attachments = postcard::to_stdvec(&draft.attachments)
            .map_err(|error| anyhow!("encode social draft attachments: {error}"))?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO social_drafts(author_id,draft_id,request_id,body,audience,attachments,created_at_ms,updated_at_ms,media_staging_ref)
             VALUES (?1,?2,?3,?4,0,?5,?6,?7,?8)
             ON CONFLICT(author_id,draft_id) DO UPDATE SET request_id=excluded.request_id,
               body=excluded.body,audience=excluded.audience,attachments=excluded.attachments,updated_at_ms=excluded.updated_at_ms,media_staging_ref=excluded.media_staging_ref",
            params![author_id.as_slice(), draft.draft_id, draft.request_id, draft.body, attachments,
                draft.created_at_ms as i64, draft.updated_at_ms as i64, draft.media_staging_ref],
        ).std_context("save social draft")?;
        Ok(())
    }

    pub(crate) fn get_social_draft(
        &self,
        author_id: &[u8; 32],
        draft_id: &str,
    ) -> Result<Option<SocialDraftRow>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT draft_id,request_id,body,audience,attachments,created_at_ms,updated_at_ms,media_staging_ref FROM social_drafts WHERE author_id=?1 AND draft_id=?2",
            params![author_id.as_slice(), draft_id], |row| {
                if row.get::<_, i64>(3)? != 0 { return Err(rusqlite::Error::InvalidQuery); }
                let encoded: Vec<u8> = row.get(4)?;
                let attachments = postcard::from_bytes(&encoded).map_err(|e| rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Blob, Box::new(e)))?;
                Ok(SocialDraftRow { draft_id: row.get(0)?, request_id: row.get(1)?, body: row.get(2)?,
                    audience: crate::social_types::Audience::Friends, attachments,
                    created_at_ms: row.get::<_, i64>(5)? as u64, updated_at_ms: row.get::<_, i64>(6)? as u64,
                    media_staging_ref: row.get(7)? })
            }).optional().std_context("read social draft")
    }

    pub(crate) fn delete_social_draft(&self, author_id: &[u8; 32], draft_id: &str) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM social_drafts WHERE author_id=?1 AND draft_id=?2",
            params![author_id.as_slice(), draft_id],
        )
        .std_context("delete social draft")
        .map(|changed| changed != 0)
    }

    pub(crate) fn social_sync_cursor(
        &self,
        owner: &[u8; 32],
        peer: &[u8; 32],
        author: &[u8; 32],
    ) -> Result<u64> {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT last_author_seq FROM social_sync_cursors WHERE owner_id=?1 AND peer_id=?2 AND author_id=?3",
            params![owner.as_slice(), peer.as_slice(), author.as_slice()], |row| row.get::<_, i64>(0))
            .optional().std_context("read social sync cursor").map(|value| value.unwrap_or(0) as u64)
    }

    pub(crate) fn advance_social_sync_cursor(
        &self,
        owner: &[u8; 32],
        peer: &[u8; 32],
        author: &[u8; 32],
        sequence: u64,
        now_ms: u64,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("INSERT INTO social_sync_cursors(owner_id,peer_id,author_id,last_author_seq,updated_at_ms) VALUES (?1,?2,?3,?4,?5)
            ON CONFLICT(owner_id,peer_id,author_id) DO UPDATE SET last_author_seq=MAX(last_author_seq,excluded.last_author_seq),updated_at_ms=excluded.updated_at_ms",
            params![owner.as_slice(), peer.as_slice(), author.as_slice(), sequence as i64, now_ms as i64])
            .std_context("advance social sync cursor")?;
        Ok(())
    }

    pub(crate) fn list_social_events_after(
        &self,
        author: &[u8; 32],
        after_seq: u64,
        limit: usize,
    ) -> Result<Vec<SocialEventRow>> {
        let conn = self.conn.lock().unwrap();
        // Remote history is reconstructed from the verified envelope ledger;
        // the materialized post table is only the fallback for local authors,
        // whose events predate the remote-event ledger.
        let mut ledger_stmt = conn
            .prepare(
                "SELECT signed_bytes FROM social_event_log
                 WHERE author_id = ?1 AND author_seq > ?2
                   AND NOT EXISTS (
                       SELECT 1 FROM social_event_quarantine q
                       WHERE q.author_id = social_event_log.author_id
                         AND q.author_seq = social_event_log.author_seq
                   )
                 ORDER BY author_seq ASC LIMIT ?3",
            )
            .std_context("prepare ledger social event history")?;
        let ledger_rows = ledger_stmt
            .query_map(
                params![author.as_slice(), after_seq as i64, limit.min(100) as i64],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .std_context("query ledger social event history")?;
        let mut ledger_events = Vec::new();
        for encoded in ledger_rows {
            let encoded = encoded.std_context("read ledger social event history row")?;
            let signed: crate::social_protocol::SignedSocialEvent = postcard::from_bytes(&encoded)
                .map_err(|error| anyhow!("decode ledger social event history: {error}"))?;
            ledger_events.push(match signed.event {
                crate::social_protocol::SocialEvent::Create {
                    post_id,
                    author_seq,
                    created_at_ms,
                    audience,
                    body,
                    attachments,
                } => SocialEventRow {
                    post_id: post_id.to_vec(),
                    author_id: author.to_vec(),
                    author_seq,
                    created_at_ms,
                    deleted_at_ms: None,
                    body: Some(body),
                    audience,
                    attachments,
                    delete_create_author_seq: None,
                    delete_create_event_id: None,
                },
                crate::social_protocol::SocialEvent::Delete {
                    post_id,
                    author_seq,
                    deleted_at_ms,
                } => SocialEventRow {
                    post_id: post_id.to_vec(),
                    author_id: author.to_vec(),
                    author_seq,
                    created_at_ms: 0,
                    deleted_at_ms: Some(deleted_at_ms),
                    body: None,
                    audience: crate::social_types::Audience::Friends,
                    attachments: Vec::new(),
                    delete_create_author_seq: None,
                    delete_create_event_id: None,
                },
                crate::social_protocol::SocialEvent::DeleteV2 {
                    post_id,
                    author_seq,
                    deleted_at_ms,
                    create_author_seq,
                    create_event_id,
                } => SocialEventRow {
                    post_id: post_id.to_vec(),
                    author_id: author.to_vec(),
                    author_seq,
                    created_at_ms: 0,
                    deleted_at_ms: Some(deleted_at_ms),
                    body: None,
                    audience: crate::social_types::Audience::Friends,
                    attachments: Vec::new(),
                    delete_create_author_seq: Some(create_author_seq),
                    delete_create_event_id: Some(create_event_id),
                },
            });
        }
        if !ledger_events.is_empty() {
            return Ok(ledger_events);
        }
        let mut stmt = conn
            .prepare(
                "SELECT post_id, author_id, author_seq, created_at_ms, deleted_at_ms, body, audience, attachments
             FROM social_posts WHERE author_id = ?1 AND author_seq > ?2
             ORDER BY author_seq ASC LIMIT ?3",
            )
            .std_context("prepare social event history")?;
        let rows = stmt
            .query_map(
                params![author.as_slice(), after_seq as i64, limit.min(100) as i64],
                |row| {
                    Ok(SocialEventRow {
                        post_id: row.get(0)?,
                        author_id: row.get(1)?,
                        author_seq: row.get::<_, i64>(2)? as u64,
                        created_at_ms: row.get::<_, i64>(3)? as u64,
                        deleted_at_ms: row.get::<_, Option<i64>>(4)?.map(|v| v as u64),
                        body: row.get(5)?,
                        audience: match row.get::<_, i64>(6)? {
                            0 => crate::social_types::Audience::Friends,
                            _ => return Err(rusqlite::Error::InvalidQuery),
                        },
                        attachments: postcard::from_bytes::<
                            Vec<crate::social_types::AttachmentManifest>,
                        >(&row.get::<_, Vec<u8>>(7)?)
                        .map_err(|e| {
                            rusqlite::Error::FromSqlConversionFailure(
                                7,
                                rusqlite::types::Type::Blob,
                                Box::new(e),
                            )
                        })?,
                        delete_create_author_seq: None,
                        delete_create_event_id: None,
                    })
                },
            )
            .std_context("query social event history")?;
        rows.map(|row| row.std_context("read social event history row"))
            .collect()
    }

    pub(crate) fn enqueue_social_sync(
        &self,
        peer_id: &[u8; 32],
        author_id: &[u8; 32],
        post_id: &[u8; 32],
        author_seq: u64,
        event: &[u8],
        next_attempt_at_ms: u64,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO social_sync_outbox
             (peer_id, author_id, post_id, author_seq, event, next_attempt_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(peer_id, author_id, post_id, author_seq) DO UPDATE SET
                 event = excluded.event,
                 state = CASE WHEN social_sync_outbox.state = 'acked' THEN 'acked' ELSE 'queued' END,
                 next_attempt_at_ms = MIN(social_sync_outbox.next_attempt_at_ms, excluded.next_attempt_at_ms)",
            params![peer_id.as_slice(), author_id.as_slice(), post_id.as_slice(), author_seq as i64, event, next_attempt_at_ms as i64],
        ).std_context("enqueue social sync event")?;
        Ok(())
    }

    pub(crate) fn list_social_dispatch_intents(
        &self,
        limit: usize,
    ) -> Result<Vec<SocialDispatchIntent>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT author_id, post_id, author_seq, event FROM social_dispatch_intents ORDER BY id LIMIT ?1").std_context("prepare social dispatch intents")?;
        let rows = stmt
            .query_map(params![limit.min(100) as i64], |row| {
                Ok(SocialDispatchIntent {
                    author_id: row.get(0)?,
                    post_id: row.get(1)?,
                    author_seq: row.get::<_, i64>(2)? as u64,
                    event: row.get(3)?,
                })
            })
            .std_context("query social dispatch intents")?;
        rows.map(|row| row.std_context("read social dispatch intent"))
            .collect()
    }

    pub(crate) fn complete_social_dispatch_intent(
        &self,
        intent: &SocialDispatchIntent,
        peers: &[([u8; 32], u64)],
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let tx = conn
            .unchecked_transaction()
            .std_context("begin social dispatch fanout")?;
        for (peer, next_attempt) in peers {
            tx.execute("INSERT INTO social_sync_outbox (peer_id,author_id,post_id,author_seq,event,next_attempt_at_ms) VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(peer_id,author_id,post_id,author_seq) DO NOTHING", params![peer.as_slice(), intent.author_id, intent.post_id, intent.author_seq as i64, intent.event, *next_attempt as i64]).std_context("materialize social dispatch")?;
        }
        tx.execute("DELETE FROM social_dispatch_intents WHERE author_id=?1 AND post_id=?2 AND author_seq=?3", params![intent.author_id, intent.post_id, intent.author_seq as i64]).std_context("complete social dispatch intent")?;
        tx.commit().std_context("commit social dispatch fanout")
    }

    /// Return queued events due for delivery, oldest first.
    pub(crate) fn list_due_social_sync(
        &self,
        now_ms: u64,
        limit: usize,
    ) -> Result<Vec<SocialSyncOutboxRow>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, peer_id, author_id, post_id, author_seq, event, state, attempts, next_attempt_at_ms
             FROM social_sync_outbox
             WHERE state = 'queued' AND next_attempt_at_ms <= ?1
             ORDER BY id LIMIT ?2",
        ).std_context("prepare due social sync")?;
        let rows = stmt
            .query_map(params![now_ms as i64, limit.min(100) as i64], |row| {
                Ok(SocialSyncOutboxRow {
                    id: row.get(0)?,
                    peer_id: row.get(1)?,
                    author_id: row.get(2)?,
                    post_id: row.get(3)?,
                    author_seq: row.get::<_, i64>(4)? as u64,
                    event: row.get(5)?,
                    state: row.get(6)?,
                    attempts: row.get::<_, i64>(7)? as u64,
                    next_attempt_at_ms: row.get::<_, i64>(8)? as u64,
                })
            })
            .std_context("query due social sync")?;
        rows.map(|row| row.std_context("read due social sync row"))
            .collect()
    }

    pub(crate) fn finish_social_sync_attempt(
        &self,
        id: i64,
        success: bool,
        next_attempt_at_ms: u64,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE social_sync_outbox SET state = CASE WHEN ?1 THEN 'acked' ELSE 'queued' END,
             attempts = attempts + 1, next_attempt_at_ms = ?2,
             acked_at_ms = CASE WHEN ?1 THEN ?2 ELSE acked_at_ms END WHERE id = ?3",
            params![success, next_attempt_at_ms as i64, id],
        )
        .std_context("finish social sync attempt")?;
        Ok(())
    }

    /// Complete a queued event when an acknowledgement arrives without the
    /// worker's row id. The full delivery key prevents cross-event ACK reuse.
    pub(crate) fn finish_social_sync_by_key(
        &self,
        peer_id: &[u8; 32],
        author_id: &[u8; 32],
        post_id: &[u8; 32],
        author_seq: u64,
        acked_at_ms: u64,
    ) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let changed = conn
            .execute(
                "UPDATE social_sync_outbox
                 SET state = 'acked', attempts = attempts + 1,
                     next_attempt_at_ms = ?1, acked_at_ms = ?1
                 WHERE peer_id = ?2 AND author_id = ?3 AND post_id = ?4
                   AND author_seq = ?5 AND state != 'acked'",
                params![
                    acked_at_ms as i64,
                    peer_id.as_slice(),
                    author_id.as_slice(),
                    post_id.as_slice(),
                    author_seq as i64,
                ],
            )
            .std_context("ack social sync event")?;
        Ok(changed > 0)
    }

    pub(crate) fn apply_remote_social_event_with_cursor(
        &self,
        owner_id: &[u8; 32],
        peer_id: &[u8; 32],
        author_id: &[u8; 32],
        post_id: &[u8; 32],
        author_seq: u64,
        created_at_ms: u64,
        body: Option<&str>,
        audience: crate::social_types::Audience,
        attachments: &[crate::social_types::AttachmentManifest],
        deleted_at_ms: Option<u64>,
        event_id: &[u8; 32],
        signed_bytes: &[u8],
        now_ms: u64,
        fail_at: Option<SocialWriteFault>,
    ) -> Result<VerifiedSocialEventOutcome> {
        let conn = self.conn.lock().unwrap();
        let tx = conn
            .unchecked_transaction()
            .std_context("begin remote social event")?;
        let quarantined: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM social_event_quarantine WHERE author_id = ?1 AND author_seq = ?2)",
            params![author_id.as_slice(), author_seq as i64],
            |row| row.get(0),
        ).std_context("check social sequence quarantine")?;
        if quarantined {
            tx.execute("INSERT OR IGNORE INTO social_event_quarantine(author_id, author_seq, event_id, signed_bytes, reason, quarantined_at_ms) VALUES (?1, ?2, ?3, ?4, 'conflicting author sequence', 0)", params![author_id.as_slice(), author_seq as i64, event_id.as_slice(), signed_bytes]).std_context("retain subsequent social sequence claimant")?;
            tx.commit()
                .std_context("commit quarantined social sequence")?;
            return Ok(VerifiedSocialEventOutcome::RecoveryRequired);
        }
        let prior: Option<(Vec<u8>, Vec<u8>)> = tx.query_row(
            "SELECT event_id, signed_bytes FROM social_event_log WHERE author_id = ?1 AND author_seq = ?2 LIMIT 1",
            params![author_id.as_slice(), author_seq as i64],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional().std_context("find verified social sequence")?;
        if let Some((prior_id, prior_bytes)) = prior {
            if prior_id.as_slice() == event_id && prior_bytes == signed_bytes {
                tx.commit().std_context("commit duplicate social event")?;
                return Ok(VerifiedSocialEventOutcome::Duplicate);
            }
            tx.execute("INSERT OR IGNORE INTO social_event_quarantine(author_id, author_seq, event_id, signed_bytes, reason, quarantined_at_ms) SELECT author_id, author_seq, event_id, signed_bytes, 'conflicting author sequence', 0 FROM social_event_log WHERE author_id = ?1 AND author_seq = ?2", params![author_id.as_slice(), author_seq as i64]).std_context("quarantine prior social event")?;
            tx.execute("INSERT INTO social_event_quarantine(author_id, author_seq, event_id, signed_bytes, reason, quarantined_at_ms) VALUES (?1, ?2, ?3, ?4, 'conflicting author sequence', 0) ON CONFLICT(author_id, author_seq, event_id) DO UPDATE SET signed_bytes = excluded.signed_bytes", params![author_id.as_slice(), author_seq as i64, event_id.as_slice(), signed_bytes]).std_context("quarantine conflicting social event")?;
            tx.execute(
                "DELETE FROM social_posts WHERE author_id = ?1 AND author_seq = ?2",
                params![author_id.as_slice(), author_seq as i64],
            )
            .std_context("hide conflicted social post")?;
            tx.commit().std_context("commit social event conflict")?;
            return Ok(VerifiedSocialEventOutcome::RecoveryRequired);
        }
        tx.execute("INSERT INTO social_event_log(author_id, author_seq, event_id, signed_bytes, event_kind, post_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6)", params![author_id.as_slice(), author_seq as i64, event_id.as_slice(), signed_bytes, if deleted_at_ms.is_some() { 1 } else { 0 }, post_id.as_slice()]).std_context("record verified social event")?;
        tx.execute(
            "INSERT OR IGNORE INTO social_projection_sequence(author_id,post_id) VALUES (?1,?2)",
            params![author_id.as_slice(), post_id.as_slice()],
        )
        .std_context("allocate social projection sequence")?;
        let existing: Option<(i64, i64)> = tx.query_row(
            "SELECT author_seq, deleted FROM social_posts WHERE post_id = ?1 AND author_id = ?2",
            params![post_id.as_slice(), author_id.as_slice()], |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional().std_context("find remote social event")?;
        let _changed = match (body, deleted_at_ms, existing) {
            (Some(text), None, None) => {
                let audience_id = match audience {
                    crate::social_types::Audience::Friends => 0_i64,
                };
                tx.execute("INSERT INTO social_posts(post_id, author_id, author_seq, created_at_ms, body, audience, attachments) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![post_id.as_slice(), author_id.as_slice(), author_seq as i64, created_at_ms as i64, text, audience_id, postcard::to_stdvec(attachments).map_err(|e| anyhow!("encode social attachments: {e}"))?])
                    .std_context("insert remote social post")?;
                tx.execute("INSERT INTO social_author_sequences(author_id, next_seq) VALUES (?1, ?2) ON CONFLICT(author_id) DO UPDATE SET next_seq = MAX(next_seq, excluded.next_seq)",
                    params![author_id.as_slice(), (author_seq + 1) as i64])
                    .std_context("advance remote social sequence")?;
                true
            }
            (None, Some(deleted_at), Some((_, deleted))) if deleted == 0 => {
                tx.execute("UPDATE social_posts SET deleted = 1, deleted_at_ms = ?1 WHERE post_id = ?2 AND author_id = ?3",
                    params![deleted_at as i64, post_id.as_slice(), author_id.as_slice()])
                    .std_context("delete remote social post")?;
                true
            }
            // A delete received before its create is retained only in the
            // verified-event ledger.  The ledger is the canonical tombstone
            // state; do not materialize a body-less row in social_posts.
            (None, Some(_), None) => false,
            _ => false,
        };
        if fail_at == Some(SocialWriteFault::BeforeCursor) {
            return Err(anyhow!("injected social cursor database failure").into());
        }
        tx.execute(
            "INSERT INTO social_sync_cursors(owner_id,peer_id,author_id,last_author_seq,updated_at_ms)
             VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(owner_id,peer_id,author_id) DO UPDATE SET
               last_author_seq=MAX(last_author_seq,excluded.last_author_seq),
               updated_at_ms=excluded.updated_at_ms",
            params![
                owner_id.as_slice(),
                peer_id.as_slice(),
                author_id.as_slice(),
                author_seq as i64,
                now_ms as i64,
            ],
        )
        .std_context("advance remote social sync cursor")?;
        if fail_at == Some(SocialWriteFault::BeforeCommit) {
            return Err(anyhow!("injected remote social database failure").into());
        }
        tx.commit().std_context("commit remote social event")?;
        Ok(VerifiedSocialEventOutcome::Applied)
    }

    pub(crate) fn create_social_post(
        &self,
        author_id: &[u8; 32],
        request_id: &str,
        request_hash: &[u8; 32],
        post_id: &[u8; 32],
        body: &str,
        audience: crate::social_types::Audience,
        attachments: &[crate::social_types::AttachmentManifest],
        created_at_ms: u64,
        sign_event: impl FnOnce(u64) -> anyhow::Result<crate::social_protocol::SignedSocialEvent>,
        fail_at: Option<SocialWriteFault>,
    ) -> Result<SocialPostWriteResult> {
        let conn = self.conn.lock().unwrap();
        let tx = conn
            .unchecked_transaction()
            .std_context("begin social post")?;
        if let Some((existing_hash, existing_post)) = tx
            .query_row(
                "SELECT request_hash, post_id FROM social_requests
                 WHERE author_id = ?1 AND request_id = ?2",
                params![author_id.as_slice(), request_id],
                |row| Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, Vec<u8>>(1)?)),
            )
            .optional()
            .std_context("check social request")?
        {
            if existing_hash != request_hash {
                return Err(anyhow!("social request id was reused with different content").into());
            }
            let seq = tx
                .query_row(
                    "SELECT author_seq FROM social_posts WHERE post_id = ?1",
                    params![existing_post.as_slice()],
                    |row| row.get::<_, i64>(0),
                )
                .std_context("read duplicate social post")?;
            let event_id = tx.query_row(
                "SELECT event_id FROM social_event_log WHERE author_id=?1 AND author_seq=?2 AND event_kind=0",
                params![author_id.as_slice(), seq],
                |row| {
                    let bytes: Vec<u8> = row.get(0)?;
                    bytes.try_into().map_err(|_| rusqlite::Error::InvalidQuery)
                },
            ).std_context("read duplicate social Create event id")?;
            tx.commit().std_context("commit duplicate social post")?;
            return Ok(SocialPostWriteResult {
                post_id: existing_post,
                author_seq: seq as u64,
                event_id,
                inserted: false,
            });
        }

        let next_seq: i64 = tx
            .query_row(
                "SELECT next_seq FROM social_author_sequences WHERE author_id = ?1",
                params![author_id.as_slice()],
                |row| row.get(0),
            )
            .optional()
            .std_context("read social sequence")?
            .unwrap_or(1);
        if next_seq <= 0 {
            return Err(anyhow!("social author sequence exhausted").into());
        }
        let following = next_seq
            .checked_add(1)
            .ok_or_else(|| anyhow!("social sequence overflow"))?;
        let audience_id = match audience {
            crate::social_types::Audience::Friends => 0_i64,
        };
        tx.execute(
            "INSERT INTO social_posts(post_id, author_id, author_seq, created_at_ms, body, audience, attachments)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                post_id.as_slice(),
                author_id.as_slice(),
                next_seq,
                created_at_ms as i64,
                body,
                audience_id,
                postcard::to_stdvec(attachments).map_err(|e| anyhow!("encode social attachments: {e}"))?
            ],
        )
        .std_context("insert social post")?;
        tx.execute(
            "INSERT INTO social_projection_sequence(author_id,post_id) VALUES (?1,?2)",
            params![author_id.as_slice(), post_id.as_slice()],
        )
        .std_context("allocate social projection sequence")?;
        for (position, attachment) in attachments.iter().enumerate() {
            let content_hash = hex::encode(attachment.content_hash);
            tx.execute(
                "INSERT OR IGNORE INTO social_post_attachments
                 (post_id, content_hash, position, display_filename, size_bytes, media_type)
                 SELECT ?1, content_hash, ?2, ?3, ?4, ?5 FROM file_objects WHERE content_hash=?6",
                params![
                    post_id.as_slice(),
                    position as i64,
                    attachment.file_name,
                    attachment.size_bytes as i64,
                    attachment.media_type,
                    content_hash
                ],
            )
            .std_context("record social post attachment ownership")?;
        }
        if fail_at == Some(SocialWriteFault::AfterPost) {
            return Err(anyhow!("injected failure after social post projection").into());
        }
        tx.execute(
            "INSERT INTO social_author_sequences(author_id, next_seq) VALUES (?1, ?2)
             ON CONFLICT(author_id) DO UPDATE SET next_seq = excluded.next_seq",
            params![author_id.as_slice(), following],
        )
        .std_context("advance social sequence")?;
        if fail_at == Some(SocialWriteFault::AfterSequence) {
            return Err(anyhow!("injected failure after social sequence").into());
        }
        tx.execute(
            "INSERT INTO social_requests(author_id, request_id, request_hash, post_id)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                author_id.as_slice(),
                request_id,
                request_hash.as_slice(),
                post_id.as_slice()
            ],
        )
        .std_context("record social request")?;
        if fail_at == Some(SocialWriteFault::AfterRequest) {
            return Err(anyhow!("injected failure after social request").into());
        }
        let event = crate::social_protocol::SocialEvent::Create {
            post_id: *post_id,
            author_seq: next_seq as u64,
            created_at_ms,
            audience,
            body: body.to_owned(),
            attachments: attachments.to_vec(),
        };
        let signed = sign_event(next_seq as u64)?;
        if !signed.verify() || signed.author.as_bytes() != author_id || signed.event != event {
            return Err(anyhow!("signed social Create does not match transaction data").into());
        }
        let model = crate::social_protocol::model_event(signed.author, &signed.event)
            .map_err(|e| anyhow!("model signed social Create: {e}"))?;
        let event_id = match model {
            crate::social_types::SocialEventModel::Create { event_id, .. } => event_id.0,
            _ => return Err(anyhow!("expected signed social Create").into()),
        };
        let signed_bytes = crate::social_protocol::encode(&signed)
            .map_err(|e| anyhow!("encode signed social Create: {e}"))?;
        tx.execute("INSERT INTO social_event_log(author_id,author_seq,event_id,signed_bytes,event_kind,post_id) VALUES (?1,?2,?3,?4,0,?5)", params![author_id.as_slice(), next_seq, event_id.as_slice(), signed_bytes, post_id.as_slice()]).std_context("persist signed social Create proof")?;
        let event = postcard::to_stdvec(&event)
            .map_err(|e| anyhow!("encode social dispatch event: {e}"))?;
        tx.execute("INSERT INTO social_dispatch_intents(author_id,post_id,author_seq,event,created_at_ms) VALUES (?1,?2,?3,?4,?5)", params![author_id.as_slice(), post_id.as_slice(), next_seq, event, created_at_ms as i64]).std_context("record social dispatch intent")?;
        if fail_at == Some(SocialWriteFault::AfterDispatchIntent) {
            return Err(anyhow!("injected failure after social dispatch intent").into());
        }
        if fail_at == Some(SocialWriteFault::BeforeCommit) {
            return Err(anyhow!("injected social post database failure").into());
        }
        tx.commit().std_context("commit social post")?;
        Ok(SocialPostWriteResult {
            post_id: post_id.to_vec(),
            author_seq: next_seq as u64,
            event_id,
            inserted: true,
        })
    }

    pub(crate) fn delete_social_post(
        &self,
        author_id: &[u8; 32],
        request_id: &str,
        request_hash: &[u8; 32],
        post_id: &[u8; 32],
        create_author_seq: u64,
        create_event_id: [u8; 32],
        deleted_at_ms: u64,
        sign_event: impl FnOnce(u64) -> anyhow::Result<crate::social_protocol::SignedSocialEvent>,
        fail_at: Option<SocialWriteFault>,
    ) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let tx = conn
            .unchecked_transaction()
            .std_context("begin social deletion")?;
        if let Some(existing_hash) = tx
            .query_row(
                "SELECT request_hash FROM social_requests
                 WHERE author_id = ?1 AND request_id = ?2",
                params![author_id.as_slice(), request_id],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .optional()
            .std_context("check social deletion request")?
        {
            if existing_hash != request_hash {
                return Err(anyhow!("social request id was reused with different content").into());
            }
            tx.commit()
                .std_context("commit duplicate social deletion")?;
            return Ok(false);
        }
        let post_state = tx
            .query_row(
                "SELECT deleted, author_seq FROM social_posts WHERE post_id = ?1 AND author_id = ?2",
                params![post_id.as_slice(), author_id.as_slice()],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            )
            .optional()
            .std_context("check social post for deletion")?;
        let Some((0, stored_create_seq)) = post_state else {
            tx.commit()
                .std_context("commit missing or deleted social post")?;
            return Ok(false);
        };
        let stored_create_id: Vec<u8> = tx.query_row(
            "SELECT event_id FROM social_event_log WHERE author_id=?1 AND author_seq=?2 AND event_kind=0 AND post_id=?3",
            params![author_id.as_slice(), stored_create_seq, post_id.as_slice()],
            |row| row.get(0),
        ).std_context("load Create proof identity for delete")?;
        if stored_create_seq as u64 != create_author_seq
            || stored_create_id.as_slice() != create_event_id
        {
            return Err(anyhow!("Create proof identity changed before deletion").into());
        }
        let rows = tx
            .execute(
                "UPDATE social_posts SET deleted = 1, deleted_at_ms = ?1
                 WHERE post_id = ?2 AND author_id = ?3 AND deleted = 0",
                params![
                    deleted_at_ms as i64,
                    post_id.as_slice(),
                    author_id.as_slice()
                ],
            )
            .std_context("delete social post")?;
        if rows != 1 {
            return Err(anyhow!("local social post changed during deletion").into());
        }
        if fail_at == Some(SocialWriteFault::AfterTombstone) {
            return Err(anyhow!("injected failure after social tombstone").into());
        }
        tx.execute(
            "INSERT INTO social_requests(author_id, request_id, request_hash, post_id)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                author_id.as_slice(),
                request_id,
                request_hash.as_slice(),
                post_id.as_slice()
            ],
        )
        .std_context("record social deletion request")?;
        if fail_at == Some(SocialWriteFault::AfterDeleteRequest) {
            return Err(anyhow!("injected failure after social deletion request").into());
        }
        let next_seq: i64 = tx
            .query_row(
                "SELECT next_seq FROM social_author_sequences WHERE author_id=?1",
                params![author_id.as_slice()],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(1);
        if next_seq <= 0 {
            return Err(anyhow!("social author sequence exhausted").into());
        }
        let following = next_seq
            .checked_add(1)
            .ok_or_else(|| anyhow!("social sequence overflow"))?;
        let event = crate::social_protocol::SocialEvent::DeleteV2 {
            post_id: *post_id,
            author_seq: next_seq as u64,
            deleted_at_ms,
            create_author_seq,
            create_event_id,
        };
        let signed = sign_event(next_seq as u64)?;
        if !signed.verify() || signed.author.as_bytes() != author_id || signed.event != event {
            return Err(anyhow!("signed social Delete does not match transaction data").into());
        }
        let model = crate::social_protocol::model_event(signed.author, &signed.event)
            .map_err(|error| anyhow!("model signed social Delete: {error}"))?;
        let event_id = match model {
            crate::social_types::SocialEventModel::Delete { event_id, .. }
            | crate::social_types::SocialEventModel::DeleteV2 { event_id, .. } => event_id.0,
            _ => return Err(anyhow!("expected signed social Delete").into()),
        };
        let signed_bytes = crate::social_protocol::encode(&signed)
            .map_err(|error| anyhow!("encode signed social Delete: {error}"))?;
        tx.execute(
            "INSERT INTO social_event_log(author_id,author_seq,event_id,signed_bytes,event_kind,post_id)
             VALUES (?1,?2,?3,?4,1,?5)",
            params![
                author_id.as_slice(),
                next_seq,
                event_id.as_slice(),
                signed_bytes,
                post_id.as_slice()
            ],
        )
        .std_context("persist signed social Delete")?;
        tx.execute(
            "INSERT INTO social_author_sequences(author_id,next_seq) VALUES (?1,?2)
             ON CONFLICT(author_id) DO UPDATE SET next_seq=excluded.next_seq",
            params![author_id.as_slice(), following],
        )
        .std_context("advance social deletion sequence")?;
        tx.execute(
            "DELETE FROM social_dispatch_intents WHERE author_id=?1 AND post_id=?2 AND author_seq=?3",
            params![author_id.as_slice(), post_id.as_slice(), create_author_seq as i64],
        ).std_context("supersede pending social Create dispatch")?;
        tx.execute(
            "UPDATE social_sync_outbox SET state='superseded' WHERE author_id=?1 AND post_id=?2 AND author_seq=?3 AND state='queued'",
            params![author_id.as_slice(), post_id.as_slice(), create_author_seq as i64],
        ).std_context("supersede queued social Create delivery")?;
        tx.execute(
            "DELETE FROM social_post_attachments WHERE post_id=?1",
            params![post_id.as_slice()],
        )
        .std_context("release deleted social post attachment ownership")?;
        let event = postcard::to_stdvec(&event)
            .map_err(|error| anyhow!("encode social deletion dispatch: {error}"))?;
        tx.execute("INSERT INTO social_dispatch_intents(author_id,post_id,author_seq,event,created_at_ms) VALUES (?1,?2,?3,?4,?5)", params![author_id.as_slice(), post_id.as_slice(), next_seq, event, deleted_at_ms as i64]).std_context("record social deletion dispatch")?;
        if fail_at == Some(SocialWriteFault::AfterDispatchIntent) {
            return Err(anyhow!("injected failure after social dispatch intent").into());
        }
        tx.commit().std_context("commit social deletion")?;
        Ok(true)
    }

    pub(crate) fn list_social_posts(
        &self,
        authors: &[Vec<u8>],
        after: Option<(u64, Vec<u8>)>,
        limit: usize,
    ) -> Result<Vec<SocialPostRow>> {
        self.list_social_posts_snapshot(authors, after, None, limit)
    }

    pub(crate) fn list_social_posts_snapshot(
        &self,
        authors: &[Vec<u8>],
        after: Option<(u64, Vec<u8>)>,
        snapshot_max_seq: Option<u64>,
        limit: usize,
    ) -> Result<Vec<SocialPostRow>> {
        if authors.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock().unwrap();
        let snapshot_max_seq = match snapshot_max_seq {
            Some(value) => value,
            None => conn
                .query_row(
                    "SELECT COALESCE(MAX(id),0) FROM social_projection_sequence",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .std_context("read social projection snapshot")? as u64,
        };
        let (mut ledger_posts, ledger_authors) =
            Self::ledger_social_posts(&conn, authors, after.clone())?;
        ledger_posts.retain(|post| post.projection_seq <= snapshot_max_seq);
        for post in &mut ledger_posts {
            post.snapshot_max_seq = snapshot_max_seq;
        }
        let placeholders = std::iter::repeat_n("?", authors.len())
            .collect::<Vec<_>>()
            .join(",");
        let mut sql = format!(
            "SELECT s.id, p.post_id, p.author_id, p.author_seq, p.created_at_ms, p.body, p.deleted, p.audience, p.attachments
             FROM social_posts p JOIN social_projection_sequence s ON s.author_id=p.author_id AND s.post_id=p.post_id
             WHERE p.deleted = 0 AND p.author_id IN ({placeholders})"
        );
        let mut values: Vec<Box<dyn rusqlite::ToSql>> = authors
            .iter()
            .map(|value| Box::new(value.clone()) as Box<dyn rusqlite::ToSql>)
            .collect();
        if !ledger_authors.is_empty() {
            let excluded = std::iter::repeat_n("?", ledger_authors.len())
                .collect::<Vec<_>>()
                .join(",");
            sql.push_str(&format!(" AND p.author_id NOT IN ({excluded})"));
            values.extend(
                ledger_authors
                    .iter()
                    .map(|value| Box::new(value.clone()) as Box<dyn rusqlite::ToSql>),
            );
        }
        sql.push_str(" AND s.id <= ?");
        values.push(Box::new(snapshot_max_seq as i64));
        if let Some((timestamp, post_id)) = after {
            sql.push_str(" AND (p.created_at_ms < ? OR (p.created_at_ms = ? AND p.post_id < ?))");
            values.push(Box::new(timestamp as i64));
            values.push(Box::new(timestamp as i64));
            values.push(Box::new(post_id));
        }
        sql.push_str(" AND NOT EXISTS (SELECT 1 FROM social_event_quarantine q WHERE q.author_id = p.author_id AND q.author_seq = p.author_seq)");
        sql.push_str(" ORDER BY p.created_at_ms DESC, p.post_id DESC LIMIT ?");
        values.push(Box::new(limit.min(100) as i64));
        let mut stmt = conn.prepare(&sql).std_context("prepare social page")?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(values.iter()), |row| {
                Ok(SocialPostRow {
                    projection_seq: row.get::<_, i64>(0)? as u64,
                    snapshot_max_seq,
                    post_id: row.get(1)?,
                    author_id: row.get(2)?,
                    author_seq: row.get::<_, i64>(3)? as u64,
                    created_at_ms: row.get::<_, i64>(4)? as u64,
                    body: row.get(5)?,
                    deleted: row.get::<_, i64>(6)? != 0,
                    audience: match row.get::<_, i64>(7)? {
                        0 => crate::social_types::Audience::Friends,
                        _ => return Err(rusqlite::Error::InvalidQuery),
                    },
                    attachments:
                        postcard::from_bytes::<Vec<crate::social_types::AttachmentManifest>>(
                            &row.get::<_, Vec<u8>>(8)?,
                        )
                        .map_err(|e| {
                            rusqlite::Error::FromSqlConversionFailure(
                                7,
                                rusqlite::types::Type::Blob,
                                Box::new(e),
                            )
                        })?,
                })
            })
            .std_context("query social page")?;
        let mut projected = rows
            .map(|row| row.std_context("read social page row"))
            .collect::<Result<Vec<_>>>()?;
        projected.append(&mut ledger_posts);
        projected.sort_by(|left, right| {
            right
                .created_at_ms
                .cmp(&left.created_at_ms)
                .then_with(|| right.post_id.cmp(&left.post_id))
        });
        projected.truncate(limit.min(100));
        Ok(projected)
    }

    /// Rebuild remote authors from the verified-event ledger.  The materialized
    /// `social_posts` table is retained for local posts, but it is never used
    /// as the authority for an author that has verified remote events.
    fn ledger_social_posts(
        conn: &rusqlite::Connection,
        authors: &[Vec<u8>],
        after: Option<(u64, Vec<u8>)>,
    ) -> Result<(Vec<SocialPostRow>, std::collections::HashSet<Vec<u8>>)> {
        use std::collections::{HashMap, HashSet};

        let placeholders = std::iter::repeat_n("?", authors.len())
            .collect::<Vec<_>>()
            .join(",");
        let values = authors
            .iter()
            .map(|author| Box::new(author.clone()) as Box<dyn rusqlite::ToSql>)
            .collect::<Vec<_>>();
        let sql = format!(
            "SELECT author_id, signed_bytes FROM social_event_log
             WHERE author_id IN ({placeholders})
             AND NOT EXISTS (
                 SELECT 1 FROM social_event_quarantine q
                 WHERE q.author_id = social_event_log.author_id
                   AND q.author_seq = social_event_log.author_seq
             )
             ORDER BY author_id, author_seq ASC, event_id ASC"
        );
        let mut stmt = conn
            .prepare(&sql)
            .std_context("prepare ledger social projection")?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(values.iter()), |row| {
                Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, Vec<u8>>(1)?))
            })
            .std_context("query ledger social projection")?;
        let mut authors_with_ledger = HashSet::new();
        let mut by_post: HashMap<Vec<u8>, (SocialPostRow, bool)> = HashMap::new();
        for row in rows {
            let (author_id, signed_bytes) = row.std_context("read ledger social projection row")?;
            authors_with_ledger.insert(author_id.clone());
            let signed: crate::social_protocol::SignedSocialEvent =
                postcard::from_bytes(&signed_bytes)
                    .map_err(|error| anyhow!("decode verified social event: {error}"))?;
            match signed.event {
                crate::social_protocol::SocialEvent::Create {
                    post_id,
                    author_seq,
                    created_at_ms,
                    audience,
                    body,
                    attachments,
                } => {
                    by_post.insert(
                        post_id.to_vec(),
                        (
                            SocialPostRow {
                                projection_seq: conn.query_row(
                                    "SELECT id FROM social_projection_sequence WHERE author_id=?1 AND post_id=?2",
                                    params![author_id.as_slice(), post_id.as_slice()],
                                    |row| row.get::<_, i64>(0),
                                ).std_context("read ledger projection sequence")? as u64,
                                snapshot_max_seq: 0,
                                post_id: post_id.to_vec(),
                                author_id: author_id.clone(),
                                author_seq,
                                created_at_ms,
                                body,
                                audience,
                                attachments,
                                deleted: false,
                            },
                            by_post
                                .get(&post_id.to_vec())
                                .is_some_and(|(_, deleted)| *deleted),
                        ),
                    );
                }
                crate::social_protocol::SocialEvent::Delete { post_id, .. }
                | crate::social_protocol::SocialEvent::DeleteV2 { post_id, .. } => {
                    if let Some((row, deleted)) = by_post.get_mut(post_id.as_slice()) {
                        *deleted = true;
                        row.deleted = true;
                    } else {
                        by_post.insert(
                            post_id.to_vec(),
                            (
                                SocialPostRow {
                                    projection_seq: conn.query_row(
                                        "SELECT id FROM social_projection_sequence WHERE author_id=?1 AND post_id=?2",
                                        params![author_id.as_slice(), post_id.as_slice()],
                                        |row| row.get::<_, i64>(0),
                                    ).std_context("read tombstone projection sequence")? as u64,
                                    snapshot_max_seq: 0,
                                    post_id: post_id.to_vec(),
                                    author_id: author_id.clone(),
                                    author_seq: 0,
                                    created_at_ms: 0,
                                    body: String::new(),
                                    audience: crate::social_types::Audience::Friends,
                                    attachments: Vec::new(),
                                    deleted: true,
                                },
                                true,
                            ),
                        );
                    }
                }
            }
        }
        let mut posts = by_post
            .into_values()
            .filter_map(|(row, deleted)| (!deleted && !row.deleted).then_some(row))
            .filter(|row| {
                after.as_ref().is_none_or(|(timestamp, post_id)| {
                    row.created_at_ms < *timestamp
                        || (row.created_at_ms == *timestamp && row.post_id < *post_id)
                })
            })
            .collect::<Vec<_>>();
        posts.sort_by(|left, right| {
            right
                .created_at_ms
                .cmp(&left.created_at_ms)
                .then_with(|| right.post_id.cmp(&left.post_id))
        });
        Ok((posts, authors_with_ledger))
    }

    pub(crate) fn set_social_preference(
        &self,
        owner_id: &[u8; 32],
        author_id: &[u8; 32],
        visible: bool,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO social_preferences(owner_id, author_id, visible) VALUES (?1, ?2, ?3)
             ON CONFLICT(owner_id, author_id) DO UPDATE SET visible = excluded.visible",
            params![owner_id.as_slice(), author_id.as_slice(), visible as i64],
        )
        .std_context("save social preference")?;
        Ok(())
    }

    pub(crate) fn social_preference(
        &self,
        owner_id: &[u8; 32],
        author_id: &[u8; 32],
    ) -> Result<Option<bool>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT visible FROM social_preferences WHERE owner_id = ?1 AND author_id = ?2",
            params![owner_id.as_slice(), author_id.as_slice()],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .std_context("read social preference")
        .map(|value| value.map(|visible| visible != 0))
    }
}
