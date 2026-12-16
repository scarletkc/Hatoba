//! Reads OpenSSH's `known_hosts` format, to import the host keys a user already trusts there.
//!
//! Hatoba checks a host key against the address exactly as typed, so a hashed name or a wildcard
//! pattern can only be read for the saved hosts it matches, the way OpenSSH tests the host it
//! connects to. Certificate authorities, revocations and key types the handshake never offers
//! have nothing to be checked against, and are left out.

use std::collections::{HashMap, HashSet};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, KeyInit, Mac};
use russh::keys::{Algorithm, PublicKey};
use sha1::Sha1;

use crate::config::glob_match;
use crate::hostkey::HostKeyInfo;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownHostEntry {
    /// As the file names it, or as the saved host does when a hash or a pattern names it.
    pub host: String,
    pub port: u16,
    /// The same fields as the key a server presents, so the host key check finds it.
    pub key: HostKeyInfo,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct KnownHosts {
    /// One per host, port and key type. Of two keys of the same type, the later line's wins:
    /// OpenSSH appends the key it learns.
    pub entries: Vec<KnownHostEntry>,
    /// Hashed names that match no saved host.
    pub hashed: usize,
    /// Names and lines left out otherwise: patterns that match no saved host, certificate
    /// authorities, revoked keys, key types Hatoba never checks, and lines that don't parse.
    pub skipped: usize,
}

struct Saved<'a> {
    address: &'a str,
    port: u16,
    /// What OpenSSH tests names against.
    name: String,
}

/// `saved` holds the address and port of each saved host, for hashed names and patterns.
pub fn parse_known_hosts(text: &str, saved: &[(&str, u16)]) -> KnownHosts {
    let saved: Vec<Saved> = saved
        .iter()
        .map(|&(address, port)| Saved {
            address,
            port,
            name: host_port(address, port),
        })
        .collect();
    let mut out = KnownHosts::default();
    let mut found: Vec<KnownHostEntry> = Vec::new();
    let mut revoked: HashSet<String> = HashSet::new();

    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let mut names = fields.next().unwrap_or_default();
        let marker = names.strip_prefix('@');
        if marker.is_some() {
            names = fields.next().unwrap_or_default();
        }
        let key = match (fields.next(), fields.next()) {
            (Some(key_type), Some(base64)) => host_key(key_type, base64),
            _ => None,
        };
        let key = match (marker, key) {
            (None, Some(key)) => key,
            (Some("revoked"), Some(key)) => {
                // Dropped for every host, not only those this line names: an import should never
                // bring in a key the user revoked anywhere.
                revoked.insert(key.public_key);
                out.skipped += 1;
                continue;
            }
            _ => {
                out.skipped += 1;
                continue;
            }
        };

        let mut add = |host: &str, port: u16| {
            found.push(KnownHostEntry {
                host: host.to_owned(),
                port,
                key: key.clone(),
            });
        };

        // OpenSSH reads a hashed field as one name, never a list.
        if let Some(hashed) = names.strip_prefix("|1|") {
            let Some((salt, hash)) = salted_hash(hashed) else {
                out.skipped += 1;
                continue;
            };
            let matched: Vec<&Saved> = saved
                .iter()
                .filter(|s| hash_matches(&salt, &hash, &s.name))
                .collect();
            if matched.is_empty() {
                out.hashed += 1;
            }
            for s in matched {
                add(s.address, s.port);
            }
            continue;
        }

        let (negated, patterns): (Vec<&str>, Vec<&str>) = names
            .split(',')
            .filter(|n| !n.is_empty())
            .partition(|n| n.starts_with('!'));
        let excluded = |name: &str| negated.iter().any(|n| glob_match(&n[1..], name));
        for pattern in patterns {
            if pattern.contains(['*', '?']) {
                let matched: Vec<&Saved> = saved
                    .iter()
                    .filter(|s| glob_match(pattern, &s.name) && !excluded(&s.name))
                    .collect();
                if matched.is_empty() {
                    out.skipped += 1;
                }
                for s in matched {
                    add(s.address, s.port);
                }
                continue;
            }
            match literal(pattern) {
                Some((host, port)) if !excluded(&host_port(host, port)) => add(host, port),
                _ => out.skipped += 1,
            }
        }
    }

    let before = found.len();
    found.retain(|e| !revoked.contains(&e.key.public_key));
    out.skipped += before - found.len();

    let mut index: HashMap<(String, u16, String), usize> = HashMap::new();
    for entry in found {
        let slot = (
            entry.host.to_ascii_lowercase(),
            entry.port,
            entry.key.key_type.clone(),
        );
        match index.get(&slot) {
            Some(&i) => out.entries[i] = entry,
            None => {
                index.insert(slot, out.entries.len());
                out.entries.push(entry);
            }
        }
    }
    out
}

