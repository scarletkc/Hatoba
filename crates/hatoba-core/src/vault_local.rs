use std::collections::HashMap;
use zeroize::Zeroizing;

use crate::crypto::{self, Aad, seal};
use crate::error::{Error, Result};
use crate::store::{LocalItemState, StoreOps, meta};
use crate::vault::Vault;

/// Device-local values kept in the meta table, sealed under the vault key and never synced. They
/// are read and written only through [`Vault::sealed_local`] and [`Vault::set_sealed_local`],
/// and a join that changes the vault key seals each one in [`SealedLocal::ALL`] again, so a new
/// value needs nothing more than a variant here, listed in `ALL`.
#[derive(Clone, Copy, Debug)]
pub(crate) enum SealedLocal {
    /// Names hosts.
    RecentTargets,
    /// Names hosts.
    AiAllowances,
    /// Holds tokens.
    ChatgptSessions,
}

impl SealedLocal {
    pub(crate) const ALL: [Self; 3] = [
        Self::RecentTargets,
        Self::AiAllowances,
        Self::ChatgptSessions,
    ];

    pub(crate) const fn meta_key(self) -> &'static str {
        match self {
            Self::RecentTargets => meta::RECENT_TARGETS,
            Self::AiAllowances => meta::AI_ALLOWANCES,
            Self::ChatgptSessions => meta::CHATGPT_SESSIONS,
        }
    }

    pub(crate) const fn aad(self) -> Aad {
        match self {
            Self::RecentTargets => Aad::RECENT_TARGETS,
            Self::AiAllowances => Aad::AI_ALLOWANCES,
            Self::ChatgptSessions => Aad::CHATGPT_SESSIONS,
        }
    }
}

impl Vault {
    /// The bundled Worker version whose "update available" notice the user dismissed on this
    /// device (spec §6.7, Upgrades). The notice comes back with the next bundled version.
    #[must_use]
    pub fn worker_update_dismissed(&self) -> Option<String> {
        self.store
            .get_meta(meta::WORKER_UPDATE_DISMISSED)
            .ok()
            .flatten()
    }

    pub fn set_worker_update_dismissed(&mut self, bundled: &str) -> Result<()> {
        self.store.set_meta(meta::WORKER_UPDATE_DISMISSED, bundled)
    }

    #[must_use]
    pub fn local_state(&self, item_id: &str) -> LocalItemState {
        self.store.local_state(item_id).unwrap_or_default()
    }

    #[must_use]
    pub fn all_local_state(&self) -> HashMap<String, LocalItemState> {
        self.store.all_local_state().unwrap_or_default()
    }

    pub fn set_last_connected(&mut self, host_id: &str, at_ms: i64) -> Result<()> {
        self.store.set_last_connected(host_id, at_ms)
    }

    #[must_use]
    pub fn last_connected(&self, host_id: &str) -> Option<i64> {
        self.store.last_connected(host_id).ok().flatten()
    }

    pub fn set_host_os(&mut self, host_id: &str, os: Option<&str>) -> Result<()> {
        self.store.set_host_os(host_id, os)
    }

    #[must_use]
    pub fn host_os(&self, host_id: &str) -> Option<String> {
        self.store.host_os(host_id).ok().flatten()
    }

    pub fn set_host_show_stats(&mut self, host_id: &str, on: bool) -> Result<()> {
        self.store.set_host_show_stats(host_id, on)
    }

    #[must_use]
    pub fn host_show_stats(&self, host_id: &str) -> bool {
        self.store.host_show_stats(host_id).unwrap_or(false)
    }

    pub fn set_serial_port(&mut self, host_id: &str, port: Option<&str>) -> Result<()> {
        self.store.set_serial_port(host_id, port)
    }

    pub fn set_dashboard_shown(&mut self, item_id: &str, shown: bool) -> Result<()> {
        self.store.set_dashboard_off(item_id, !shown)
    }

