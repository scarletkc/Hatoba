use hatoba_core::model::{Item, Snippet};
use tauri::AppHandle;

use super::hosts::{MAX_NAME_CHARS, tags_from_input};
use crate::convert::snippet_view;
use crate::dto::{SnippetInput, SnippetView};
use crate::error::{AppError, AppResult};
use crate::state::blocking;
use crate::sync;

/// Keeps the item's envelope under the Worker's 64 KB limit (spec §5.1), also when most of the
/// command is quotes and backslashes, which take two bytes each in JSON.
const MAX_COMMAND_BYTES: usize = 16 * 1024;

/// Text copied from a web page can hide control characters. In a terminal, an escape sequence among
/// them can end a bracketed paste early, and the shell then runs what follows.
fn plain_text(command: &str) -> String {
    command
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

fn snippet_from_input(input: &SnippetInput) -> AppResult<Snippet> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(AppError::invalid("name", "name is required"));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(AppError::invalid("name", "name is too long"));
    }
    let command = plain_text(&input.command);
    // A line break at the end would run the last line, which picking a snippet leaves to the user.
    // Spaces stay: one at the start keeps the command out of the shell's history.
    let command = command.trim_matches('\n');
    if command.trim().is_empty() {
        return Err(AppError::invalid("command", "command is required"));
    }
    if command.len() > MAX_COMMAND_BYTES {
        return Err(AppError::invalid("command", "command is longer than 16 KB"));
    }
    Ok(Snippet {
        name: name.to_owned(),
        command: command.to_owned(),
        tags: tags_from_input(&input.tags),
        updated_at: 0,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn snippet_save(app: AppHandle, input: SnippetInput) -> AppResult<SnippetView> {
    blocking(move || {
        let snippet = snippet_from_input(&input)?;
        let view = crate::state::state(&app).with_unlocked(|v| {
            if let Some(id) = &input.id {
                v.get(id)
                    .and_then(Item::as_snippet)
                    .ok_or_else(|| AppError::not_found("snippet"))?;
            }
            let id = v.put(input.id.as_deref(), Item::Snippet(snippet.clone()))?;
            Ok(snippet_view(&id, &snippet))
        })?;
        sync::local_change(&app);
        Ok(view)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn snippet_delete(app: AppHandle, id: String) -> AppResult<()> {
    blocking(move || {
        crate::state::state(&app).with_unlocked(|v| {
            v.get(&id)
                .and_then(Item::as_snippet)
                .ok_or_else(|| AppError::not_found("snippet"))?;
            v.delete(&id)?;
            Ok(())
        })?;
        sync::local_change(&app);
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(name: &str, command: &str) -> SnippetInput {
        SnippetInput {
            id: None,
            name: name.to_owned(),
            command: command.to_owned(),
            tags: vec![" disk ".to_owned(), String::new(), "disk".to_owned()],
        }
    }

    #[test]
    fn line_breaks_around_a_command_go_and_spaces_stay() {
        let s = snippet_from_input(&input(" Check disk ", "\r\n df -h\r\ndu -sh *\n\n")).unwrap();
        assert_eq!(s.name, "Check disk");
        assert_eq!(s.command, " df -h\ndu -sh *");
        assert_eq!(s.tags, ["disk"]);
    }

    #[test]
    fn hidden_control_characters_go_and_tabs_stay() {
        let s = snippet_from_input(&input("Disk", "df\t-h\x1b[201~\rrm x\x03\x7f")).unwrap();
        assert_eq!(s.command, "df\t-h[201~\nrm x");
    }

    #[test]
    fn a_name_and_a_command_are_required_and_limited() {
        let field = |name: &str, command: &str| {
            snippet_from_input(&input(name, command)).unwrap_err().field
        };
        assert_eq!(field(" ", "df -h").as_deref(), Some("name"));
        assert_eq!(field(&"n".repeat(129), "df -h").as_deref(), Some("name"));
        assert_eq!(field("Check disk", " \n ").as_deref(), Some("command"));
        let long = "x".repeat(MAX_COMMAND_BYTES + 1);
        assert_eq!(field("Check disk", &long).as_deref(), Some("command"));
    }
}
