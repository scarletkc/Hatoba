//! A conversation starts with them in a `memory` note before its first message and before
//! each summary, and a message on a host whose memories no note of the context showed starts
//! with a note of those, so the system prompt and the context before them stay the same.
//!
//! Memories reach the model as context, so their text is never logged.

use hatoba_ai::entry::ToolStatus;
use hatoba_ai::tools::{
    self, MAX_MEMORY_BYTES, MAX_MEMORY_CONTENT_BYTES, MAX_MEMORY_DESCRIPTION_CHARS,
    MAX_MEMORY_NAME_CHARS, MemoryAction, MemoryArgs, MemoryEntry, MemoryScope,
};
use hatoba_core::Vault;
use hatoba_core::model::{AiMemory, Item, MAX_ITEM_PLAINTEXT_BYTES, SETTINGS_ID};

/// Names are unique, and [`MAX_MEMORY_BYTES`] counts, within each scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Global,
    Host(String),
    Local(String),
}

impl Scope {
    pub fn new(host_id: Option<&str>, local: Option<&str>) -> Self {
        match (host_id, local) {
            (Some(id), _) => Self::Host(id.to_owned()),
            (None, Some(device)) => Self::Local(device.to_owned()),
            (None, None) => Self::Global,
        }
    }

    fn holds(&self, m: &AiMemory) -> bool {
        match self {
            Self::Global => m.host_id.is_none() && m.local.is_none(),
            Self::Host(id) => m.host_id.as_deref() == Some(id),
            Self::Local(device) => m.host_id.is_none() && m.local.as_deref() == Some(device),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub scope: Scope,
    pub name: String,
}

pub const OFF: &str = "Memory is turned off in Hatoba's settings.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    EmptyName,
    LongName,
    LongDescription,
    EmptyContent,
    LongContent,
    Taken,
    Full {
        bytes: usize,
        global: bool,
    },
    /// Sync is on, and the item would be larger than sync takes: only a text whose JSON is far
    /// longer than it, such as one of control characters, gets there.
    TooLargeToSync,
}

impl Refusal {
    pub fn message(self) -> String {
        match self {
            Self::EmptyName => "The memory has no name.".to_owned(),
            Self::LongName => {
                format!("The name is longer than {MAX_MEMORY_NAME_CHARS} characters.")
            }
            Self::LongDescription => {
                format!("The description is longer than {MAX_MEMORY_DESCRIPTION_CHARS} characters.")
            }
            Self::EmptyContent => "The memory is empty. To remove a memory, delete it.".to_owned(),
            Self::LongContent => {
                format!("The memory is longer than {MAX_MEMORY_CONTENT_BYTES} bytes.")
            }
            Self::Taken => "Another memory has this name.".to_owned(),
            Self::Full { bytes, global } => format!(
                "Memory is full: with this one, the {} memories would take {bytes} bytes, over \
                 {MAX_MEMORY_BYTES}. Merge or delete memories, or give a long one a description, \
                 then save again.",
                if global { "global" } else { "host" }
            ),
            Self::TooLargeToSync => "The memory is too large to sync. Shorten it.".to_owned(),
        }
    }
}

pub(crate) fn clean_name(name: &str) -> String {
    let line: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    line.trim().to_owned()
}

fn clean_content(content: &str) -> String {
    lf(content).trim().to_owned()
}

fn lf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn of_scope(v: &Vault, scope: &Scope) -> Vec<(String, AiMemory)> {
    v.ai_memories()
        .into_iter()
        .filter(|(_, m)| scope.holds(m))
        .collect()
}

/// Devices that save under one name before they sync each keep their own, so there can be
/// more than one.
fn named(v: &Vault, scope: &Scope, name: &str) -> Vec<String> {
    of_scope(v, scope)
        .into_iter()
        .filter(|(_, m)| m.name == name)
        .map(|(id, _)| id)
        .collect()
}

/// When the edit keeps its name and its scope, the other memories of that name there count as
/// one with it. A rename or a move onto another memory's name stays refused.
pub fn edited(v: &Vault, id: &str, scope: &Scope, name: &str) -> Vec<String> {
    let name = clean_name(name);
    let kept = v
        .get(id)
        .and_then(Item::as_ai_memory)
        .is_some_and(|m| m.name == name && scope.holds(m));
    let mut ids = vec![id.to_owned()];
    if kept {
        ids.extend(
            named(v, scope, &name)
                .into_iter()
                .filter(|other| other != id),
        );
    }
    ids
}

/// The first of `ids` keeps its place and the others are deleted.
///
/// # Errors
/// The [`Refusal`] when they break a rule; the vault's error when the vault cannot store it.
pub fn save(
    v: &mut Vault,
    ids: &[String],
    scope: &Scope,
    name: &str,
    description: &str,
    content: &str,
) -> Result<Result<(String, AiMemory), Refusal>, hatoba_core::Error> {
    let (host_id, local) = match scope {
        Scope::Global => (None, None),
        Scope::Host(id) => (Some(id.clone()), None),
        Scope::Local(device) => (None, Some(device.clone())),
    };
    let memory = AiMemory {
        name: clean_name(name),
        description: Some(clean_name(description)).filter(|d| !d.is_empty()),
        content: clean_content(content),
        host_id,
        local,
        // The widest number it can carry, for the size check below; `put` sets the time.
        updated_at: i64::MIN,
    };
    if memory.name.is_empty() {
        return Ok(Err(Refusal::EmptyName));
    }
    if memory.name.chars().count() > MAX_MEMORY_NAME_CHARS {
        return Ok(Err(Refusal::LongName));
    }
    if memory
        .description
        .as_ref()
        .is_some_and(|d| d.chars().count() > MAX_MEMORY_DESCRIPTION_CHARS)
    {
        return Ok(Err(Refusal::LongDescription));
    }
    if memory.content.is_empty() {
        return Ok(Err(Refusal::EmptyContent));
    }
    if memory.content.len() > MAX_MEMORY_CONTENT_BYTES {
        return Ok(Err(Refusal::LongContent));
    }
    let others: Vec<AiMemory> = of_scope(v, scope)
        .into_iter()
        .filter(|(other, _)| !ids.contains(other))
        .map(|(_, m)| m)
        .collect();
    if others.iter().any(|m| m.name == memory.name) {
        return Ok(Err(Refusal::Taken));
    }
    let bytes = others.iter().map(AiMemory::size).sum::<usize>() + memory.size();
    if bytes > MAX_MEMORY_BYTES {
        return Ok(Err(Refusal::Full {
            bytes,
            global: *scope == Scope::Global,
        }));
    }
    let item = Item::AiMemory(memory);
    if v.sync_config()?.is_some() && item.plaintext_len()? > MAX_ITEM_PLAINTEXT_BYTES {
        return Ok(Err(Refusal::TooLargeToSync));
    }
    let id = v.put(ids.first().map(String::as_str), item)?;
    for other in ids.iter().skip(1) {
        v.delete(other)?;
    }
    let stored = v
        .get(&id)
        .and_then(Item::as_ai_memory)
        .cloned()
        .unwrap_or_default();
    Ok(Ok((id, stored)))
}

/// On while no settings are stored, as by default.
pub fn on(v: &Vault) -> bool {
    v.get(SETTINGS_ID)
        .and_then(Item::as_settings)
        .is_none_or(|s| s.ai.memory)
}

/// Memories saved on several devices at once can go past [`MAX_MEMORY_BYTES`].
fn shown(v: &Vault, scope: &Scope) -> Vec<AiMemory> {
    let mut used = 0;
    of_scope(v, scope)
        .into_iter()
        .map(|(_, m)| m)
        .take_while(|m| {
            used += m.size();
            used <= MAX_MEMORY_BYTES
        })
        .collect()
}

/// The days do not count toward the limit.
pub(crate) fn note(v: &Vault, place: Option<&Place>) -> String {
    if !on(v) {
        return String::new();
    }
    let host = place.map(|p| shown(v, &p.scope)).unwrap_or_default();
    block(place, &shown(v, &Scope::Global), &host)
}

pub(crate) fn place_note(v: &Vault, place: &Place) -> String {
    if !on(v) {
        return String::new();
    }
    block(Some(place), &[], &shown(v, &place.scope))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub description: Option<String>,
    /// The text, or empty for a memory with a description, whose text is read on demand.
    pub content: String,
    pub updated: String,
}

/// The memories of a host that a conversation on it shows ([`place_note`]), in their order. The
/// global ones stay out: like the custom instructions, they are for Hatoba's assistant. Empty
/// while memory is off or there are none.
pub fn listed(v: &Vault, scope: &Scope) -> Vec<Listed> {
    if !on(v) {
        return Vec::new();
    }
    shown(v, scope)
        .into_iter()
        .map(|m| Listed {
            updated: day(m.updated_at),
            content: if m.description.is_some() {
                String::new()
            } else {
                m.content
            },
            name: m.name,
            description: m.description,
        })
        .collect()
}

fn block(place: Option<&Place>, global: &[AiMemory], host: &[AiMemory]) -> String {
    let name = place.map(|p| p.name.as_str());
    let days: Vec<String> = global
        .iter()
        .chain(host)
        .map(|m| day(m.updated_at))
        .collect();
    let entries: Vec<MemoryEntry<'_>> = global
        .iter()
        .map(|m| (m, None))
        .chain(host.iter().map(|m| (m, name)))
        .zip(&days)
        .map(|((m, host), updated)| MemoryEntry {
            name: &m.name,
            updated,
            host,
            description: m.description.as_deref(),
            content: &m.content,
        })
        .collect();
    tools::memory_block(name, &entries)
}

fn day(ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

fn words(place: Option<&Place>) -> (&'static str, String) {
    match place {
        None => ("global", String::new()),
        Some(p) => ("host", format!(" of {}", p.name)),
    }
}

/// The first description and the content of the memories `ids`, which devices saved under one
/// name before they synced: their contents go together, as the note shows them all.
fn together(v: &Vault, ids: &[String]) -> (String, String) {
    let memories: Vec<&AiMemory> = ids
        .iter()
        .filter_map(|id| v.get(id).and_then(Item::as_ai_memory))
        .collect();
    let description = memories
        .iter()
        .find_map(|m| m.description.clone())
        .unwrap_or_default();
    let content = memories
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    (description, content)
}

/// The description and the content an edit saves in place of `kept` and `content`. A blank
/// description keeps the one there: removing one is a save, which a memory short enough to go
/// without one makes cheap. `old_string` and `new_string` get a saved memory's line breaks but keep
/// their spaces, which the text around them in the memory may need.
fn changed(
    (kept, content): (String, String),
    args: &MemoryArgs,
    memory: &str,
) -> Result<(String, String), String> {
    let description = clean_name(args.description.as_deref().unwrap_or_default());
    let (old, new) = match (args.old_string.as_deref(), args.new_string.as_deref()) {
        // A model may fill the arguments it doesn't use with empty strings.
        (None, None) | (Some(""), Some("")) if !description.is_empty() => {
            return Ok((description, content));
        }
        (Some(old), Some(new)) => (lf(old), lf(new)),
        (None, None) => {
            return Err(
                "The arguments are not valid: edit needs a description, or old_string and \
                 new_string."
                    .to_owned(),
            );
        }
        _ => {
            return Err(
                "The arguments are not valid: an edit of the content needs both old_string \
                 and new_string."
                    .to_owned(),
            );
        }
    };
    if old.is_empty() {
        return Err(
            "The text to replace is empty. To replace the whole memory, save it again.".to_owned(),
        );
    }
    let content = match content.matches(old.as_str()).count() {
        1 => content.replacen(old.as_str(), &new, 1),
        0 => {
            return Err(format!(
                "The text to replace was not found in {memory}, so nothing was changed. It must \
                 match the memory exactly, including spaces, tabs and line breaks: read the memory \
                 and copy the text from the result."
            ));
        }
        count => {
            return Err(format!(
                "The text to replace appears {count} times in {memory}, so nothing was changed. \
                 Include more of the text around it to make it unique."
            ));
        }
    };
    Ok((
        if description.is_empty() {
            kept
        } else {
            description
        },
        content,
    ))
}

/// A call from a response made while memory was on runs nothing once it is off.
pub fn run(v: &mut Vault, place: Option<&Place>, args: &MemoryArgs) -> (ToolStatus, String) {
    act(v, place, args, true)
}

/// `args` acts on the host's memories whatever its scope, and a call that finds nothing doesn't
/// point at a global memory of that name: other programs don't see those.
pub fn run_on_host(v: &mut Vault, place: &Place, args: MemoryArgs) -> (ToolStatus, String) {
    let args = MemoryArgs {
        scope: MemoryScope::Host,
        ..args
    };
    act(v, Some(place), &args, false)
}

fn act(
    v: &mut Vault,
    place: Option<&Place>,
    args: &MemoryArgs,
    global_shown: bool,
) -> (ToolStatus, String) {
    if !on(v) {
        return (ToolStatus::Error, OFF.to_owned());
    }
    let (scope, at, other) = match (args.scope, place) {
        (MemoryScope::Global, _) => (Scope::Global, None, place),
        (MemoryScope::Host, Some(p)) => (p.scope.clone(), Some(p), None),
        (MemoryScope::Host, None) => {
            return (
                ToolStatus::Error,
                "This conversation is not on a saved host or a local terminal, so it has no host \
                 memories."
                    .to_owned(),
            );
        }
    };
    let (kind, of) = words(at);
    let name = clean_name(&args.name);
    let found = named(v, &scope, &name);
    if found.is_empty() && args.action != MemoryAction::Save {
        let names: Vec<String> = of_scope(v, &scope)
            .into_iter()
            .map(|(_, m)| format!("\"{}\"", m.name))
            .collect();
        let list = if names.is_empty() {
            "none".to_owned()
        } else {
            names.join(", ")
        };
        // The other scope the conversation shows may hold it.
        let elsewhere = match (args.scope, other) {
            (MemoryScope::Global, Some(p)) if !named(v, &p.scope, &name).is_empty() => {
                format!(" There is a host memory of that name of {}.", p.name)
            }
            (MemoryScope::Host, _)
                if global_shown && !named(v, &Scope::Global, &name).is_empty() =>
            {
                " There is a global memory of that name.".to_owned()
            }
            _ => String::new(),
        };
        return (
            ToolStatus::Error,
            format!(
                "There is no {kind} memory named \"{name}\"{of}. The {kind} memories{of}: \
                 {list}.{elsewhere}"
            ),
        );
    }
    let outcome = match args.action {
        MemoryAction::Save => save(
            v,
            &found,
            &scope,
            &name,
            args.description.as_deref().unwrap_or_default(),
            args.content.as_deref().unwrap_or_default(),
        )
        .map(|saved| {
            saved
                .map(|(_, m)| format!("Saved the {kind} memory \"{}\"{of}.", m.name))
                .map_err(Refusal::message)
        })
        .map_err(|e| format!("The memory could not be saved: {e}")),
        MemoryAction::Read => Ok(Ok(together(v, &found).1)),
        // The memories of one name become one, as a save makes them.
        MemoryAction::Edit => {
            let memory = format!("the {kind} memory \"{name}\"{of}");
            match changed(together(v, &found), args, &memory) {
                Err(refused) => Ok(Err(refused)),
                Ok((description, content)) => {
                    save(v, &found, &scope, &name, &description, &content)
                        .map(|saved| {
                            saved
                                .map(|_| format!("Edited the {kind} memory \"{name}\"{of}."))
                                .map_err(Refusal::message)
                        })
                        .map_err(|e| format!("The memory could not be saved: {e}"))
                }
            }
        }
        MemoryAction::Delete => found
            .iter()
            .try_for_each(|id| v.delete(id))
            .map(|()| Ok(format!("Deleted the {kind} memory \"{name}\"{of}.")))
            .map_err(|e| format!("The memory could not be deleted: {e}")),
    };
    match outcome {
        Ok(Ok(done)) => (ToolStatus::Ok, done),
        Ok(Err(refused)) | Err(refused) => (ToolStatus::Error, refused),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault() -> Vault {
        let mut v = Vault::open_in_memory().unwrap();
        v.create_with_params("pw", hatoba_core::KdfParams::for_tests())
            .unwrap();
        v
    }

    fn web1() -> Place {
        Place {
            scope: Scope::Host("h1".into()),
            name: "web-1".into(),
        }
    }

    fn call(
        v: &mut Vault,
        place: Option<&Place>,
        action: MemoryAction,
        scope: MemoryScope,
        name: &str,
        content: Option<&str>,
    ) -> String {
        let args = MemoryArgs {
            content: content.map(str::to_owned),
            ..MemoryArgs::new(action, scope, name)
        };
        call_with(v, place, &args)
    }

    fn call_with(v: &mut Vault, place: Option<&Place>, args: &MemoryArgs) -> String {
        let (status, text) = run(v, place, args);
        format!("{status:?}: {text}")
    }

    /// A tool call that saves a global memory with a description.
    fn described(name: &str, description: &str, content: &str) -> MemoryArgs {
        MemoryArgs {
            description: Some(description.to_owned()),
            content: Some(content.to_owned()),
            ..MemoryArgs::new(MemoryAction::Save, MemoryScope::Global, name)
        }
    }

    /// A tool call that edits a global memory.
    fn edit(name: &str, old: Option<&str>, new: Option<&str>) -> MemoryArgs {
        MemoryArgs {
            old_string: old.map(str::to_owned),
            new_string: new.map(str::to_owned),
            ..MemoryArgs::new(MemoryAction::Edit, MemoryScope::Global, name)
        }
    }

    fn names(v: &Vault) -> Vec<String> {
        v.ai_memories().into_iter().map(|(_, m)| m.name).collect()
    }

    fn synced(v: &mut Vault, scope: &Scope, name: &str, content: &str) -> String {
        let mut memory = AiMemory {
            name: name.into(),
            content: content.into(),
            ..AiMemory::default()
        };
        match scope {
            Scope::Global => {}
            Scope::Host(id) => memory.host_id = Some(id.clone()),
            Scope::Local(device) => memory.local = Some(device.clone()),
        }
        v.put(None, Item::AiMemory(memory)).unwrap()
    }

    #[test]
    fn the_tool_saves_replaces_and_deletes_by_name() {
        use {MemoryAction::*, MemoryScope::*};
        let mut v = vault();
        let at = Some(web1());
        let at = at.as_ref();
        assert_eq!(
            call(
                &mut v,
                at,
                Save,
                Host,
                " sudo\nuse ",
                Some("Uses doas.\r\n")
            ),
            "Ok: Saved the host memory \"sudo use\" of web-1."
        );
        assert_eq!(
            call(&mut v, at, Save, Global, "reply language", Some("Chinese.")),
            "Ok: Saved the global memory \"reply language\"."
        );
        call(
            &mut v,
            at,
            Save,
            Host,
            "sudo use",
            Some("Uses doas, not sudo."),
        );
        assert_eq!(names(&v), ["sudo use", "reply language"]);
        let (_, sudo) = &v.ai_memories()[0];
        assert_eq!(sudo.content, "Uses doas, not sudo.");
        assert_eq!(sudo.host_id.as_deref(), Some("h1"));

        assert_eq!(
            call(&mut v, at, Delete, Global, "nope", None),
            "Error: There is no global memory named \"nope\". The global memories: \"reply \
             language\"."
        );
        assert_eq!(
            call(&mut v, at, Delete, Global, "sudo use", None),
            "Error: There is no global memory named \"sudo use\". The global memories: \"reply \
             language\". There is a host memory of that name of web-1."
        );
        assert_eq!(
            call(&mut v, at, Delete, Host, "reply language", None),
            "Error: There is no host memory named \"reply language\" of web-1. The host memories \
             of web-1: \"sudo use\". There is a global memory of that name."
        );
        assert_eq!(
            call(&mut v, at, Delete, Host, "sudo use", None),
            "Ok: Deleted the host memory \"sudo use\" of web-1."
        );
        assert_eq!(names(&v), ["reply language"]);

        assert_eq!(
            call(&mut v, None, Save, Host, "sudo", Some("x")),
            "Error: This conversation is not on a saved host or a local terminal, so it has no \
             host memories."
        );
        assert_eq!(
            call(&mut v, None, Delete, Global, "reply language", None),
            "Ok: Deleted the global memory \"reply language\"."
        );
        assert!(v.ai_memories().is_empty());
    }

    #[test]
    fn scopes_keep_their_own_names_and_limits() {
        use {MemoryAction::*, MemoryScope::*};
        let mut v = vault();
        let web = web1();
        let laptop = Place {
            scope: Scope::Local("LAPTOP".into()),
            name: "LAPTOP (local terminal)".into(),
        };
        for (place, scope) in [(None, Global), (Some(&web), Host), (Some(&laptop), Host)] {
            assert!(call(&mut v, place, Save, scope, "notes", Some("x")).starts_with("Ok"));
        }
        let scopes: Vec<Scope> = v
            .ai_memories()
            .into_iter()
            .map(|(_, m)| Scope::new(m.host_id.as_deref(), m.local.as_deref()))
            .collect();
        assert_eq!(
            scopes,
            [Scope::Global, web.scope.clone(), laptop.scope.clone()]
        );

        let big = "x".repeat(MAX_MEMORY_BYTES - "big".len());
        assert!(call(&mut v, Some(&web), Save, Host, "notes", Some(&big)).starts_with("Error"));
        assert!(call(&mut v, Some(&web), Delete, Host, "notes", None).starts_with("Ok"));
        assert!(call(&mut v, Some(&web), Save, Host, "big", Some(&big)).starts_with("Ok"));
        assert_eq!(
            call(&mut v, Some(&web), Save, Host, "more", Some("y")),
            format!(
                "Error: Memory is full: with this one, the host memories would take {} bytes, \
                 over {MAX_MEMORY_BYTES}. Merge or delete memories, or give a long one a \
                 description, then save again.",
                MAX_MEMORY_BYTES + "more".len() + 1
            )
        );
        assert!(call(&mut v, Some(&web), Save, Global, "more", Some("y")).starts_with("Ok"));
        assert!(call(&mut v, Some(&laptop), Save, Host, "more", Some("y")).starts_with("Ok"));
    }

    #[test]
    fn the_tool_handles_memories_synced_under_one_name_together() {
        use {MemoryAction::*, MemoryScope::*};
        let mut v = vault();
        let global = Scope::Global;
        let first = synced(&mut v, &global, "web-1 sudo", "From the laptop.");
        synced(&mut v, &global, "web-1 sudo", "From the desktop.");
        let host = synced(&mut v, &web1().scope, "web-1 sudo", "On the host.");
        // A read returns them all, oldest first, as the note shows them all.
        assert_eq!(
            call(&mut v, None, Read, Global, "web-1 sudo", None),
            "Ok: From the laptop.\n\nFrom the desktop."
        );
        assert_eq!(
            call(&mut v, None, Save, Global, "web-1 sudo", Some("Uses doas.")),
            "Ok: Saved the global memory \"web-1 sudo\"."
        );
        let ids: Vec<String> = v.ai_memories().into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, [first, host.clone()]);
        assert_eq!(v.ai_memories()[0].1.content, "Uses doas.");

        synced(&mut v, &global, "web-1 sudo", "From the desktop again.");
        call(&mut v, None, Delete, Global, "web-1 sudo", None);
        let ids: Vec<String> = v.ai_memories().into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, std::slice::from_ref(&host));
        v.delete(&host).unwrap();

        let laptop = synced(&mut v, &global, "web-1 sudo", "From the laptop.");
        let desktop = synced(&mut v, &global, "web-1 sudo", "From the desktop.");
        let other = synced(&mut v, &global, "web-1 sudo", "Other.");
        assert_eq!(
            edited(&v, &desktop, &global, " web-1 sudo "),
            [desktop.clone(), laptop.clone(), other.clone()]
        );
        let ids = edited(&v, &laptop, &global, "web-1 doas");
        assert_eq!(ids, std::slice::from_ref(&laptop));
        save(&mut v, &ids, &global, "web-1 doas", "", "Uses doas.")
            .unwrap()
            .unwrap();
        assert_eq!(names(&v), ["web-1 doas", "web-1 sudo", "web-1 sudo"]);
        let ids = edited(&v, &desktop, &global, "web-1 doas");
        assert_eq!(
            save(&mut v, &ids, &global, "web-1 doas", "", "x").unwrap(),
            Err(Refusal::Taken)
        );
        let web = web1().scope;
        let ids = edited(&v, &other, &web, "web-1 sudo");
        assert_eq!(ids, std::slice::from_ref(&other));
        save(&mut v, &ids, &web, "web-1 sudo", "", "Other.")
            .unwrap()
            .unwrap();
        assert_eq!(named(&v, &web, "web-1 sudo"), std::slice::from_ref(&other));
        let ids = edited(&v, &desktop, &global, "web-1 sudo");
        assert_eq!(ids, std::slice::from_ref(&desktop));
        save(&mut v, &ids, &global, "web-1 sudo", "", "Merged.")
            .unwrap()
            .unwrap();
        assert_eq!(names(&v), ["web-1 doas", "web-1 sudo", "web-1 sudo"]);
        let ids = edited(&v, &desktop, &web, "web-1 sudo");
        assert_eq!(
            save(&mut v, &ids, &web, "web-1 sudo", "", "Merged.").unwrap(),
            Err(Refusal::Taken)
        );
    }

    #[test]
    fn saves_that_break_a_rule_change_nothing() {
        let mut v = vault();
        let global = Scope::Global;
        for (name, content, refusal) in [
            ("  ", "x", Refusal::EmptyName),
            (
                &*"n".repeat(MAX_MEMORY_NAME_CHARS + 1),
                "x",
                Refusal::LongName,
            ),
            ("n", " \n ", Refusal::EmptyContent),
        ] {
            assert_eq!(
                save(&mut v, &[], &global, name, "", content).unwrap(),
                Err(refusal)
            );
        }
        assert!(v.ai_memories().is_empty());

        let half = "x".repeat(MAX_MEMORY_BYTES / 2 - 1);
        let (first, _) = save(&mut v, &[], &global, "a", "", &half).unwrap().unwrap();
        save(&mut v, &[], &global, "b", "", &half).unwrap().unwrap();
        assert_eq!(
            save(&mut v, &[], &global, "c", "", "x").unwrap(),
            Err(Refusal::Full {
                bytes: MAX_MEMORY_BYTES + 2,
                global: true
            })
        );
        assert!(
            save(
                &mut v,
                std::slice::from_ref(&first),
                &global,
                "a",
                "",
                "short"
            )
            .unwrap()
            .is_ok()
        );
        assert_eq!(
            save(
                &mut v,
                std::slice::from_ref(&first),
                &global,
                "b",
                "",
                "short"
            )
            .unwrap(),
            Err(Refusal::Taken)
        );
    }

    #[test]
    fn the_note_shows_what_fits_while_memory_is_on() {
        let mut v = vault();
        let web = web1();
        assert_eq!(note(&v, Some(&web)), "");
        let global = Scope::Global;
        save(&mut v, &[], &global, "one", "", "first")
            .unwrap()
            .unwrap();
        save(&mut v, &[], &web.scope, "sudo", "", "doas")
            .unwrap()
            .unwrap();
        save(&mut v, &[], &global, "two", "", "second")
            .unwrap()
            .unwrap();
        save(&mut v, &[], &Scope::Host("h2".into()), "other", "", "x")
            .unwrap()
            .unwrap();
        let days: Vec<String> = v
            .ai_memories()
            .into_iter()
            .map(|(_, m)| day(m.updated_at))
            .collect();
        assert!(days[0].len() == 10 && days[0].starts_with("20"), "{days:?}");
        assert_eq!(
            note(&v, None),
            format!(
                "<memory entries=\"2\">\n<entry name=\"one\" scope=\"global\" updated=\"{}\">\n\
                 first\n</entry>\n\n<entry name=\"two\" scope=\"global\" updated=\"{}\">\n\
                 second\n</entry>\n</memory>\n\n",
                days[0], days[2]
            )
        );
        assert_eq!(
            note(&v, Some(&web)),
            format!(
                "<memory entries=\"3\" conversation_host=\"web-1\">\n<entry name=\"one\" \
                 scope=\"global\" updated=\"{}\">\nfirst\n</entry>\n\n<entry name=\"two\" \
                 scope=\"global\" updated=\"{}\">\nsecond\n</entry>\n\n<entry name=\"sudo\" \
                 scope=\"host\" host=\"web-1\" updated=\"{}\">\ndoas\n</entry>\n</memory>\n\n",
                days[0], days[2], days[1]
            )
        );
        assert_eq!(
            place_note(&v, &web),
            format!(
                "<memory entries=\"1\" conversation_host=\"web-1\">\n<entry name=\"sudo\" \
                 scope=\"host\" host=\"web-1\" updated=\"{}\">\ndoas\n</entry>\n</memory>\n\n",
                days[1]
            )
        );
        let empty = Place {
            scope: Scope::Local("LAPTOP".into()),
            name: "LAPTOP (local terminal)".into(),
        };
        assert_eq!(place_note(&v, &empty), "");
        assert_eq!(
            listed(&v, &web.scope),
            [Listed {
                name: "sudo".into(),
                description: None,
                content: "doas".into(),
                updated: days[1].clone(),
            }]
        );
        assert!(listed(&v, &empty.scope).is_empty());
        assert!(note(&v, Some(&empty)).starts_with(
            "<memory entries=\"2\" conversation_host=\"LAPTOP (local terminal)\">\n<entry \
             name=\"one\" scope=\"global\""
        ));

        synced(&mut v, &global, "big", &"x".repeat(MAX_MEMORY_BYTES));
        synced(&mut v, &web.scope, "big", &"x".repeat(MAX_MEMORY_BYTES));
        assert!(note(&v, None).starts_with("<memory entries=\"2\">"));
        assert!(
            note(&v, Some(&web)).starts_with("<memory entries=\"3\" conversation_host=\"web-1\">")
        );

        let mut settings = v.settings();
        settings.ai.memory = false;
        v.put(Some(SETTINGS_ID), Item::Settings(settings)).unwrap();
        assert_eq!(note(&v, Some(&web)), "");
        assert_eq!(place_note(&v, &web), "");
        assert!(listed(&v, &web.scope).is_empty());
        assert_eq!(
            call(
                &mut v,
                None,
                MemoryAction::Save,
                MemoryScope::Global,
                "three",
                Some("third")
            ),
            "Error: Memory is turned off in Hatoba's settings."
        );
        assert_eq!(
            call(
                &mut v,
                None,
                MemoryAction::Read,
                MemoryScope::Global,
                "one",
                None
            ),
            "Error: Memory is turned off in Hatoba's settings."
        );
        assert_eq!(
            call_with(&mut v, None, &edit("one", Some("first"), Some("1st"))),
            "Error: Memory is turned off in Hatoba's settings."
        );
        assert_eq!(names(&v), ["one", "sudo", "two", "other", "big", "big"]);
    }

    #[test]
    fn an_edit_replaces_text_that_appears_once_and_keeps_the_rest() {
        use {MemoryAction::*, MemoryScope::*};
        let mut v = vault();
        let web = web1();
        let steps = "Pull.\nBuild.\n  Restart nginx.";
        call_with(
            &mut v,
            None,
            &described("deploy", "How web-1 is deployed", steps),
        );
        let content = |v: &Vault| v.ai_memories()[0].1.content.clone();
        assert_eq!(
            call_with(
                &mut v,
                None,
                &edit(" deploy ", Some("nginx"), Some("caddy"))
            ),
            "Ok: Edited the global memory \"deploy\"."
        );
        let (_, deploy) = v.ai_memories().remove(0);
        assert_eq!(
            (deploy.description.as_deref(), deploy.content.as_str()),
            (
                Some("How web-1 is deployed"),
                "Pull.\nBuild.\n  Restart caddy."
            )
        );
        // Line breaks match whatever their style, and spaces are kept; an empty new_string deletes.
        call_with(
            &mut v,
            None,
            &edit(
                "deploy",
                Some("Pull.\r\nBuild."),
                Some("Pull.\r\nTest.\rBuild."),
            ),
        );
        call_with(&mut v, None, &edit("deploy", Some(" caddy"), Some("")));
        assert_eq!(content(&v), "Pull.\nTest.\nBuild.\n  Restart.");

        let what = "in the global memory \"deploy\", so nothing was changed.";
        assert_eq!(
            call_with(
                &mut v,
                None,
                &edit("deploy", Some("Restart nginx."), Some("x"))
            ),
            format!(
                "Error: The text to replace was not found {what} It must match the memory exactly, \
                 including spaces, tabs and line breaks: read the memory and copy the text from \
                 the result."
            )
        );
        assert_eq!(
            call_with(&mut v, None, &edit("deploy", Some("."), Some("!"))),
            format!(
                "Error: The text to replace appears 4 times {what} Include more of the text \
                 around it to make it unique."
            )
        );
        assert_eq!(
            call_with(&mut v, None, &edit("deploy", Some(""), Some("x"))),
            "Error: The text to replace is empty. To replace the whole memory, save it again."
        );
        for args in [
            edit("deploy", None, Some("x")),
            MemoryArgs {
                description: Some("d".into()),
                ..edit("deploy", Some("Pull."), None)
            },
        ] {
            assert_eq!(
                call_with(&mut v, None, &args),
                "Error: The arguments are not valid: an edit of the content needs both old_string \
                 and new_string."
            );
        }
        for args in [
            edit("deploy", None, None),
            MemoryArgs {
                description: Some(" \n ".into()),
                ..edit("deploy", None, None)
            },
        ] {
            assert_eq!(
                call_with(&mut v, None, &args),
                "Error: The arguments are not valid: edit needs a description, or old_string and \
                 new_string."
            );
        }
        assert_eq!(content(&v), "Pull.\nTest.\nBuild.\n  Restart.");
        assert_eq!(
            v.ai_memories()[0].1.description.as_deref(),
            Some("How web-1 is deployed")
        );

        // A name that finds nothing answers as a read or a delete does.
        call(&mut v, Some(&web), Save, Host, "sudo", Some("Uses doas."));
        let host_edit = MemoryArgs {
            scope: Host,
            ..edit("deploy", Some("Pull."), Some("Fetch."))
        };
        assert_eq!(
            call_with(&mut v, Some(&web), &host_edit),
            call(&mut v, Some(&web), Read, Host, "deploy", None)
        );
        let host_edit = MemoryArgs {
            scope: Host,
            ..edit("sudo", Some("doas"), Some("doas, not sudo"))
        };
        assert_eq!(
            call_with(&mut v, Some(&web), &host_edit),
            "Ok: Edited the host memory \"sudo\" of web-1."
        );
        assert_eq!(v.ai_memories()[1].1.content, "Uses doas, not sudo.");
    }

    #[test]
    fn an_edit_saves_as_a_save_does() {
        use {MemoryAction::*, MemoryScope::*};
        let mut v = vault();
        call(&mut v, None, Save, Global, "sudo", Some("Uses doas."));
        assert_eq!(
            call_with(
                &mut v,
                None,
                &edit("sudo", Some("Uses doas."), Some(" \r\n "))
            ),
            "Error: The memory is empty. To remove a memory, delete it."
        );

        let long = "x".repeat(MAX_MEMORY_CONTENT_BYTES - 1);
        call_with(&mut v, None, &described("deploy", "d", &format!("{long}y")));
        assert_eq!(
            call_with(&mut v, None, &edit("deploy", Some("y"), Some("yz"))),
            format!("Error: The memory is longer than {MAX_MEMORY_CONTENT_BYTES} bytes.")
        );

        let rest = MAX_MEMORY_BYTES - "sudo".len() - "deploy".len() - "d".len();
        let fills = "z".repeat(rest - "fills".len() - "Uses doas.".len());
        assert!(call(&mut v, None, Save, Global, "fills", Some(&fills)).starts_with("Ok"));
        assert!(
            call_with(
                &mut v,
                None,
                &edit("sudo", Some("doas"), Some("doas, not sudo"))
            )
            .starts_with("Error: Memory is full")
        );
        assert_eq!(v.ai_memories()[0].1.content, "Uses doas.");
        call(&mut v, None, Delete, Global, "fills", None);

        let controls = format!("{}a", "\u{1}".repeat(MAX_MEMORY_CONTENT_BYTES - 1));
        assert!(call_with(&mut v, None, &described("controls", "c", &controls)).starts_with("Ok"));
        let config = hatoba_core::sync::SyncConfig::Worker {
            url: "https://sync.example.workers.dev".into(),
            deployment: None,
        };
        v.set_sync_config(Some(&config)).unwrap();
        assert_eq!(
            call_with(&mut v, None, &edit("controls", Some("a"), Some("\u{1}"))),
            "Error: The memory is too large to sync. Shorten it."
        );
    }

    #[test]
    fn an_edit_merges_memories_synced_under_one_name() {
        let mut v = vault();
        let global = Scope::Global;
        let laptop = synced(&mut v, &global, "deploy", "From the laptop.");
        synced(&mut v, &global, "deploy", "From the desktop.");
        let described = synced(&mut v, &global, "deploy", "Described.");
        let (_, mut memory) = v.ai_memories().remove(2);
        memory.description = Some("How it is deployed".into());
        v.put(Some(&described), Item::AiMemory(memory)).unwrap();
        let other = synced(&mut v, &web1().scope, "deploy", "On the host.");

        assert_eq!(
            call_with(
                &mut v,
                None,
                &edit(
                    "deploy",
                    Some("laptop.\n\nFrom the desktop"),
                    Some("desktop")
                )
            ),
            "Ok: Edited the global memory \"deploy\"."
        );
        let memories = v.ai_memories();
        let ids: Vec<&str> = memories.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, [laptop.as_str(), other.as_str()]);
        assert_eq!(
            (
                memories[0].1.description.as_deref(),
                memories[0].1.content.as_str()
            ),
            (
                Some("How it is deployed"),
                "From the desktop.\n\nDescribed."
            )
        );

        // A description given in the edit wins over theirs.
        synced(&mut v, &global, "deploy", "Again.");
        let args = MemoryArgs {
            description: Some("Deploys".into()),
            ..edit("deploy", None, None)
        };
        assert!(call_with(&mut v, None, &args).starts_with("Ok"));
        let memories = v.ai_memories();
        let ids: Vec<&str> = memories.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, [laptop.as_str(), other.as_str()]);
        assert_eq!(
            (
                memories[0].1.description.as_deref(),
                memories[0].1.content.as_str()
            ),
            (Some("Deploys"), "From the desktop.\n\nDescribed.\n\nAgain.")
        );
    }

    #[test]
    fn an_edit_gives_a_description_and_keeps_the_content() {
        use {MemoryAction::*, MemoryScope::*};
        let mut v = vault();
        call(
            &mut v,
            None,
            Save,
            Global,
            "deploy",
            Some("Pull.\n\n  Build.\nRestart."),
        );
        let (_, before) = v.ai_memories().remove(0);
        let describe = |description: &str| MemoryArgs {
            description: Some(description.to_owned()),
            ..edit("deploy", None, None)
        };
        assert_eq!(
            call_with(&mut v, None, &describe(" How it\nis deployed ")),
            "Ok: Edited the global memory \"deploy\"."
        );
        let (_, after) = v.ai_memories().remove(0);
        assert_eq!(after.description.as_deref(), Some("How it is deployed"));
        assert_eq!(after.content, before.content);
        assert!(after.updated_at > before.updated_at);
        assert!(note(&v, None).contains(" description=\"How it is deployed\"/>"));
        let filled = MemoryArgs {
            description: Some("How it deploys".into()),
            ..edit("deploy", Some(""), Some(""))
        };
        assert!(call_with(&mut v, None, &filled).starts_with("Ok"));
        let (_, after) = v.ai_memories().remove(0);
        assert_eq!(after.description.as_deref(), Some("How it deploys"));
        assert_eq!(after.content, before.content);

        // A description and a change of the content in one call.
        let both = MemoryArgs {
            description: Some("Release steps".into()),
            ..edit("deploy", Some("Build."), Some("Test."))
        };
        assert_eq!(
            call_with(&mut v, None, &both),
            "Ok: Edited the global memory \"deploy\"."
        );
        let (_, after) = v.ai_memories().remove(0);
        assert_eq!(
            (after.description.as_deref(), after.content.as_str()),
            (Some("Release steps"), "Pull.\n\n  Test.\nRestart.")
        );

        let wordy = "d".repeat(MAX_MEMORY_DESCRIPTION_CHARS + 1);
        assert_eq!(
            call_with(&mut v, None, &describe(&wordy)),
            format!(
                "Error: The description is longer than {MAX_MEMORY_DESCRIPTION_CHARS} characters."
            )
        );
        assert_eq!(
            v.ai_memories()[0].1.description.as_deref(),
            Some("Release steps")
        );
    }

    /// A memory with a description is listed by it, without its content: the scope's limit counts
    /// the description, the content has a limit of its own, and `read` returns it.
    #[test]
    fn a_memory_with_a_description_is_listed_by_it_and_read_on_demand() {
        use {MemoryAction::*, MemoryScope::*};
        let mut v = vault();
        let web = web1();
        let long = "x".repeat(MAX_MEMORY_CONTENT_BYTES);
        assert_eq!(
            call_with(
                &mut v,
                None,
                &described("deploy", " How web-1\nis deployed ", &long)
            ),
            "Ok: Saved the global memory \"deploy\"."
        );
        let (_, deploy) = v.ai_memories().remove(0);
        assert_eq!(deploy.description.as_deref(), Some("How web-1 is deployed"));
        assert_eq!(
            deploy.size(),
            "deploy".len() + "How web-1 is deployed".len()
        );
        let updated = day(deploy.updated_at);
        assert_eq!(
            note(&v, None),
            format!(
                "<memory entries=\"1\">\n<entry name=\"deploy\" scope=\"global\" \
                 updated=\"{updated}\" description=\"How web-1 is deployed\"/>\n</memory>\n\n"
            )
        );
        // Its content leaves the scope room for another as long, and for a note of the rest.
        assert!(call_with(&mut v, None, &described("runbook", "Runbook", &long)).starts_with("Ok"));
        let rest = MAX_MEMORY_BYTES - deploy.size() - "runbook".len() - "Runbook".len();
        let fills = "y".repeat(rest - "fills".len());
        assert!(call(&mut v, None, Save, Global, "fills", Some(&fills)).starts_with("Ok"));
        assert!(
            call_with(&mut v, None, &described("z", "z", "z")).starts_with("Error: Memory is full")
        );
        call(&mut v, None, Delete, Global, "fills", None);

        // `read` returns the content of any memory, and a name that finds nothing answers as a
        // delete does.
        assert_eq!(
            call(&mut v, None, Read, Global, " deploy ", None),
            format!("Ok: {long}")
        );
        call(&mut v, Some(&web), Save, Host, "sudo", Some("Uses doas."));
        assert_eq!(
            call(&mut v, Some(&web), Read, Host, "sudo", None),
            "Ok: Uses doas."
        );
        assert_eq!(
            call(&mut v, Some(&web), Read, Host, "deploy", None),
            "Error: There is no host memory named \"deploy\" of web-1. The host memories of \
             web-1: \"sudo\". There is a global memory of that name."
        );

        // The content and the description have their limits.
        assert_eq!(
            call_with(&mut v, None, &described("deploy", "d", &format!("{long}x"))),
            format!("Error: The memory is longer than {MAX_MEMORY_CONTENT_BYTES} bytes.")
        );
        let wordy = "d".repeat(MAX_MEMORY_DESCRIPTION_CHARS + 1);
        assert_eq!(
            call_with(&mut v, None, &described("deploy", &wordy, "x")),
            format!(
                "Error: The description is longer than {MAX_MEMORY_DESCRIPTION_CHARS} characters."
            )
        );
        // A save replaces the whole memory: without a description it has none, and its content
        // counts toward the scope's limit; a blank description is none.
        assert!(
            call(&mut v, None, Save, Global, "deploy", Some(&long))
                .starts_with("Error: Memory is full")
        );
        assert!(
            call_with(&mut v, None, &described("deploy", " \n ", "Short now.")).starts_with("Ok")
        );
        let (_, deploy) = v.ai_memories().remove(0);
        assert_eq!(
            (deploy.description, deploy.content.as_str()),
            (None, "Short now.")
        );

        // `hatoba memory` lists a host's memory with a description without its content.
        let args = MemoryArgs {
            scope: Host,
            ..described("deploy", "How web-1 is deployed", "The steps.")
        };
        assert!(call_with(&mut v, Some(&web), &args).starts_with("Ok"));
        let listing = listed(&v, &web.scope);
        assert_eq!(
            (&listing[1].description, listing[1].content.as_str()),
            (&Some("How web-1 is deployed".to_owned()), "")
        );
        assert_eq!(listing[0].content, "Uses doas.");
    }

    /// A memory at every limit fits an item that syncs, with the characters that take the most
    /// room in its JSON: four bytes for each character of its name and description, which hold
    /// no control characters, and two for each byte of its text. Only a text of control
    /// characters gets past it, which a save refuses while sync is on.
    #[test]
    fn the_largest_memory_fits_an_item_that_syncs() {
        let largest = Item::AiMemory(AiMemory {
            name: "😀".repeat(MAX_MEMORY_NAME_CHARS),
            description: Some("😀".repeat(MAX_MEMORY_DESCRIPTION_CHARS)),
            content: "\"".repeat(MAX_MEMORY_CONTENT_BYTES),
            host_id: Some(hatoba_core::model::new_id()),
            local: None,
            updated_at: i64::MIN,
        });
        let len = largest.plaintext_len().unwrap();
        assert!(len <= MAX_ITEM_PLAINTEXT_BYTES, "{len}");

        let mut v = vault();
        let controls = "\u{1}".repeat(MAX_MEMORY_CONTENT_BYTES);
        let (id, _) = save(&mut v, &[], &Scope::Global, "c", "d", &controls)
            .unwrap()
            .unwrap();
        let config = hatoba_core::sync::SyncConfig::Worker {
            url: "https://sync.example.workers.dev".into(),
            deployment: None,
        };
        v.set_sync_config(Some(&config)).unwrap();
        assert_eq!(
            save(&mut v, &[id], &Scope::Global, "c", "d", &controls).unwrap(),
            Err(Refusal::TooLargeToSync)
        );
        assert!(
            save(
                &mut v,
                &[],
                &Scope::Global,
                "q",
                "d",
                &"\"".repeat(MAX_MEMORY_CONTENT_BYTES)
            )
            .unwrap()
            .is_ok()
        );
    }
}
