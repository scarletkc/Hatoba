//! What the review of a sync conflict shows: the fields in which the two versions differ. A secret
//! stays here: its row only says that it differs.

use std::collections::BTreeMap;

use hatoba_core::model::{
    AiChatgptAccount, AiConversation, AiMemory, AiMessage, AiModel, AiModelRef, AiProvider,
    AiSettings, EnvVar, ForwardKind, Group, Host, HostAuth, HostProxy, Item, KnownHost, McpServer,
    McpTransport, PortForward, Proxy, SearchProvider, SerialHost, Settings, Skill, SkillFile,
    Snippet, SshKey, TelnetHost, TerminalSettings,
};
use hatoba_core::sync::{ConflictEntry, Resolution};
use hatoba_core::vault::Vault;
use serde::Serialize;
use zeroize::Zeroizing;

use crate::commands::sync::item_type;
use crate::dto::{
    ConflictField, ConflictFieldName as Field, ConflictResolution, ConflictValue, ConflictView,
};

#[derive(PartialEq)]
struct Row<'a> {
    field: Field,
    shown: Option<ConflictValue>,
    exact: Exact<'a>,
}

/// What a shown value stands for, where two versions can differ and still show the same.
#[derive(PartialEq)]
enum Exact<'a> {
    Shown,
    Id(&'a str),
    List(&'a [String]),
    Model(&'a AiModelRef),
    Models(&'a [AiModel]),
    Secret(&'a str),
    Secrets(&'a BTreeMap<String, Zeroizing<String>>),
}

fn row<'a>(field: Field, shown: Option<ConflictValue>) -> Row<'a> {
    Row {
        field,
        shown,
        exact: Exact::Shown,
    }
}

fn text<'a>(field: Field, value: impl Into<String>) -> Row<'a> {
    let value = value.into();
    row(
        field,
        (!value.is_empty()).then_some(ConflictValue::Text(value)),
    )
}

fn flag<'a>(field: Field, on: bool) -> Row<'a> {
    row(field, Some(ConflictValue::Flag(on)))
}

/// `value` is a string or an enum without data, whose serialized names the interface knows.
fn choice<'a>(field: Field, value: impl Serialize) -> Row<'a> {
    let shown = match serde_json::to_value(value) {
        Ok(serde_json::Value::String(value)) => Some(ConflictValue::Choice(value)),
        _ => None,
    };
    row(field, shown)
}

fn list<'a>(field: Field, items: &'a [String], separator: &str) -> Row<'a> {
    Row {
        exact: Exact::List(items),
        ..text(field, items.join(separator))
    }
}

fn secret(field: Field, value: &str) -> Row<'_> {
    Row {
        exact: Exact::Secret(value),
        ..row(field, None)
    }
}

/// Environment variables or headers: their names show, their values are secrets.
fn secrets(field: Field, map: &BTreeMap<String, Zeroizing<String>>) -> Row<'_> {
    let names: Vec<&str> = map.keys().map(String::as_str).collect();
    Row {
        exact: Exact::Secrets(map),
        ..text(field, names.join(", "))
    }
}

fn reference<'a>(field: Field, id: Option<&'a str>, v: &Vault) -> Row<'a> {
    let Some(id) = id else {
        return row(field, None);
    };
    let shown = v.get(id).map_or(ConflictValue::Deleted, |item| {
        ConflictValue::Text(item.display_name())
    });
    Row {
        exact: Exact::Id(id),
        ..row(field, Some(shown))
    }
}

fn proxy_row<'a>(proxy: &'a HostProxy, v: &Vault) -> Row<'a> {
    match proxy {
        HostProxy::DeviceDefault => choice(Field::Proxy, "device_default"),
        HostProxy::Direct => choice(Field::Proxy, "direct"),
        HostProxy::Proxy { proxy_id } => reference(Field::Proxy, Some(proxy_id), v),
    }
}

fn model_name(model: &AiModel) -> &str {
    if model.name.is_empty() {
        &model.id
    } else {
        &model.name
    }
}

