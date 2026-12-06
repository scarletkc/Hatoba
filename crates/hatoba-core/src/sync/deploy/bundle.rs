//! The Worker package that `scripts/worker/bundle.mjs` builds and the shell embeds.

use serde::Deserialize;

use crate::error::{Error, Result};

const FORMAT: u32 = 1;

#[derive(Clone, Debug, Deserialize)]
pub struct WorkerBundle {
    format: u32,
    pub version: String,
    pub name: String,
    pub compatibility_date: String,
    #[serde(default)]
    pub compatibility_flags: Vec<String>,
    /// The single ES module that `wrangler deploy --dry-run` builds.
    pub module: Module,
    pub migrations: Vec<Migration>,
    pub d1: D1Binding,
    pub ratelimit: RateLimitBinding,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Module {
    /// File name, which is also the upload's part name.
    pub name: String,
    pub content: String,
}

/// A D1 migration. Its file name is its name in `d1_migrations`.
#[derive(Clone, Debug, Deserialize)]
pub struct Migration {
    pub name: String,
    pub sql: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct D1Binding {
    pub binding: String,
    pub database_name: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct RateLimitBinding {
    pub name: String,
    pub namespace_id: String,
    pub limit: u32,
    pub period: u32,
}

impl WorkerBundle {
    pub fn parse(json: &str) -> Result<Self> {
        let bundle: Self =
            serde_json::from_str(json).map_err(|_| Error::Format("worker bundle".into()))?;
        if bundle.format != FORMAT {
            return Err(Error::UnsupportedVersion(format!(
                "worker bundle format {}",
                bundle.format
            )));
        }
        if bundle.migrations.is_empty() || bundle.module.content.is_empty() {
            return Err(Error::Format("worker bundle".into()));
        }
        Ok(bundle)
    }

    /// Tables that the bundled migrations create, plus `d1_migrations`. A database whose tables
    /// are all among these, and whose recorded migrations are all bundled, was migrated by Hatoba.
    pub(crate) fn owned_tables(&self) -> Vec<String> {
        let mut tables = vec![super::MIGRATIONS_TABLE.to_owned()];
        for migration in &self.migrations {
            tables.extend(created_tables(&migration.sql));
        }
        tables
    }
}

fn created_tables(sql: &str) -> Vec<String> {
    let words: Vec<String> = sql
        .split(|c: char| c.is_whitespace() || c == '(' || c == ';')
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let mut tables = Vec::new();
    for (i, pair) in words.windows(2).enumerate() {
        if pair[0] != "create" || pair[1] != "table" {
            continue;
        }
        let mut rest = words[i + 2..].iter();
        let mut name = rest.next();
        if name.is_some_and(|w| w == "if") {
            name = rest.nth(2);
        }
        if let Some(name) = name {
            tables.push(name.trim_matches(['"', '`', '[', ']']).to_owned());
        }
    }
    tables
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_created_tables() {
        let sql = "-- comment\nCREATE TABLE meta (\n id INTEGER);\ncreate table if not exists \"Items\"(x);\nCREATE INDEX idx ON meta(id);\nCREATE TABLE sessions(a)";
        assert_eq!(created_tables(sql), ["meta", "items", "sessions"]);
    }
}
