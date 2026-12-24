use hatoba_ai::tools::{
    DeviceLink, Environment, LocalSession, MemoryEntry, PermissionMode, PromptContext, PromptModel,
    PromptTools, Session, SessionKind, ToolPlace, ToolSet, builtin_tools, environment_block,
    file_revert_block, host_change_block, host_notes_block, interrupted_block, memory_block,
    model_change_block, permission_mode_block, shell_change_block, system_prompt,
    terminal_change_block, terminal_state_block, user_instructions_block,
};
use insta::{assert_json_snapshot, assert_snapshot};

#[test]
fn builtin_tools_snapshots() {
    let no_terminal_none = ToolSet::default();
    assert_json_snapshot!(
        "builtin_tools_no_terminal_none",
        builtin_tools(&no_terminal_none)
    );

    let no_terminal_all = ToolSet {
        terminal: false,
        web_search: true,
        memory: true,
        place: ToolPlace::Ssh,
    };
    assert_json_snapshot!(
        "builtin_tools_no_terminal_all",
        builtin_tools(&no_terminal_all)
    );

    for place in [
        ToolPlace::Ssh,
        ToolPlace::Local,
        ToolPlace::LocalWindows,
        ToolPlace::Device,
    ] {
        assert_eq!(
            builtin_tools(&ToolSet {
                place,
                ..no_terminal_none
            }),
            builtin_tools(&no_terminal_none)
        );
        assert_eq!(
            builtin_tools(&ToolSet {
                place,
                ..no_terminal_all
            }),
            builtin_tools(&no_terminal_all)
        );
    }

    for (label, place) in PLACES {
        let terminal_only = ToolSet {
            terminal: true,
            web_search: false,
            memory: false,
            place,
        };
        assert_json_snapshot!(
            format!("builtin_tools_{label}_terminal_only"),
            builtin_tools(&terminal_only)
        );

        let all = ToolSet {
            terminal: true,
            web_search: true,
            memory: true,
            place,
        };
        assert_json_snapshot!(format!("builtin_tools_{label}_all"), builtin_tools(&all));
    }
}

const PLACES: [(&str, ToolPlace); 4] = [
    ("ssh", ToolPlace::Ssh),
    ("local", ToolPlace::Local),
    ("local_windows", ToolPlace::LocalWindows),
    ("device", ToolPlace::Device),
];

fn prompt(tools: PromptTools, memory: bool) -> String {
    system_prompt(&PromptContext {
        model: PromptModel {
            id: "claude-opus-5-5",
            name: "Claude Opus 5.5",
            provider: "Anthropic",
        },
        memory,
        tools,
    })
}

#[test]
fn system_prompt_snapshots() {
    for (label, tools) in [
        ("none", PromptTools::None),
        ("side_question", PromptTools::SideQuestion),
    ] {
        assert_snapshot!(format!("system_prompt_{label}"), prompt(tools, false));
        assert_eq!(prompt(tools, true), prompt(tools, false));
    }
    for (memory_label, memory) in [("memory_off", false), ("memory_on", true)] {
        assert_snapshot!(
            format!("system_prompt_no_terminal_{memory_label}"),
            prompt(PromptTools::NoTerminal, memory)
        );
        for (place_label, place) in PLACES {
            assert_snapshot!(
                format!("system_prompt_terminal_{place_label}_{memory_label}"),
                prompt(PromptTools::Terminal(place), memory)
            );
        }
    }
}

