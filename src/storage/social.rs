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

impl Storage {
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
