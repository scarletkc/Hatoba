use std::collections::{HashMap, HashSet};
use std::path::Path;

use hatoba_core::model::{
    EnvVar, EnvVarError, Group, Host, HostAuth, HostProxy, Item, MAX_HOST_ENV_BYTES,
    MAX_HOST_ENV_VARS, MAX_ITEM_PLAINTEXT_BYTES, Proxy, ProxyKind, check_env_var, new_id,
};
use hatoba_core::vault::Vault;
use hatoba_ssh::ParsedKey;
use hatoba_ssh::forward::host_port;
use tauri::{AppHandle, State};
use zeroize::Zeroizing;

use crate::commands::hosts::MAX_NAME_CHARS;
use crate::commands::proxies::MAX_CREDENTIAL_BYTES;
use crate::dto::{
    ImportCandidate, ImportEnvReason, ImportPreview, ImportProblem, ImportProxyReason,
    ImportResult, ImportSource, ImportWarning,
};
use crate::error::{AppError, AppResult, KeyParseErrorKind};
use crate::import::{self, Entry, Gateway, Jump};
use crate::platform::system::default_user;
use crate::state::{AppState, blocking};
use crate::sync;

/// Read before the vault is locked: a file on an unreachable network path can take long to answer.
/// Addresses lose the brackets of an IPv6 address, as hosts keep them without, and entries whose
/// address no host could have are left out.
fn read(source: ImportSource, path: Option<&str>) -> AppResult<import::Source> {
    let mut found = import::read(source, path.map(Path::new))?;
    for entry in &mut found.entries {
        entry.address = unbracketed(&entry.address).to_owned();
        if let Some(Jump::Gateways(list)) = &mut entry.jump {
            for gateway in list {
                gateway.address = unbracketed(&gateway.address).to_owned();
            }
        }
        if let Some(proxy) = &mut entry.proxy {
            proxy.address = unbracketed(&proxy.address).to_owned();
        }
    }
    found
        .entries
        .retain(|e| e.address.len() <= 255 && !e.address.contains(char::is_whitespace));
    Ok(found)
}

fn unbracketed(address: &str) -> &str {
    let address = address.trim();
    address
        .strip_prefix('[')
        .and_then(|a| a.split_once(']'))
        .map_or(address, |(inner, _)| inner)
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_import_preview(
    state: State<'_, AppState>,
    source: ImportSource,
    path: Option<String>,
) -> AppResult<ImportPreview> {
    let (found, identities) = blocking(move || {
        let found = read(source, path.as_deref())?;
        let identities: Vec<Option<String>> = found
            .entries
            .iter()
            .map(|e| identity_path(e, &found.key_files))
            .collect();
        Ok((found, identities))
    })
    .await?;
    state
        .with_unlocked_blocking(move |v| {
            let names: HashSet<String> = v
                .items()
                .filter_map(|(_, item)| item.as_host().map(|h| h.name.to_lowercase()))
                .collect();
            let by_id: HashMap<&str, &str> = found
                .entries
                .iter()
                .map(|e| (e.id.as_str(), e.name.as_str()))
                .collect();
            let candidates = found
                .entries
                .iter()
                .zip(identities)
                .map(|(e, found)| ImportCandidate {
                    id: e.id.clone(),
                    name: host_name(e),
                    address: e.address.clone(),
                    port: e.port,
                    username: e.username.clone().unwrap_or_else(default_user),
                    folder: (!e.folder.is_empty()).then(|| e.folder.join(" / ")),
                    identity_file_found: found.is_some(),
                    identity_file: found.or_else(|| e.identity_files.first().cloned()),
                    kept_key: e.kept_key.clone(),
                    jump: e.jump.as_ref().map(|j| match j {
                        Jump::Named(raw) => raw.clone(),
                        Jump::Entry(id) => {
                            by_id.get(id.as_str()).unwrap_or(&id.as_str()).to_string()
                        }
                        Jump::Gateways(list) => list
                            .iter()
                            .map(Gateway::label)
                            .collect::<Vec<_>>()
                            .join(", "),
                    }),
                    proxy: e.proxy.as_ref().map(import::Proxy::label),
                    skipped_proxy: e.skipped_proxy.clone(),
                    exists: names.contains(&host_name(e).to_lowercase()),
                })
                .collect();
            Ok(ImportPreview {
                location: found.location.clone(),
                encrypted: found.encrypted,
                candidates,
            })
        })
        .await
}

/// It imports as keys only the unencrypted key files in `key_files`, the ones the preview listed
/// and the user confirmed. A host whose key file is not among them (the sessions or the files
/// changed after the preview) asks how to sign in, with a warning. A host whose key is on a
/// hardware security key signs in with the SSH agent, with a warning too. With no `key_files`, no
/// private key file is read.
#[tauri::command]
#[specta::specta]
pub async fn hosts_import(
    app: AppHandle,
    state: State<'_, AppState>,
    source: ImportSource,
    path: Option<String>,
    ids: Vec<String>,
    key_files: Vec<String>,
) -> AppResult<ImportResult> {
    let wanted: HashSet<String> = ids.into_iter().collect();
    let confirmed: HashSet<String> = key_files.into_iter().collect();
    let prepared = blocking(move || {
        let found = read(source, path.as_deref())?;
        Ok(prepare_import(
            found.entries,
            &found.key_files,
            &wanted,
            &confirmed,
        ))
    })
    .await?;
    let result = state
        .with_unlocked_blocking(move |v| import_hosts(v, prepared))
        .await?;
    sync::local_change(&app);
    Ok(result)
}

fn host_name(entry: &Entry) -> String {
    let name = entry.name.trim();
    let name = if name.is_empty() {
        &entry.address
    } else {
        name
    };
    name.chars().take(MAX_NAME_CHARS).collect()
}

fn identity_path(entry: &Entry, held: &KeyFiles) -> Option<String> {
    entry
        .identity_files
        .iter()
        .find(|p| held.contains_key(*p) || Path::new(p).is_file())
        .cloned()
}

type KeyFiles = HashMap<String, Zeroizing<Vec<u8>>>;

type Identities = HashMap<String, Identity>;

enum Identity {
    Key(ParsedKey),
    Skipped(ImportProblem),
}

struct Prepared {
    chosen: Vec<(Entry, Option<String>)>,
    identities: Identities,
    names: HashMap<String, String>,
}

/// A confirmed file that has gone since the preview still counts, so the host gets a warning rather
/// than silently none. Each confirmed file is read and parsed once, from the source when it holds
/// it; any other file is left unread.
fn prepare_import(
    entries: Vec<Entry>,
    held: &KeyFiles,
    wanted: &HashSet<String>,
    confirmed: &HashSet<String>,
) -> Prepared {
    let names = entries
        .iter()
        .map(|e| (e.id.clone(), host_name(e)))
        .collect();
    let chosen: Vec<(Entry, Option<String>)> = entries
        .into_iter()
        .filter(|e| wanted.contains(&e.id))
        .map(|e| {
            let path = if confirmed.is_empty() {
                None
            } else {
                identity_path(&e, held).or_else(|| {
                    e.identity_files
                        .iter()
                        .find(|p| confirmed.contains(*p))
                        .cloned()
                })
            };
            (e, path)
        })
        .collect();
    let mut identities = Identities::new();
    for path in chosen.iter().filter_map(|(_, path)| path.as_ref()) {
        if !identities.contains_key(path) {
            let identity = if confirmed.contains(path) {
                read_identity(path, held.get(path))
            } else {
                Identity::Skipped(ImportProblem::KeyUnlisted { path: path.clone() })
            };
            identities.insert(path.clone(), identity);
        }
    }
    Prepared {
        chosen,
        identities,
        names,
    }
}

enum ProxySlot {
    Existing(String),
    Staged(usize),
}

struct HostSlot {
    id: String,
    username: String,
    jump_host_id: Option<String>,
}

type ProxyEndpointKey = (ProxyKind, String, u16, String);
type HostEndpointKey = (String, u16);

/// Stages every key, group, proxy, host and gateway in memory so the import builds indexes once
/// without cloning secrets and commits everything in one store transaction.
struct ImportStage<'a> {
    vault: &'a Vault,
    sync_on: bool,
    keys_by_fp: HashMap<String, String>,
    groups_by_name: HashMap<String, String>,
    next_group_sort: i64,
    proxies_by_endpoint: HashMap<ProxyEndpointKey, Vec<ProxySlot>>,
    hosts_by_name: HashMap<String, String>,
    hosts_by_endpoint: HashMap<HostEndpointKey, Vec<HostSlot>>,
    staged_other: Vec<(String, Item)>,
    staged_hosts: Vec<(String, Host)>,
}