fn model_row<'a>(field: Field, model: Option<&'a AiModelRef>, v: &Vault) -> Row<'a> {
    let Some(model) = model else {
        return row(field, None);
    };
    let AiModelRef {
        provider_id,
        model_id,
    } = model;
    let shown = match v.get(provider_id).and_then(Item::as_ai_provider) {
        Some(provider) => {
            let listed = provider.models.iter().find(|m| m.id == *model_id);
            let name = listed.map_or(model_id.as_str(), model_name);
            ConflictValue::Text(format!("{name} · {}", provider.name))
        }
        None => ConflictValue::Deleted,
    };
    Row {
        exact: Exact::Model(model),
        ..row(field, Some(shown))
    }
}

/// The rows an SSH and a Telnet host both begin with.
fn place_rows<'a>(name: &str, address: &str, port: u16, username: &str) -> [Row<'a>; 4] {
    [
        text(Field::Name, name),
        text(Field::Address, address),
        text(Field::Port, port.to_string()),
        text(Field::Username, username),
    ]
}

/// The rows every kind of host ends with.
fn host_rows<'a>(
    group_id: Option<&'a str>,
    tags: &'a [String],
    favorite: bool,
    (note, ai_notes): (&str, &str),
    v: &Vault,
) -> [Row<'a>; 5] {
    [
        reference(Field::Group, group_id, v),
        list(Field::Tags, tags, ", "),
        flag(Field::Favorite, favorite),
        text(Field::Note, note),
        text(Field::AiNotes, ai_notes),
    ]
}

