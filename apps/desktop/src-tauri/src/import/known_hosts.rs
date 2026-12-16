use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;

use hatoba_core::model::{Item, KnownHost};
use hatoba_core::vault::Vault;
use hatoba_ssh::{KnownHostEntry, KnownHosts, parse_known_hosts};

use crate::dto::{KnownHostCandidate, KnownHostImportStatus, KnownHostsImportPreview};
use crate::error::{AppError, AppResult};
use crate::state::now_ms;

/// Far larger than any known_hosts file: a larger file is not one, and is not read into memory.
const MAX_FILE: u64 = 16 * 1024 * 1024;

/// `None` reads `~/.ssh/known_hosts`, where no file means no keys. Returns where it read and the
/// text. Call it off the async runtime and without the vault lock: the file may be slow to read.
pub fn read(path: Option<&Path>) -> AppResult<(String, String)> {
    let default = path.is_none();
    let path = match path {
        Some(path) => path.to_path_buf(),
        None => dirs::home_dir()
            .ok_or_else(|| AppError::not_found("home directory"))?
            .join(".ssh")
            .join("known_hosts"),
    };
    let location = path.to_string_lossy().into_owned();
    let file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(e) if default && e.kind() == std::io::ErrorKind::NotFound => {
            return Ok((location, String::new()));
        }
        Err(e) => return Err(AppError::io(e)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(AppError::invalid(
            "path",
            "file is too large to be a known_hosts file",
        ));
    }
    // A comment in another encoding must not cost the keys around it.
    Ok((location, String::from_utf8_lossy(&bytes).into_owned()))
}

pub fn preview(vault: &Vault, location: String, text: &str) -> KnownHostsImportPreview {
    let parsed = parse(vault, text);
    let trusted = Trusted::new(vault);
    let mut candidates: Vec<KnownHostCandidate> = parsed
        .entries
        .iter()
        .map(|e| KnownHostCandidate {
            id: id(e),
            host: e.host.clone(),
            port: e.port,
            key_type: e.key.key_type.clone(),
            fingerprint: e.key.fingerprint.clone(),
            status: trusted.status(e),
        })
        .collect();
    candidates.sort_by_cached_key(|c| (c.host.to_lowercase(), c.port, c.key_type.clone()));
    KnownHostsImportPreview {
        location,
        candidates,
        hashed: u32::try_from(parsed.hashed).unwrap_or(u32::MAX),
        skipped: u32::try_from(parsed.skipped).unwrap_or(u32::MAX),
    }
}

/// Imports the keys among `ids` that are still in the file and still new. A key in the file never
/// replaces one trusted here, which may be the newer of the two. Returns how many it imported.
pub fn import(vault: &mut Vault, text: &str, ids: &HashSet<String>) -> AppResult<u32> {
    let parsed = parse(vault, text);
    let trusted = Trusted::new(vault);
    let chosen: Vec<KnownHostEntry> = parsed
        .entries
        .into_iter()
        .filter(|e| ids.contains(&id(e)) && trusted.status(e) == KnownHostImportStatus::New)
        .collect();
    let now = now_ms();
    for entry in &chosen {
        vault.put(
            None,
            Item::KnownHost(KnownHost {
                host: entry.host.clone(),
                port: entry.port,
                key_type: entry.key.key_type.clone(),
                public_key: entry.key.public_key.clone(),
                fingerprint: entry.key.fingerprint.clone(),
                first_seen_at: now,
                updated_at: 0,
            }),
        )?;
    }
    Ok(u32::try_from(chosen.len()).unwrap_or(u32::MAX))
}

/// Hashed names and patterns are read for the saved SSH hosts they match.
fn parse(vault: &Vault, text: &str) -> KnownHosts {
    let hosts = vault.hosts();
    let saved: Vec<(&str, u16)> = hosts
        .iter()
        .map(|(_, h)| (h.address.as_str(), h.port))
        .collect();
    parse_known_hosts(text, &saved)
}

/// Holds the fingerprint, so a file changed after the preview can't import a key the user never
/// saw.
fn id(entry: &KnownHostEntry) -> String {
    format!(
        "{} {} {}",
        entry.host.to_ascii_lowercase(),
        entry.port,
        entry.key.fingerprint
    )
}

/// The keys trusted for each address and port, matched as the host key check matches them.
struct Trusted(HashMap<(String, u16), Vec<(String, String)>>);

impl Trusted {
    fn new(vault: &Vault) -> Self {
        let mut by_host: HashMap<(String, u16), Vec<(String, String)>> = HashMap::new();
        for (_, k) in vault.known_hosts() {
            by_host
                .entry((k.host.to_ascii_lowercase(), k.port))
                .or_default()
                .push((k.key_type, k.public_key));
        }
        Self(by_host)
    }

    fn status(&self, entry: &KnownHostEntry) -> KnownHostImportStatus {
        let keys = self
            .0
            .get(&(entry.host.to_ascii_lowercase(), entry.port))
            .map_or(&[][..], Vec::as_slice);
        let same_type = || keys.iter().filter(|(t, _)| *t == entry.key.key_type);
        if same_type().any(|(_, k)| *k == entry.key.public_key) {
            KnownHostImportStatus::Trusted
        } else if same_type().next().is_some() {
            KnownHostImportStatus::Differs
        } else {
            KnownHostImportStatus::New
        }
    }
}

