//! The blocks a stored user message starts with, before the text the user typed (spec §13.3,
//! "Attachment blocks"): the notes Hatoba wrote, then what the user attached.

use super::{
    ENVIRONMENT_TAG, FILE_REVERT_TAG, HOST_CHANGE_TAG, HOST_NOTES_TAG, INTERRUPTED_TAG,
    MEMORY_NOTE_HOST, MEMORY_TAG, MODEL_CHANGE_TAG, PERMISSION_MODE_TAG, SHELL_CHANGE_TAG,
    SKILLS_TAG, TERMINAL_CHANGE_TAG, TERMINAL_STATE_TAG, USER_INSTRUCTIONS_TAG,
    split_permission_note,
};
use crate::mcp::deferred::LIST_TAG;

pub const INTERRUPTED: &str = INTERRUPTED_TAG;
pub const HOST_CHANGE: &str = HOST_CHANGE_TAG;
pub const TERMINAL_CHANGE: &str = TERMINAL_CHANGE_TAG;
pub const SHELL_CHANGE: &str = SHELL_CHANGE_TAG;
pub const MODEL_CHANGE: &str = MODEL_CHANGE_TAG;
pub const PERMISSION_MODE: &str = PERMISSION_MODE_TAG;
pub const FILE_REVERT: &str = FILE_REVERT_TAG;
pub const MCP_TOOLS: &str = LIST_TAG;
/// Hatoba 0.7.3 to 0.9.2 wrote it; it is only read.
pub const MCP_CHANGE: &str = "mcp_change";
pub const TERMINAL_STATE: &str = TERMINAL_STATE_TAG;
pub const MEMORY: &str = MEMORY_TAG;
pub const SKILLS: &str = SKILLS_TAG;
pub const ENVIRONMENT: &str = ENVIRONMENT_TAG;
pub const USER_INSTRUCTIONS: &str = USER_INSTRUCTIONS_TAG;
pub const HOST_NOTES: &str = HOST_NOTES_TAG;

pub struct AttachmentKind {
    pub tag: &'static str,
    pub note: bool,
    pub title: fn(&[(&str, &str)]) -> String,
    pub placeholder: fn(&[(&str, &str)]) -> String,
    attributes: fn(&[(&str, &str)]) -> bool,
}

impl AttachmentKind {
    /// Only a block that is not a note has a title and a placeholder.
    const fn note(tag: &'static str, attributes: fn(&[(&str, &str)]) -> bool) -> Self {
        Self {
            tag,
            note: true,
            title: no_text,
            placeholder: no_text,
            attributes,
        }
    }
}

fn no_text(_: &[(&str, &str)]) -> String {
    String::new()
}

fn is_count(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
}

fn lines_of(attrs: &[(&str, &str)]) -> String {
    match attrs.iter().find(|(name, _)| *name == "lines") {
        Some((_, "1")) => "1 line".to_owned(),
        Some((_, count)) => format!("{count} lines"),
        None => "no lines".to_owned(),
    }
}

