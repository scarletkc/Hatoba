mod finalshell;
pub mod known_hosts;
mod mobaxterm;
mod putty;
mod securecrt;
mod ssh_config;
mod tabby;
mod text;
mod xshell;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use hatoba_core::model::ProxyKind;
use hatoba_ssh::forward::host_port;
use zeroize::Zeroizing;

use crate::dto::ImportSource;
use crate::error::AppResult;

#[derive(Debug, Clone, Default)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub address: String,
    pub port: u16,
    /// `None` signs in as the local user, as OpenSSH does.
    pub username: Option<String>,
    pub folder: Vec<String>,
    /// In order of precedence.
    pub identity_files: Vec<String>,
    /// The client keeps the private key itself, so it can't be imported; the key's name there,
    /// when the session names it.
    pub kept_key: Option<String>,
    pub agent: bool,
    pub jump: Option<Jump>,
    pub proxy: Option<Proxy>,
    pub skipped_proxy: Option<String>,
    pub set_env: Vec<(String, String)>,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Jump {
    Named(String),
    Entry(String),
    Gateways(Vec<Gateway>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gateway {
    pub address: String,
    pub port: u16,
    pub username: Option<String>,
}

impl Gateway {
    pub fn label(&self) -> String {
        match &self.username {
            Some(user) => format!("{user}@{}", host_port(&self.address, self.port)),
            None => host_port(&self.address, self.port),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Proxy {
    pub kind: ProxyKind,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub password: Zeroizing<String>,
}

impl Proxy {
    pub fn label(&self) -> String {
        let kind = match self.kind {
            ProxyKind::Socks5 => "SOCKS5",
            ProxyKind::Http => "HTTP",
        };
        format!("{kind} {}", host_port(&self.address, self.port))
    }
}

#[derive(Debug, Default)]
pub struct Source {
    pub location: Option<String>,
    pub encrypted: bool,
    pub entries: Vec<Entry>,
    /// Key files the source holds itself, by the path its entries name them with, as a SecureCRT
    /// export holds the files its settings name. An import reads these rather than the files at
    /// those paths, which are usually on the device the export came from.
    pub key_files: HashMap<String, Zeroizing<Vec<u8>>>,
}

/// Nothing there is not an error: the source is empty.
pub fn read(source: ImportSource, path: Option<&Path>) -> AppResult<Source> {
    match source {
        ImportSource::SshConfig => ssh_config::read(),
        ImportSource::Xshell => xshell::read(path),
        ImportSource::Finalshell => finalshell::read(path),
        ImportSource::Mobaxterm => mobaxterm::read(path),
        ImportSource::Putty => putty::read(path),
        ImportSource::Securecrt => securecrt::read(path),
        ImportSource::Tabby => tabby::read(path),
    }
}

/// What `parse` reads in the file at `path`, or else at the importer's `default_file`.
fn read_file_source(
    path: Option<&Path>,
    default_file: fn() -> Option<PathBuf>,
    parse: impl FnOnce(&str) -> AppResult<Source>,
) -> AppResult<Source> {
    let Some(path) = path.map(Path::to_path_buf).or_else(default_file) else {
        return Ok(Source::default());
    };
    let mut source = parse(&text::decode(&text::read_file(&path)?))?;
    source.location = Some(path.to_string_lossy().into_owned());
    Ok(source)
}

fn split_user(address: &str) -> (Option<&str>, &str) {
    match address.rsplit_once('@') {
        Some((user, host)) => (Some(user).filter(|u| !u.is_empty()), host),
        None => (None, address),
    }
}

fn port_or(value: Option<&str>, default: u16) -> u16 {
    value
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|p| *p != 0)
        .unwrap_or(default)
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}