impl<'a> ImportStage<'a> {
    fn new(vault: &'a Vault) -> AppResult<Self> {
        let sync_on = vault.sync_config()?.is_some();
        let mut keys_by_fp = HashMap::new();
        let mut groups_by_name = HashMap::new();
        let mut max_group_sort: Option<i64> = None;
        let mut proxies_by_endpoint: HashMap<ProxyEndpointKey, Vec<ProxySlot>> = HashMap::new();
        let mut hosts_by_name = HashMap::new();
        let mut hosts_by_endpoint: HashMap<HostEndpointKey, Vec<HostSlot>> = HashMap::new();

        for (id, item) in vault.items() {
            match item {
                Item::Key(k) => {
                    keys_by_fp
                        .entry(k.fingerprint.clone())
                        .or_insert_with(|| id.to_owned());
                }
                Item::Group(g) => {
                    max_group_sort = Some(max_group_sort.map_or(g.sort, |m| m.max(g.sort)));
                    if g.parent_id.is_none() {
                        groups_by_name
                            .entry(g.name.to_lowercase())
                            .or_insert_with(|| id.to_owned());
                    }
                }
                Item::Proxy(p) => {
                    proxies_by_endpoint
                        .entry((
                            p.kind,
                            p.address.to_ascii_lowercase(),
                            p.port,
                            p.username.clone(),
                        ))
                        .or_default()
                        .push(ProxySlot::Existing(id.to_owned()));
                }
                Item::Host(h) => {
                    hosts_by_name.insert(h.name.to_lowercase(), id.to_owned());
                    hosts_by_endpoint
                        .entry((h.address.to_ascii_lowercase(), h.port))
                        .or_default()
                        .push(HostSlot {
                            id: id.to_owned(),
                            username: h.username.clone(),
                            jump_host_id: h.jump_host_id.clone(),
                        });
                }
                _ => {}
            }
        }

        Ok(Self {
            vault,
            sync_on,
            keys_by_fp,
            groups_by_name,
            next_group_sort: max_group_sort.map_or(0, |s| s + 1),
            proxies_by_endpoint,
            hosts_by_name,
            hosts_by_endpoint,
            staged_other: Vec::new(),
            staged_hosts: Vec::new(),
        })
    }

    /// The private key moves into the staged item rather than being copied; a later host with the
    /// same file finds the key by its fingerprint.
    fn stage_identity(&mut self, path: &str, parsed: &mut ParsedKey) -> (String, bool) {
        if let Some(id) = self.keys_by_fp.get(&parsed.fingerprint) {
            return (id.clone(), false);
        }
        // A source may hold a key file by a path written on another system.
        let name = path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_owned();
        let id = new_id();
        let private_key = std::mem::take(&mut parsed.openssh_private);
        let key = crate::commands::keys::new_key(name, parsed, private_key, None);
        self.keys_by_fp
            .insert(parsed.fingerprint.clone(), id.clone());
        self.staged_other.push((id.clone(), Item::Key(key)));
        (id, true)
    }

    /// Named after the path with ` / ` between its folders, as the host list shows groups flat. A
    /// top-level group with that name is reused.
    fn stage_group(&mut self, folder: &[String]) -> Option<String> {
        if folder.is_empty() {
            return None;
        }
        let name: String = folder.join(" / ").chars().take(MAX_NAME_CHARS).collect();
        let key = name.to_lowercase();
        if let Some(id) = self.groups_by_name.get(&key) {
            return Some(id.clone());
        }
        let id = new_id();
        let sort = self.next_group_sort;
        self.next_group_sort += 1;
        self.groups_by_name.insert(key, id.clone());
        self.staged_other.push((
            id.clone(),
            Item::Group(Group {
                name,
                parent_id: None,
                sort,
                updated_at: 0,
            }),
        ));
        Some(id)
    }

    fn stage_proxy(&mut self, proxy: &import::Proxy) -> Result<String, ImportProxyReason> {
        let address = proxy.address.as_str();
        if address.is_empty()
            || address.len() > 255
            || address.contains(|c: char| c.is_whitespace() || c.is_control())
            || address.contains(['@', '/', '\\'])
        {
            return Err(ImportProxyReason::Address);
        }
        let username = proxy.username.trim();
        if username.contains(char::is_control) {
            return Err(ImportProxyReason::Username);
        }
        if proxy.kind == ProxyKind::Http && username.contains(':') {
            return Err(ImportProxyReason::UsernameColon);
        }
        if username.len() > MAX_CREDENTIAL_BYTES || proxy.password.len() > MAX_CREDENTIAL_BYTES {
            return Err(ImportProxyReason::TooLong);
        }
        let password = if username.is_empty() {
            zeroize::Zeroizing::new(String::new())
        } else {
            proxy.password.clone()
        };
        let key = (
            proxy.kind,
            address.to_ascii_lowercase(),
            proxy.port,
            username.to_owned(),
        );
        if let Some(slots) = self.proxies_by_endpoint.get(&key) {
            for slot in slots {
                let (id, existing) = match slot {
                    ProxySlot::Existing(id) => {
                        (id.as_str(), self.vault.get(id).and_then(Item::as_proxy))
                    }
                    ProxySlot::Staged(idx) => {
                        let (id, item) = &self.staged_other[*idx];
                        (id.as_str(), item.as_proxy())
                    }
                };
                if existing.is_some_and(|p| p.password == password) {
                    return Ok(id.to_owned());
                }
            }
        }
        let id = new_id();
        let idx = self.staged_other.len();
        self.staged_other.push((
            id.clone(),
            Item::Proxy(Proxy {
                name: host_port(address, proxy.port),
                kind: proxy.kind,
                address: address.to_owned(),
                port: proxy.port,
                username: username.to_owned(),
                password,
                updated_at: 0,
            }),
        ));
        self.proxies_by_endpoint
            .entry(key)
            .or_default()
            .push(ProxySlot::Staged(idx));
        Ok(id)
    }

