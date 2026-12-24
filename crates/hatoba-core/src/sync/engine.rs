//! **Locking discipline:** the vault lives behind a `std::sync::Mutex`. Every step locks it,
//! reads or writes locally, and unlocks *before* any network `await`, so the UI thread is never
//! blocked on I/O and the guard is never held across a suspension point.
//!
//! **Cancellation:** every vault step first checks [`SyncOptions::cancel`] under the lock, and
//! every request is dropped as soon as the token is cancelled. A cancelled round therefore stops
//! between two complete local steps, exactly like a round whose network failed there.
//!
//! **Cursor discipline:** `sync_cursor` only ever advances from *pulled* sequence numbers. The
//! `seq` returned for our own pushes is deliberately ignored: another device may have written
//! items with a lower `seq` between our pull and our push, and jumping past them would lose them.

use std::collections::HashMap;
use std::sync::Arc;

use serde::Serialize;

use crate::error::{Error, Result};
use crate::model::{Item, new_id};
use crate::store::{ItemRow, NewConflict, StoreOps, StoreTx, meta};
use crate::sync::backend::{
    Change, MAX_CHANGES_PER_PUSH, MAX_ENVELOPE_BYTES, PushResult, RemoteItem, SyncBackend,
};
use crate::sync::conflict::{DEFAULT_CONFLICT_SUFFIX, Decision, Side, conflict_copy, decide};
use crate::sync::{CancelToken, SharedVault, lock_vault};
use crate::vault::{Vault, decode_envelope, seal_item};
use crate::vault_sync::{RefreshSummary, SyncTouched};

pub const PULL_PAGE_SIZE: u32 = 500;
const MAX_PUSH_ATTEMPTS: u8 = 2;

#[derive(Clone, Debug)]
pub struct SyncOptions {
    /// Appended to the name of a preserved key conflict copy. The desktop app passes the
    /// localized "（冲突副本）".
    pub conflict_suffix: String,
    pub cancel: CancelToken,
}

