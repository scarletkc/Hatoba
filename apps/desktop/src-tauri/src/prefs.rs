use hatoba_core::vault::Vault;

use crate::dto::LocalPrefs;
use crate::error::AppResult;

pub(crate) fn read(vault: &Vault) -> AppResult<LocalPrefs> {
    Ok(vault
        .local_prefs()?
        .as_deref()
        .map(LocalPrefs::from_stored)
        .unwrap_or_default())
}