#[must_use]
pub fn attribute_text(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Kept in step with the parser of `features/ai/attachments.ts`, which reads the blocks the
/// panel writes after these notes.
const ATTACHMENTS: &[AttachmentKind] = &[
    AttachmentKind::note(INTERRUPTED, |attrs| attrs.is_empty()),
    AttachmentKind::note(HOST_CHANGE, |attrs| {
        matches!(attrs, [("from", _), ("to", _)])
    }),
    AttachmentKind::note(TERMINAL_CHANGE, |attrs| {
        matches!(attrs, [("to", "attached" | "detached")])
    }),
    AttachmentKind::note(SHELL_CHANGE, |attrs| {
        matches!(attrs, [("from", _), ("to", _)])
    }),
    AttachmentKind::note(MODEL_CHANGE, |attrs| {
        matches!(attrs, [("from", _), ("to", _)])
    }),
    AttachmentKind::note(PERMISSION_MODE, |attrs| {
        matches!(attrs, [("mode", "manual" | "auto" | "bypass")])
    }),
    AttachmentKind::note(MEMORY, |attrs| match attrs {
        [("entries", entries)] => is_count(entries),
        // Notes stored before the attribute had its own name call it `host`.
        [("entries", entries), (host, _)] => {
            is_count(entries) && (*host == MEMORY_NOTE_HOST || *host == "host")
        }
        _ => false,
    }),
    AttachmentKind::note(FILE_REVERT, |attrs| {
        matches!(attrs, [("path", _), ("tool_call_id", _)])
    }),
    AttachmentKind::note(TERMINAL_STATE, |attrs| {
        matches!(attrs, [("host", _), ("alternate_screen", "true" | "false"), ("lines", lines)]
                if is_count(lines))
    }),
    AttachmentKind::note(MCP_TOOLS, |attrs| {
        matches!(attrs, [("servers", servers), ("tools", tools)]
                if is_count(servers) && is_count(tools))
    }),
    AttachmentKind::note(
        SKILLS,
        |attrs| matches!(attrs, [("count", count)] if is_count(count)),
    ),
    AttachmentKind::note(ENVIRONMENT, |attrs| attrs.is_empty()),
    AttachmentKind::note(USER_INSTRUCTIONS, |attrs| attrs.is_empty()),
    AttachmentKind::note(HOST_NOTES, |attrs| matches!(attrs, [] | [("host", _)])),
    AttachmentKind::note(MCP_CHANGE, |attrs| {
        matches!(attrs, [("available", available), ("unavailable", unavailable)]
                if is_count(available) && is_count(unavailable))
    }),
    AttachmentKind {
        tag: "terminal_selection",
        note: false,
        title: |_| "Terminal selection".to_owned(),
        placeholder: |attrs| format!("[terminal selection, {}]", lines_of(attrs)),
        attributes: |attrs| match attrs {
            [("host", _), ("lines", lines)]
            | [("host", _), ("lines", lines), ("truncated", "true")] => is_count(lines),
            _ => false,
        },
    },
    AttachmentKind {
        tag: "connection_diagnostics",
        note: false,
        title: |_| "Connection diagnostics".to_owned(),
        placeholder: |_| "[connection diagnostics]".to_owned(),
        attributes: |attrs| matches!(attrs, [("host", _)]),
    },
    AttachmentKind {
        tag: "pasted_text",
        note: false,
        title: |_| "Pasted text".to_owned(),
        placeholder: |attrs| format!("[pasted text, {}]", lines_of(attrs)),
        attributes: |attrs| matches!(attrs, [("lines", lines)] if is_count(lines)),
    },
    AttachmentKind {
        tag: "file",
        note: false,
        title: |attrs| {
            attrs
                .first()
                .map(|(_, name)| attribute_text(name))
                .unwrap_or_default()
        },
        placeholder: |attrs| {
            let name = attrs.first().map(|(_, name)| attribute_text(name));
            format!("[file {}, {}]", name.unwrap_or_default(), lines_of(attrs))
        },
        attributes: |attrs| matches!(attrs, [("name", _), ("lines", lines)] if is_count(lines)),
    },
    AttachmentKind {
        tag: "host_file",
        note: false,
        title: |attrs| {
            let path = attrs.get(1).map(|(_, path)| attribute_text(path));
            path.as_deref()
                .map(|p| p.rsplit('/').find(|part| !part.is_empty()).unwrap_or(p))
                .unwrap_or_default()
                .to_owned()
        },
        placeholder: |attrs| {
            let path = attrs.get(1).map(|(_, path)| attribute_text(path));
            format!(
                "[file {} on the host, {}]",
                path.unwrap_or_default(),
                lines_of(attrs)
            )
        },
        attributes: |attrs| matches!(attrs, [("host", _), ("path", _), ("lines", lines)] if is_count(lines)),
    },
    AttachmentKind {
        tag: "host_directory",
        note: false,
        title: |attrs| {
            attrs
                .get(1)
                .map(|(_, path)| attribute_text(path))
                .unwrap_or_default()
        },
        placeholder: |attrs| {
            let path = attrs.get(1).map(|(_, path)| attribute_text(path));
            let entries = attrs.get(2).map_or("0", |(_, n)| *n);
            format!(
                "[listing of the directory {} on the host, {entries} entries]",
                path.unwrap_or_default()
            )
        },
        attributes: |attrs| match attrs {
            [("host", _), ("path", _), ("entries", entries)]
            | [
                ("host", _),
                ("path", _),
                ("entries", entries),
                ("truncated", "true"),
            ] => is_count(entries),
            _ => false,
        },
    },
    AttachmentKind {
        tag: "mcp_resource",
        note: false,
        title: |attrs| {
            attrs
                .get(1)
                .map(|(_, uri)| attribute_text(uri))
                .unwrap_or_default()
        },
        placeholder: |attrs| {
            let server = attrs.first().map(|(_, server)| attribute_text(server));
            let uri = attrs.get(1).map(|(_, uri)| attribute_text(uri));
            format!(
                "[MCP resource {} of {}, {}]",
                uri.unwrap_or_default(),
                server.unwrap_or_default(),
                lines_of(attrs)
            )
        },
        attributes: |attrs| matches!(attrs, [("server", _), ("uri", _), ("lines", lines)] if is_count(lines)),
    },
    AttachmentKind {
        tag: "skill",
        note: false,
        title: |attrs| {
            attrs
                .first()
                .map(|(_, name)| format!("/{}", attribute_text(name)))
                .unwrap_or_default()
        },
        placeholder: |attrs| {
            let name = attrs.first().map(|(_, name)| attribute_text(name));
            format!("[skill /{} run]", name.unwrap_or_default())
        },
        attributes: |attrs| matches!(attrs, [("name", _)]),
    },
    AttachmentKind {
        tag: "mcp_prompt",
        note: false,
        title: |attrs| {
            attrs
                .get(1)
                .map(|(_, name)| attribute_text(name))
                .unwrap_or_default()
        },
        placeholder: |attrs| {
            let server = attrs.first().map(|(_, server)| attribute_text(server));
            let name = attrs.get(1).map(|(_, name)| attribute_text(name));
            format!(
                "[MCP prompt {} of {} run]",
                name.unwrap_or_default(),
                server.unwrap_or_default()
            )
        },
        attributes: |attrs| matches!(attrs, [("server", _), ("name", _)]),
    },
];

pub struct Block<'a> {
    pub kind: &'static AttachmentKind,
    pub attrs: Vec<(&'a str, &'a str)>,
}