/// Each value quoted and escaped, so two different lists never read the same.
fn env_summary(env: &[EnvVar]) -> String {
    env.iter()
        .map(|EnvVar { name, value }| format!("{name}={value:?}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Every item type is taken apart without `..`, so a new field doesn't compile until someone
/// decides whether the review shows it. `_` stands for one that it doesn't show: the reason is
/// given unless the field is a time (the review has the time of each edit above its version) or a
/// place in a list's order.
fn rows<'a>(item: &'a Item, v: &Vault) -> Vec<Row<'a>> {
    match item {
        Item::Host(Host {
            name,
            address,
            port,
            username,
            auth,
            group_id,
            tags,
            favorite,
            sort: _,
            jump_host_id,
            proxy,
            note,
            ai_notes,
            updated_at: _,
            env,
        }) => {
            let mut rows = Vec::from(place_rows(name, address, *port, username));
            match auth {
                HostAuth::Password { password } => rows.extend([
                    choice(Field::Auth, "password"),
                    secret(Field::Password, password),
                ]),
                HostAuth::Key { key_id } => rows.extend([
                    choice(Field::Auth, "key"),
                    reference(Field::Key, Some(key_id), v),
                ]),
                HostAuth::Agent => rows.push(choice(Field::Auth, "agent")),
                HostAuth::Ask => rows.push(choice(Field::Auth, "ask")),
            }
            rows.push(reference(Field::JumpHost, jump_host_id.as_deref(), v));
            rows.push(proxy_row(proxy, v));
            rows.extend(host_rows(
                group_id.as_deref(),
                tags,
                *favorite,
                (note, ai_notes),
                v,
            ));
            rows.push(text(Field::Env, env_summary(env)));
            rows
        }
        Item::TelnetHost(TelnetHost {
            name,
            address,
            port,
            username,
            password,
            group_id,
            tags,
            favorite,
            sort: _,
            proxy,
            note,
            ai_notes,
            updated_at: _,
        }) => {
            let mut rows = Vec::from(place_rows(name, address, *port, username));
            rows.push(secret(Field::Password, password));
            rows.push(proxy_row(proxy, v));
            rows.extend(host_rows(
                group_id.as_deref(),
                tags,
                *favorite,
                (note, ai_notes),
                v,
            ));
            rows
        }
        Item::SerialHost(SerialHost {
            name,
            baud_rate,
            data_bits,
            parity,
            stop_bits,
            flow_control,
            group_id,
            tags,
            favorite,
            sort: _,
            note,
            ai_notes,
            updated_at: _,
        }) => {
            let mut rows = vec![
                text(Field::Name, name),
                text(Field::BaudRate, baud_rate.to_string()),
                text(Field::DataBits, data_bits.to_string()),
                choice(Field::Parity, parity),
                text(Field::StopBits, stop_bits.to_string()),
                choice(Field::FlowControl, flow_control),
            ];
            rows.extend(host_rows(
                group_id.as_deref(),
                tags,
                *favorite,
                (note, ai_notes),
                v,
            ));
            rows
        }
        Item::Group(Group {
            name,
            // Nothing in the interface shows or sets it.
            parent_id: _,
            sort: _,
            updated_at: _,
        }) => vec![text(Field::Name, name)],
        // A saved key can only be renamed, and its fingerprint stands for the rest.
        Item::Key(SshKey {
            name,
            algorithm: _,
            private_key: _,
            passphrase: _,
            public_key: _,
            fingerprint,
            comment: _,
            created_at: _,
            updated_at: _,
        }) => vec![
            text(Field::Name, name),
            text(Field::Fingerprint, fingerprint),
        ],
        Item::KnownHost(KnownHost {
            // The review's title.
            host: _,
            port: _,
            // The fingerprint stands for the key.
            key_type: _,
            public_key: _,
            fingerprint,
            first_seen_at: _,
            updated_at: _,
        }) => vec![text(Field::Fingerprint, fingerprint)],
        Item::Forward(PortForward {
            host_id,
            name,
            kind,
            bind_address,
            bind_port,
            dest_host,
            dest_port,
            auto_start,
            updated_at: _,
        }) => {
            let listens = match kind {
                ForwardKind::Local | ForwardKind::Dynamic => Field::LocalAddress,
                ForwardKind::Remote => Field::ServerAddress,
            };
            let port = dest_port.map(|port| format!(":{port}")).unwrap_or_default();
            let destination = format!("{}{port}", dest_host.as_deref().unwrap_or_default());
            vec![
                reference(Field::Host, Some(host_id), v),
                text(Field::Name, name),
                choice(Field::ForwardKind, kind),
                text(listens, format!("{bind_address}:{bind_port}")),
                text(Field::Destination, destination),
                flag(Field::AutoStart, *auto_start),
            ]
        }
        Item::Snippet(Snippet {
            name,
            command,
            tags,
            updated_at: _,
        }) => vec![
            text(Field::Name, name),
            text(Field::Command, command),
            list(Field::Tags, tags, ", "),
        ],
        Item::Proxy(Proxy {
            name,
            kind,
            address,
            port,
            username,
            password,
            updated_at: _,
        }) => {
            let mut rows = Vec::from(place_rows(name, address, *port, username));
            rows.insert(1, choice(Field::ProxyKind, kind));
            rows.push(secret(Field::Password, password));
            rows
        }
        Item::AiProvider(AiProvider {
            name,
            protocol,
            base_url,
            api_key,
            auth_header,
            models,
            chatgpt,
            updated_at: _,
        }) => {
            let account = chatgpt.as_ref().map(|account| {
                let AiChatgptAccount {
                    // How this app is registered with OpenAI for the account.
                    client_id: _,
                    subject: _,
                    email,
                } = account;
                email.as_str()
            });
            let names: Vec<&str> = models.iter().map(model_name).collect();
            vec![
                text(Field::Name, name),
                text(Field::ChatgptAccount, account.unwrap_or_default()),
                choice(Field::Protocol, protocol),
                text(Field::BaseUrl, base_url),
                secret(Field::ApiKey, api_key),
                choice(Field::AuthHeader, auth_header),
                Row {
                    exact: Exact::Models(models),
                    ..text(Field::Models, names.join(", "))
                },
            ]
        }
        Item::SearchProvider(SearchProvider {
            // The review's title.
            kind: _,
            base_url,
            api_key,
            updated_at: _,
        }) => vec![
            text(Field::InstanceUrl, base_url.as_deref().unwrap_or_default()),
            secret(Field::ApiKey, api_key),
        ],
        Item::AiConversation(AiConversation {
            title,
            // These follow the tab each message was sent from; nobody sets them.
            host_id: _,
            quick_target: _,
            origin: _,
            local: _,
            pinned,
            // Moves when the conversation is compacted.
            context_start: _,
            effort,
            created_at: _,
            updated_at: _,
        }) => vec![
            text(Field::Title, title),
            flag(Field::Pinned, *pinned),
            choice(Field::Effort, effort.map_or("default", |e| e.as_str())),
        ],
        // Written once, so two versions never differ.
        Item::AiMessage(AiMessage {
            conversation_id: _,
            entry_id: _,
            part: _,
            part_count: _,
            data: _,
            updated_at: _,
        }) => Vec::new(),
        Item::Skill(Skill {
            name,
            description,
            // Kept for export; nothing in the interface shows it.
            frontmatter: _,
            enabled,
            updated_at: _,
        }) => vec![
            text(Field::Name, name),
            text(Field::Description, description),
            flag(Field::Enabled, *enabled),
        ],
        Item::SkillFile(SkillFile {
            // In the review's title (`item_name`).
            skill_id: _,
            path,
            content,
            updated_at: _,
        }) => vec![text(Field::Path, path), text(Field::Content, content)],
        Item::McpServer(McpServer {
            name,
            transport,
            always_ask,
            updated_at: _,
        }) => {
            let mut rows = vec![
                text(Field::Name, name),
                choice(Field::Transport, transport.kind_str()),
            ];
            match transport {
                McpTransport::Stdio { command, args, env } => rows.extend([
                    text(Field::Command, command),
                    list(Field::Arguments, args, " "),
                    secrets(Field::Env, env),
                ]),
                McpTransport::Http { url, headers } => {
                    rows.extend([text(Field::Url, url), secrets(Field::Headers, headers)]);
                }
            }
            rows.push(flag(Field::AlwaysAsk, *always_ask));
            rows
        }
        Item::AiMemory(AiMemory {
            name,
            description,
            content,
            host_id,
            local,
            updated_at: _,
        }) => vec![
            text(Field::Name, name),
            match (host_id, local) {
                (Some(host_id), _) => reference(Field::Scope, Some(host_id), v),
                (None, Some(computer)) => text(Field::Scope, computer),
                (None, None) => choice(Field::Scope, "global"),
            },
            text(
                Field::Description,
                description.as_deref().unwrap_or_default(),
            ),
            text(Field::Content, content),
        ],
        Item::Settings(Settings {
            terminal,
            ai,
            updated_at: _,
        }) => {
            let mut rows = terminal_rows(terminal);
            rows.extend(ai_rows(ai, v));
            rows
        }
    }
}

fn terminal_rows(settings: &TerminalSettings) -> Vec<Row<'_>> {
    let TerminalSettings {
        font_family,
        font_size,
        theme,
        dark_scheme,
        light_scheme,
        cursor_style,
        scrollback,
        right_click,
        // These two are read below with their defaults: one never set shows what it reads as.
        confirm_multiline_paste: _,
        suggest_commands: _,
    } = settings;
    let scheme = |field, id: &Option<String>| choice(field, id.as_deref().unwrap_or_default());
    vec![
        text(Field::FontFamily, font_family),
        text(Field::FontSize, font_size.to_string()),
        choice(Field::CursorStyle, cursor_style),
        choice(Field::TerminalColors, theme),
        scheme(Field::DarkScheme, dark_scheme),
        scheme(Field::LightScheme, light_scheme),
        // Its default is not the same on every system, so one never set is not this one's default.
        match right_click {
            Some(value) => choice(Field::RightClick, value),
            None => choice(Field::RightClick, "device_default"),
        },
        flag(
            Field::ConfirmMultilinePaste,
            settings.confirm_multiline_paste(),
        ),
        flag(Field::SuggestCommands, settings.suggest_commands()),
        text(Field::Scrollback, scrollback.to_string()),
    ]
}