    fn stage_host(&mut self, host: Host, index_by_name: bool) -> (String, usize) {
        let id = new_id();
        let idx = self.staged_hosts.len();
        if index_by_name {
            self.hosts_by_name
                .insert(host.name.to_lowercase(), id.clone());
        }
        self.hosts_by_endpoint
            .entry((host.address.to_ascii_lowercase(), host.port))
            .or_default()
            .push(HostSlot {
                id: id.clone(),
                username: host.username.clone(),
                jump_host_id: host.jump_host_id.clone(),
            });
        self.staged_hosts.push((id.clone(), host));
        (id, idx)
    }

    fn set_staged_jump(&mut self, idx: usize, jump_id: String) {
        let (id, host) = &mut self.staged_hosts[idx];
        host.jump_host_id = Some(jump_id.clone());
        let key = (host.address.to_ascii_lowercase(), host.port);
        if let Some(slots) = self.hosts_by_endpoint.get_mut(&key)
            && let Some(slot) = slots.iter_mut().find(|s| s.id == *id)
        {
            slot.jump_host_id = Some(jump_id);
        }
    }

    /// A new one signs in with the SSH agent, as MobaXterm and PuTTY try first, since a jump host
    /// can't ask for a password.
    fn gateway_chain(
        &mut self,
        list: &[Gateway],
        cache: &mut HashMap<GatewayKey, String>,
        result: &mut ImportResult,
    ) -> Option<String> {
        let mut previous: Option<String> = None;
        for gateway in list {
            let key = (
                gateway.address.to_ascii_lowercase(),
                gateway.port,
                gateway.username.clone(),
                previous.clone(),
            );
            if let Some(id) = cache.get(&key) {
                previous = Some(id.clone());
                continue;
            }
            let existing = self
                .hosts_by_endpoint
                .get(&(gateway.address.to_ascii_lowercase(), gateway.port))
                .and_then(|slots| {
                    slots.iter().find(|s| {
                        gateway.username.as_ref().is_none_or(|u| *u == s.username)
                            && (previous.is_none() || s.jump_host_id == previous)
                    })
                })
                .map(|s| s.id.clone());
            let id = match existing {
                Some(id) => id,
                None => {
                    result.hosts_created += 1;
                    self.stage_host(
                        Host {
                            name: gateway.address.chars().take(MAX_NAME_CHARS).collect(),
                            address: gateway.address.clone(),
                            port: gateway.port,
                            username: gateway.username.clone().unwrap_or_else(default_user),
                            auth: HostAuth::Agent,
                            jump_host_id: previous.clone(),
                            ..Host::default()
                        },
                        false,
                    )
                    .0
                }
            };
            cache.insert(key, id.clone());
            previous = Some(id);
        }
        previous
    }
}