const SINGLE_ATTACHMENTS: [&str; 2] = ["terminal_selection", "connection_diagnostics"];

/// Notes come first, at most one of each kind but `file_revert`, which comes once for each
/// reverted call: a note after an attachment, or a second one of another kind, is typed
/// text, and so is a second selection or diagnostics block.
#[must_use]
pub fn leading_blocks(text: &str) -> (Vec<Block<'_>>, &str) {
    let mut blocks: Vec<Block<'_>> = Vec::new();
    let mut rest = text;
    while let Some((block, after)) = leading_block(rest) {
        let repeated = blocks.iter().any(|b| b.kind.tag == block.kind.tag);
        let typed = if block.kind.note {
            blocks.iter().any(|b| !b.kind.note) || (repeated && block.kind.tag != FILE_REVERT)
        } else {
            repeated && SINGLE_ATTACHMENTS.contains(&block.kind.tag)
        };
        if typed {
            break;
        }
        blocks.push(block);
        rest = after;
    }
    (blocks, rest)
}

#[must_use]
pub fn note_attr(text: &str, tag: &str, name: &str) -> Option<String> {
    leading_blocks(text)
        .0
        .iter()
        .take_while(|b| b.kind.note)
        .find(|b| b.kind.tag == tag)
        .and_then(|b| b.attrs.iter().find(|(n, _)| *n == name))
        .map(|(_, value)| attribute_text(value))
}

#[must_use]
pub fn has_note(text: &str, tag: &str) -> bool {
    leading_blocks(text)
        .0
        .iter()
        .take_while(|b| b.kind.note)
        .any(|b| b.kind.tag == tag)
}

