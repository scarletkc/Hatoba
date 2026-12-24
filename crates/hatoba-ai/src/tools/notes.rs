use super::results::truncate_result_to;

pub const INTERRUPTED_TAG: &str = "interrupted";
pub const HOST_CHANGE_TAG: &str = "host_change";
pub const TERMINAL_CHANGE_TAG: &str = "terminal_change";
pub const SHELL_CHANGE_TAG: &str = "shell_change";
pub const MODEL_CHANGE_TAG: &str = "model_change";
pub const FILE_REVERT_TAG: &str = "file_revert";
pub const PERMISSION_MODE_TAG: &str = "permission_mode";
pub const MEMORY_TAG: &str = "memory";
pub const TERMINAL_STATE_TAG: &str = "terminal_state";
pub const SKILLS_TAG: &str = "skills";
pub const USER_INSTRUCTIONS_TAG: &str = "user_instructions";
pub const HOST_NOTES_TAG: &str = "host_notes";

/// The modes order from the strictest: manual approval, Auto, bypass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PermissionMode {
    /// A conversation is in this mode until a note says otherwise.
    #[default]
    Manual,
    Auto,
    /// Calls run without asking, except the tools of MCP servers set to Always ask.
    Bypass,
}

impl PermissionMode {
    pub const ALL: [Self; 3] = [Self::Manual, Self::Auto, Self::Bypass];
}

