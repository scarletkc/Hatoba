//! The boundary where secret fields are dropped (spec §10.1).

use std::collections::{BTreeMap, HashMap};

use hatoba_core::model::{
    Group, Host, HostAuth, HostProxy, Item, KeyAlgorithm as CoreAlg, KnownHost, Proxy, SerialHost,
    Snippet, SshKey, TelnetHost,
};
use hatoba_core::store::LocalItemState;
use hatoba_core::vault::Vault;
use hatoba_ssh::ServerStats;

use crate::dto::{
    AuthKind, GroupView, HostEnvVar, HostView, KeyView, KnownHostKeyView, KnownHostView, MountView,
    ProxyMode, ProxyView, SerialHostView, ServerStatsView, SnippetView, TagCount, TelnetHostView,
    WorkspaceSnapshot,
};

/// The group a host names, or `None` when it no longer exists: another device deleted it while
/// this one put the host in it, so `Vault::delete_group` never saw the host. It is then in no
/// group, as after a deletion here, in the views and in what a form saves.
pub(crate) fn live_group(group_id: Option<&str>, vault: &Vault) -> Option<String> {
    group_id
        .filter(|id| vault.get(id).and_then(Item::as_group).is_some())
        .map(str::to_owned)
}

pub fn host_view(id: &str, host: &Host, vault: &Vault) -> HostView {
    host_view_with_local(id, host, Some(&vault.local_state(id)), vault)
}

pub fn host_views(vault: &Vault) -> Vec<HostView> {
    let local = vault.all_local_state();
    vault
        .items()
        .filter_map(|(id, item)| {
            item.as_host()
                .map(|host| host_view_with_local(id, host, local.get(id), vault))
        })
        .collect()
}

fn host_view_with_local(
    id: &str,
    host: &Host,
    local: Option<&LocalItemState>,
    vault: &Vault,
) -> HostView {
    let (auth_kind, has_password, key_id) = match &host.auth {
        HostAuth::Password { password } => (AuthKind::Password, !password.is_empty(), None),
        HostAuth::Key { key_id } => (AuthKind::Key, false, Some(key_id.clone())),
        HostAuth::Agent => (AuthKind::Agent, false, None),
        HostAuth::Ask => (AuthKind::Ask, false, None),
    };
    let (proxy_mode, proxy_id) = proxy_choice(&host.proxy);
    HostView {
        id: id.to_owned(),
        name: host.name.clone(),
        address: host.address.clone(),
        port: host.port,
        username: host.username.clone(),
        auth_kind,
        has_password,
        key_id,
        group_id: live_group(host.group_id.as_deref(), vault),
        tags: host.tags.clone(),
        favorite: host.favorite,
        sort: host.sort,
        jump_host_id: host.jump_host_id.clone(),
        proxy_mode,
        proxy_id,
        note: host.note.clone(),
        ai_notes: host.ai_notes.clone(),
        updated_at: host.updated_at,
        last_connected_at: local.and_then(|s| s.last_connected_at),
        os: local.and_then(|s| s.os.clone()),
        show_stats: local.is_some_and(|s| s.show_stats),
        dashboard: local.is_none_or(LocalItemState::dashboard_shown),
        env: host
            .env
            .iter()
            .map(|v| HostEnvVar {
                name: v.name.clone(),
                value: v.value.clone(),
            })
            .collect(),
    }
}

fn proxy_choice(proxy: &HostProxy) -> (ProxyMode, Option<String>) {
    match proxy {
        HostProxy::DeviceDefault => (ProxyMode::DeviceDefault, None),
        HostProxy::Direct => (ProxyMode::Direct, None),
        HostProxy::Proxy { proxy_id } => (ProxyMode::Proxy, Some(proxy_id.clone())),
    }
}

pub fn telnet_host_view(id: &str, host: &TelnetHost, vault: &Vault) -> TelnetHostView {
    telnet_host_view_with_local(id, host, vault.last_connected(id), vault)
}