#[must_use]
pub fn note_block<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let (blocks, _) = leading_blocks(text);
    let mut rest = text;
    for block in blocks.iter().take_while(|b| b.kind.note) {
        let (_, after) = leading_block(rest)?;
        if block.kind.tag == tag {
            return Some(&rest[..rest.len() - after.len()]);
        }
        rest = after;
    }
    None
}

/// The notes a message starts with, and what the user sent: the attachments and the typed text.
#[must_use]
pub fn split_notes(text: &str) -> (&str, &str) {
    let (blocks, _) = leading_blocks(text);
    let sent = blocks
        .iter()
        .take_while(|b| b.kind.note)
        .fold(text, |rest, _| {
            leading_block(rest).map_or(rest, |(_, after)| after)
        });
    text.split_at(text.len() - sent.len())
}

/// The notes Hatoba stores before a summary, after the `permission_mode` note, in their order.
const SUMMARY_NOTES: [&str; 6] = [
    MEMORY,
    MCP_TOOLS,
    SKILLS,
    ENVIRONMENT,
    USER_INSTRUCTIONS,
    HOST_NOTES,
];

/// The notes a stored summary starts with, and the summary. Any of them can be missing. What the
/// model wrote starts at the first block that is not the next of them.
#[must_use]
pub fn split_summary(stored: &str) -> (&str, &str) {
    let (_, mut summary) = split_permission_note(stored);
    for tag in SUMMARY_NOTES {
        if let Some((block, after)) = leading_block(summary)
            && block.kind.tag == tag
        {
            summary = after;
        }
    }
    stored.split_at(stored.len() - summary.len())
}

/// The body ends at the first closing tag that a blank line, a line break or the end
/// follows; its writer escapes closing tags inside it.
#[must_use]
pub fn leading_block(text: &str) -> Option<(Block<'_>, &str)> {
    let rest = text.strip_prefix('<')?;
    let kind = ATTACHMENTS.iter().find(|k| {
        rest.strip_prefix(k.tag)
            .is_some_and(|after| after.starts_with([' ', '>']))
    })?;
    let mut rest = &rest[kind.tag.len()..];
    let mut attrs = Vec::new();
    while let Some(after) = rest.strip_prefix(' ') {
        let (name, after) = after.split_once("=\"")?;
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
            return None;
        }
        let (value, after) = after.split_once('"')?;
        attrs.push((name, value));
        rest = after;
    }
    if !(kind.attributes)(&attrs) {
        return None;
    }
    let body = rest.strip_prefix(">\n")?;
    let close = format!("\n</{}>", kind.tag);
    let mut from = 0;
    while let Some(at) = body[from..].find(&close) {
        let after = &body[from + at + close.len()..];
        if let Some(typed) = after
            .strip_prefix("\n\n")
            .or_else(|| after.strip_prefix('\n'))
        {
            return Some((Block { kind, attrs }, typed));
        }
        if after.is_empty() {
            return Some((Block { kind, attrs }, after));
        }
        from += at + 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leading_blocks_read_the_shared_cases_as_the_panel_does() {
        #[derive(serde::Deserialize)]
        struct Case {
            name: String,
            text: String,
            blocks: usize,
            typed: String,
        }
        let cases: Vec<Case> = serde_json::from_str(include_str!(
            "../../../../apps/desktop/src/features/ai/blocks.fixtures.json"
        ))
        .unwrap();
        for case in cases {
            let (blocks, typed) = leading_blocks(&case.text);
            assert_eq!(
                (blocks.len(), typed),
                (case.blocks, case.typed.as_str()),
                "{}",
                case.name
            );
            let (notes, sent) = split_notes(&case.text);
            assert_eq!(format!("{notes}{sent}"), case.text, "{}", case.name);
            let noted = blocks.iter().take_while(|b| b.kind.note).count();
            let (blocks, rest) = leading_blocks(notes);
            assert_eq!((blocks.len(), rest), (noted, ""), "{}", case.name);
        }
    }
}