/// The key as the server would present it, or `None` when it doesn't parse, its type field names
/// another type, or it is of a type Hatoba never asks a server for.
fn host_key(key_type: &str, base64: &str) -> Option<HostKeyInfo> {
    let key = PublicKey::from_openssh(&format!("{key_type} {base64}")).ok()?;
    let algorithm = key.algorithm();
    (algorithm.as_str() == key_type && offered(&algorithm))
        .then(|| HostKeyInfo::from_public_key(&key))
}

/// russh's host key algorithms, where RSA is one key type whatever hash signs with it.
fn offered(algorithm: &Algorithm) -> bool {
    russh::Preferred::default().key.iter().any(|a| {
        a == algorithm
            || matches!(
                (a, algorithm),
                (Algorithm::Rsa { .. }, Algorithm::Rsa { .. })
            )
    })
}

/// `[host]:port` names a port other than 22.
fn literal(name: &str) -> Option<(&str, u16)> {
    let (host, port) = match name.strip_prefix('[') {
        Some(rest) => {
            let (host, port) = rest.split_once("]:")?;
            (host, port.parse::<u16>().ok().filter(|p| *p != 0)?)
        }
        None => (name, 22),
    };
    let valid = !host.is_empty() && host.len() <= 255 && !host.contains(['[', ']', '|']);
    valid.then_some((host, port))
}

/// The name OpenSSH looks a host up by, and hashes.
fn host_port(host: &str, port: u16) -> String {
    let host = host.to_ascii_lowercase();
    if port == 22 {
        host
    } else {
        format!("[{host}]:{port}")
    }
}

fn salted_hash(field: &str) -> Option<(Vec<u8>, Vec<u8>)> {
    let (salt, hash) = field.split_once('|')?;
    Some((STANDARD.decode(salt).ok()?, STANDARD.decode(hash).ok()?))
}