pub fn telnet_host_views(vault: &Vault) -> Vec<TelnetHostView> {
    let local = vault.all_local_state();
    vault
        .items()
        .filter_map(|(id, item)| {
            item.as_telnet_host().map(|host| {
                telnet_host_view_with_local(
                    id,
                    host,
                    local.get(id).and_then(|s| s.last_connected_at),
                    vault,
                )
            })
        })
        .collect()
}

fn telnet_host_view_with_local(
    id: &str,
    host: &TelnetHost,
    last_connected_at: Option<i64>,
    vault: &Vault,
) -> TelnetHostView {
    let (proxy_mode, proxy_id) = proxy_choice(&host.proxy);
    TelnetHostView {
        id: id.to_owned(),
        name: host.name.clone(),
        address: host.address.clone(),
        port: host.port,
        username: host.username.clone(),
        has_password: !host.password.is_empty(),
        group_id: live_group(host.group_id.as_deref(), vault),
        tags: host.tags.clone(),
        favorite: host.favorite,
        sort: host.sort,
        proxy_mode,
        proxy_id,
        note: host.note.clone(),
        ai_notes: host.ai_notes.clone(),
        updated_at: host.updated_at,
        last_connected_at,
    }
}

pub fn serial_host_view(id: &str, host: &SerialHost, vault: &Vault) -> SerialHostView {
    serial_host_view_with_local(id, host, Some(&vault.local_state(id)), vault)
}

pub fn serial_host_views(vault: &Vault) -> Vec<SerialHostView> {
    let local = vault.all_local_state();
    vault
        .items()
        .filter_map(|(id, item)| {
            item.as_serial_host()
                .map(|host| serial_host_view_with_local(id, host, local.get(id), vault))
        })
        .collect()
}

fn serial_host_view_with_local(
    id: &str,
    host: &SerialHost,
    local: Option<&LocalItemState>,
    vault: &Vault,
) -> SerialHostView {
    SerialHostView {
        id: id.to_owned(),
        name: host.name.clone(),
        baud_rate: host.baud_rate,
        data_bits: host.data_bits,
        parity: host.parity.into(),
        stop_bits: host.stop_bits,
        flow_control: host.flow_control.into(),
        serial_port: local.and_then(|s| s.serial_port.clone()),
        group_id: live_group(host.group_id.as_deref(), vault),
        tags: host.tags.clone(),
        favorite: host.favorite,
        sort: host.sort,
        note: host.note.clone(),
        ai_notes: host.ai_notes.clone(),
        updated_at: host.updated_at,
        last_connected_at: local.and_then(|s| s.last_connected_at),
    }
}

pub fn proxy_view(id: &str, proxy: &Proxy, vault: &Vault) -> ProxyView {
    let mut host_ids = Vec::new();
    let mut telnet_ids = Vec::new();
    for (host_id, item) in vault.items() {
        match item {
            Item::Host(h) if h.proxy.proxy_id() == Some(id) => host_ids.push(host_id.to_owned()),
            Item::TelnetHost(h) if h.proxy.proxy_id() == Some(id) => {
                telnet_ids.push(host_id.to_owned());
            }
            _ => {}
        }
    }
    host_ids.extend(telnet_ids);
    proxy_view_with_hosts(id, proxy, host_ids)
}

pub fn proxy_views(vault: &Vault) -> Vec<ProxyView> {
    let mut hosts_by_proxy: HashMap<&str, (Vec<String>, Vec<String>)> = HashMap::new();
    for (host_id, item) in vault.items() {
        match item {
            Item::Host(h) => {
                if let Some(proxy_id) = h.proxy.proxy_id() {
                    hosts_by_proxy
                        .entry(proxy_id)
                        .or_default()
                        .0
                        .push(host_id.to_owned());
                }
            }
            Item::TelnetHost(h) => {
                if let Some(proxy_id) = h.proxy.proxy_id() {
                    hosts_by_proxy
                        .entry(proxy_id)
                        .or_default()
                        .1
                        .push(host_id.to_owned());
                }
            }
            _ => {}
        }
    }
    vault
        .items()
        .filter_map(|(id, item)| {
            item.as_proxy().map(|proxy| {
                proxy_view_with_hosts(id, proxy, proxy_host_ids(&mut hosts_by_proxy, id))
            })
        })
        .collect()
}