    #[must_use]
    pub fn dashboard_shown(&self, item_id: &str) -> bool {
        !self.store.dashboard_off(item_id).unwrap_or(false)
    }

    /// Plaintext JSON owned by the shell. Works while locked.
    pub fn local_prefs(&self) -> Result<Option<String>> {
        self.store.get_meta(meta::LOCAL_PREFS)
    }

    /// Works while locked. Must not contain secrets.
    pub fn set_local_prefs(&mut self, json: &str) -> Result<()> {
        self.store.set_meta(meta::LOCAL_PREFS, json)
    }

    /// Plaintext JSON owned by the shell. Works while locked.
    pub fn star_prompt(&self) -> Result<Option<String>> {
        self.store.get_meta(meta::STAR_PROMPT)
    }

    /// Works while locked. Must not contain secrets.
    pub fn set_star_prompt(&mut self, json: &str) -> Result<()> {
        self.store.set_meta(meta::STAR_PROMPT, json)
    }

    /// Plaintext JSON owned by the shell. Works while locked.
    pub fn telemetry(&self) -> Result<Option<String>> {
        self.store.get_meta(meta::TELEMETRY)
    }

    /// Works while locked. Must not contain secrets or name hosts.
    pub fn set_telemetry(&mut self, json: &str) -> Result<()> {
        self.store.set_meta(meta::TELEMETRY, json)
    }

    /// Plaintext JSON owned by the shell. Works while locked.
    pub fn mcp_device_state(&self) -> Result<Option<String>> {
        self.store.get_meta(meta::MCP_DEVICE_STATE)
    }

    /// Works while locked. Must not contain secrets.
    pub fn set_mcp_device_state(&mut self, json: &str) -> Result<()> {
        self.store.set_meta(meta::MCP_DEVICE_STATE, json)
    }

    /// Never synced, and sealed under the vault key because it names hosts. A value this vault key
    /// cannot open reads as `None`.
    pub fn recent_targets(&self) -> Result<Option<String>> {
        self.sealed_local(SealedLocal::RecentTargets)
    }

    pub fn set_recent_targets(&mut self, json: &str) -> Result<()> {
        self.set_sealed_local(SealedLocal::RecentTargets, json)
    }

    /// Never synced, and sealed under the vault key because they name hosts. A value this vault key
    /// cannot open reads as `None`.
    pub fn ai_allowances(&self) -> Result<Option<String>> {
        self.sealed_local(SealedLocal::AiAllowances)
    }

    pub fn set_ai_allowances(&mut self, json: &str) -> Result<()> {
        self.set_sealed_local(SealedLocal::AiAllowances, json)
    }

    /// Never synced, and sealed under the vault key because it holds tokens. A value this vault key
    /// cannot open reads as `None`.
    pub fn chatgpt_sessions(&self) -> Result<Option<Zeroizing<String>>> {
        Ok(self
            .sealed_local(SealedLocal::ChatgptSessions)?
            .map(Zeroizing::new))
    }

    pub fn set_chatgpt_sessions(&mut self, json: &str) -> Result<()> {
        self.set_sealed_local(SealedLocal::ChatgptSessions, json)
    }

    fn sealed_local(&self, which: SealedLocal) -> Result<Option<String>> {
        let unlocked = self.unlocked.as_ref().ok_or(Error::Locked)?;
        let Some(sealed) = self.store.get_meta(which.meta_key())? else {
            return Ok(None);
        };
        Ok(
            crypto::open_json(&unlocked.vault_key, &which.aad(), &sealed)
                .ok()
                .and_then(|plain| String::from_utf8(plain.to_vec()).ok()),
        )
    }