fn hash_matches(salt: &[u8], hash: &[u8], name: &str) -> bool {
    Hmac::<Sha1>::new_from_slice(salt)
        .is_ok_and(|mac| mac.chain_update(name.as_bytes()).verify_slice(hash).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Written by `ssh-keygen` (OpenSSH 9.9); the fingerprints are what `ssh-keygen -l` printed.
    const ED25519: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMDrH13nfHYU2Tvc1Bl+Vy2Z0/zHm/ipfzRBhJDDBlE3";
    const ED25519_FINGERPRINT: &str = "SHA256:Gq7sMHnSipA95/Oot3PshMTBPiVn1yYC2Z40ibkXvwI";
    const ECDSA: &str = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBBTWPxxXYuI6gAYxkDf3i0NAxBRZvLQwPEINIFGDwBpfWkxwSOuPDsAGTEZPUjrdDeBBNukS71GPIm0fshAWoI0=";
    const ECDSA_FINGERPRINT: &str = "SHA256:/cuZhDlyY+osexavgzzvBgZ7/rtKoeuLnC9khdXHto8";
    const RSA: &str = "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABAQD2oPfJ/5HQjism1kRs+AYb3Ho5abHir44YQki7XP52SncV1dTnsrJLPIKYaTk2ZH8aVHW71VpEM5FbXG7zA6HYSWZRJrVDN+cxIsEAfutmr/2zuKUytkjzmzmGsCxifk2Lr4FpOQxvbmr+wFzRzPHn64RWcxLp5z3QV5dUhUqw67KILXvA1C02bNwwDqRqqzAbh80u/WPWHYWPy/YoILxgCMiqffh3eALZZ7npRyyq64bXPEc/1KdNzrhSOLPGr3ZdLCc1cfvxIa0/9s6urhO4b/22zg1PuzsLl5BSc26SOfJ6i7jhLWtauFcZPzptVnOU7LfZOUlq9Ndn+ZOQG8kR";
    const RSA_FINGERPRINT: &str = "SHA256:ULNrqzRafCE9VyJLra3VI8dvQawkTl6siTXUOzf/34U";
    // `ssh-keygen -H` of "web.example.com <ED25519>" and "[db.example.com]:2222 <ECDSA>".
    const HASHED: &str = "\
|1|OZiT0sSZhpWaLeJYRgblKn37OCw=|gsx4179a5bZr5wwhwVzClsOWQic= ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMDrH13nfHYU2Tvc1Bl+Vy2Z0/zHm/ipfzRBhJDDBlE3
|1|++u5L0UdQWUvD0yGO79FZpC0u6E=|ERCKqOy91Z4sNWrOSaiX3xba7nk= ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBBTWPxxXYuI6gAYxkDf3i0NAxBRZvLQwPEINIFGDwBpfWkxwSOuPDsAGTEZPUjrdDeBBNukS71GPIm0fshAWoI0=
";

    fn hosts(parsed: &KnownHosts) -> Vec<(&str, u16, &str)> {
        parsed
            .entries
            .iter()
            .map(|e| (e.host.as_str(), e.port, e.key.key_type.as_str()))
            .collect()
    }

    fn ssh_string(bytes: &[u8]) -> Vec<u8> {
        let mut out = u32::try_from(bytes.len()).unwrap().to_be_bytes().to_vec();
        out.extend_from_slice(bytes);
        out
    }

    #[test]
    fn keys_are_stored_as_the_server_presents_them() {
        for (line, key_type, fingerprint) in [
            (ED25519, "ssh-ed25519", ED25519_FINGERPRINT),
            (RSA, "ssh-rsa", RSA_FINGERPRINT),
        ] {
            let parsed = parse_known_hosts(&format!("web.example.com {line} a comment\n"), &[]);
            let presented = HostKeyInfo::from_public_key(&PublicKey::from_openssh(line).unwrap());
            assert_eq!(parsed.entries.len(), 1);
            let key = &parsed.entries[0].key;
            assert_eq!(*key, presented);
            assert_eq!(key.key_type, key_type);
            assert_eq!(key.fingerprint, fingerprint);
            assert_eq!(key.public_key, line.split_once(' ').unwrap().1);
        }
    }

    #[test]
    fn names_lists_ports_and_layout() {
        let text = format!(
            "\u{feff}# a comment\r\n\r\n  \
             web.example.com,203.0.113.7 {ED25519}\r\n\
             [db.example.com]:2222\t{ECDSA}\n\
             fe80::1 {ED25519}\n\
             [fe80::2]:2200 {ED25519}\n"
        );
        let parsed = parse_known_hosts(&text, &[]);
        assert_eq!(
            hosts(&parsed),
            [
                ("web.example.com", 22, "ssh-ed25519"),
                ("203.0.113.7", 22, "ssh-ed25519"),
                ("db.example.com", 2222, "ecdsa-sha2-nistp256"),
                ("fe80::1", 22, "ssh-ed25519"),
                ("fe80::2", 2200, "ssh-ed25519"),
            ]
        );
        assert_eq!(parsed.entries[2].key.fingerprint, ECDSA_FINGERPRINT);
        assert_eq!((parsed.hashed, parsed.skipped), (0, 0));
    }

    #[test]
    fn hashed_names_are_read_for_the_saved_hosts_they_match() {
        let saved = [
            ("Web.Example.com", 22),
            ("db.example.com", 2222),
            // The hash covers the port.
            ("db.example.com", 22),
        ];
        let parsed = parse_known_hosts(HASHED, &saved);
        assert_eq!(
            hosts(&parsed),
            [
                ("Web.Example.com", 22, "ssh-ed25519"),
                ("db.example.com", 2222, "ecdsa-sha2-nistp256"),
            ]
        );
        assert_eq!((parsed.hashed, parsed.skipped), (0, 0));

        let parsed = parse_known_hosts(HASHED, &[("web.example.com", 22)]);
        assert_eq!(hosts(&parsed), [("web.example.com", 22, "ssh-ed25519")]);
        assert_eq!((parsed.hashed, parsed.skipped), (1, 0));
    }

    #[test]
    fn patterns_are_read_for_the_saved_hosts_they_match() {
        let saved = [
            ("web.example.com", 22),
            ("bad.example.com", 22),
            ("api.example.com", 2222),
            ("other.org", 22),
        ];
        let text = format!(
            "*.example.com,!bad.example.com {ED25519}\n\
             [api.example.?om]:2222 {ECDSA}\n\
             *.nowhere.net {ED25519}\n\
             solo.example.com,!solo.* {ED25519}\n"
        );
        let parsed = parse_known_hosts(&text, &saved);
        assert_eq!(
            hosts(&parsed),
            [
                ("web.example.com", 22, "ssh-ed25519"),
                ("api.example.com", 2222, "ecdsa-sha2-nistp256"),
            ]
        );
        // The pattern that matches no saved host, and the name its own line negates.
        assert_eq!((parsed.hashed, parsed.skipped), (0, 2));
    }

    #[test]
    fn markers_are_left_out_and_revoked_keys_are_never_imported() {
        let text = format!(
            "@cert-authority *.example.com {ED25519}\n\
             @revoked * {ECDSA}\n\
             db.example.com {ECDSA}\n\
             web.example.com {ED25519}\n"
        );
        let parsed = parse_known_hosts(&text, &[("web.example.com", 22)]);
        assert_eq!(hosts(&parsed), [("web.example.com", 22, "ssh-ed25519")]);
        assert_eq!((parsed.hashed, parsed.skipped), (0, 3));
    }

    #[test]
    fn lines_that_cannot_be_checked_are_skipped_without_failing_the_file() {
        let base64 = |blob: Vec<u8>| STANDARD.encode(blob);
        let security_key = base64(
            [
                ssh_string(b"sk-ssh-ed25519@openssh.com"),
                ssh_string(&[7; 32]),
                ssh_string(b"ssh:"),
            ]
            .concat(),
        );
        let ed25519_blob = ED25519.split_once(' ').unwrap().1;
        let text = format!(
            "sk.example.com sk-ssh-ed25519@openssh.com {security_key}\n\
             liar.example.com ssh-rsa {ed25519_blob}\n\
             broken.example.com ssh-ed25519 AAAA!!!\n\
             short.example.com ssh-ed25519\n\
             old.example.com 1024 35 1234567890\n\
             [noport.example.com] {ED25519}\n\
             [badport.example.com]:0 {ED25519}\n\
             |1|%%%|x= {ED25519}\n\
             fine.example.com {ED25519}\n"
        );
        let parsed = parse_known_hosts(&text, &[]);
        assert_eq!(hosts(&parsed), [("fine.example.com", 22, "ssh-ed25519")]);
        assert_eq!((parsed.hashed, parsed.skipped), (0, 8));
    }

    #[test]
    fn the_later_key_of_a_type_wins() {
        let other =
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ";
        let text = format!(
            "web.example.com {ED25519}\n\
             WEB.example.com {ECDSA}\n\
             Web.Example.com {other}\n"
        );
        let parsed = parse_known_hosts(&text, &[]);
        assert_eq!(
            hosts(&parsed),
            [
                ("Web.Example.com", 22, "ssh-ed25519"),
                ("WEB.example.com", 22, "ecdsa-sha2-nistp256"),
            ]
        );
        assert_eq!(
            parsed.entries[0].key.public_key,
            other.split_once(' ').unwrap().1
        );
    }
}