fn import_hosts(v: &mut Vault, prepared: Prepared) -> AppResult<ImportResult> {
    let Prepared {
        chosen,
        mut identities,
        names,
    } = prepared;
    let mut result = ImportResult {
        hosts_created: 0,
        keys_imported: 0,
        warnings: Vec::new(),
    };
    // One for each chosen entry. Those without a problem are dropped at the end.
    let mut reports: Vec<ImportWarning> = Vec::new();
    let mut report_of: HashMap<usize, usize> = HashMap::new();
    let mut created: Vec<(usize, String, Option<Jump>)> = Vec::new();
    let mut by_entry: HashMap<String, String> = HashMap::new();

    let (sync_on, staged_other, staged_hosts) = {
        let mut stage = ImportStage::new(v)?;
        for (entry, path) in chosen {
            let name = host_name(&entry);
            let report = reports.len();
            reports.push(ImportWarning {
                id: entry.id.clone(),
                problems: Vec::new(),
            });
            let problems = &mut reports[report].problems;
            let auth = match path.and_then(|p| identities.get_mut(&p).map(|slot| (p, slot))) {
                None if entry.agent => HostAuth::Agent,
                None => HostAuth::Ask,
                Some((path, slot)) => match slot {
                    Identity::Key(parsed) => {
                        let (key_id, fresh) = stage.stage_identity(&path, parsed);
                        result.keys_imported += u32::from(fresh);
                        HostAuth::Key { key_id }
                    }
                    Identity::Skipped(problem) => {
                        problems.push(problem.clone());
                        match problem {
                            // Only an SSH agent can sign with it.
                            ImportProblem::KeyOnSecurityKey { .. } => HostAuth::Agent,
                            _ => HostAuth::Ask,
                        }
                    }
                },
            };
            if let Some(key) = &entry.kept_key
                && matches!(auth, HostAuth::Ask)
            {
                problems.push(ImportProblem::KeyKept { key: key.clone() });
            }
            if let Some(skipped) = &entry.skipped_proxy {
                problems.push(ImportProblem::ProxySkipped {
                    proxy: skipped.clone(),
                });
            }
            let proxy = match &entry.proxy {
                None => HostProxy::DeviceDefault,
                Some(proxy) => match stage.stage_proxy(proxy) {
                    Ok(proxy_id) => HostProxy::Proxy { proxy_id },
                    Err(reason) => {
                        problems.push(ImportProblem::ProxyRejected {
                            proxy: proxy.label(),
                            reason,
                        });
                        HostProxy::DeviceDefault
                    }
                },
            };
            let mut host = Host {
                group_id: stage.stage_group(&entry.folder),
                env: import_env(&entry.set_env, problems),
                name,
                address: entry.address,
                port: entry.port,
                username: entry.username.unwrap_or_else(default_user),
                auth,
                proxy,
                note: entry.note,
                ..Host::default()
            };
            // As the host editor does while sync is on, a host too large to sync is not saved.
            // Its note, which other clients don't bound, is left out when that is enough.
            if stage.sync_on && over_sync_limit(&Item::Host(host.clone()))? {
                host.note.clear();
                if over_sync_limit(&Item::Host(host.clone()))? {
                    // The host isn't there, so nothing else about it matters.
                    *problems = vec![ImportProblem::HostTooLarge];
                    continue;
                }
                problems.push(ImportProblem::NoteTooLong);
            }
            let (id, idx) = stage.stage_host(host, true);
            result.hosts_created += 1;
            by_entry.insert(entry.id, id.clone());
            report_of.insert(idx, report);
            created.push((idx, id, entry.jump));
        }

        let mut gateways: HashMap<GatewayKey, String> = HashMap::new();
        for (idx, id, jump) in created {
            let (jump_id, label) = match &jump {
                None => continue,
                Some(Jump::Named(raw)) => {
                    let first = raw.split(',').next().unwrap_or_default();
                    let alias = first
                        .rsplit('@')
                        .next()
                        .unwrap_or(first)
                        .split(':')
                        .next()
                        .unwrap_or_default()
                        .to_lowercase();
                    (stage.hosts_by_name.get(&alias).cloned(), raw.clone())
                }
                Some(Jump::Entry(entry)) => {
                    let jump_name = names.get(entry).cloned().unwrap_or_else(|| entry.clone());
                    let found = by_entry
                        .get(entry)
                        .or_else(|| stage.hosts_by_name.get(&jump_name.to_lowercase()))
                        .cloned();
                    (found, jump_name)
                }
                Some(Jump::Gateways(list)) => (
                    stage.gateway_chain(list, &mut gateways, &mut result),
                    list.iter()
                        .map(Gateway::label)
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
            };
            match jump_id {
                Some(jump_id) if jump_id != id => stage.set_staged_jump(idx, jump_id),
                _ => reports[report_of[&idx]]
                    .problems
                    .push(ImportProblem::JumpMissing { jump: label }),
            }
        }
        (stage.sync_on, stage.staged_other, stage.staged_hosts)
    };

    let (places, mut puts) = v.allocate_host_places(staged_hosts.len())?;
    puts.reserve(staged_other.len() + staged_hosts.len());
    puts.extend(staged_other);
    for (idx, ((id, mut host), place)) in staged_hosts.into_iter().zip(places).enumerate() {
        host.sort = place;
        let mut item = Item::Host(host);
        // The place and the jump host add a few bytes after the first check. The host is kept
        // even if that is not enough, as another host of this import may jump through it.
        if sync_on
            && over_sync_limit(&item)?
            && let Item::Host(host) = &mut item
            && !host.note.is_empty()
        {
            host.note.clear();
            // A gateway added on the way has no note, so this is always an entry's host.
            if let Some(&report) = report_of.get(&idx) {
                reports[report].problems.push(ImportProblem::NoteTooLong);
            }
        }
        puts.push((id, item));
    }
    v.put_batch(puts)?;
    reports.retain(|r| !r.problems.is_empty());
    result.warnings = reports;
    Ok(result)
}

fn over_sync_limit(item: &Item) -> AppResult<bool> {
    Ok(item.plaintext_len()? > MAX_ITEM_PLAINTEXT_BYTES)
}

type GatewayKey = (String, u16, Option<String>, Option<String>);

fn import_env(set_env: &[(String, String)], problems: &mut Vec<ImportProblem>) -> Vec<EnvVar> {
    let mut env: Vec<EnvVar> = Vec::new();
    let mut bytes = 0;
    for (name, value) in set_env {
        // As in OpenSSH, a name given twice keeps its first value.
        if env.iter().any(|v| v.name == *name) {
            continue;
        }
        let var = EnvVar::new(name.as_str(), value.as_str());
        let size = name.len() + value.len();
        let checked = if env.len() == MAX_HOST_ENV_VARS {
            Err(EnvVarError::TooMany)
        } else if bytes + size > MAX_HOST_ENV_BYTES {
            Err(EnvVarError::TooLarge)
        } else {
            check_env_var(&var)
        };
        let reason = match checked {
            Ok(()) => {
                bytes += size;
                env.push(var);
                continue;
            }
            Err(EnvVarError::NameMissing | EnvVarError::NameInvalid(_)) => ImportEnvReason::Name,
            Err(EnvVarError::NameTooLong) => ImportEnvReason::NameTooLong,
            Err(EnvVarError::ValueInvalid(_)) => ImportEnvReason::Value,
            Err(EnvVarError::ValueTooLong(_)) => ImportEnvReason::ValueTooLong,
            Err(EnvVarError::TooMany) => ImportEnvReason::TooMany,
            Err(EnvVarError::TooLarge) => ImportEnvReason::TooLarge,
            Err(EnvVarError::NameDuplicate(_)) => continue,
        };
        problems.push(ImportProblem::EnvRejected {
            name: name.clone(),
            reason,
        });
    }
    env
}

/// Passphrase-protected keys are left to the Keys page.
fn read_identity(path: &str, held: Option<&Zeroizing<Vec<u8>>>) -> Identity {
    let text = match held {
        Some(bytes) => crate::commands::keys::key_file_text(bytes.clone()),
        None => crate::commands::keys::read_key_file(Path::new(path)),
    };
    let parsed = text.and_then(|text| Ok(hatoba_ssh::parse_private_key(&text, None)?));
    match parsed {
        Ok(parsed) => Identity::Key(parsed),
        Err(e) => Identity::Skipped(key_problem(path.to_owned(), &e)),
    }
}

fn key_problem(path: String, error: &AppError) -> ImportProblem {
    match error.key_kind {
        None => ImportProblem::KeyUnreadable { path },
        Some(KeyParseErrorKind::PassphraseRequired) => ImportProblem::KeyPassphrase { path },
        Some(KeyParseErrorKind::SecurityKey) => ImportProblem::KeyOnSecurityKey { path },
        Some(reason) => ImportProblem::KeyRejected { path, reason },
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use hatoba_core::KdfParams;
    use hatoba_core::model::SshKey;
    use hatoba_ssh::GenerateKind;

    use super::*;

    fn vault() -> Vault {
        let mut v = Vault::open_in_memory().unwrap();
        v.create_with_params(&hatoba_core::new_id(), KdfParams::for_tests())
            .unwrap();
        v
    }

    fn warning(id: &str, problems: impl Into<Vec<ImportProblem>>) -> ImportWarning {
        ImportWarning {
            id: id.into(),
            problems: problems.into(),
        }
    }

    struct KeyDir(PathBuf);

    impl KeyDir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "hatoba-ssh-import-{}-{}",
                std::process::id(),
                uuid::Uuid::now_v7()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self, name: &str, text: &str) -> String {
            let path = self.0.join(name);
            std::fs::write(&path, text).unwrap();
            path.to_string_lossy().into_owned()
        }

        fn key(&self, name: &str, passphrase: Option<&str>) -> (String, String) {
            let key = hatoba_ssh::generate_key(GenerateKind::Ed25519, name, passphrase).unwrap();
            (self.file(name, &key.openssh_private), key.fingerprint)
        }
    }

    impl Drop for KeyDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn entry(alias: &str, identity_files: &[&str]) -> Entry {
        Entry {
            id: alias.into(),
            name: alias.into(),
            address: format!("{alias}.example.org"),
            port: 22,
            username: Some("ops".into()),
            identity_files: identity_files.iter().map(|p| (*p).to_owned()).collect(),
            ..Entry::default()
        }
    }

    fn import(
        v: &mut Vault,
        entries: Vec<Entry>,
        ids: &[&str],
        key_files: &[&str],
    ) -> ImportResult {
        let wanted = ids.iter().map(|a| (*a).to_owned()).collect();
        let confirmed = key_files.iter().map(|f| (*f).to_owned()).collect();
        import_hosts(
            v,
            prepare_import(entries, &KeyFiles::new(), &wanted, &confirmed),
        )
        .unwrap()
    }

    fn host(v: &Vault, name: &str) -> (String, Host) {
        v.hosts().into_iter().find(|(_, h)| h.name == name).unwrap()
    }

    fn auth_of(v: &Vault, alias: &str) -> HostAuth {
        host(v, alias).1.auth
    }

    #[test]
    fn hosts_import_without_their_keys_unless_asked() {
        let dir = KeyDir::new();
        let (path, _) = dir.key("id_ed25519", None);
        let mut v = vault();

        let prepared = prepare_import(
            vec![entry("web", &[&path])],
            &KeyFiles::new(),
            &HashSet::from(["web".into()]),
            &HashSet::new(),
        );
        assert_eq!(prepared.chosen[0].1, None, "no key file is chosen");
        assert!(prepared.identities.is_empty(), "no key file is read");
        let result = import_hosts(&mut v, prepared).unwrap();

        assert_eq!((result.hosts_created, result.keys_imported), (1, 0));
        assert!(result.warnings.is_empty());
        assert!(v.keys().is_empty());
        assert!(matches!(auth_of(&v, "web"), HostAuth::Ask));
    }

    #[test]
    fn keys_import_once_and_reuse_keys_already_in_the_vault() {
        let dir = KeyDir::new();
        let (shared, shared_fp) = dir.key("id_shared", None);
        let (existing, existing_fp) = dir.key("id_existing", None);
        let mut v = vault();
        let Identity::Key(parsed) = read_identity(&existing, None) else {
            panic!("the key file is readable");
        };
        v.put(
            None,
            Item::Key(SshKey {
                name: "already here".into(),
                private_key: parsed.openssh_private.clone(),
                fingerprint: parsed.fingerprint.clone(),
                ..SshKey::default()
            }),
        )
        .unwrap();
        let missing = dir.0.join("id_missing").to_string_lossy().into_owned();

        let result = import(
            &mut v,
            vec![
                entry("a", &[&missing, &shared]),
                entry("b", &[&shared]),
                entry("c", &[&existing]),
                entry("skipped", &[&shared]),
            ],
            &["a", "b", "c"],
            &[&shared, &existing],
        );

        assert_eq!((result.hosts_created, result.keys_imported), (3, 1));
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let keys = v.keys();
        assert_eq!(keys.len(), 2);
        let id_of = |fp: &str| {
            keys.iter()
                .find(|(_, k)| k.fingerprint == fp)
                .unwrap()
                .0
                .clone()
        };
        let (shared_id, existing_id) = (id_of(&shared_fp), id_of(&existing_fp));
        let saved = &keys.iter().find(|(id, _)| *id == shared_id).unwrap().1;
        assert_eq!(saved.name, "id_shared");
        assert!(saved.private_key.contains("OPENSSH PRIVATE KEY"));
        for (alias, key) in [("a", &shared_id), ("b", &shared_id), ("c", &existing_id)] {
            assert!(
                matches!(auth_of(&v, alias), HostAuth::Key { key_id } if key_id == *key),
                "{alias}"
            );
        }
    }

    #[test]
    fn a_securecrt_export_imports_the_key_file_it_holds() {
        let dir = KeyDir::new();
        let key = hatoba_ssh::generate_key(GenerateKind::Ed25519, "Identity", None).unwrap();
        let hex: Vec<String> = key
            .openssh_private
            .bytes()
            .map(|b| format!("{b:02x}"))
            .collect();
        let session = |name: &str| {
            format!(
                "<key name=\"{name}\"><string name=\"Hostname\">{name}.example.org</string>\
                 <string name=\"Protocol Name\">SSH2</string></key>"
            )
        };
        let export = dir.file(
            "SecureCRT.xml",
            &format!(
                "<VanDyke version=\"3.0\">\n<key name=\"Sessions\">{}{}</key>\n\
                 <key name=\"SSH2\"><string name=\"Identity Filename V2\">D:\\keys\\Identity\
                 </string></key>\n<key name=\"Files\"><key name=\"File 0\">\
                 <string name=\"Path\">D:\\keys\\Identity</string>\
                 <binary name=\"Contents\">{}</binary></key></key>\n</VanDyke>\n",
                session("web"),
                session("db"),
                hex.join(" ")
            ),
        );
        let found = read(ImportSource::Securecrt, Some(&export)).unwrap();
        let path = identity_path(&found.entries[0], &found.key_files).unwrap();
        assert_eq!(path, "D:\\keys\\Identity");
        let mut v = vault();

        let prepared = prepare_import(
            found.entries,
            &found.key_files,
            &HashSet::from(["web".into(), "db".into()]),
            &HashSet::from([path]),
        );
        let result = import_hosts(&mut v, prepared).unwrap();

        assert_eq!((result.hosts_created, result.keys_imported), (2, 1));
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let keys = v.keys();
        assert_eq!(
            (keys[0].1.name.as_str(), keys[0].1.fingerprint.as_str()),
            ("Identity", key.fingerprint.as_str())
        );
        for alias in ["web", "db"] {
            assert!(
                matches!(auth_of(&v, alias), HostAuth::Key { key_id } if key_id == keys[0].0),
                "{alias}"
            );
        }
    }

    #[test]
    fn unreadable_keys_become_warnings_and_their_hosts_ask() {
        let dir = KeyDir::new();
        let (locked, _) = dir.key("id_locked", Some("synthetic passphrase"));
        let big = dir.file("id_big", &"A".repeat(256 * 1024 + 1));
        let not_a_key = dir.file("id_text", "not a key\n");
        let mut v = vault();

        let result = import(
            &mut v,
            vec![
                entry("locked", &[&locked]),
                entry("locked-too", &[&locked]),
                entry("big", &[&big]),
                entry("text", &[&not_a_key]),
            ],
            &["locked", "locked-too", "big", "text"],
            &[&locked, &big, &not_a_key],
        );

        assert_eq!((result.hosts_created, result.keys_imported), (4, 0));
        let passphrase = ImportProblem::KeyPassphrase {
            path: locked.clone(),
        };
        let rejected = |path: &str| ImportProblem::KeyRejected {
            path: path.into(),
            reason: KeyParseErrorKind::UnsupportedFormat,
        };
        assert_eq!(
            result.warnings,
            [
                warning("locked", [passphrase.clone()]),
                warning("locked-too", [passphrase]),
                warning("big", [rejected(&big)]),
                warning("text", [rejected(&not_a_key)]),
            ]
        );
        for alias in ["locked", "locked-too", "big", "text"] {
            assert!(matches!(auth_of(&v, alias), HostAuth::Ask), "{alias}");
        }
        assert!(v.keys().is_empty());
    }

    #[test]
    fn hosts_with_a_key_on_a_security_key_use_the_agent() {
        let dir = KeyDir::new();
        let plain = dir.file(
            "id_ed25519_sk",
            include_str!("../../../../../crates/hatoba-ssh/tests/fixtures/keys/ed25519_sk"),
        );
        let locked = dir.file(
            "id_locked_sk",
            include_str!("../../../../../crates/hatoba-ssh/tests/fixtures/keys/ed25519_sk_enc"),
        );
        let mut v = vault();

        let result = import(
            &mut v,
            vec![entry("plain", &[&plain]), entry("locked", &[&locked])],
            &["plain", "locked"],
            &[&plain, &locked],
        );
        assert_eq!((result.hosts_created, result.keys_imported), (2, 0));
        let on_security_key = |path: &str| ImportProblem::KeyOnSecurityKey { path: path.into() };
        assert_eq!(
            result.warnings,
            [
                warning("plain", [on_security_key(&plain)]),
                warning("locked", [on_security_key(&locked)]),
            ]
        );
        for alias in ["plain", "locked"] {
            assert!(matches!(auth_of(&v, alias), HostAuth::Agent), "{alias}");
        }
        assert!(v.keys().is_empty());

        let result = import(&mut v, vec![entry("unread", &[&plain])], &["unread"], &[]);
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        assert!(matches!(auth_of(&v, "unread"), HostAuth::Ask));
    }

    #[test]
    fn only_the_confirmed_key_files_are_read() {
        let dir = KeyDir::new();
        let (listed, _) = dir.key("id_listed", None);
        let (appeared, _) = dir.key("id_appeared", None);
        let (gone, _) = dir.key("id_gone", None);
        std::fs::remove_file(&gone).unwrap();
        let mut v = vault();

        let result = import(
            &mut v,
            vec![
                entry("listed", &[&listed]),
                entry("appeared", &[&appeared]),
                entry("gone", &[&gone]),
            ],
            &["listed", "appeared", "gone"],
            &[&listed, &gone],
        );

        assert_eq!((result.hosts_created, result.keys_imported), (3, 1));
        assert_eq!(
            result.warnings,
            [
                warning("appeared", [ImportProblem::KeyUnlisted { path: appeared }]),
                warning("gone", [ImportProblem::KeyUnreadable { path: gone }]),
            ]
        );
        assert!(matches!(auth_of(&v, "listed"), HostAuth::Key { .. }));
        assert!(matches!(auth_of(&v, "appeared"), HostAuth::Ask));
        assert!(matches!(auth_of(&v, "gone"), HostAuth::Ask));
        assert_eq!(v.keys().len(), 1);
    }

    #[test]
    fn imported_set_env_keeps_the_variables_a_host_accepts() {
        let pairs = |list: &[(&str, &str)]| -> Vec<(String, String)> {
            list.iter()
                .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                .collect()
        };
        let rejected = |name: &str, reason| ImportProblem::EnvRejected {
            name: name.into(),
            reason,
        };
        let mut problems = Vec::new();
        let env = import_env(
            &pairs(&[
                ("TZ", "UTC"),
                ("BAD-NAME", "x"),
                ("BELL", "\u{7}"),
                ("LANG", "C.UTF-8"),
            ]),
            &mut problems,
        );
        assert_eq!(
            env,
            [EnvVar::new("TZ", "UTC"), EnvVar::new("LANG", "C.UTF-8")]
        );
        assert_eq!(
            problems,
            [
                rejected("BAD-NAME", ImportEnvReason::Name),
                rejected("BELL", ImportEnvReason::Value),
            ]
        );

        let mut problems = Vec::new();
        let env = import_env(
            &pairs(&[("TZ", "UTC"), ("TZ", "Asia/Tokyo")]),
            &mut problems,
        );
        assert_eq!(env, [EnvVar::new("TZ", "UTC")]);
        assert_eq!(problems, []);

        let many: Vec<(String, String)> = (0..=MAX_HOST_ENV_VARS)
            .map(|i| (format!("V{i}"), String::new()))
            .collect();
        let mut problems = Vec::new();
        assert_eq!(import_env(&many, &mut problems).len(), MAX_HOST_ENV_VARS);
        assert_eq!(
            problems,
            [rejected(
                &format!("V{MAX_HOST_ENV_VARS}"),
                ImportEnvReason::TooMany
            )]
        );

        let long = "x".repeat(4_000);
        let wide: Vec<(String, String)> = (0..5)
            .map(|i| (format!("L{i}"), long.clone()))
            .chain([("TZ".to_owned(), "UTC".to_owned())])
            .collect();
        let mut problems = Vec::new();
        let env = import_env(&wide, &mut problems);
        assert_eq!(
            env.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(),
            ["L0", "L1", "L2", "L3", "TZ"]
        );
        assert_eq!(hatoba_core::model::check_host_env(&env), Ok(()));
        assert_eq!(problems, [rejected("L4", ImportEnvReason::TooLarge)]);
    }

    #[test]
    fn folders_become_groups_named_after_their_path() {
        let mut v = vault();
        let prod = v
            .put(
                None,
                Item::Group(Group {
                    name: "Prod".into(),
                    sort: 4,
                    ..Group::default()
                }),
            )
            .unwrap();
        let in_folder = |name: &str, folder: &[&str]| Entry {
            folder: folder.iter().map(|f| (*f).to_owned()).collect(),
            ..entry(name, &[])
        };
        let result = import(
            &mut v,
            vec![
                in_folder("web", &["prod"]),
                in_folder("pg", &["Prod", "DB", "PG"]),
                in_folder("pg-replica", &["prod", "db", "PG"]),
                in_folder("lab", &["Lab"]),
                in_folder("loose", &[]),
            ],
            &["web", "pg", "pg-replica", "lab", "loose"],
            &[],
        );
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);

        let groups = v.groups();
        assert_eq!(groups.len(), 3, "{groups:?}");
        let group_of = |name: &str| host(&v, name).1.group_id;
        assert_eq!(group_of("web"), Some(prod));
        let db = group_of("pg").unwrap();
        assert_eq!(group_of("pg-replica"), Some(db.clone()));
        let db = groups.iter().find(|(id, _)| *id == db).unwrap().1.clone();
        assert_eq!(
            (db.name.as_str(), db.parent_id, db.sort),
            ("Prod / DB / PG", None, 5)
        );
        let lab = group_of("lab").unwrap();
        let lab = groups.iter().find(|(id, _)| *id == lab).unwrap().1.clone();
        assert_eq!((lab.name.as_str(), lab.sort), ("Lab", 6));
        assert_eq!(group_of("loose"), None);
    }

    #[test]
    fn proxies_are_reused_or_saved() {
        let mut v = vault();
        let saved = v
            .put(
                None,
                Item::Proxy(Proxy {
                    name: "Local SOCKS".into(),
                    address: "127.0.0.1".into(),
                    port: 1080,
                    ..Proxy::default()
                }),
            )
            .unwrap();
        let via = |name: &str, kind: ProxyKind, address: &str, port: u16, user: &str| Entry {
            proxy: Some(import::Proxy {
                kind,
                address: address.into(),
                port,
                username: user.into(),
                password: zeroize::Zeroizing::new("proxy secret".into()),
            }),
            ..entry(name, &[])
        };
        let result = import(
            &mut v,
            vec![
                via("a", ProxyKind::Socks5, "127.0.0.1", 1080, ""),
                via("b", ProxyKind::Http, "proxy.example.org", 3128, "ops"),
                via("c", ProxyKind::Http, "proxy.example.org", 3128, "ops"),
                via("d", ProxyKind::Http, "proxy.example.org", 3128, "a:b"),
                entry("e", &[]),
                Entry {
                    proxy: Some(import::Proxy {
                        password: zeroize::Zeroizing::new("other secret".into()),
                        ..via("x", ProxyKind::Http, "proxy.example.org", 3128, "ops")
                            .proxy
                            .unwrap()
                    }),
                    ..entry("f", &[])
                },
                via("g", ProxyKind::Socks5, "proxy example", 1080, ""),
                via("h", ProxyKind::Socks5, "::1", 1080, ""),
            ],
            &["a", "b", "c", "d", "e", "f", "g", "h"],
            &[],
        );
        let rejected = |proxy: &str, reason| ImportProblem::ProxyRejected {
            proxy: proxy.into(),
            reason,
        };
        assert_eq!(
            result.warnings,
            [
                warning(
                    "d",
                    [rejected(
                        "HTTP proxy.example.org:3128",
                        ImportProxyReason::UsernameColon
                    )]
                ),
                warning(
                    "g",
                    [rejected(
                        "SOCKS5 proxy example:1080",
                        ImportProxyReason::Address
                    )]
                ),
            ]
        );

        let proxies = v.proxies();
        assert_eq!(proxies.len(), 4);
        let proxy_of = |name: &str| host(&v, name).1.proxy;
        assert_eq!(proxy_of("a"), HostProxy::Proxy { proxy_id: saved });
        let HostProxy::Proxy { proxy_id } = proxy_of("b") else {
            panic!("b has no proxy");
        };
        assert_eq!(
            proxy_of("c"),
            HostProxy::Proxy {
                proxy_id: proxy_id.clone()
            }
        );
        let new = &proxies.iter().find(|(id, _)| *id == proxy_id).unwrap().1;
        assert_eq!(
            (
                new.name.as_str(),
                new.kind,
                new.username.as_str(),
                new.password.as_str()
            ),
            (
                "proxy.example.org:3128",
                ProxyKind::Http,
                "ops",
                "proxy secret"
            )
        );
        assert_eq!(proxy_of("d"), HostProxy::DeviceDefault);
        assert_eq!(proxy_of("e"), HostProxy::DeviceDefault);
        assert_ne!(proxy_of("f"), proxy_of("b"));
        let HostProxy::Proxy { proxy_id } = proxy_of("h") else {
            panic!("h has no proxy");
        };
        let ipv6 = &proxies.iter().find(|(id, _)| *id == proxy_id).unwrap().1;
        assert_eq!(
            (ipv6.name.as_str(), ipv6.address.as_str()),
            ("[::1]:1080", "::1")
        );
    }

    #[test]
    fn jump_hosts_resolve_to_imported_or_saved_hosts_and_gateways_are_added() {
        let mut v = vault();
        let old = v
            .put(
                None,
                Item::Host(Host {
                    name: "old-bastion".into(),
                    address: "10.0.0.1".into(),
                    port: 22,
                    username: "ops".into(),
                    ..Host::default()
                }),
            )
            .unwrap();
        v.put(
            None,
            Item::Host(Host {
                name: "direct-inner".into(),
                address: "10.9.9.9".into(),
                port: 2200,
                ..Host::default()
            }),
        )
        .unwrap();
        let jumping = |name: &str, jump: Jump| Entry {
            jump: Some(jump),
            ..entry(name, &[])
        };
        let gateway = |address: &str, port: u16, user: Option<&str>| Gateway {
            address: address.into(),
            port,
            username: user.map(str::to_owned),
        };
        let chain = || {
            Jump::Gateways(vec![
                gateway("gw.example.org", 22, Some("jump")),
                gateway("10.9.9.9", 2200, None),
            ])
        };
        let entries = vec![
            Entry {
                id: "b1".into(),
                ..entry("bastion", &[])
            },
            jumping("web", Jump::Entry("b1".into())),
            jumping("api", Jump::Entry("missing".into())),
            jumping("proxied", Jump::Named("ops@bastion:2222,other".into())),
            jumping(
                "cache",
                Jump::Gateways(vec![gateway("10.0.0.1", 22, Some("ops"))]),
            ),
            jumping("pg", chain()),
            jumping("pg2", chain()),
            Entry {
                id: "s1".into(),
                ..entry("old-bastion", &[])
            },
            jumping("queue", Jump::Entry("s1".into())),
        ];
        let result = import(
            &mut v,
            entries,
            &["b1", "web", "api", "proxied", "cache", "pg", "pg2", "queue"],
            &[],
        );
        assert_eq!(result.hosts_created, 8 + 2, "two gateways are added");
        assert_eq!(
            result.warnings,
            [warning(
                "api",
                [ImportProblem::JumpMissing {
                    jump: "missing".into()
                }]
            )]
        );

        let jump_of = |name: &str| host(&v, name).1.jump_host_id;
        let bastion = host(&v, "bastion").0;
        assert_eq!(jump_of("web"), Some(bastion.clone()));
        assert_eq!(jump_of("proxied"), Some(bastion));
        assert_eq!(jump_of("api"), None);
        assert_eq!(jump_of("cache"), Some(old.clone()));
        assert_eq!(jump_of("queue"), Some(old));
        let (outer, outer_host) = host(&v, "gw.example.org");
        assert_eq!(
            (outer_host.username.as_str(), outer_host.jump_host_id),
            ("jump", None)
        );
        assert!(
            matches!(outer_host.auth, HostAuth::Agent),
            "a jump host can't ask"
        );
        let (inner, inner_host) = host(&v, "10.9.9.9");
        assert_eq!(
            (inner_host.port, inner_host.jump_host_id),
            (2200, Some(outer))
        );
        assert_eq!(jump_of("pg"), Some(inner.clone()));
        assert_eq!(jump_of("pg2"), Some(inner));
    }

    #[test]
    fn a_gateway_reached_through_another_route_is_another_host() {
        let mut v = vault();
        let via = |name: &str, outer: &str| Entry {
            jump: Some(Jump::Gateways(vec![
                Gateway {
                    address: outer.into(),
                    port: 22,
                    username: None,
                },
                Gateway {
                    address: "inner.example.org".into(),
                    port: 22,
                    username: None,
                },
            ])),
            ..entry(name, &[])
        };
        let result = import(
            &mut v,
            vec![via("a", "one.example.org"), via("b", "two.example.org")],
            &["a", "b"],
            &[],
        );
        assert_eq!(result.hosts_created, 2 + 4);
        let jump_of = |id: &str| {
            v.get(id)
                .and_then(Item::as_host)
                .and_then(|h| h.jump_host_id.clone())
        };
        let inner_a = host(&v, "a").1.jump_host_id.unwrap();
        let inner_b = host(&v, "b").1.jump_host_id.unwrap();
        assert_ne!(inner_a, inner_b);
        assert_eq!(jump_of(&inner_a), Some(host(&v, "one.example.org").0));
        assert_eq!(jump_of(&inner_b), Some(host(&v, "two.example.org").0));
    }

    #[test]
    fn a_note_too_large_to_sync_is_left_out_while_sync_is_on() {
        let mut v = vault();
        let config = hatoba_core::sync::SyncConfig::Worker {
            url: "https://sync.example.workers.dev".into(),
            deployment: None,
        };
        v.set_sync_config(Some(&config)).unwrap();
        let noted = |name: &str, note: String| Entry {
            note,
            ..entry(name, &[])
        };
        let max = hatoba_core::model::MAX_ITEM_PLAINTEXT_BYTES;
        let result = import(
            &mut v,
            vec![
                noted("long", "n".repeat(max)),
                noted("short", "on the rack".into()),
                Entry {
                    username: Some("u".repeat(max)),
                    ..noted("huge", "rack A".into())
                },
            ],
            &["long", "short", "huge"],
            &[],
        );
        assert_eq!(
            result.warnings,
            [
                warning("long", [ImportProblem::NoteTooLong]),
                warning("huge", [ImportProblem::HostTooLarge]),
            ]
        );
        assert_eq!(result.hosts_created, 2);
        assert_eq!(host(&v, "long").1.note, "");
        assert_eq!(host(&v, "short").1.note, "on the rack");
        assert!(v.hosts().iter().all(|(_, h)| h.name != "huge"));
    }

    #[test]
    fn read_drops_ipv6_brackets_and_addresses_no_host_could_have() {
        let dir = KeyDir::new();
        let config = dir.file(
            "config.yaml",
            "profiles:\n\
             - {type: ssh, id: a, name: v6, options: {host: '[2001:db8::1]'}}\n\
             - {type: ssh, id: b, name: spaced, options: {host: 'web example'}}\n\
             - {type: ssh, id: c, name: web, options: {host: web.example.org, \
             socksProxyHost: '[::1]', socksProxyPort: 1080}}\n",
        );
        let found = read(ImportSource::Tabby, Some(&config)).unwrap();
        let addresses: Vec<&str> = found.entries.iter().map(|e| e.address.as_str()).collect();
        assert_eq!(addresses, ["2001:db8::1", "web.example.org"]);
        let proxy = found.entries[1].proxy.as_ref().unwrap();
        assert_eq!(proxy.address, "::1");
        assert_eq!(proxy.label(), "SOCKS5 [::1]:1080");
    }

    #[test]
    fn ipv6_addresses_lose_their_brackets() {
        assert_eq!(unbracketed("[2001:db8::1]"), "2001:db8::1");
        assert_eq!(unbracketed(" [::1]:2222"), "::1");
        assert_eq!(unbracketed("::1"), "::1");
        assert_eq!(unbracketed("web.example.org"), "web.example.org");
    }

    #[test]
    fn kept_keys_and_skipped_proxies_warn_and_agent_entries_use_the_agent() {
        let mut v = vault();
        let result = import(
            &mut v,
            vec![
                Entry {
                    kept_key: Some("id_rsa_2048".into()),
                    ..entry("xshell", &[])
                },
                Entry {
                    skipped_proxy: Some("SOCKS4 proxy 10.0.0.1:1080".into()),
                    jump: Some(Jump::Named("ops@gone".into())),
                    id: "Prod/old".into(),
                    ..entry("old", &[])
                },
                Entry {
                    id: "Staging/old".into(),
                    ..entry("old", &[])
                },
                Entry {
                    agent: true,
                    ..entry("agent", &[])
                },
                Entry {
                    name: " ".into(),
                    username: None,
                    ..entry("unnamed", &[])
                },
            ],
            &["xshell", "Prod/old", "Staging/old", "agent", "unnamed"],
            &[],
        );
        assert_eq!(
            result.warnings,
            [
                warning(
                    "xshell",
                    [ImportProblem::KeyKept {
                        key: "id_rsa_2048".into()
                    }]
                ),
                warning(
                    "Prod/old",
                    [
                        ImportProblem::ProxySkipped {
                            proxy: "SOCKS4 proxy 10.0.0.1:1080".into()
                        },
                        ImportProblem::JumpMissing {
                            jump: "ops@gone".into()
                        },
                    ]
                ),
            ]
        );
        assert!(matches!(auth_of(&v, "agent"), HostAuth::Agent));
        let (_, unnamed) = host(&v, "unnamed.example.org");
        assert_eq!(unnamed.username, default_user());
    }

    #[test]
    fn import_places_hosts_and_gateways_in_custom_order() {
        let mut v = vault();
        let first = v
            .put(
                None,
                Item::Host(Host {
                    name: "existing".into(),
                    address: "10.0.0.1".into(),
                    ..Host::default()
                }),
            )
            .unwrap();
        v.arrange_hosts(std::slice::from_ref(&first)).unwrap();
        let first_sort = host(&v, "existing").1.sort;
        assert!(first_sort > 0);

        let entries = vec![
            Entry {
                jump: Some(Jump::Gateways(vec![Gateway {
                    address: "gw.example.org".into(),
                    port: 22,
                    username: Some("jump".into()),
                }])),
                ..entry("app-1", &[])
            },
            entry("app-2", &[]),
        ];
        let result = import(&mut v, entries, &["app-1", "app-2"], &[]);
        assert_eq!(result.hosts_created, 3);
        let s1 = host(&v, "app-1").1.sort;
        let s2 = host(&v, "app-2").1.sort;
        let sgw = host(&v, "gw.example.org").1.sort;
        assert!(
            first_sort < s1 && s1 < s2 && s2 < sgw,
            "{first_sort} {s1} {s2} {sgw}"
        );
    }

    #[test]
    fn generated_gateway_does_not_shadow_saved_jump_host_by_name() {
        let mut v = vault();
        let saved_bastion = v
            .put(
                None,
                Item::Host(Host {
                    name: "bastion".into(),
                    address: "10.0.0.1".into(),
                    port: 22,
                    username: "ops".into(),
                    ..Host::default()
                }),
            )
            .unwrap();

        let entries = vec![
            Entry {
                jump: Some(Jump::Gateways(vec![Gateway {
                    address: "bastion".into(),
                    port: 2222,
                    username: Some("gw".into()),
                }])),
                ..entry("via-gateway", &[])
            },
            Entry {
                jump: Some(Jump::Named("bastion".into())),
                ..entry("via-named", &[])
            },
        ];
        let result = import(&mut v, entries, &["via-gateway", "via-named"], &[]);
        assert_eq!(result.hosts_created, 3);
        let (_, via_named) = host(&v, "via-named");
        assert_eq!(
            via_named.jump_host_id.as_deref(),
            Some(saved_bastion.as_str())
        );
    }

    #[test]
    fn import_size_check_accounts_for_allocated_sort_position() {
        let mut v = vault();
        // Turn on sync and custom host ordering so the imported host receives a non-zero `sort`.
        v.set_sync_config(Some(&hatoba_core::sync::SyncConfig::Worker {
            url: "https://sync.example.com".into(),
            deployment: None,
        }))
        .unwrap();
        let existing_id = v
            .put(
                None,
                Item::Host(Host {
                    name: "existing".into(),
                    address: "10.0.0.1".into(),
                    ..Host::default()
                }),
            )
            .unwrap();
        v.arrange_hosts(&[existing_id]).unwrap();

        let base_entry = entry("sized-host", &[]);
        let base_host = Host {
            name: base_entry.name.clone(),
            address: base_entry.address.clone(),
            port: base_entry.port,
            username: base_entry.username.clone().unwrap(),
            ..Host::default()
        };
        let base_len = Item::Host(base_host).plaintext_len().unwrap();
        // Fill `note` so `sort == 0` fits exactly within `MAX_ITEM_PLAINTEXT_BYTES`, while a
        // positive `sort` (e.g. `,"sort":2048`) pushes the serialized item over the limit.
        let note_len = MAX_ITEM_PLAINTEXT_BYTES - base_len;
        let boundary_entry = Entry {
            note: "x".repeat(note_len),
            ..base_entry
        };
        let result = import(&mut v, vec![boundary_entry], &["sized-host"], &[]);
        assert_eq!(result.hosts_created, 1);
        assert_eq!(
            result.warnings,
            [warning("sized-host", [ImportProblem::NoteTooLong])]
        );
        let (_, imported) = host(&v, "sized-host");
        assert!(imported.sort > 0);
        assert!(imported.note.is_empty());
        assert!(Item::Host(imported).plaintext_len().unwrap() <= MAX_ITEM_PLAINTEXT_BYTES);
    }
}
