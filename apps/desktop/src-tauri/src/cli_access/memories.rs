//! The global memories stay out: like the custom instructions, they are for Hatoba's assistant, and
//! coding agents keep their own.
//!
//! Memories reach models as context, so their text is never logged.

use hatoba_ai::entry::ToolStatus;
use hatoba_ai::tools::MemoryAction;
use hatoba_assistant::ai::memory::{self, Listed, Place, Scope};
use hatoba_core::vault::Vault;
use serde::Serialize;

use super::find_host;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Listing {
    pub(super) text: String,
    pub(super) notice: Option<String>,
}

fn place(vault: &Vault, host: &str) -> Result<Place, String> {
    find_host(vault, host).map(|(id, host)| Place {
        scope: Scope::Host(id),
        name: host.name,
    })
}

pub(super) fn list(vault: &Vault, host: &str, json: bool) -> Result<Listing, String> {
    if !memory::on(vault) {
        return Err(memory::OFF.to_owned());
    }
    let place = place(vault, host)?;
    let memories = memory::listed(vault, &place.scope);
    let hint = memories
        .iter()
        .any(|m| m.description.is_some())
        .then(|| READ_HINT.to_owned());
    if json {
        let entries: Vec<Entry<'_>> = memories.iter().map(Entry::new).collect();
        let mut text = serde_json::to_string_pretty(&entries).unwrap_or_default();
        text.push('\n');
        return Ok(Listing { text, notice: hint });
    }
    let notice = if memories.is_empty() {
        Some(format!(
            "no memories of {} are saved in Hatoba yet",
            place.name
        ))
    } else {
        hint
    };
    let text = memories.iter().map(lines).collect::<Vec<_>>().join("\n");
    Ok(Listing { text, notice })
}

const READ_HINT: &str = "For the text of a memory marked read when needed: hatoba memory read \
                         --host <host> <name>";

#[derive(Serialize)]
struct Entry<'a> {
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    updated: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<&'a str>,
}

impl<'a> Entry<'a> {
    fn new(m: &'a Listed) -> Self {
        Self {
            name: &m.name,
            updated: Some(m.updated.as_str()).filter(|day| !day.is_empty()),
            description: m.description.as_deref(),
            content: m.description.is_none().then_some(m.content.as_str()),
        }
    }
}

/// Each line of the text is two spaces in, so no line of it reads as the start of another memory.
fn lines(m: &Listed) -> String {
    let mut marks: Vec<&str> = Vec::new();
    if !m.updated.is_empty() {
        marks.push(&m.updated);
    }
    if m.description.is_some() {
        marks.push("read when needed");
    }
    let mut out = if marks.is_empty() {
        format!("{}\n", m.name)
    } else {
        format!("{} ({})\n", m.name, marks.join(", "))
    };
    for line in m.description.as_deref().unwrap_or(&m.content).lines() {
        if !line.is_empty() {
            out.push_str("  ");
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

pub(super) fn run(
    vault: &mut Vault,
    host: &str,
    action: MemoryAction,
    name: String,
    description: Option<String>,
    content: Option<String>,
) -> Result<String, String> {
    let place = place(vault, host)?;
    match memory::run_on_host(vault, &place, action, name, description, content) {
        (ToolStatus::Ok, done) => Ok(done),
        (_, refused) => Err(refused),
    }
}