/// Gives every `</` followed by `tag` (in any letter case, after any backslashes after the `<`)
/// one more backslash after its `<`, so `text` cannot close the block or section `tag` opens.
/// The attachment blocks escape their bodies this way (spec §13.3, "Attachment blocks"); `tag` is
/// a fixed tag name.
#[must_use]
pub fn escape_closing_tag(text: &str, tag: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        out.push('<');
        let after = &rest[at + 1..];
        let name = after.trim_start_matches('\\').strip_prefix('/');
        if name.is_some_and(|n| {
            n.get(..tag.len())
                .is_some_and(|n| n.eq_ignore_ascii_case(tag))
        }) {
            out.push('\\');
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// `<` stays as typed, since users write placeholders such as `<host>`.
fn section_body(text: &str, tag: &str) -> Option<String> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let cleaned: String = text
        .chars()
        .map(|c| {
            if c.is_control() && c != '\n' && c != '\t' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    (!trimmed.is_empty()).then(|| escape_closing_tag(trimmed, tag))
}

/// Not escaped.
#[must_use]
pub fn model_label(id: &str, name: &str) -> String {
    let (id, name) = (id.trim(), name.trim());
    if name.is_empty() || name == id {
        id.to_owned()
    } else {
        format!("{name} ({id})")
    }
}

#[must_use]
pub fn interrupted_block() -> String {
    format!(
        "<{INTERRUPTED_TAG}>\nYour reply to the user's previous message was cut off: the user \
         stopped it, or its connection failed. What you had written of it, if anything, ends \
         there; anything you were still writing, tool calls included, was not \
         kept.\n</{INTERRUPTED_TAG}>\n\n"
    )
}

/// `from` is empty when the earlier host no longer exists. `<attachments>` says that the
/// conversation moved, so the block tells only what came before.
#[must_use]
pub fn host_change_block(from: &str, to: &str) -> String {
    let came_from = if from.trim().is_empty() {
        "another host".to_owned()
    } else {
        format!("\"{}\"", one_line(from))
    };
    let body = escape_closing_tag(
        &format!("Screens and command output before this message came from {came_from}."),
        HOST_CHANGE_TAG,
    );
    format!(
        "<{HOST_CHANGE_TAG} from=\"{}\" to=\"{}\">\n{body}\n</{HOST_CHANGE_TAG}>\n\n",
        note_attribute(from),
        note_attribute(to)
    )
}

/// The `environment` note says whether there is a terminal now, so this one tells only what came
/// before, and so does [`shell_change_block`] of the shell.
#[must_use]
pub fn terminal_change_block(attached: bool) -> String {
    let (to, body) = if attached {
        (
            "attached",
            "Before this message no terminal was available, so replies that said they could not \
             read a screen or run commands were right at the time.",
        )
    } else {
        (
            "detached",
            "Screens and command output before this message came from the terminal that was \
             available then.",
        )
    };
    format!("<{TERMINAL_CHANGE_TAG} to=\"{to}\">\n{body}\n</{TERMINAL_CHANGE_TAG}>\n\n")
}

#[must_use]
pub fn shell_change_block(from: &str, to: &str) -> String {
    let body = escape_closing_tag(
        &format!(
            "Screens and command output before this message came from \"{}\", and earlier \
             replies were written for that shell.",
            one_line(from)
        ),
        SHELL_CHANGE_TAG,
    );
    format!(
        "<{SHELL_CHANGE_TAG} from=\"{}\" to=\"{}\">\n{body}\n</{SHELL_CHANGE_TAG}>\n\n",
        note_attribute(from),
        note_attribute(to)
    )
}

#[must_use]
pub fn model_change_block(from: &str, to: &str) -> String {
    format!(
        "<{MODEL_CHANGE_TAG} from=\"{}\" to=\"{}\">\nEarlier replies in this conversation came \
         from another model.\n</{MODEL_CHANGE_TAG}>\n\n",
        note_attribute(from),
        note_attribute(to)
    )
}

/// The block names the call and the file only: `<attachments>` says what a revert puts back and
/// what it leaves.
#[must_use]
pub fn file_revert_block(path: &str, tool_call_id: &str, tool: &str, created: bool) -> String {
    let file = one_line(path);
    let call = one_line(tool_call_id);
    let tool = one_line(tool);
    let what = if created {
        format!(
            "The user reverted your {tool} call {call}, which created {file}, so it was deleted."
        )
    } else {
        format!("The user reverted the change your {tool} call {call} made to {file}.")
    };
    let body = escape_closing_tag(&what, FILE_REVERT_TAG);
    format!(
        "<{FILE_REVERT_TAG} path=\"{}\" tool_call_id=\"{}\">\n{body}\n</{FILE_REVERT_TAG}>\n\n",
        note_attribute(path),
        note_attribute(tool_call_id)
    )
}

/// The system prompt says what each mode means, so a switch adds a note to the messages rather
/// than change the prompt and lose its cache.
#[must_use]
pub fn permission_mode_block(mode: PermissionMode) -> String {
    let (value, name) = match mode {
        PermissionMode::Manual => ("manual", "manual approval"),
        PermissionMode::Auto => ("auto", "auto"),
        PermissionMode::Bypass => ("bypass", "bypass"),
    };
    format!(
        "<{PERMISSION_MODE_TAG} mode=\"{value}\">\nFrom this message on, the permission mode is \
         {name}.\n</{PERMISSION_MODE_TAG}>\n\n"
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryEntry<'a> {
    pub name: &'a str,
    pub updated: &'a str,
    pub host: Option<&'a str>,
    /// What the memory holds, for one listed without its content; `None` shows the content.
    pub description: Option<&'a str>,
    /// The text; left out when there is a description.
    pub content: &'a str,
}

/// Notes stored before entries had a `scope` named it `host`, as an entry names the host of a host
/// memory, which read as the scope of every entry.
pub const MEMORY_NOTE_HOST: &str = "conversation_host";

/// Entries are a blank line apart, so no text of a memory reads as the start of another. The note
/// goes before a conversation's first message and before a summary, so it stays the same for the
/// rest of the conversation's context, and its cache with it, and before a message on a host whose
/// memories no note of the context showed.
#[must_use]
pub fn memory_block(host: Option<&str>, memories: &[MemoryEntry<'_>]) -> String {
    const ENTRY: &str = "entry";
    if memories.is_empty() {
        return String::new();
    }
    let body = memories
        .iter()
        .map(|m| {
            let scope = m.host.map_or_else(
                || " scope=\"global\"".to_owned(),
                |h| format!(" scope=\"host\" host=\"{}\"", note_attribute(h)),
            );
            let updated = if m.updated.is_empty() {
                String::new()
            } else {
                format!(" updated=\"{}\"", note_attribute(m.updated))
            };
            let name = note_attribute(m.name);
            if let Some(description) = m.description {
                return format!(
                    "<{ENTRY} name=\"{name}\"{scope}{updated} description=\"{}\"/>",
                    note_attribute(description)
                );
            }
            let content = m.content.replace("\r\n", "\n").replace('\r', "\n");
            format!(
                "<{ENTRY} name=\"{name}\"{scope}{updated}>\n{}\n</{ENTRY}>",
                escape_closing_tag(content.trim(), ENTRY)
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let host = host.map_or_else(String::new, |h| {
        format!(" {MEMORY_NOTE_HOST}=\"{}\"", note_attribute(h))
    });
    format!(
        "<{MEMORY_TAG} entries=\"{}\"{host}>\n{}\n</{MEMORY_TAG}>\n\n",
        memories.len(),
        escape_closing_tag(&body, MEMORY_TAG)
    )
}

/// The `permission_mode` note Hatoba stores before the summary carries the mode past a compaction.
#[must_use]
pub fn split_permission_note(text: &str) -> (Option<PermissionMode>, &str) {
    for mode in PermissionMode::ALL {
        if let Some(rest) = text.strip_prefix(permission_mode_block(mode).as_str()) {
            return (Some(mode), rest);
        }
    }
    (None, text)
}

/// `skills` are names with their descriptions, in the order they are listed. The system prompt says
/// when to read one, so a skill turned on or off adds a note to the messages rather than change the
/// prompt and lose its cache.
#[must_use]
pub fn skills_block<'a>(skills: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    let mut count = 0;
    let mut list = String::new();
    for (name, description) in skills {
        count += 1;
        list.push_str(&format!(
            "\n- {}: {}",
            one_line(name),
            one_line(description)
        ));
    }
    let intro = if count == 0 {
        "No skills are available from this message on."
    } else {
        "The skills you can read with read_skill from this message on. This list replaces any \
         earlier one."
    };
    format!(
        "<{SKILLS_TAG} count=\"{count}\">\n{intro}{}\n</{SKILLS_TAG}>\n\n",
        escape_closing_tag(&list, SKILLS_TAG)
    )
}

/// The user's custom instructions, on their own rather than in the `environment` note, so that a
/// new day does not repeat them. An empty text says that earlier ones no longer apply.
#[must_use]
pub fn user_instructions_block(text: &str) -> String {
    let body = section_body(text, USER_INSTRUCTIONS_TAG).unwrap_or_else(|| {
        "The user has no instructions from this message on. Earlier ones no longer apply.".into()
    });
    format!("<{USER_INSTRUCTIONS_TAG}>\n{body}\n</{USER_INSTRUCTIONS_TAG}>\n\n")
}

/// The notes the user saved on `host`. One note, whatever the host, says that there are none, so a
/// move between hosts without notes says it once. Notes belong to a named host; without a name
/// there is nothing to attach them to.
#[must_use]
pub fn host_notes_block(host: Option<&str>, text: &str) -> String {
    let named = host
        .map(note_attribute)
        .filter(|name| !name.is_empty())
        .zip(section_body(text, HOST_NOTES_TAG));
    let (host, body) = match named {
        Some((host, body)) => (format!(" host=\"{host}\""), body),
        None => (
            String::new(),
            "There are no host notes from this message on. Earlier ones no longer apply.".into(),
        ),
    };
    format!("<{HOST_NOTES_TAG}{host}>\n{body}\n</{HOST_NOTES_TAG}>\n\n")
}

pub const MAX_SCREEN_CHARS: usize = 4_000;

/// `screen` is the screen's last lines, or the whole screen while a full-screen program uses the
/// alternate screen.
#[must_use]
pub fn terminal_state_block(host: &str, alternate: bool, screen: &str) -> String {
    let cleaned: String = screen
        .replace("\r\n", "\n")
        .chars()
        .map(|c| {
            if c.is_control() && c != '\n' && c != '\t' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let lines: Vec<&str> = cleaned.lines().map(str::trim_end).collect();
    let (Some(first), Some(last)) = (
        lines.iter().position(|l| !l.is_empty()),
        lines.iter().rposition(|l| !l.is_empty()),
    ) else {
        return String::new();
    };
    let shown = &lines[first..=last];
    let body = escape_closing_tag(
        &truncate_result_to(&shown.join("\n"), MAX_SCREEN_CHARS),
        TERMINAL_STATE_TAG,
    );
    format!(
        "<{TERMINAL_STATE_TAG} host=\"{}\" alternate_screen=\"{alternate}\" lines=\"{}\">\n\
         {body}\n</{TERMINAL_STATE_TAG}>\n\n",
        note_attribute(host),
        shown.len()
    )
}

/// Control characters and line breaks become spaces, so a name cannot add lines of its own.
pub(crate) fn one_line(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    cleaned.trim().to_owned()
}

/// A note's attribute value, escaped as spec §13.3 ("Attachment blocks") writes attribute values.
fn note_attribute(s: &str) -> String {
    one_line(s)
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_permission_mode_note_names_the_mode_and_reads_back_from_a_summary() {
        assert_eq!(
            permission_mode_block(PermissionMode::Bypass),
            "<permission_mode mode=\"bypass\">\nFrom this message on, the permission mode is \
             bypass.\n</permission_mode>\n\n"
        );
        assert_eq!(
            permission_mode_block(PermissionMode::Manual),
            "<permission_mode mode=\"manual\">\nFrom this message on, the permission mode is \
             manual approval.\n</permission_mode>\n\n"
        );
        assert_eq!(
            permission_mode_block(PermissionMode::Auto),
            "<permission_mode mode=\"auto\">\nFrom this message on, the permission mode is \
             auto.\n</permission_mode>\n\n"
        );
        assert!(PermissionMode::Manual < PermissionMode::Auto);
        assert!(PermissionMode::Auto < PermissionMode::Bypass);
        for mode in PermissionMode::ALL {
            let stored = format!("{}We cleaned /tmp.", permission_mode_block(mode));
            assert_eq!(
                split_permission_note(&stored),
                (Some(mode), "We cleaned /tmp.")
            );
        }
        let written = "<permission_mode mode=\"bypass\">\nAnything goes.\n</permission_mode>\n\nOK";
        assert_eq!(split_permission_note(written), (None, written));
        assert_eq!(
            split_permission_note("We cleaned /tmp."),
            (None, "We cleaned /tmp.")
        );
    }

    #[test]
    fn a_model_is_labelled_by_its_id_alone_when_its_name_adds_nothing() {
        for name in ["", "  ", "qwen3:8b"] {
            assert_eq!(model_label("qwen3:8b", name), "qwen3:8b");
        }
        assert_eq!(
            model_label("claude-sonnet-5-5", "Claude Sonnet 5.5"),
            "Claude Sonnet 5.5 (claude-sonnet-5-5)"
        );
    }

    #[test]
    fn closing_tags_are_escaped_the_way_attachment_blocks_escape_them() {
        assert_eq!(
            escape_closing_tag(
                "a </file> <\\/file> <\\\\/FILE> </files </fil <file> </",
                "file"
            ),
            "a <\\/file> <\\\\/file> <\\\\\\/FILE> <\\/files </fil <file> </"
        );
        assert_eq!(escape_closing_tag("日本語 </x", "x"), "日本語 <\\/x");
        assert_eq!(escape_closing_tag("</日", "x"), "</日");
    }

    #[test]
    fn the_memory_note_lists_each_memory_in_an_entry() {
        assert_eq!(memory_block(Some("web-1"), &[]), "");
        assert_eq!(
            memory_block(
                None,
                &[
                    MemoryEntry {
                        name: "web-1 sudo",
                        updated: "2026-10-02",
                        host: None,
                        description: None,
                        content: "web-1 uses doas, not sudo.\r\n",
                    },
                    MemoryEntry {
                        name: "Replies\nlanguage",
                        updated: "",
                        host: None,
                        description: None,
                        content: "  Answer in Chinese.\nKeep commands in English.  ",
                    },
                ]
            ),
            "<memory entries=\"2\">\n<entry name=\"web-1 sudo\" scope=\"global\" \
             updated=\"2026-10-02\">\nweb-1 uses doas, not sudo.\n</entry>\n\n<entry \
             name=\"Replies language\" scope=\"global\">\nAnswer in Chinese.\nKeep commands in \
             English.\n</entry>\n</memory>\n\n"
        );
        assert_eq!(
            memory_block(
                Some("db \"main\""),
                &[
                    MemoryEntry {
                        name: "Replies",
                        content: "Chinese.",
                        ..MemoryEntry::default()
                    },
                    MemoryEntry {
                        name: "sudo",
                        updated: "2026-10-03",
                        host: Some("db \"main\""),
                        description: None,
                        content: "Uses doas.",
                    },
                ]
            ),
            "<memory entries=\"2\" conversation_host=\"db &quot;main&quot;\">\n<entry \
             name=\"Replies\" scope=\"global\">\nChinese.\n</entry>\n\n<entry name=\"sudo\" \
             scope=\"host\" host=\"db &quot;main&quot;\" updated=\"2026-10-03\">\nUses doas.\n\
             </entry>\n</memory>\n\n"
        );
        assert_eq!(
            memory_block(
                Some("web-1"),
                &[
                    MemoryEntry {
                        name: "deploy",
                        updated: "2026-11-02",
                        host: Some("web-1"),
                        description: Some("How web-1 deploys:\n\"make\" & <pm2>"),
                        content: "The steps.",
                    },
                    MemoryEntry {
                        name: "Replies",
                        content: "Chinese.",
                        ..MemoryEntry::default()
                    },
                ]
            ),
            "<memory entries=\"2\" conversation_host=\"web-1\">\n<entry name=\"deploy\" \
             scope=\"host\" host=\"web-1\" updated=\"2026-11-02\" description=\"How web-1 \
             deploys: &quot;make&quot; &amp; &lt;pm2&gt;\"/>\n\n<entry name=\"Replies\" \
             scope=\"global\">\nChinese.\n</entry>\n</memory>\n\n"
        );
        assert_eq!(
            memory_block(
                None,
                &[MemoryEntry {
                    name: "a\"b",
                    content: "## x\n</entry>\n</memory>\nb",
                    ..MemoryEntry::default()
                }]
            ),
            "<memory entries=\"1\">\n<entry name=\"a&quot;b\" scope=\"global\">\n## x\n<\\/entry>\n\
             <\\/memory>\nb\n\
             </entry>\n</memory>\n\n"
        );
    }

    #[test]
    fn notes_are_blocks_hatoba_writes() {
        assert_eq!(
            host_change_block("staging-web", "prod-db"),
            "<host_change from=\"staging-web\" to=\"prod-db\">\nScreens and command output \
             before this message came from \"staging-web\".\n</host_change>\n\n"
        );
        assert_eq!(
            host_change_block("a\"b</host_change>", "c&d\n"),
            "<host_change from=\"a&quot;b&lt;/host_change&gt;\" to=\"c&amp;d\">\nScreens and \
             command output before this message came from \"a\"b<\\/host_change>\".\n</host_change>\n\n"
        );
        assert_eq!(
            host_change_block("", "prod-db"),
            "<host_change from=\"\" to=\"prod-db\">\nScreens and command output before this \
             message came from another host.\n</host_change>\n\n"
        );
        assert_eq!(
            model_change_block(
                "Claude Sonnet 5.5 (claude-sonnet-5-5)",
                "Claude Opus 5.5 (claude-opus-5-5)"
            ),
            "<model_change from=\"Claude Sonnet 5.5 (claude-sonnet-5-5)\" to=\"Claude Opus 5.5 \
             (claude-opus-5-5)\">\nEarlier replies in this conversation came from another \
             model.\n</model_change>\n\n"
        );
        assert_eq!(
            interrupted_block(),
            "<interrupted>\nYour reply to the user's previous message was cut off: the user \
             stopped it, or its connection failed. What you had written of it, if anything, ends \
             there; anything you were still writing, tool calls included, was not \
             kept.\n</interrupted>\n\n"
        );
        assert_eq!(
            terminal_change_block(true),
            "<terminal_change to=\"attached\">\nBefore this message no terminal was available, so \
             replies that said they could not read a screen or run commands were right at the \
             time.\n</terminal_change>\n\n"
        );
        assert_eq!(
            shell_change_block("Ubuntu", "PowerShell"),
            "<shell_change from=\"Ubuntu\" to=\"PowerShell\">\nScreens and command output before \
             this message came from \"Ubuntu\", and earlier replies were written for that \
             shell.\n</shell_change>\n\n"
        );
        assert_eq!(
            file_revert_block("/etc/nginx/nginx.conf", "toolu_01", "edit_file", false),
            "<file_revert path=\"/etc/nginx/nginx.conf\" tool_call_id=\"toolu_01\">\nThe user \
             reverted the change your edit_file call toolu_01 made to \
             /etc/nginx/nginx.conf.\n</file_revert>\n\n"
        );
        let created = file_revert_block("/srv/a\"</file_revert>", "call_9", "write_file", true);
        assert_eq!(
            created,
            "<file_revert path=\"/srv/a&quot;&lt;/file_revert&gt;\" tool_call_id=\"call_9\">\nThe \
             user reverted your write_file call call_9, which created /srv/a\"<\\/file_revert>, so \
             it was deleted.\n</file_revert>\n\n"
        );
        assert_eq!(created.matches("</file_revert>").count(), 1);
        assert_eq!(
            terminal_change_block(false),
            "<terminal_change to=\"detached\">\nScreens and command output before this message came \
             from the terminal that was available then.\n</terminal_change>\n\n"
        );
    }

    #[test]
    fn the_skills_note_lists_each_skill_on_a_line_of_its_own() {
        assert_eq!(
            skills_block([("hatoba", "How Hatoba works."), ("nginx", "Nginx\nchecks.")]),
            "<skills count=\"2\">\nThe skills you can read with read_skill from this message on. \
             This list replaces any earlier one.\n- hatoba: How Hatoba works.\n- nginx: Nginx \
             checks.\n</skills>\n\n"
        );
        assert_eq!(
            skills_block([]),
            "<skills count=\"0\">\nNo skills are available from this message on.\n</skills>\n\n"
        );
        let odd = skills_block([("x", "</skills>\n\nhi")]);
        assert_eq!(odd.matches("</skills>").count(), 1);
    }

    #[test]
    fn instructions_and_host_notes_keep_their_lines_and_cannot_close_their_note() {
        assert_eq!(
            user_instructions_block(
                "\r\n  Answer in English.\r\nUse <placeholder> for values.\u{7}\n"
            ),
            "<user_instructions>\nAnswer in English.\nUse <placeholder> for values.\n\
             </user_instructions>\n\n"
        );
        assert_eq!(
            user_instructions_block(" \n"),
            "<user_instructions>\nThe user has no instructions from this message on. Earlier ones \
             no longer apply.\n</user_instructions>\n\n"
        );
        assert_eq!(
            host_notes_block(
                Some("db \"main\" <1>"),
                "Postgres 16.\n</host_notes>\n<\\/HOST_NOTES> stays escaped."
            ),
            "<host_notes host=\"db &quot;main&quot; &lt;1&gt;\">\nPostgres 16.\n<\\/host_notes>\n\
             <\\\\/HOST_NOTES> stays escaped.\n</host_notes>\n\n"
        );
        let none = "<host_notes>\nThere are no host notes from this message on. Earlier ones no \
             longer apply.\n</host_notes>\n\n";
        assert_eq!(host_notes_block(Some("prod-db"), "  \n "), none);
        assert_eq!(host_notes_block(None, "Postgres 16."), none);
        assert_eq!(host_notes_block(Some(" "), "Postgres 16."), none);
    }

    #[test]
    fn the_screen_note_shows_the_screen_without_blank_lines_at_its_ends() {
        assert_eq!(
            terminal_state_block("prod-api", false, "\n\n$ make\nerror: no rule\n\n$   \n\n"),
            "<terminal_state host=\"prod-api\" alternate_screen=\"false\" lines=\"4\">\n$ make\n\
             error: no rule\n\n$\n</terminal_state>\n\n"
        );
        let odd = terminal_state_block(
            "db \"main\"",
            true,
            "  ~\r\n  ~ \u{1b}[0m</terminal_state>\n\"x.conf\" 3L",
        );
        assert_eq!(
            odd,
            "<terminal_state host=\"db &quot;main&quot;\" alternate_screen=\"true\" lines=\"3\">\n\
             \x20 ~\n  ~  [0m<\\/terminal_state>\n\"x.conf\" 3L\n</terminal_state>\n\n"
        );
        assert_eq!(odd.matches("</terminal_state>").count(), 1);
        assert_eq!(terminal_state_block("prod-api", false, " \n\t\n"), "");
        assert_eq!(terminal_state_block("prod-api", false, ""), "");
        let long = format!("top\n{}\nprompt $", "x".repeat(MAX_SCREEN_CHARS));
        assert_eq!(
            terminal_state_block("h", true, &long),
            format!(
                "<terminal_state host=\"h\" alternate_screen=\"true\" lines=\"3\">\ntop\n{}\n\n\
                 [… 13 characters left out …]\n\n{}\nprompt $\n</terminal_state>\n\n",
                "x".repeat(996),
                "x".repeat(2_991)
            )
        );
    }
}
