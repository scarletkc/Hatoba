//! What the model is told of the day, itself, the session and what the user wrote for it. These
//! notes are in the messages, so that the system prompt stays the same when one of them changes.

use std::sync::Arc;

use hatoba_ai::entry::AiEntry;
use hatoba_ai::tools::blocks::{ENVIRONMENT, HOST_NOTES, USER_INSTRUCTIONS};
use hatoba_ai::tools::{self, Environment, LocalSession, LocalSystem, Model, Session, SessionKind};
use hatoba_core::Vault;
use hatoba_core::model::{Item, MAX_CUSTOM_INSTRUCTIONS_BYTES, MAX_HOST_AI_NOTES_BYTES};

use super::notes::unless_shown;
use super::places::{local_name, quick_label, saved_host};
use super::request::{bytes_prefix, local_tab};
use crate::dto::{AiTurnContext, LocalShellKind};

/// The notes on the environment, the user's instructions and the host, but those that `entries`,
/// the entries of the context, show as they are now. A conversation of 0.9.2 or older shows none.
/// Every request has them: a message, a retry and a summary with the lists, the rest at the start
/// of its own last message.
///
/// They come after the notes that 0.9.2 and older know, which show a note they do not know, and
/// what follows it, as typed text.
pub(super) fn setup_notes(
    v: &Vault,
    context: &AiTurnContext,
    server_id: Option<&str>,
    entries: &[Arc<AiEntry>],
) -> String {
    let settings = v.settings();
    let instructions = bytes_prefix(
        &settings.ai.custom_instructions,
        MAX_CUSTOM_INSTRUCTIONS_BYTES,
    );
    let host = context.host_id.as_deref().and_then(|id| saved_host(v, id));
    let host_notes = tools::host_notes_block(
        host.as_ref().map(|h| h.name),
        host.as_ref()
            .map_or("", |h| bytes_prefix(h.ai_notes, MAX_HOST_AI_NOTES_BYTES)),
    );
    [
        unless_shown(
            entries,
            ENVIRONMENT,
            environment_note(v, context, server_id),
            None,
        ),
        unless_shown(
            entries,
            USER_INSTRUCTIONS,
            tools::user_instructions_block(instructions),
            Some(&tools::user_instructions_block("")),
        ),
        unless_shown(
            entries,
            HOST_NOTES,
            host_notes,
            Some(&tools::host_notes_block(None, "")),
        ),
    ]
    .concat()
}

/// The name of the zone `chrono::Local` takes the date from. On Unix it follows `TZ`, which can also
/// be a rule or a file without a name and which `iana_time_zone` ignores, so the date then goes
/// without a name rather than with the wrong one.
pub(super) fn time_zone() -> Option<String> {
    if cfg!(unix) && std::env::var_os("TZ").is_some() {
        return None;
    }
    iana_time_zone::get_timezone().ok()
}

fn environment_note(v: &Vault, context: &AiTurnContext, server_id: Option<&str>) -> String {
    let host = context.host_id.as_deref().and_then(|id| saved_host(v, id));
    let provider = v.get(&context.provider_id).and_then(Item::as_ai_provider);
    let model = provider.and_then(|p| p.models.iter().find(|m| m.id == context.model_id));
    let target = context.target.as_ref().map(quick_label);
    // A local tab's computer, named like a host, and its shell.
    let local = local_tab(context);
    let local_named = local.map(|l| local_name(&l.device));
    // A WSL distribution's user is its own, which Windows does not know.
    let local_user = local
        .filter(|l| l.kind != Some(LocalShellKind::Wsl))
        .map(|_| hatoba_local::system::default_user());
    let os = hatoba_local::system::os_label();
    let local_session = local.and_then(|l| {
        Some(LocalSession {
            device: &l.device,
            os: &os,
            shell: l.shell.as_deref()?,
            system: match l.kind {
                Some(LocalShellKind::Wsl) => LocalSystem::Wsl,
                Some(
                    LocalShellKind::Powershell | LocalShellKind::Cmd | LocalShellKind::GitBash,
                ) => LocalSystem::Windows,
                Some(LocalShellKind::Unix) | None => LocalSystem::Unix,
            },
        })
    });
    let kind = match (local_session, context.device) {
        (Some(local), _) => SessionKind::Local(local),
        (None, Some(link)) => SessionKind::Device(link.into()),
        (None, None) => SessionKind::Ssh { server_id },
    };
    tools::environment_block(&Environment {
        date: &chrono::Local::now().format("%Y-%m-%d").to_string(),
        time_zone: time_zone().as_deref(),
        model: Model {
            id: &context.model_id,
            name: model.map_or("", |m| m.name.as_str()),
            provider: provider.map_or("", |p| p.name.as_str()),
        },
        host_name: host
            .as_ref()
            .map(|h| h.name)
            .or(target.as_deref())
            .or(local_named.as_deref()),
        host_user: host
            .as_ref()
            .map(|h| h.username)
            .or(context.target.as_ref().map(|t| t.username.as_str()))
            .or(local_user.as_deref()),
        session: context.tab.then_some(Session {
            kind,
            connected: context.connected(),
        }),
    })
}