#[test]
fn environment_block_snapshots() {
    let local = |shell, os, wsl| {
        SessionKind::Local(LocalSession {
            device: "workstation",
            os,
            shell,
            wsl,
        })
    };
    let ssh = SessionKind::Ssh {
        server_id: Some("SSH-2.0-OpenSSH_9.6p1"),
    };
    let connected = |kind| {
        Some(Session {
            kind,
            connected: true,
        })
    };
    for (label, session) in [
        ("no_terminal", None),
        ("ssh", connected(ssh)),
        (
            "ssh_disconnected",
            Some(Session {
                kind: SessionKind::Ssh { server_id: None },
                connected: false,
            }),
        ),
        ("telnet", connected(SessionKind::Device(DeviceLink::Telnet))),
        ("serial", connected(SessionKind::Device(DeviceLink::Serial))),
        ("local_unix", connected(local("zsh", "macOS", false))),
        ("local_wsl", connected(local("Ubuntu", "Windows", true))),
        (
            "local_windows",
            connected(local("PowerShell", "Windows", false)),
        ),
    ] {
        assert_snapshot!(
            format!("block_environment_{label}"),
            environment_block(&Environment {
                date: "2026-12-24",
                host_name: Some("prod-db"),
                host_user: Some("ops"),
                session,
            })
        );
    }
}

#[test]
fn note_block_snapshots() {
    assert_snapshot!("block_interrupted", interrupted_block());
    assert_snapshot!(
        "block_host_change_named",
        host_change_block("staging-web", "prod-db")
    );
    assert_snapshot!(
        "block_host_change_empty_from",
        host_change_block("", "prod-db")
    );
    assert_snapshot!(
        "block_terminal_change_attached",
        terminal_change_block(true)
    );
    assert_snapshot!(
        "block_terminal_change_detached",
        terminal_change_block(false)
    );
    assert_snapshot!(
        "block_shell_change",
        shell_change_block("Ubuntu", "PowerShell")
    );
    assert_snapshot!(
        "block_model_change",
        model_change_block(
            "Claude Sonnet 5.5 (claude-sonnet-5-5)",
            "Claude Opus 5.5 (claude-opus-5-5)"
        )
    );
    assert_snapshot!(
        "block_file_revert_edited",
        file_revert_block("/etc/nginx/nginx.conf", "toolu_01", "edit_file", false)
    );
    assert_snapshot!(
        "block_file_revert_created",
        file_revert_block("/etc/nginx/new.conf", "toolu_02", "write_file", true)
    );
    assert_snapshot!(
        "block_permission_mode_manual",
        permission_mode_block(PermissionMode::Manual)
    );
    assert_snapshot!(
        "block_permission_mode_auto",
        permission_mode_block(PermissionMode::Auto)
    );
    assert_snapshot!(
        "block_permission_mode_bypass",
        permission_mode_block(PermissionMode::Bypass)
    );
    assert_snapshot!(
        "block_memory",
        memory_block(
            Some("prod-db"),
            &[
                MemoryEntry {
                    name: "Replies language",
                    updated: "",
                    host: None,
                    description: None,
                    content: "Answer in English.",
                },
                MemoryEntry {
                    name: "sudo",
                    updated: "2026-10-03",
                    host: Some("prod-db"),
                    description: None,
                    content: "Uses doas.",
                },
                MemoryEntry {
                    name: "deploy",
                    updated: "2026-11-02",
                    host: Some("prod-db"),
                    description: Some("How prod-db is deployed: services, paths, release steps"),
                    content: "Read on demand.",
                },
            ]
        )
    );
    assert_snapshot!(
        "block_terminal_state_normal",
        terminal_state_block("prod-api", false, "\n\n$ make\nerror: no rule\n\n$   \n\n")
    );
    assert_snapshot!(
        "block_terminal_state_alternate",
        terminal_state_block("prod-api", true, "  ~\n\"x.conf\" 3L")
    );
    assert_snapshot!(
        "block_user_instructions",
        user_instructions_block("Answer in English.\nI use zsh; write <placeholders> for values.")
    );
    assert_snapshot!("block_user_instructions_none", user_instructions_block(""));
    assert_snapshot!(
        "block_host_notes",
        host_notes_block(
            Some("prod-db"),
            "PostgreSQL 16 primary. Never restart postgresql during business hours."
        )
    );
    assert_snapshot!(
        "block_host_notes_none",
        host_notes_block(Some("prod-db"), "")
    );
}