/// The SSH hosts, then the Telnet hosts, that use proxy `id`.
fn proxy_host_ids(
    hosts_by_proxy: &mut HashMap<&str, (Vec<String>, Vec<String>)>,
    id: &str,
) -> Vec<String> {
    match hosts_by_proxy.remove(id) {
        Some((mut ssh, telnet)) => {
            ssh.extend(telnet);
            ssh
        }
        None => Vec::new(),
    }
}

/// Most used first, then by name.
pub fn tag_list(counts: BTreeMap<&str, u32>) -> Vec<TagCount> {
    let mut tags: Vec<TagCount> = counts
        .into_iter()
        .map(|(name, count)| TagCount {
            name: name.to_owned(),
            count,
        })
        .collect();
    tags.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    tags
}

fn proxy_view_with_hosts(id: &str, proxy: &Proxy, host_ids: Vec<String>) -> ProxyView {
    ProxyView {
        id: id.to_owned(),
        name: proxy.name.clone(),
        kind: proxy.kind.into(),
        address: proxy.address.clone(),
        port: proxy.port,
        username: proxy.username.clone(),
        has_password: !proxy.password.is_empty(),
        host_ids,
        updated_at: proxy.updated_at,
    }
}

pub fn stats_view(stats: ServerStats) -> ServerStatsView {
    ServerStatsView {
        cpu_percent: stats.cpu_percent,
        cpus: stats.cpus,
        load: stats.load,
        mem_total: stats.mem_total,
        mem_used: stats.mem_used,
        swap_total: stats.swap_total,
        swap_used: stats.swap_used,
        net_rx_rate: stats.net_rx_rate,
        net_tx_rate: stats.net_tx_rate,
        net_interfaces: stats.net_interfaces,
        disk_total: stats.disk_total,
        disk_used: stats.disk_used,
        disk_available: stats.disk_available,
        uptime_secs: stats.uptime_secs,
        net_rx_total: stats.net_rx_total,
        net_tx_total: stats.net_tx_total,
        mounts: stats
            .mounts
            .into_iter()
            .map(|m| MountView {
                source: m.source,
                mount_point: m.mount_point,
                total: m.total,
                used: m.used,
                available: m.available,
            })
            .collect(),
    }
}

pub fn group_view(id: &str, group: &Group, vault: &Vault) -> GroupView {
    group_view_with_local(id, group, vault.dashboard_shown(id))
}

pub fn group_views(vault: &Vault) -> Vec<GroupView> {
    let local = vault.all_local_state();
    vault
        .items()
        .filter_map(|(id, item)| {
            item.as_group().map(|group| {
                group_view_with_local(
                    id,
                    group,
                    local.get(id).is_none_or(LocalItemState::dashboard_shown),
                )
            })
        })
        .collect()
}

fn group_view_with_local(id: &str, group: &Group, dashboard: bool) -> GroupView {
    GroupView {
        id: id.to_owned(),
        name: group.name.clone(),
        parent_id: group.parent_id.clone(),
        sort: group.sort.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
        dashboard,
    }
}

/// Derived from the public key so it needn't be stored.
pub fn key_bits(key: &SshKey) -> u32 {
    match key.algorithm {
        CoreAlg::Ed25519 => 256,
        CoreAlg::Ecdsa => {
            if key.public_key.contains("nistp521") {
                521
            } else if key.public_key.contains("nistp384") {
                384
            } else {
                256
            }
        }
        CoreAlg::Rsa => rsa_bits(&key.public_key).unwrap_or(0),
        // The sizes `ssh-keygen -l` prints for these hybrids.
        CoreAlg::Mldsa44Ed25519 => 512,
        CoreAlg::Mldsa87P384 => 640,
    }
}