impl Default for SyncOptions {
    fn default() -> Self {
        Self {
            conflict_suffix: DEFAULT_CONFLICT_SUFFIX.to_owned(),
            cancel: CancelToken::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SyncReport {
    pub pulled: u32,
    pub pushed: u32,
    pub conflicts_resolved: u32,
    pub skipped: u32,
    pub failed: u32,
    /// The ids among `failed` that are larger than sync accepts (§6.2), held back unsent or
    /// refused by the server as `too_large`. They stay pending, and every round tries them again.
    pub too_large: Vec<String>,
    pub pending_after: u64,
    /// Whether any pulled or conflict-resolved item in this round was outside the assistant's own
    /// items ([`Item::is_ai_data`]).
    #[serde(skip)]
    pub touched_non_ai: bool,
}

impl SyncReport {
    /// Whether the round changed what the vault holds: items pulled, or conflicts resolved, which
    /// can add a conflict copy. A round that only pushed or found nothing new changed nothing the
    /// UI shows.
    #[must_use]
    pub fn changed_items(&self) -> bool {
        self.pulled > 0 || self.conflicts_resolved > 0
    }

    /// Whether the round changed items and every changed item belongs to the assistant's own state
    /// (conversations, message parts, and memories).
    #[must_use]
    pub fn changed_ai_only(&self) -> bool {
        self.changed_items() && !self.touched_non_ai
    }
}

pub struct SyncEngine {
    vault: SharedVault,
    backend: Arc<dyn SyncBackend>,
    options: SyncOptions,
}

impl SyncEngine {
    #[must_use]
    pub fn new(vault: SharedVault, backend: Arc<dyn SyncBackend>) -> Self {
        Self {
            vault,
            backend,
            options: SyncOptions::default(),
        }
    }

    #[must_use]
    pub fn with_conflict_suffix(mut self, suffix: impl Into<String>) -> Self {
        self.options.conflict_suffix = suffix.into();
        self
    }

    #[must_use]
    pub fn with_cancel(mut self, cancel: CancelToken) -> Self {
        self.options.cancel = cancel;
        self
    }

    #[must_use]
    pub fn vault(&self) -> &SharedVault {
        &self.vault
    }

    #[must_use]
    pub fn backend(&self) -> &Arc<dyn SyncBackend> {
        &self.backend
    }

    pub async fn sync(&self) -> Result<SyncReport> {
        let mut report = SyncReport::default();
        self.sync_into(&mut report).await?;
        Ok(report)
    }

    /// Like [`Self::sync`], but counts into `report`, which keeps what a failed round already
    /// applied: the pages it pulled stay in the vault.
    pub async fn sync_into(&self, report: &mut SyncReport) -> Result<()> {
        sync_round_into(&self.vault, self.backend.as_ref(), &self.options, report).await
    }
}

/// Runs `f` with the vault locked, unless the round is cancelled. The token is checked under
/// the lock, so a round cancelled before the shell clears or replaces the sync state can no
/// longer see or overwrite it. The guard never escapes, so it can never cross an `await`.
fn with_vault<T>(
    vault: &SharedVault,
    cancel: &CancelToken,
    f: impl FnOnce(&mut Vault) -> Result<T>,
) -> Result<T> {
    let mut guard = lock_vault(vault)?;
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    f(&mut guard)
}

pub async fn sync_round(
    vault: &SharedVault,
    backend: &dyn SyncBackend,
    options: &SyncOptions,
) -> Result<SyncReport> {
    let mut report = SyncReport::default();
    sync_round_into(vault, backend, options, &mut report).await?;
    Ok(report)
}

pub(crate) async fn sync_round_into(
    vault: &SharedVault,
    backend: &dyn SyncBackend,
    options: &SyncOptions,
    report: &mut SyncReport,
) -> Result<()> {
    let cancel = &options.cancel;
    with_vault(vault, cancel, |v| {
        if v.is_unlocked() {
            Ok(())
        } else {
            Err(Error::Locked)
        }
    })?;
    if !backend.revokes_sessions() {
        check_remote_keys(vault, backend, cancel).await?;
    }
    let pulled_changes = pull_all(vault, backend, options, report).await?;
    // Message parts of conversations deleted on either side, so their tombstones go out with
    // this round's push (§13.7). A failure here leaves the parts until a round that pulls
    // changes or has AI rows to push, or the next unlock.
    with_vault(vault, cancel, |v| {
        if !v.is_unlocked() {
            return Err(Error::Locked);
        }
        if pulled_changes || v.has_pending_ai_rows()? {
            match v.ai_sweep_orphaned_parts() {
                Ok(0) => {}
                Ok(parts) => {
                    tracing::info!(parts, "deleted message parts of deleted conversations")
                }
                Err(e) => tracing::warn!("could not delete orphaned message parts: {e}"),
            }
        }
        Ok(())
    })?;
    push_all(vault, backend, options, report).await?;
    with_vault(vault, cancel, |v| {
        if !v.is_unlocked() {
            return Err(Error::Locked);
        }
        let pending = v.try_pending_count()?;
        v.record_sync_completed()?;
        report.pending_after = pending;
        Ok(())
    })?;
    tracing::debug!(
        pulled = report.pulled,
        pushed = report.pushed,
        conflicts = report.conflicts_resolved,
        skipped = report.skipped,
        failed = report.failed,
        pending = report.pending_after,
        "sync round finished"
    );
    Ok(())
}

/// Stops the round as an ended session does when the password or the recovery code changed on
/// another device. The new metadata is not adopted here: without the password nothing shows that
/// it wraps this vault's key (§4.4).
async fn check_remote_keys(
    vault: &SharedVault,
    backend: &dyn SyncBackend,
    cancel: &CancelToken,
) -> Result<()> {
    let keys = with_vault(vault, cancel, |v| Ok(Arc::clone(&v.remote_keys)))?;
    let current = cancel
        .guard(async {
            let _keys = keys.lock().await;
            let remote = backend.fetch_vault().await?;
            with_vault(vault, cancel, |v| v.has_keys_of(&remote))
        })
        .await?;
    if current {
        Ok(())
    } else {
        Err(Error::Unauthorized)
    }
}

async fn pull_all(
    vault: &SharedVault,
    backend: &dyn SyncBackend,
    options: &SyncOptions,
    report: &mut SyncReport,
) -> Result<bool> {
    let cancel = &options.cancel;
    let mut pulled_changes = false;
    loop {
        let since = with_vault(vault, cancel, |v| v.sync_cursor())?;
        let page = cancel.guard(backend.pull(since, PULL_PAGE_SIZE)).await?;
        let has_more = page.has_more;
        let next = page.next_since;
        // Skip opening a write transaction on an empty page whose cursor did not move; a non-empty
        // page still advances sync_cursor even when every item is this device's own echo.
        if !page.items.is_empty() || next > since {
            let page_changed = with_vault(vault, cancel, |v| {
                apply_pull_page(v, &page.items, next, options, report)
            })?;
            pulled_changes |= page_changed;
        }
        if !has_more {
            return Ok(pulled_changes);
        }
        if next <= since {
            // A server that says "more" but does not move the cursor would loop us forever.
            return Err(Error::Protocol("pull cursor did not advance".into()));
        }
    }
}

/// Reads the whole remote vault once and returns the item `id` as it stands there, without
/// touching the local store. Flow C uses it to take the remote's settings item before it commits.
pub(crate) async fn find_remote_item(
    backend: &dyn SyncBackend,
    id: &str,
) -> Result<Option<RemoteItem>> {
    let mut since = 0;
    let mut found = None;
    loop {
        let page = backend.pull(since, PULL_PAGE_SIZE).await?;
        // Pages come in sequence order, so a later copy is newer.
        if let Some(item) = page.items.into_iter().rfind(|i| i.id == id) {
            found = Some(item);
        }
        if !page.has_more {
            return Ok(found);
        }
        if page.next_since <= since {
            return Err(Error::Protocol("pull cursor did not advance".into()));
        }
        since = page.next_since;
    }
}

#[derive(Default)]
struct Batch {
    touched: Vec<SyncTouched>,
    pulled: u32,
    conflicts: u32,
    max_seq: u64,
    touched_non_ai: bool,
}

fn apply_pull_page(
    vault: &mut Vault,
    items: &[RemoteItem],
    next_since: u64,
    options: &SyncOptions,
    report: &mut SyncReport,
) -> Result<bool> {
    let (summary, (changed, batch)) = vault.sync_transaction(|tx, key, now| {
        let mut batch = Batch::default();
        for remote in items {
            batch.max_seq = batch.max_seq.max(remote.seq);
            apply_remote(
                tx,
                key,
                now,
                &options.conflict_suffix,
                remote,
                false,
                &mut batch,
            )?;
        }
        let current = tx
            .get_meta_i64(meta::SYNC_CURSOR)?
            .and_then(|n| u64::try_from(n).ok())
            .unwrap_or(0);
        let cursor = current.max(next_since).max(batch.max_seq);
        if cursor > current {
            tx.set_meta(meta::SYNC_CURSOR, &cursor.to_string())?;
        }
        let touched = std::mem::take(&mut batch.touched);
        let changed = !touched.is_empty() || batch.conflicts > 0;
        Ok((touched, (changed, batch)))
    })?;
    finish_batch(summary, batch, report);
    Ok(changed)
}

fn finish_batch(summary: RefreshSummary, batch: Batch, report: &mut SyncReport) {
    report.skipped += summary.skipped;
    report.pulled += batch.pulled;
    report.conflicts_resolved += batch.conflicts;
    report.touched_non_ai |= summary.touched_non_ai || batch.touched_non_ai;
}

#[derive(Debug, PartialEq, Eq)]
enum Disposition {
    UpToDate,
    Adopted,
    LocalKept,
}

pub(crate) fn remote_row(remote: &RemoteItem) -> ItemRow {
    ItemRow {
        id: remote.id.clone(),
        envelope: remote.envelope.clone().filter(|_| !remote.deleted),
        revision: remote.revision,
        deleted: remote.deleted,
        dirty: false,
        updated_at: remote.updated_at,
    }
}

fn touched_from(row: ItemRow, decoded: Option<Item>) -> SyncTouched {
    match decoded {
        Some(item) if !row.deleted => SyncTouched::Decoded {
            id: row.id,
            item: Box::new(item),
        },
        _ => SyncTouched::Row {
            id: row.id,
            envelope: row.envelope,
        },
    }
}

fn adopt(
    tx: &StoreTx<'_>,
    remote: &RemoteItem,
    decoded: Option<Item>,
    batch: &mut Batch,
) -> Result<Disposition> {
    let row = remote_row(remote);
    tx.upsert_item_row(&row)?;
    batch.touched.push(touched_from(row, decoded));
    batch.pulled += 1;
    Ok(Disposition::Adopted)
}

/// Applies one remote row (from a pull page or a push conflict) to the local store.
///
/// `from_push` marks a row returned as the *server side of a push conflict*: there the server
/// revision may legitimately be lower than ours (a rolled-back server), and the right move is to
/// push our newer data on top of it.
fn apply_remote(
    tx: &StoreTx<'_>,
    key: &[u8; 32],
    now: i64,
    suffix: &str,
    remote: &RemoteItem,
    from_push: bool,
    batch: &mut Batch,
) -> Result<Disposition> {
    let Some(local) = tx.item_row(&remote.id)? else {
        return adopt(tx, remote, None, batch);
    };

    if !local.dirty {
        if remote.revision <= local.revision {
            return Ok(Disposition::UpToDate);
        }
        return adopt(tx, remote, None, batch);
    }

    if remote.revision <= local.revision {
        if from_push && remote.revision != local.revision {
            tx.set_row_revision(&remote.id, remote.revision)?;
            return Ok(Disposition::LocalKept);
        }
        return Ok(Disposition::UpToDate);
    }
    // This device's own push, whose answer never arrived. What was edited or deleted here since
    // then builds on that version, so it is no conflict. At a later revision it is not that push:
    // a device restored from a backup uploaded the same envelope again.
    if let Some(envelope) = remote.envelope.as_deref().filter(|_| !remote.deleted)
        && remote.revision == local.revision + 1
        && tx.was_sent(&remote.id, envelope)?
    {
        tx.mark_pushed(&remote.id, remote.revision, Some(envelope))?;
        return Ok(Disposition::LocalKept);
    }
    // A copy that was only queued again holds no edit of this device's for the deletion to lose
    // to (§6.4): it goes, as it would have on a device that had stayed connected. That holds for
    // a deletion of a version this remote held. A tombstone still at revision 1 was uploaded as
    // one, perhaps by a device that never saw the copy, so it is left to the conflict rules.
    if remote.deleted && remote.revision > 1 && !local.deleted && tx.is_requeued(&remote.id)? {
        return adopt(tx, remote, None, batch);
    }
    resolve_conflict(tx, key, now, suffix, &local, remote, batch)
}

fn resolve_conflict(
    tx: &StoreTx<'_>,
    key: &[u8; 32],
    now: i64,
    suffix: &str,
    local: &ItemRow,
    remote: &RemoteItem,
    batch: &mut Batch,
) -> Result<Disposition> {
    let id = remote.id.as_str();

    // Decrypt both sides. A remote we cannot read cannot win a comparison: keep our version and
    // let the push overwrite it. A local row we cannot read loses to the remote.
    let remote_item = match remote.envelope.as_deref().filter(|_| !remote.deleted) {
        Some(env) => match decode_envelope(key, id, env) {
            Ok(item) => Some(item),
            Err(_) => {
                tracing::warn!(
                    item_id = id,
                    "remote item could not be decrypted; keeping local version"
                );
                tx.set_row_revision(id, remote.revision)?;
                return Ok(Disposition::LocalKept);
            }
        },
        None => None,
    };
    let local_item = match local.envelope.as_deref().filter(|_| !local.deleted) {
        Some(env) => match decode_envelope(key, id, env) {
            Ok(item) => Some(item),
            Err(_) => {
                tracing::warn!(
                    item_id = id,
                    "local item could not be decrypted; taking remote version"
                );
                return adopt(tx, remote, remote_item, batch);
            }
        },
        None => None,
    };

    let local_side = local_item
        .as_ref()
        .map_or_else(|| Side::tombstone(local.updated_at), Side::live);
    let remote_side = remote_item
        .as_ref()
        .map_or_else(|| Side::tombstone(remote.updated_at), Side::live);
    let decision = decide(&local_side, &remote_side);

    if let Some(resolution) = decision.resolution() {
        tx.insert_conflict(&NewConflict {
            item_id: id.to_owned(),
            resolution: resolution.as_str().to_owned(),
            local_envelope: local.envelope.clone(),
            remote_envelope: remote.envelope.clone(),
            local_deleted: local.deleted,
            remote_deleted: remote.deleted,
            local_updated_at: Some(local_side.updated_at),
            remote_updated_at: Some(remote_side.updated_at),
            created_at: now,
        })?;
        batch.conflicts += 1;
        if local_item.as_ref().is_some_and(|i| !i.is_ai_data())
            || remote_item.as_ref().is_some_and(|i| !i.is_ai_data())
        {
            batch.touched_non_ai = true;
        }
    }

    match decision {
        Decision::Converged => {
            let row = remote_row(remote);
            tx.upsert_item_row(&row)?;
            batch.touched.push(touched_from(row, remote_item));
            Ok(Disposition::Adopted)
        }
        Decision::KeepLocal { copy_remote } => {
            if copy_remote && let Some(loser) = &remote_item {
                save_conflict_copy(tx, key, now, suffix, loser, batch)?;
            }
            tx.set_row_revision(id, remote.revision)?;
            Ok(Disposition::LocalKept)
        }
        Decision::KeepRemote { copy_local } => {
            if copy_local && let Some(loser) = &local_item {
                save_conflict_copy(tx, key, now, suffix, loser, batch)?;
            }
            adopt(tx, remote, remote_item, batch)
        }
    }
}

/// Stores `loser` as a brand-new dirty item so it propagates and is never lost.
fn save_conflict_copy(
    tx: &StoreTx<'_>,
    key: &[u8; 32],
    now: i64,
    suffix: &str,
    loser: &Item,
    batch: &mut Batch,
) -> Result<()> {
    let copy = conflict_copy(loser, suffix, now);
    let copy_id = new_id();
    let envelope = seal_item(key, &copy_id, &copy)?;
    tx.upsert_item_row(&ItemRow {
        id: copy_id.clone(),
        envelope: Some(envelope.to_json()),
        revision: 0,
        deleted: false,
        dirty: true,
        updated_at: copy.updated_at(),
    })?;
    batch.touched.push(SyncTouched::Decoded {
        id: copy_id,
        item: Box::new(copy),
    });
    Ok(())
}

fn to_change(row: &ItemRow) -> Change {
    Change {
        id: row.id.clone(),
        base_revision: row.revision,
        deleted: row.deleted,
        envelope: row.envelope.clone().filter(|_| !row.deleted),
        updated_at: row.updated_at,
    }
}

fn too_large_to_send(row: &ItemRow) -> bool {
    !row.deleted
        && row
            .envelope
            .as_ref()
            .is_some_and(|e| e.len() > MAX_ENVELOPE_BYTES)
}

fn split_by_bytes<'a>(rows: &[&'a ItemRow], max_bytes: usize) -> Vec<Vec<&'a ItemRow>> {
    let mut chunks = Vec::new();
    let mut current = Vec::new();
    let mut bytes = 0usize;
    for &row in rows {
        let len = row.envelope.as_ref().map_or(0, String::len);
        if !current.is_empty() && bytes.saturating_add(len) > max_bytes {
            chunks.push(std::mem::take(&mut current));
            bytes = 0;
        }
        current.push(row);
        bytes = bytes.saturating_add(len);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

async fn push_all(
    vault: &SharedVault,
    backend: &dyn SyncBackend,
    options: &SyncOptions,
    report: &mut SyncReport,
) -> Result<()> {
    let cancel = &options.cancel;
    let (max_items, max_bytes) = backend.max_push_chunk();
    let max_items = max_items.min(MAX_CHANGES_PER_PUSH);
    // How often each item has been pushed this round; bounds retries and conflict ping-pong.
    let mut attempts: HashMap<String, u8> = HashMap::new();
    loop {
        let ids: Vec<String> = with_vault(vault, cancel, |v| {
            Ok(v.dirty_ids()?
                .into_iter()
                .map(|(id, _)| id)
                .filter(|id| attempts.get(id).copied().unwrap_or(0) < MAX_PUSH_ATTEMPTS)
                .collect())
        })?;
        if ids.is_empty() {
            return Ok(());
        }
        for id_chunk in ids.chunks(max_items) {
            let chunk: Vec<ItemRow> = with_vault(vault, cancel, |v| {
                let refs: Vec<&str> = id_chunk.iter().map(String::as_str).collect();
                v.take_rows_to_push(&refs)
            })?;
            if chunk.is_empty() {
                continue;
            }
            // The server would refuse these, and a few of them in one request pass the Worker's
            // body limit, which fails the whole chunk.
            let (oversized, sendable): (Vec<&ItemRow>, Vec<&ItemRow>) =
                chunk.iter().partition(|row| too_large_to_send(row));
            let mut oversized_results: Vec<PushResult> = oversized
                .iter()
                .map(|row| {
                    *attempts.entry(row.id.clone()).or_default() += 1;
                    PushResult::Error {
                        id: row.id.clone(),
                        error: "too_large".into(),
                    }
                })
                .collect();
            let sub_chunks = split_by_bytes(&sendable, max_bytes);
            if sub_chunks.is_empty() {
                let given_up = with_vault(vault, cancel, |v| {
                    apply_push_results(v, &chunk, &oversized_results, options, report)
                })?;
                for id in given_up {
                    attempts.insert(id, MAX_PUSH_ATTEMPTS);
                }
                continue;
            }
            for sub in sub_chunks {
                for row in &sub {
                    *attempts.entry(row.id.clone()).or_default() += 1;
                }
                let mut results = std::mem::take(&mut oversized_results);
                let changes = sub.into_iter().map(to_change).collect();
                results.extend(cancel.guard(backend.push(changes)).await?);
                let given_up = with_vault(vault, cancel, |v| {
                    apply_push_results(v, &chunk, &results, options, report)
                })?;
                for id in given_up {
                    attempts.insert(id, MAX_PUSH_ATTEMPTS);
                }
            }
        }
    }
}

fn apply_push_results(
    vault: &mut Vault,
    pushed: &[ItemRow],
    results: &[PushResult],
    options: &SyncOptions,
    report: &mut SyncReport,
) -> Result<Vec<String>> {
    let by_id: HashMap<&str, &ItemRow> = pushed.iter().map(|r| (r.id.as_str(), r)).collect();
    let mut pushed_ok = 0u32;
    let mut failed = 0u32;
    let mut too_large = Vec::new();
    let mut given_up = Vec::new();

    let (summary, batch) = vault.sync_transaction(|tx, key, now| {
        let mut batch = Batch::default();
        for result in results {
            let Some(sent) = by_id.get(result.id()) else {
                continue;
            };
            match result {
                PushResult::Ok { id, revision, .. } => {
                    tx.mark_pushed(
                        id,
                        *revision,
                        sent.envelope.as_deref().filter(|_| !sent.deleted),
                    )?;
                    pushed_ok += 1;
                }
                PushResult::Conflict { server, .. } => {
                    apply_remote(
                        tx,
                        key,
                        now,
                        &options.conflict_suffix,
                        server,
                        true,
                        &mut batch,
                    )?;
                }
                PushResult::Error { id, error } if error == "not_found" => {
                    // The server has no such row (for example its database was reset): resend as
                    // new.
                    tx.set_row_revision(id, 0)?;
                }
                PushResult::Error { id, error } => {
                    tracing::warn!(item_id = %id, error = %error, "server rejected a change");
                    if error == "too_large" {
                        too_large.push(id.clone());
                    }
                    failed += 1;
                    given_up.push(id.clone());
                }
            }
        }
        let touched = std::mem::take(&mut batch.touched);
        Ok((touched, batch))
    })?;
    report.pushed += pushed_ok;
    report.failed += failed;
    report.too_large.extend(too_large);
    finish_batch(summary, batch, report);
    Ok(given_up)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_options_use_the_english_suffix() {
        assert_eq!(SyncOptions::default().conflict_suffix, " (conflict copy)");
    }

    #[test]
    fn report_serialises_for_the_shell() {
        let json = serde_json::to_value(SyncReport {
            pulled: 1,
            pushed: 2,
            ..SyncReport::default()
        })
        .unwrap();
        assert_eq!(json["pulled"], 1);
        assert_eq!(json["pushed"], 2);
        assert_eq!(json["pending_after"], 0);
    }
}