fn ai_rows<'a>(settings: &'a AiSettings, v: &Vault) -> Vec<Row<'a>> {
    let AiSettings {
        default_model,
        default_effort,
        search_provider_id,
        native_search,
        builtin_skill_enabled,
        custom_instructions,
        send_terminal_screen,
        judge_model,
        quick_model,
        memory,
        text_size,
        auto_compact_limit,
    } = settings;
    // One setting in the interface.
    let search = match search_provider_id {
        Some(id) => match v.get(id).and_then(Item::as_search_provider) {
            Some(provider) => Row {
                exact: Exact::Id(id),
                ..choice(Field::SearchProvider, provider.kind)
            },
            None => reference(Field::SearchProvider, Some(id), v),
        },
        None if *native_search => choice(Field::SearchProvider, "native"),
        None => choice(Field::SearchProvider, "none"),
    };
    vec![
        model_row(Field::DefaultModel, default_model.as_ref(), v),
        choice(
            Field::DefaultEffort,
            default_effort.map_or("default", |e| e.as_str()),
        ),
        match quick_model {
            Some(_) => model_row(Field::QuickModel, quick_model.as_ref(), v),
            None => choice(Field::QuickModel, "conversation"),
        },
        choice(
            Field::AutoCompactLimit,
            auto_compact_limit.map_or_else(|| "auto".to_owned(), |tokens| tokens.to_string()),
        ),
        search,
        text(Field::CustomInstructions, custom_instructions),
        flag(Field::SendTerminalScreen, *send_terminal_screen),
        flag(Field::Memory, *memory),
        flag(Field::BuiltinSkill, *builtin_skill_enabled),
        model_row(Field::JudgeModel, judge_model.as_ref(), v),
        text(Field::AiTextSize, text_size.to_string()),
    ]
}