#[cfg(test)]
mod tests {
    use hatoba_core::crypto::KdfParams;
    use hatoba_core::model::Host;

    use super::*;
    use crate::ssh::known_host_keys;

    fn vault() -> Vault {
        let mut vault = Vault::open_in_memory().unwrap();
        vault
            .create_with_params("pw", KdfParams::for_tests())
            .unwrap();
        vault
    }

    const WEB: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMDrH13nfHYU2Tvc1Bl+Vy2Z0/zHm/ipfzRBhJDDBlE3";
    const OTHER: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ";
    const ECDSA: &str = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBBTWPxxXYuI6gAYxkDf3i0NAxBRZvLQwPEINIFGDwBpfWkxwSOuPDsAGTEZPUjrdDeBBNukS71GPIm0fshAWoI0=";
    // `ssh-keygen -H` of "web.example.com <WEB>".
    const HASHED_WEB: &str = "|1|OZiT0sSZhpWaLeJYRgblKn37OCw=|gsx4179a5bZr5wwhwVzClsOWQic= ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMDrH13nfHYU2Tvc1Bl+Vy2Z0/zHm/ipfzRBhJDDBlE3";

    fn trust(vault: &mut Vault, host: &str, port: u16, line: &str) {
        let parsed = parse_known_hosts(&format!("{host} {line}"), &[]);
        let key = &parsed.entries[0].key;
        vault
            .put(
                None,
                Item::KnownHost(KnownHost {
                    host: host.to_owned(),
                    port,
                    key_type: key.key_type.clone(),
                    public_key: key.public_key.clone(),
                    fingerprint: key.fingerprint.clone(),
                    first_seen_at: 1,
                    updated_at: 0,
                }),
            )
            .unwrap();
    }

    fn statuses(preview: &KnownHostsImportPreview) -> Vec<(&str, &str, KnownHostImportStatus)> {
        preview
            .candidates
            .iter()
            .map(|c| (c.host.as_str(), c.key_type.as_str(), c.status))
            .collect()
    }

    #[test]
    fn the_preview_tells_new_keys_from_trusted_ones() {
        let mut vault = vault();
        trust(&mut vault, "Trusted.example.com", 22, WEB);
        trust(&mut vault, "differs.example.com", 22, OTHER);
        let text = format!(
            "trusted.example.com {WEB}\n\
             differs.example.com {WEB}\n\
             differs.example.com {ECDSA}\n\
             new.example.com {WEB}\n"
        );
        let preview = preview(&vault, "known_hosts".into(), &text);
        assert_eq!(
            statuses(&preview),
            [
                (
                    "differs.example.com",
                    "ecdsa-sha2-nistp256",
                    KnownHostImportStatus::New
                ),
                (
                    "differs.example.com",
                    "ssh-ed25519",
                    KnownHostImportStatus::Differs
                ),
                ("new.example.com", "ssh-ed25519", KnownHostImportStatus::New),
                (
                    "trusted.example.com",
                    "ssh-ed25519",
                    KnownHostImportStatus::Trusted
                ),
            ]
        );
    }

    #[test]
    fn imported_keys_are_found_by_the_host_key_check() {
        let mut vault = vault();
        vault
            .put(
                None,
                Item::Host(Host {
                    name: "web".into(),
                    address: "Web.Example.com".into(),
                    port: 22,
                    ..Host::default()
                }),
            )
            .unwrap();
        trust(&mut vault, "differs.example.com", 22, OTHER);
        let text = format!(
            "{HASHED_WEB}\n\
             [db.example.com]:2222 {ECDSA}\n\
             differs.example.com {WEB}\n"
        );
        let all: HashSet<String> = preview(&vault, String::new(), &text)
            .candidates
            .into_iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(import(&mut vault, &text, &all).unwrap(), 2);

        let web = known_host_keys(&vault, "web.example.com", 22);
        assert_eq!(web.len(), 1);
        assert_eq!(web[0].1.host, "Web.Example.com");
        assert_eq!(web[0].1.public_key, WEB.split_once(' ').unwrap().1);
        let db = known_host_keys(&vault, "db.example.com", 2222);
        assert_eq!(db[0].1.key_type, "ecdsa-sha2-nistp256");
        // The key trusted here stays.
        let differs = known_host_keys(&vault, "differs.example.com", 22);
        assert_eq!(differs.len(), 1);
        assert_eq!(differs[0].1.public_key, OTHER.split_once(' ').unwrap().1);

        // A second import finds them all trusted.
        assert_eq!(import(&mut vault, &text, &all).unwrap(), 0);
    }

    #[test]
    fn only_the_keys_the_preview_showed_are_imported() {
        let mut vault = vault();
        let shown = preview(&vault, String::new(), &format!("web.example.com {WEB}\n"));
        let ids: HashSet<String> = shown.candidates.into_iter().map(|c| c.id).collect();
        // The file changed after the preview.
        let changed = format!("web.example.com {OTHER}\nnew.example.com {WEB}\n");
        assert_eq!(import(&mut vault, &changed, &ids).unwrap(), 0);
        assert!(vault.known_hosts().is_empty());
    }
}