fn rsa_bits(public_line: &str) -> Option<u32> {
    use base64::Engine as _;
    let blob = public_line.split_whitespace().nth(1)?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(blob)
        .ok()?;
    let mut rest = bytes.as_slice();
    let mut field = || -> Option<&[u8]> {
        let len = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
        let value = rest.get(4..4 + len)?;
        rest = &rest[4 + len..];
        Some(value)
    };
    let _alg = field()?;
    let _e = field()?;
    let n = field()?;
    let n = n.strip_prefix(&[0]).unwrap_or(n);
    let leading = n.first().map_or(0, |b| b.leading_zeros());
    Some((n.len() as u32 * 8).saturating_sub(leading))
}

pub fn key_view(id: &str, key: &SshKey, vault: &Vault) -> KeyView {
    let used_by = vault
        .items()
        .filter_map(|(hid, item)| match item {
            Item::Host(h) if matches!(&h.auth, HostAuth::Key { key_id } if key_id == id) => {
                Some(hid.to_owned())
            }
            _ => None,
        })
        .collect();
    key_view_with_used_by(id, key, used_by)
}

pub fn key_views(vault: &Vault) -> Vec<KeyView> {
    let mut used_by_key: HashMap<&str, Vec<String>> = HashMap::new();
    for (hid, item) in vault.items() {
        if let Item::Host(h) = item
            && let HostAuth::Key { key_id } = &h.auth
        {
            used_by_key
                .entry(key_id.as_str())
                .or_default()
                .push(hid.to_owned());
        }
    }
    vault
        .items()
        .filter_map(|(id, item)| {
            item.as_key().map(|key| {
                key_view_with_used_by(id, key, used_by_key.remove(id).unwrap_or_default())
            })
        })
        .collect()
}

fn key_view_with_used_by(id: &str, key: &SshKey, used_by: Vec<String>) -> KeyView {
    KeyView {
        id: id.to_owned(),
        name: key.name.clone(),
        algorithm: key.algorithm.into(),
        bits: key_bits(key),
        public_key: key.public_key.clone(),
        fingerprint: key.fingerprint.clone(),
        comment: key.comment.clone(),
        has_passphrase: key.passphrase.is_some()
            || key.private_key.contains("ENCRYPTED")
            || is_encrypted_openssh(&key.private_key),
        created_at: key.created_at,
        updated_at: key.updated_at,
        used_by,
    }
}

/// Grouped by address and port as the host key check matches them, so each group holds the keys
/// one server is checked against.
pub fn known_host_views(vault: &Vault) -> Vec<KnownHostView> {
    let mut groups: BTreeMap<(String, u16), Vec<&KnownHost>> = BTreeMap::new();
    let mut hosts_at: HashMap<(String, u16), Vec<String>> = HashMap::new();
    for (id, item) in vault.items() {
        match item {
            Item::KnownHost(k) => groups
                .entry((k.host.to_ascii_lowercase(), k.port))
                .or_default()
                .push(k),
            Item::Host(h) => hosts_at
                .entry((h.address.to_ascii_lowercase(), h.port))
                .or_default()
                .push(id.to_owned()),
            _ => {}
        }
    }
    groups
        .into_iter()
        .map(|(at, mut keys)| {
            keys.sort_by(|a, b| {
                (a.first_seen_at, &a.key_type).cmp(&(b.first_seen_at, &b.key_type))
            });
            KnownHostView {
                host: keys[0].host.clone(),
                port: keys[0].port,
                keys: keys
                    .iter()
                    .map(|k| KnownHostKeyView {
                        key_type: k.key_type.clone(),
                        public_key: format!("{} {}", k.key_type, k.public_key),
                        fingerprint: k.fingerprint.clone(),
                        trusted_at: k.first_seen_at,
                    })
                    .collect(),
                used_by: hosts_at.remove(&at).unwrap_or_default(),
            }
        })
        .collect()
}