fn differing(local: &[Row<'_>], remote: &[Row<'_>]) -> Vec<ConflictField> {
    let shown = |row: Option<&Row<'_>>| row.and_then(|row| row.shown.clone());
    let mut fields: Vec<ConflictField> = Vec::new();
    for field in local.iter().chain(remote).map(|row| row.field) {
        if fields.iter().any(|f| f.field == field) {
            continue;
        }
        let l = local.iter().find(|row| row.field == field);
        let r = remote.iter().find(|row| row.field == field);
        let differs = match (l, r) {
            (Some(l), Some(r)) => l != r,
            // Only one version has the field, such as the password of a host that now signs in with
            // a key: a secret of that version alone is nothing to compare.
            (one, other) => shown(one.or(other)).is_some(),
        };
        if differs {
            fields.push(ConflictField {
                field,
                local: shown(l),
                remote: shown(r),
            });
        }
    }
    fields
}

fn item_name(item: &Item, v: &Vault) -> String {
    match item {
        // Every skill has a `SKILL.md`.
        Item::SkillFile(file) => match v.get(&file.skill_id) {
            Some(skill) => format!("{}/{}", skill.display_name(), file.path),
            None => file.path.clone(),
        },
        item => item.display_name(),
    }
}

pub fn conflict_view(c: &ConflictEntry, v: &Vault) -> ConflictView {
    let local = c.local.as_ref().map(|item| rows(item, v));
    let remote = c.remote.as_ref().map(|item| rows(item, v));
    let mut fields = Vec::new();
    if c.local_deleted != c.remote_deleted {
        let state = |deleted: bool| {
            let state = if deleted { "deleted" } else { "modified" };
            Some(ConflictValue::Choice(state.to_owned()))
        };
        fields.push(ConflictField {
            field: Field::State,
            local: state(c.local_deleted),
            remote: state(c.remote_deleted),
        });
    }
    fields.extend(differing(
        &local.unwrap_or_default(),
        &remote.unwrap_or_default(),
    ));
    if fields.is_empty() {
        fields.push(ConflictField {
            field: Field::Other,
            local: None,
            remote: None,
        });
    }
    let item = c.local.as_ref().or(c.remote.as_ref());
    ConflictView {
        id: c.id,
        item_id: c.item_id.clone(),
        item_type: item_type(item),
        item_name: item.map_or_else(|| c.item_id.clone(), |item| item_name(item, v)),
        resolution: match c.resolution {
            Resolution::LocalWins if c.remote_deleted => ConflictResolution::ModifiedWon,
            Resolution::RemoteWins if c.local_deleted => ConflictResolution::ModifiedWon,
            Resolution::LocalWins => ConflictResolution::LocalWon,
            Resolution::RemoteWins => ConflictResolution::RemoteWon,
            Resolution::LocalWinsRemoteCopied | Resolution::RemoteWinsLocalCopied => {
                ConflictResolution::KeptBoth
            }
        },
        local_updated_at: c.local_updated_at,
        remote_updated_at: c.remote_updated_at,
        local_deleted: c.local_deleted,
        remote_deleted: c.remote_deleted,
        fields,
        created_at: c.created_at,
    }
}

