use super::*;

/// A live social post row returned by the local projection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocialPostRow {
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
}

/// Result of an idempotent social-post write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocialPostWriteResult {
    /// Stable post identifier bytes.
    pub post_id: Vec<u8>,
    /// Sequence allocated by the author.
    pub author_seq: u64,
    /// Whether a new row was inserted.
    pub inserted: bool,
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

impl Storage {
    pub(crate) fn list_social_events_after(
        &self,
        author: &[u8; 32],
        after_seq: u64,
        limit: usize,
    ) -> Result<Vec<SocialEventRow>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT post_id, author_id, author_seq, created_at_ms, deleted_at_ms, body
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
             WHERE state != 'acked' AND next_attempt_at_ms <= ?1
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

    pub(crate) fn apply_remote_social_event(
        &self,
        author_id: &[u8; 32],
        post_id: &[u8; 32],
        author_seq: u64,
        created_at_ms: u64,
        body: Option<&str>,
        deleted_at_ms: Option<u64>,
    ) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let tx = conn
            .unchecked_transaction()
            .std_context("begin remote social event")?;
        let existing: Option<(i64, i64)> = tx.query_row(
            "SELECT author_seq, deleted FROM social_posts WHERE post_id = ?1 AND author_id = ?2",
            params![post_id.as_slice(), author_id.as_slice()], |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional().std_context("find remote social event")?;
        let changed = match (body, deleted_at_ms, existing) {
            (Some(text), None, None) => {
                tx.execute("INSERT INTO social_posts(post_id, author_id, author_seq, created_at_ms, body) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![post_id.as_slice(), author_id.as_slice(), author_seq as i64, created_at_ms as i64, text])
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
            _ => false,
        };
        tx.commit().std_context("commit remote social event")?;
        Ok(changed)
    }

    pub(crate) fn create_social_post(
        &self,
        author_id: &[u8; 32],
        request_id: &str,
        request_hash: &[u8; 32],
        post_id: &[u8; 32],
        body: &str,
        created_at_ms: u64,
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
            tx.commit().std_context("commit duplicate social post")?;
            return Ok(SocialPostWriteResult {
                post_id: existing_post,
                author_seq: seq as u64,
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
        tx.execute(
            "INSERT INTO social_posts(post_id, author_id, author_seq, created_at_ms, body)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                post_id.as_slice(),
                author_id.as_slice(),
                next_seq,
                created_at_ms as i64,
                body
            ],
        )
        .std_context("insert social post")?;
        tx.execute(
            "INSERT INTO social_author_sequences(author_id, next_seq) VALUES (?1, ?2)
             ON CONFLICT(author_id) DO UPDATE SET next_seq = excluded.next_seq",
            params![author_id.as_slice(), following],
        )
        .std_context("advance social sequence")?;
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
        tx.commit().std_context("commit social post")?;
        Ok(SocialPostWriteResult {
            post_id: post_id.to_vec(),
            author_seq: next_seq as u64,
            inserted: true,
        })
    }

    pub(crate) fn delete_social_post(
        &self,
        author_id: &[u8; 32],
        request_id: &str,
        request_hash: &[u8; 32],
        post_id: &[u8; 32],
        deleted_at_ms: u64,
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
        let post_exists = tx
            .query_row(
                "SELECT 1 FROM social_posts WHERE post_id = ?1 AND author_id = ?2",
                params![post_id.as_slice(), author_id.as_slice()],
                |_| Ok(()),
            )
            .optional()
            .std_context("check social post for deletion")?
            .is_some();
        if !post_exists {
            tx.commit().std_context("commit missing social deletion")?;
            return Ok(false);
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
        tx.commit().std_context("commit social deletion")?;
        Ok(rows != 0)
    }

    pub(crate) fn list_social_posts(
        &self,
        authors: &[Vec<u8>],
        after: Option<(u64, Vec<u8>)>,
        limit: usize,
    ) -> Result<Vec<SocialPostRow>> {
        if authors.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let placeholders = std::iter::repeat_n("?", authors.len())
            .collect::<Vec<_>>()
            .join(",");
        let mut sql = format!(
            "SELECT post_id, author_id, author_seq, created_at_ms, body, deleted
             FROM social_posts WHERE deleted = 0 AND author_id IN ({placeholders})"
        );
        let mut values: Vec<Box<dyn rusqlite::ToSql>> = authors
            .iter()
            .map(|value| Box::new(value.clone()) as Box<dyn rusqlite::ToSql>)
            .collect();
        if let Some((timestamp, post_id)) = after {
            sql.push_str(" AND (created_at_ms < ? OR (created_at_ms = ? AND post_id < ?))");
            values.push(Box::new(timestamp as i64));
            values.push(Box::new(timestamp as i64));
            values.push(Box::new(post_id));
        }
        sql.push_str(" ORDER BY created_at_ms DESC, post_id DESC LIMIT ?");
        values.push(Box::new(limit.min(100) as i64));
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&sql).std_context("prepare social page")?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(values.iter()), |row| {
                Ok(SocialPostRow {
                    post_id: row.get(0)?,
                    author_id: row.get(1)?,
                    author_seq: row.get::<_, i64>(2)? as u64,
                    created_at_ms: row.get::<_, i64>(3)? as u64,
                    body: row.get(4)?,
                    deleted: row.get::<_, i64>(5)? != 0,
                })
            })
            .std_context("query social page")?;
        rows.map(|row| row.std_context("read social page row"))
            .collect()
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