/// OpenSSH-format keys don't say "ENCRYPTED" in the armor; the cipher name is inside the blob.
fn is_encrypted_openssh(pem: &str) -> bool {
    use base64::Engine as _;
    if !pem.contains("BEGIN OPENSSH PRIVATE KEY") {
        return false;
    }
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(body.trim()) else {
        return false;
    };
    // "openssh-key-v1\0" then a length-prefixed cipher name; "none" means unencrypted.
    let magic = b"openssh-key-v1\0";
    let Some(rest) = bytes.strip_prefix(magic.as_slice()) else {
        return false;
    };
    let Some(len) = rest
        .get(..4)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
    else {
        return false;
    };
    rest.get(4..4 + len).is_some_and(|cipher| cipher != b"none")
}

pub fn snippet_view(id: &str, snippet: &Snippet) -> SnippetView {
    SnippetView {
        id: id.to_owned(),
        name: snippet.name.clone(),
        command: snippet.command.clone(),
        tags: snippet.tags.clone(),
    }
}

/// Builds every workspace list in a single pass over `vault.items()` with one local-state query,
/// producing the same views and sort order as the individual `*_list` commands.
pub fn workspace_snapshot(vault: &Vault) -> WorkspaceSnapshot {
    let local = vault.all_local_state();
    let mut hosts = Vec::new();
    let mut telnet_hosts = Vec::new();
    let mut serial_hosts = Vec::new();
    let mut groups = Vec::new();
    let mut tag_counts: BTreeMap<&str, u32> = BTreeMap::new();
    let mut used_by_key: HashMap<&str, Vec<String>> = HashMap::new();
    let mut hosts_by_proxy: HashMap<&str, (Vec<String>, Vec<String>)> = HashMap::new();
    let mut raw_keys: Vec<(&str, &SshKey)> = Vec::new();
    let mut raw_proxies: Vec<(&str, &Proxy)> = Vec::new();
    let mut snippets = Vec::new();

    for (id, item) in vault.items() {
        match item {
            Item::Host(h) => {
                hosts.push(host_view_with_local(id, h, local.get(id), vault));
                for tag in &h.tags {
                    *tag_counts.entry(tag.as_str()).or_default() += 1;
                }
                if let HostAuth::Key { key_id } = &h.auth {
                    used_by_key
                        .entry(key_id.as_str())
                        .or_default()
                        .push(id.to_owned());
                }
                if let Some(proxy_id) = h.proxy.proxy_id() {
                    hosts_by_proxy
                        .entry(proxy_id)
                        .or_default()
                        .0
                        .push(id.to_owned());
                }
            }
            Item::TelnetHost(h) => {
                telnet_hosts.push(telnet_host_view_with_local(
                    id,
                    h,
                    local.get(id).and_then(|s| s.last_connected_at),
                    vault,
                ));
                for tag in &h.tags {
                    *tag_counts.entry(tag.as_str()).or_default() += 1;
                }
                if let Some(proxy_id) = h.proxy.proxy_id() {
                    hosts_by_proxy
                        .entry(proxy_id)
                        .or_default()
                        .1
                        .push(id.to_owned());
                }
            }
            Item::SerialHost(h) => {
                serial_hosts.push(serial_host_view_with_local(id, h, local.get(id), vault));
                for tag in &h.tags {
                    *tag_counts.entry(tag.as_str()).or_default() += 1;
                }
            }
            Item::Group(g) => {
                groups.push(group_view_with_local(
                    id,
                    g,
                    local.get(id).is_none_or(LocalItemState::dashboard_shown),
                ));
            }
            Item::Key(k) => raw_keys.push((id, k)),
            Item::Proxy(p) => raw_proxies.push((id, p)),
            Item::Snippet(s) => snippets.push(snippet_view(id, s)),
            _ => {}
        }
    }

    hosts.sort_by_cached_key(|h| h.name.to_lowercase());
    telnet_hosts.sort_by_cached_key(|h| h.name.to_lowercase());
    serial_hosts.sort_by_cached_key(|h| h.name.to_lowercase());
    groups.sort_by(|a, b| a.sort.cmp(&b.sort).then_with(|| a.name.cmp(&b.name)));

    let tags = tag_list(tag_counts);

    let mut keys: Vec<KeyView> = raw_keys
        .into_iter()
        .map(|(id, key)| key_view_with_used_by(id, key, used_by_key.remove(id).unwrap_or_default()))
        .collect();
    keys.sort_by_cached_key(|k| k.name.to_lowercase());

    let mut proxies: Vec<ProxyView> = raw_proxies
        .into_iter()
        .map(|(id, proxy)| {
            proxy_view_with_hosts(id, proxy, proxy_host_ids(&mut hosts_by_proxy, id))
        })
        .collect();
    proxies.sort_by_cached_key(|p| p.name.to_lowercase());
    snippets.sort_by_cached_key(|s| s.name.to_lowercase());

    WorkspaceSnapshot {
        hosts,
        telnet_hosts,
        serial_hosts,
        groups,
        tags,
        keys,
        proxies,
        snippets,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rsa_bits_from_public_line() {
        let line = "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABAQC5yXqO2G+uN7XwKr6wYxn9xmR8PUYBu7T9EE1T+NF4iXL/JdPuRZl735qQOkeXPRqyCFwWCLpoWG/YFoKhIHh2mFa+7eEkQsJ8gXDrt1uiMiTkMEryyxSiDnV883q1SBgdbtPczDrE9qOHttWYk5nSfmK544NjFy8XSE+depQOwtCP2nn4hhcpX+FxJwFOj9ZV5cDToN4NoHS775IySxu8hz2Aa3zgy93eKEQk2R8NMGOB7lBl2kggZZojrJrm6yvMQgMufB9u9FCu3YRukdqk5E/94kir5xXi/Z2bU75Gjz69tf8k5GJDUL63XeNF8jlygqGg+99KLEkxwKfrFqJn test";
        assert_eq!(rsa_bits(line), Some(2048));
    }

    #[test]
    fn mldsa_hybrids_have_the_sizes_ssh_keygen_prints() {
        for (algorithm, bits) in [(CoreAlg::Mldsa44Ed25519, 512), (CoreAlg::Mldsa87P384, 640)] {
            let key = SshKey {
                algorithm,
                ..SshKey::default()
            };
            assert_eq!(key_bits(&key), bits, "{algorithm:?}");
        }
    }

    #[test]
    fn known_hosts_list_the_hosts_their_key_is_checked_for() {
        let mut vault = Vault::open_in_memory().unwrap();
        vault
            .create_with_params("pw", hatoba_core::crypto::KdfParams::for_tests())
            .unwrap();
        let host = |address: &str, port: u16| {
            Item::Host(Host {
                name: address.into(),
                address: address.into(),
                port,
                ..Host::default()
            })
        };
        let web = vault.put(None, host("Web.example", 22)).unwrap();
        vault.put(None, host("web.example", 2222)).unwrap();
        vault.put(None, host("db.example", 22)).unwrap();
        let known = |host: &str, key_type: &str, first_seen_at: i64| {
            Item::KnownHost(KnownHost {
                host: host.into(),
                port: 22,
                key_type: key_type.into(),
                public_key: "AAAA".into(),
                fingerprint: "SHA256:x".into(),
                first_seen_at,
                updated_at: 0,
            })
        };
        vault
            .put(None, known("web.example", "ssh-ed25519", 7))
            .unwrap();
        vault
            .put(None, known("WEB.example", "ecdsa-sha2-nistp256", 3))
            .unwrap();
        vault
            .put(None, known("other.example", "ssh-ed25519", 1))
            .unwrap();

        let views = known_host_views(&vault);
        let web_view = views
            .iter()
            .find(|v| v.used_by == vec![web.clone()])
            .unwrap();
        assert_eq!(views.len(), 2);
        assert_eq!(web_view.host, "WEB.example");
        let keys: Vec<_> = web_view
            .keys
            .iter()
            .map(|k| (k.public_key.as_str(), k.trusted_at))
            .collect();
        assert_eq!(
            keys,
            [("ecdsa-sha2-nistp256 AAAA", 3), ("ssh-ed25519 AAAA", 7)]
        );
    }

    #[test]
    fn a_host_whose_group_no_longer_exists_is_in_no_group() {
        let mut vault = Vault::open_in_memory().unwrap();
        vault
            .create_with_params("pw", hatoba_core::crypto::KdfParams::for_tests())
            .unwrap();
        let group = Item::Group(Group {
            name: "prod".into(),
            ..Group::default()
        });
        let live = vault.put(None, group).unwrap();
        for group_id in [Some(live.clone()), Some("deleted-elsewhere".to_owned())] {
            let hosts = [
                Item::Host(Host {
                    group_id: group_id.clone(),
                    ..Host::default()
                }),
                Item::TelnetHost(TelnetHost {
                    group_id: group_id.clone(),
                    ..TelnetHost::default()
                }),
                Item::SerialHost(SerialHost {
                    group_id,
                    ..SerialHost::default()
                }),
            ];
            for host in hosts {
                vault.put(None, host).unwrap();
            }
        }

        let mut lists = [Vec::new(), Vec::new(), Vec::new()];
        let snapshot = workspace_snapshot(&vault);
        for views in [host_views(&vault), snapshot.hosts] {
            lists[0].push(views.into_iter().map(|h| h.group_id).collect::<Vec<_>>());
        }
        for views in [telnet_host_views(&vault), snapshot.telnet_hosts] {
            lists[1].push(views.into_iter().map(|h| h.group_id).collect());
        }
        for views in [serial_host_views(&vault), snapshot.serial_hosts] {
            lists[2].push(views.into_iter().map(|h| h.group_id).collect());
        }
        for mut groups in lists.into_iter().flatten() {
            groups.sort();
            assert_eq!(groups, [None, Some(live.clone())]);
        }
    }

    #[test]
    fn batch_views_match_single_item_views() {
        let mut vault = Vault::open_in_memory().unwrap();
        vault
            .create_with_params("pw", hatoba_core::crypto::KdfParams::for_tests())
            .unwrap();

        let key_id = vault
            .put(
                None,
                Item::Key(SshKey {
                    name: "k1".into(),
                    ..SshKey::default()
                }),
            )
            .unwrap();
        let proxy_id = vault
            .put(
                None,
                Item::Proxy(Proxy {
                    name: "p1".into(),
                    address: "10.0.0.1".into(),
                    port: 1080,
                    ..Proxy::default()
                }),
            )
            .unwrap();
        let group_id = vault
            .put(
                None,
                Item::Group(Group {
                    name: "g1".into(),
                    ..Group::default()
                }),
            )
            .unwrap();
        vault.set_dashboard_shown(&group_id, false).unwrap();

        let host_id = vault
            .put(
                None,
                Item::Host(Host {
                    name: "h1".into(),
                    address: "192.0.2.1".into(),
                    auth: HostAuth::Key {
                        key_id: key_id.clone(),
                    },
                    proxy: HostProxy::Proxy {
                        proxy_id: proxy_id.clone(),
                    },
                    group_id: Some(group_id.clone()),
                    ..Host::default()
                }),
            )
            .unwrap();
        vault.set_last_connected(&host_id, 123_456).unwrap();
        vault.set_host_os(&host_id, Some("debian")).unwrap();
        vault.set_host_show_stats(&host_id, true).unwrap();
        vault.set_dashboard_shown(&host_id, false).unwrap();

        let host2_id = vault
            .put(
                None,
                Item::Host(Host {
                    name: "h2".into(),
                    address: "192.0.2.2".into(),
                    ..Host::default()
                }),
            )
            .unwrap();
        assert!(!host2_id.is_empty());

        let telnet_id = vault
            .put(
                None,
                Item::TelnetHost(TelnetHost {
                    name: "t1".into(),
                    address: "192.0.2.3".into(),
                    proxy: HostProxy::Proxy {
                        proxy_id: proxy_id.clone(),
                    },
                    ..TelnetHost::default()
                }),
            )
            .unwrap();
        vault.set_last_connected(&telnet_id, 789_012).unwrap();

        let serial_id = vault
            .put(
                None,
                Item::SerialHost(SerialHost {
                    name: "c1".into(),
                    tags: vec!["lab".into()],
                    ..SerialHost::default()
                }),
            )
            .unwrap();
        vault.set_serial_port(&serial_id, Some("COM3")).unwrap();
        for name in ["b", "A"] {
            let snippet = Snippet {
                name: name.into(),
                command: "df -h".into(),
                ..Snippet::default()
            };
            vault.put(None, Item::Snippet(snippet)).unwrap();
        }

        let expected_hosts: Vec<HostView> = vault
            .hosts()
            .iter()
            .map(|(id, h)| host_view(id, h, &vault))
            .collect();
        assert_eq!(
            serde_json::to_value(host_views(&vault)).unwrap(),
            serde_json::to_value(expected_hosts).unwrap()
        );

        let expected_telnet: Vec<TelnetHostView> = vault
            .telnet_hosts()
            .iter()
            .map(|(id, h)| telnet_host_view(id, h, &vault))
            .collect();
        assert_eq!(
            serde_json::to_value(telnet_host_views(&vault)).unwrap(),
            serde_json::to_value(expected_telnet).unwrap()
        );

        let expected_groups: Vec<GroupView> = vault
            .groups()
            .iter()
            .map(|(id, g)| group_view(id, g, &vault))
            .collect();
        assert_eq!(
            serde_json::to_value(group_views(&vault)).unwrap(),
            serde_json::to_value(expected_groups).unwrap()
        );

        let expected_keys: Vec<KeyView> = vault
            .keys()
            .iter()
            .map(|(id, k)| key_view(id, k, &vault))
            .collect();
        assert_eq!(
            serde_json::to_value(key_views(&vault)).unwrap(),
            serde_json::to_value(expected_keys).unwrap()
        );

        let expected_proxies: Vec<ProxyView> = vault
            .proxies()
            .iter()
            .map(|(id, p)| proxy_view(id, p, &vault))
            .collect();
        assert_eq!(
            serde_json::to_value(proxy_views(&vault)).unwrap(),
            serde_json::to_value(expected_proxies).unwrap()
        );

        let snap = workspace_snapshot(&vault);
        let mut sorted_hosts = host_views(&vault);
        sorted_hosts.sort_by_cached_key(|h| h.name.to_lowercase());
        let mut sorted_telnet = telnet_host_views(&vault);
        sorted_telnet.sort_by_cached_key(|h| h.name.to_lowercase());
        let mut sorted_groups = group_views(&vault);
        sorted_groups.sort_by(|a, b| a.sort.cmp(&b.sort).then_with(|| a.name.cmp(&b.name)));
        let mut sorted_keys = key_views(&vault);
        sorted_keys.sort_by_cached_key(|k| k.name.to_lowercase());
        let mut sorted_proxies = proxy_views(&vault);
        sorted_proxies.sort_by_cached_key(|p| p.name.to_lowercase());
        assert_eq!(
            serde_json::to_value(&snap.hosts).unwrap(),
            serde_json::to_value(&sorted_hosts).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&snap.telnet_hosts).unwrap(),
            serde_json::to_value(&sorted_telnet).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&snap.serial_hosts).unwrap(),
            serde_json::to_value(serial_host_views(&vault)).unwrap()
        );
        assert_eq!(snap.serial_hosts[0].serial_port.as_deref(), Some("COM3"));
        assert_eq!(snap.tags[0].name, "lab");
        assert_eq!(
            serde_json::to_value(&snap.groups).unwrap(),
            serde_json::to_value(&sorted_groups).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&snap.keys).unwrap(),
            serde_json::to_value(&sorted_keys).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&snap.proxies).unwrap(),
            serde_json::to_value(&sorted_proxies).unwrap()
        );
        let names: Vec<&str> = snap.snippets.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["A", "b"]);
    }
}