#[cfg(test)]
mod tests {
    use hatoba_core::KdfParams;
    use hatoba_core::model::{AiEffort, RightClick, SearchKind, ThemeMode};

    use super::*;

    fn vault() -> Vault {
        let mut v = Vault::open_in_memory().unwrap();
        v.create_with_params(&hatoba_core::new_id(), KdfParams::for_tests())
            .unwrap();
        v
    }

    fn view(v: &Vault, local: Item, remote: Item) -> ConflictView {
        let entry = ConflictEntry {
            id: 1,
            item_id: "i".into(),
            resolution: Resolution::RemoteWins,
            local: Some(local),
            remote: Some(remote),
            local_deleted: false,
            remote_deleted: false,
            local_updated_at: Some(1),
            remote_updated_at: Some(2),
            created_at: 3,
            reviewed: false,
        };
        conflict_view(&entry, v)
    }

    type Shown = (Field, Option<ConflictValue>, Option<ConflictValue>);

    fn shown(v: &Vault, local: Item, remote: Item) -> Vec<Shown> {
        view(v, local, remote)
            .fields
            .into_iter()
            .map(|f| (f.field, f.local, f.remote))
            .collect()
    }

    fn word(value: &str) -> Option<ConflictValue> {
        Some(ConflictValue::Text(value.to_owned()))
    }

    fn named(value: &str) -> Option<ConflictValue> {
        Some(ConflictValue::Choice(value.to_owned()))
    }

    fn host(edit: impl FnOnce(&mut Host)) -> Item {
        let mut host = Host::default();
        edit(&mut host);
        Item::Host(host)
    }

    fn settings(edit: impl FnOnce(&mut Settings)) -> Item {
        let mut settings = Settings::default();
        edit(&mut settings);
        Item::Settings(settings)
    }

    fn mcp(transport: McpTransport) -> Item {
        Item::McpServer(McpServer {
            transport,
            ..McpServer::default()
        })
    }

    fn values(value: &str) -> BTreeMap<String, Zeroizing<String>> {
        BTreeMap::from([("TOKEN".to_owned(), Zeroizing::new(value.to_owned()))])
    }

    #[test]
    fn a_right_click_never_set_differs_from_this_systems_default() {
        let set = RightClick::platform_default();
        assert_eq!(
            shown(
                &vault(),
                settings(|s| s.terminal.right_click = Some(set)),
                settings(|_| ()),
            ),
            [(
                Field::RightClick,
                choice(Field::RightClick, set).shown,
                named("device_default"),
            )]
        );
    }

    #[test]
    fn a_quick_model_never_set_is_the_conversations() {
        let model = AiModelRef {
            provider_id: "gone".into(),
            model_id: "small".into(),
        };
        assert_eq!(
            shown(
                &vault(),
                settings(|_| ()),
                settings(|s| s.ai.quick_model = Some(model)),
            ),
            [(
                Field::QuickModel,
                named("conversation"),
                Some(ConflictValue::Deleted),
            )]
        );
    }