    fn set_sealed_local(&mut self, which: SealedLocal, json: &str) -> Result<()> {
        let unlocked = self.unlocked.as_ref().ok_or(Error::Locked)?;
        let sealed = seal(&unlocked.vault_key, &which.aad(), json.as_bytes())?;
        self.store.set_meta(which.meta_key(), &sealed.to_json())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::random_key;
    use crate::test_support::{TEST_PASSWORD as PW, host_item as host, unlocked_vault};

    #[test]
    fn local_state_and_prefs_work_while_locked() {
        let (mut vault, _clock) = unlocked_vault();
        let id = vault.put(None, host("h")).unwrap();
        vault.set_last_connected(&id, 123).unwrap();
        vault.lock();
        assert_eq!(vault.last_connected(&id), Some(123));
        assert_eq!(vault.local_prefs().unwrap(), None);
        vault.set_local_prefs(r#"{"window":{"w":1200}}"#).unwrap();
        assert_eq!(
            vault.local_prefs().unwrap().as_deref(),
            Some(r#"{"window":{"w":1200}}"#)
        );
        assert_eq!(vault.star_prompt().unwrap(), None);
        vault.set_star_prompt(r#"{"done":true}"#).unwrap();
        assert_eq!(
            vault.star_prompt().unwrap().as_deref(),
            Some(r#"{"done":true}"#)
        );
        assert_eq!(vault.mcp_device_state().unwrap(), None);
        vault.set_mcp_device_state(r#"{"servers":{}}"#).unwrap();
        assert_eq!(
            vault.mcp_device_state().unwrap().as_deref(),
            Some(r#"{"servers":{}}"#)
        );
        assert_eq!(vault.worker_update_dismissed(), None);
        vault.set_worker_update_dismissed("0.3.0").unwrap();
        assert_eq!(vault.worker_update_dismissed().as_deref(), Some("0.3.0"));
        assert_eq!(vault.pending_count(), 2);
    }

    #[test]
    fn recent_targets_are_sealed_and_need_the_vault_unlocked() {
        let (mut vault, _clock) = unlocked_vault();
        assert_eq!(vault.recent_targets().unwrap(), None);
        let json = r#"[{"address":"db.internal.example","port":22,"username":"deploy"}]"#;
        vault.set_recent_targets(json).unwrap();
        assert_eq!(vault.recent_targets().unwrap().as_deref(), Some(json));
        let raw = vault.store.get_meta(meta::RECENT_TARGETS).unwrap().unwrap();
        assert!(!raw.contains("db.internal.example"), "{raw}");
        assert_eq!(vault.pending_count(), 1);

        vault.lock();
        assert!(matches!(vault.recent_targets(), Err(Error::Locked)));
        assert!(matches!(vault.set_recent_targets("[]"), Err(Error::Locked)));
        vault.unlock(PW).unwrap();
        assert_eq!(vault.recent_targets().unwrap().as_deref(), Some(json));

        vault
            .store
            .set_meta(
                meta::RECENT_TARGETS,
                &seal(&[7u8; 32], &Aad::RECENT_TARGETS, b"[]")
                    .unwrap()
                    .to_json(),
            )
            .unwrap();
        assert_eq!(vault.recent_targets().unwrap(), None);
    }

    #[test]
    fn ai_allowances_are_sealed_and_need_the_vault_unlocked() {
        let (mut vault, _clock) = unlocked_vault();
        assert_eq!(vault.ai_allowances().unwrap(), None);
        let json = r#"[{"kind":"command","target":"deploy@db.internal.example:22","value":"git"}]"#;
        vault.set_ai_allowances(json).unwrap();
        assert_eq!(vault.ai_allowances().unwrap().as_deref(), Some(json));
        let raw = vault.store.get_meta(meta::AI_ALLOWANCES).unwrap().unwrap();
        assert!(!raw.contains("db.internal.example"), "{raw}");
        assert_eq!(vault.pending_count(), 1);

        vault.lock();
        assert!(matches!(vault.ai_allowances(), Err(Error::Locked)));
        assert!(matches!(vault.set_ai_allowances("[]"), Err(Error::Locked)));
        vault.unlock(PW).unwrap();
        assert_eq!(vault.ai_allowances().unwrap().as_deref(), Some(json));

        vault
            .store
            .set_meta(
                meta::AI_ALLOWANCES,
                &seal(&random_key().unwrap(), &Aad::AI_ALLOWANCES, b"[]")
                    .unwrap()
                    .to_json(),
            )
            .unwrap();
        assert_eq!(vault.ai_allowances().unwrap(), None);
    }

    #[test]
    fn chatgpt_sessions_are_sealed_and_need_the_vault_unlocked() {
        let (mut vault, _clock) = unlocked_vault();
        assert_eq!(vault.chatgpt_sessions().unwrap(), None);
        let json = r#"{"host_id":"urn:uuid:1","sessions":{"p":{"access_token":"tok-secret"}}}"#;
        vault.set_chatgpt_sessions(json).unwrap();
        let read = vault.chatgpt_sessions().unwrap().unwrap();
        assert_eq!(read.as_str(), json);
        let raw = vault
            .store
            .get_meta(meta::CHATGPT_SESSIONS)
            .unwrap()
            .unwrap();
        assert!(!raw.contains("tok-secret"), "{raw}");
        assert_eq!(vault.pending_count(), 1);

        vault.lock();
        assert!(matches!(vault.chatgpt_sessions(), Err(Error::Locked)));
        assert!(matches!(
            vault.set_chatgpt_sessions("{}"),
            Err(Error::Locked)
        ));
        vault.unlock(PW).unwrap();
        assert_eq!(vault.chatgpt_sessions().unwrap().unwrap().as_str(), json);
    }

    #[test]
    fn host_os_is_device_local() {
        let (mut vault, _clock) = unlocked_vault();
        let id = vault.put(None, host("h")).unwrap();
        let row = vault.store.item_row(&id).unwrap();
        let pending = vault.pending_count();
        assert_eq!(vault.host_os(&id), None);
        vault.set_last_connected(&id, 123).unwrap();
        vault.set_host_os(&id, Some("ubuntu")).unwrap();
        assert_eq!(vault.host_os(&id).as_deref(), Some("ubuntu"));
        assert_eq!(vault.store.item_row(&id).unwrap(), row);
        assert_eq!(vault.pending_count(), pending);
        vault.lock();
        assert_eq!(vault.host_os(&id).as_deref(), Some("ubuntu"));
        vault.set_host_os(&id, None).unwrap();
        assert_eq!(vault.host_os(&id), None);
        assert_eq!(vault.last_connected(&id), Some(123));
    }

    #[test]
    fn show_stats_is_device_local_and_off_by_default() {
        let (mut vault, _clock) = unlocked_vault();
        let id = vault.put(None, host("h")).unwrap();
        let row = vault.store.item_row(&id).unwrap();
        let pending = vault.pending_count();
        assert!(!vault.host_show_stats(&id));
        vault.set_host_show_stats(&id, true).unwrap();
        assert!(vault.host_show_stats(&id));
        assert_eq!(vault.store.item_row(&id).unwrap(), row);
        assert_eq!(vault.pending_count(), pending);
        vault.set_host_show_stats(&id, false).unwrap();
        assert!(!vault.host_show_stats(&id));
    }

    #[test]
    fn dashboard_switch_is_device_local_and_on_by_default() {
        let (mut vault, _clock) = unlocked_vault();
        let id = vault.put(None, host("h")).unwrap();
        let row = vault.store.item_row(&id).unwrap();
        let pending = vault.pending_count();
        assert!(vault.dashboard_shown(&id));
        vault.set_dashboard_shown(&id, false).unwrap();
        assert!(!vault.dashboard_shown(&id));
        assert_eq!(vault.store.item_row(&id).unwrap(), row);
        assert_eq!(vault.pending_count(), pending);
        vault.set_dashboard_shown(&id, true).unwrap();
        assert!(vault.dashboard_shown(&id));
    }
}
