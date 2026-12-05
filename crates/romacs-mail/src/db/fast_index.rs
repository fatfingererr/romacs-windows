//! Compact in-memory `msg_id -> (thread_id, excluded_mask)` and `thread_id -> newest` index
//! for sub-150ms broad FTS5 search and count over 700K+ messages.

use crate::model::MailError;
use rusqlite::{Connection, params};

const MAX_RETAINED_SEARCHES: i64 = 16;

/// Compact lookup tables indexed directly by integer `messages.id` and `threads.id`.
#[derive(Debug, Default)]
pub struct FastIndex {
    msg_thread: Vec<u32>,
    msg_excl: Vec<u8>,
    thread_newest: Vec<i64>,
    max_thread_id: usize,
}

impl FastIndex {
    /// Load compact lookup vectors from `SQLite` (~7 MB for 712K messages).
    ///
    /// # Errors
    /// Returns `MailError::Db` on `SQLite` failure.
    pub fn load(conn: &Connection) -> Result<Self, MailError> {
        let max_msg: i64 =
            conn.query_row("SELECT COALESCE(MAX(id), 0) FROM messages", [], |r| r.get(0))?;
        let max_tid: i64 =
            conn.query_row("SELECT COALESCE(MAX(id), 0) FROM threads", [], |r| r.get(0))?;
        let msg_len = usize::try_from(max_msg).unwrap_or(0) + 1;
        let tid_len = usize::try_from(max_tid).unwrap_or(0) + 1;

        let mut msg_thread = vec![0u32; msg_len];
        let mut msg_excl = vec![0u8; msg_len];
        {
            let mut stmt = conn.prepare("SELECT id, thread_id, excluded_mask FROM messages")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let id = usize::try_from(row.get::<_, i64>(0)?).unwrap_or(0);
                let tid = u32::try_from(row.get::<_, i64>(1)?).unwrap_or(0);
                let excl = u8::try_from(row.get::<_, i64>(2)?).unwrap_or(0);
                if id < msg_thread.len() {
                    msg_thread[id] = tid;
                    msg_excl[id] = excl;
                }
            }
        }

        let mut thread_newest = vec![i64::MIN; tid_len];
        {
            let mut stmt = conn.prepare("SELECT id, newest FROM threads")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let id = usize::try_from(row.get::<_, i64>(0)?).unwrap_or(0);
                let newest: i64 = row.get(1)?;
                if id < thread_newest.len() {
                    thread_newest[id] = newest;
                }
            }
        }

        Ok(Self {
            msg_thread,
            msg_excl,
            thread_newest,
            max_thread_id: tid_len.saturating_sub(1),
        })
    }

    /// Update `msg_excl` and `thread_newest` for a small set of changed threads.
    ///
    /// # Errors
    /// Returns `MailError::Db` on `SQLite` failure.
    pub fn refresh_threads(&mut self, conn: &Connection, thread_ids: &[i64]) -> Result<(), MailError> {
        let mut msg_stmt =
            conn.prepare_cached("SELECT id, thread_id, excluded_mask FROM messages WHERE thread_id = ?1")?;
        let mut thr_stmt = conn.prepare_cached("SELECT newest FROM threads WHERE id = ?1")?;
        for &tid in thread_ids {
            let tid_usize = usize::try_from(tid).unwrap_or(0);
            if tid_usize >= self.thread_newest.len() {
                self.thread_newest.resize(tid_usize + 1, i64::MIN);
                self.max_thread_id = self.thread_newest.len().saturating_sub(1);
            }
            self.thread_newest[tid_usize] = thr_stmt
                .query_row([tid], |r| r.get::<_, i64>(0))
                .unwrap_or(i64::MIN);
            let mut rows = msg_stmt.query([tid])?;
            while let Some(row) = rows.next()? {
                let id = usize::try_from(row.get::<_, i64>(0)?).unwrap_or(0);
                let t = u32::try_from(row.get::<_, i64>(1)?).unwrap_or(0);
                let excl = u8::try_from(row.get::<_, i64>(2)?).unwrap_or(0);
                if id >= self.msg_thread.len() {
                    self.msg_thread.resize(id + 1, 0);
                    self.msg_excl.resize(id + 1, 0);
                }
                self.msg_thread[id] = t;
                self.msg_excl[id] = excl;
            }
        }
        Ok(())
    }

    /// Count distinct non-excluded threads matching `fts_match`.
    ///
    /// # Errors
    /// Returns `MailError::Db` on `SQLite` failure.
    pub fn count_fts(
        &self,
        conn: &Connection,
        fts_match: &str,
        excl_mask: u8,
    ) -> Result<i64, MailError> {
        let bitset = self.collect_matching_thread_bits(conn, fts_match, excl_mask)?;
        let count: u64 = bitset.iter().map(|w| u64::from(w.count_ones())).sum();
        Ok(i64::try_from(count).unwrap_or(0))
    }

    /// Materialize distinct non-excluded threads matching `fts_match` into `search_results`
    /// in sorted `(newest DESC, id ASC)` order for sequential B-tree inserts.
    ///
    /// # Errors
    /// Returns `MailError::Db` on `SQLite` failure.
    pub fn materialize_fts(
        &self,
        conn: &mut Connection,
        search_id: i64,
        fts_match: &str,
        excl_mask: u8,
    ) -> Result<(), MailError> {
        let bitset = self.collect_matching_thread_bits(conn, fts_match, excl_mask)?;
        let mut pairs = self.extract_sorted_threads(&bitset);
        pairs.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

        let tx = conn.transaction()?;
        let evict = search_id - MAX_RETAINED_SEARCHES;
        if evict > 0 {
            tx.execute("DELETE FROM search_results WHERE search_id = ?1", [evict])?;
        }
        tx.execute("DELETE FROM search_results WHERE search_id = ?1", [search_id])?;
        {
            let mut ins = tx.prepare_cached(
                "INSERT INTO search_results (search_id, newest, id) VALUES (?1, ?2, ?3)",
            )?;
            for (newest, tid) in pairs {
                ins.execute(params![search_id, newest, tid])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    fn collect_matching_thread_bits(
        &self,
        conn: &Connection,
        fts_match: &str,
        excl_mask: u8,
    ) -> Result<Vec<u64>, MailError> {
        let words = (self.max_thread_id / 64) + 1;
        let mut bitset = vec![0u64; words];
        let mut stmt = conn.prepare_cached("SELECT rowid FROM fts WHERE fts MATCH ?1")?;
        let mut rows = stmt.query([fts_match])?;
        while let Some(row) = rows.next()? {
            let id = usize::try_from(row.get::<_, i64>(0)?).unwrap_or(0);
            if id >= self.msg_thread.len() {
                continue;
            }
            if (self.msg_excl[id] & excl_mask) != 0 {
                continue;
            }
            let tid = self.msg_thread[id] as usize;
            if tid > 0 && tid <= self.max_thread_id {
                bitset[tid >> 6] |= 1u64 << (tid & 63);
            }
        }
        Ok(bitset)
    }

    fn extract_sorted_threads(&self, bitset: &[u64]) -> Vec<(i64, i64)> {
        let mut pairs = Vec::new();
        for (word_idx, &word) in bitset.iter().enumerate() {
            let mut w = word;
            while w != 0 {
                let tz = w.trailing_zeros() as usize;
                let tid = (word_idx << 6) + tz;
                if tid < self.thread_newest.len() && self.thread_newest[tid] != i64::MIN {
                    pairs.push((self.thread_newest[tid], i64::try_from(tid).unwrap_or(0)));
                }
                w &= w - 1;
            }
        }
        pairs
    }
}