    #[test]
    fn forwards_hosts_settings_and_skill_files_show_what_differs() {
        let mut v = vault();
        let provider = v
            .put(
                None,
                Item::SearchProvider(SearchProvider {
                    kind: SearchKind::Tavily,
                    ..SearchProvider::default()
                }),
            )
            .unwrap();
        let on = Some(ConflictValue::Flag(true));
        let off = Some(ConflictValue::Flag(false));

        assert_eq!(
            shown(
                &v,
                Item::Forward(PortForward::default()),
                Item::Forward(PortForward {
                    host_id: "gone".into(),
                    name: "db".into(),
                    kind: ForwardKind::Remote,
                    bind_address: "localhost".into(),
                    bind_port: 8080,
                    dest_host: Some("10.0.0.5".into()),
                    dest_port: Some(5432),
                    auto_start: true,
                    updated_at: 1,
                }),
            )
            .into_iter()
            .map(|(field, _, remote)| (field, remote))
            .collect::<Vec<_>>(),
            [
                (Field::Host, Some(ConflictValue::Deleted)),
                (Field::Name, word("db")),
                (Field::ForwardKind, named("remote")),
                (Field::LocalAddress, None),
                (Field::Destination, word("10.0.0.5:5432")),
                (Field::AutoStart, on.clone()),
                (Field::ServerAddress, word("localhost:8080")),
            ]
        );
        assert_eq!(
            shown(
                &v,
                host(|_| ()),
                host(|h| {
                    h.favorite = true;
                    h.group_id = Some("gone".into());
                })
            ),
            [
                (Field::Group, None, Some(ConflictValue::Deleted)),
                (Field::Favorite, off.clone(), on.clone()),
            ]
        );
        assert_eq!(
            shown(
                &v,
                settings(|_| ()),
                settings(|s| {
                    s.terminal.theme = ThemeMode::Light;
                    s.ai.default_effort = Some(AiEffort::High);
                    s.ai.auto_compact_limit = Some(200_000);
                    s.ai.search_provider_id = Some(provider);
                    s.ai.memory = !s.ai.memory;
                })
            )
            .into_iter()
            .map(|(field, _, remote)| (field, remote))
            .collect::<Vec<_>>(),
            [
                (Field::TerminalColors, named("light")),
                (Field::DefaultEffort, named("high")),
                (Field::AutoCompactLimit, named("200000")),
                (Field::SearchProvider, named("tavily")),
                (
                    Field::Memory,
                    Some(ConflictValue::Flag(!AiSettings::default().memory))
                ),
            ]
        );
        assert_eq!(
            shown(
                &v,
                Item::SkillFile(SkillFile::default()),
                Item::SkillFile(SkillFile {
                    content: "body".into(),
                    ..SkillFile::default()
                })
            ),
            [(Field::Content, None, word("body"))]
        );
    }

    #[test]
    fn a_secret_that_differs_says_so_without_its_value() {
        const OLD: &str = "old-secret";
        const NEW: &str = "new-secret";
        fn both(item: impl Fn(&str) -> Item) -> (Item, Item, Item) {
            (item(OLD), item(OLD), item(NEW))
        }
        let secret = |value: &str| Zeroizing::new(value.to_owned());
        let names = word("TOKEN");
        let cases = [
            (
                both(|s| host(|h| h.auth = HostAuth::password(s))),
                (Field::Password, None),
            ),
            (
                both(|s| {
                    Item::TelnetHost(TelnetHost {
                        password: secret(s),
                        ..TelnetHost::default()
                    })
                }),
                (Field::Password, None),
            ),
            (
                both(|s| {
                    Item::Proxy(Proxy {
                        password: secret(s),
                        ..Proxy::default()
                    })
                }),
                (Field::Password, None),
            ),
            (
                both(|s| {
                    Item::AiProvider(AiProvider {
                        api_key: secret(s),
                        ..AiProvider::default()
                    })
                }),
                (Field::ApiKey, None),
            ),
            (
                both(|s| {
                    Item::SearchProvider(SearchProvider {
                        api_key: secret(s),
                        ..SearchProvider::default()
                    })
                }),
                (Field::ApiKey, None),
            ),
            (
                both(|s| {
                    mcp(McpTransport::Stdio {
                        command: "run".into(),
                        args: Vec::new(),
                        env: values(s),
                    })
                }),
                (Field::Env, names.clone()),
            ),
            (
                both(|s| {
                    mcp(McpTransport::Http {
                        url: "https://mcp.example.com".into(),
                        headers: values(s),
                    })
                }),
                (Field::Headers, names),
            ),
        ];
        let v = vault();
        for ((old, same, new), (field, value)) in cases {
            assert_eq!(
                shown(&v, old.clone(), same),
                [(Field::Other, None, None)],
                "{field:?} is equal"
            );
            let view = view(&v, old, new);
            let json = serde_json::to_string(&view).unwrap();
            assert!(!json.contains(OLD) && !json.contains(NEW), "{json}");
            let [row] = &view.fields[..] else {
                panic!("{field:?}: {json}");
            };
            assert_eq!(
                (row.field, &row.local, &row.remote),
                (field, &value, &value)
            );
        }
        // Only one version has a password: the way each signs in is what differs.
        assert_eq!(
            shown(
                &v,
                host(|h| h.auth = HostAuth::password(OLD)),
                host(|h| h.auth = HostAuth::Ask)
            ),
            [(Field::Auth, named("password"), named("ask"))]
        );
    }

    #[test]
    fn references_compare_the_chosen_item_not_its_name() {
        // Two items can share a name, and every deleted one reads alike.
        let mut v = vault();
        let mut saved = |item: &Item| v.put(None, item.clone()).unwrap();
        let bastion = host(|h| h.name = "Same".into());
        let proxy = Item::Proxy(Proxy {
            name: "Same".into(),
            ..Proxy::default()
        });
        let (host_a, host_b) = (saved(&bastion), saved(&bastion));
        let (proxy_a, proxy_b) = (saved(&proxy), saved(&proxy));

        let behind = |id: &str| host(|h| h.jump_host_id = Some(id.to_owned()));
        let via = |id: &str| {
            host(|h| {
                h.proxy = HostProxy::Proxy {
                    proxy_id: id.to_owned(),
                };
            })
        };
        let gone = || Some(ConflictValue::Deleted);
        let same = [(Field::Other, None, None)];
        assert_eq!(
            shown(&v, behind(&host_a), behind(&host_b)),
            [(Field::JumpHost, word("Same"), word("Same"))]
        );
        assert_eq!(
            shown(&v, behind("gone"), behind("also-gone")),
            [(Field::JumpHost, gone(), gone())]
        );
        assert_eq!(
            shown(&v, behind("gone"), host(|_| ())),
            [(Field::JumpHost, gone(), None)]
        );
        assert_eq!(shown(&v, behind(&host_a), behind(&host_a)), same);
        assert_eq!(
            shown(&v, via(&proxy_a), via(&proxy_b)),
            [(Field::Proxy, word("Same"), word("Same"))]
        );
        assert_eq!(
            shown(&v, via(&proxy_a), host(|_| ())),
            [(Field::Proxy, word("Same"), named("device_default"))]
        );
        assert_eq!(shown(&v, via("gone"), via("gone")), same);
    }

    #[test]
    fn env_conflicts_show_even_when_the_values_look_alike() {
        // One variable whose value holds ", B=" is not the same as two variables.
        assert_eq!(
            shown(
                &vault(),
                host(|h| h.env = vec![EnvVar::new("A", "x, B=y")]),
                host(|h| h.env = vec![EnvVar::new("A", "x"), EnvVar::new("B", "y")]),
            ),
            [(Field::Env, word(r#"A="x, B=y""#), word(r#"A="x", B="y""#))]
        );
    }
}
