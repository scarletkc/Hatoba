use hatoba_assistant::ai::memory;
use hatoba_cli::protocol::AuthKind;
use hatoba_core::KdfParams;
use hatoba_core::model::{Group, Host, HostProxy, KeyAlgorithm, SerialHost, SshKey, TelnetHost};
use hatoba_core::vault::Vault;
use zeroize::Zeroizing;

use super::exec::pass_stdin;
#[cfg(unix)]
use super::server::peer_uid;
use super::transfer::join_remote;
use super::*;

fn vault() -> Vault {
    let mut vault = Vault::open_in_memory().unwrap();
    vault
        .create_with_params(&hatoba_core::new_id(), KdfParams::for_tests())
        .unwrap();
    vault
}

fn host(name: &str, auth: HostAuth) -> Host {
    Host {
        name: name.to_owned(),
        address: format!("{}.internal", name.to_lowercase().replace(' ', "-")),
        port: 22,
        username: "deploy".to_owned(),
        auth,
        proxy: HostProxy::Direct,
        ..Host::default()
    }
}

#[test]
fn hosts_are_found_by_id_or_by_name() {
    let mut v = vault();
    let db = v
        .put(None, Item::Host(host("db", HostAuth::Agent)))
        .unwrap();
    let web = v
        .put(None, Item::Host(host("My Server", HostAuth::Agent)))
        .unwrap();
    assert_eq!(find_host(&v, &db).unwrap().0, db);
    assert_eq!(find_host(&v, "db").unwrap().0, db);
    assert_eq!(find_host(&v, " my server ").unwrap().0, web);

    let missing = find_host(&v, "nope").unwrap_err();
    assert!(missing.contains("hatoba hosts"), "{missing}");

    let twin = v
        .put(None, Item::Host(host("DB", HostAuth::Agent)))
        .unwrap();
    let both = find_host(&v, "db").unwrap_err();
    assert!(both.contains(&db) && both.contains(&twin), "{both}");
    assert_eq!(find_host(&v, &twin).unwrap().0, twin);
}

#[test]
fn a_telnet_or_serial_host_is_left_out_and_named_as_one() {
    let mut v = vault();
    let switch = v
        .put(
            None,
            Item::TelnetHost(TelnetHost {
                name: "Core Switch".to_owned(),
                address: "10.0.0.2".to_owned(),
                ..TelnetHost::default()
            }),
        )
        .unwrap();
    assert!(host_list(&v).is_empty());
    for wanted in [switch.as_str(), "core switch"] {
        let error = find_host(&v, wanted).unwrap_err();
        assert!(
            error.contains("is a Telnet host") && error.contains("Run hatoba Core Switch to open"),
            "{error}"
        );
    }
    v.put(
        None,
        Item::SerialHost(SerialHost {
            name: "Rack Console".to_owned(),
            ..SerialHost::default()
        }),
    )
    .unwrap();
    assert!(host_list(&v).is_empty());
    let error = find_host(&v, "rack console").unwrap_err();
    assert!(error.contains("is a serial host"), "{error}");
    let ssh = v
        .put(None, Item::Host(host("core switch", HostAuth::Agent)))
        .unwrap();
    assert_eq!(find_host(&v, "Core Switch").unwrap().0, ssh);
}

#[test]
fn the_host_list_names_groups_and_jump_hosts_and_holds_no_secret() {
    let mut v = vault();
    let key = v
        .put(
            None,
            Item::Key(SshKey {
                name: "deploy key".into(),
                algorithm: KeyAlgorithm::Ed25519,
                private_key: Zeroizing::new("PRIVATE-KEY-SECRET".into()),
                passphrase: Some(Zeroizing::new("PASSPHRASE-SECRET".into())),
                public_key: "ssh-ed25519 AAAA".into(),
                fingerprint: "SHA256:x".into(),
                comment: String::new(),
                created_at: 0,
                updated_at: 0,
            }),
        )
        .unwrap();
    let group = v
        .put(
            None,
            Item::Group(Group {
                name: "Production".into(),
                ..Group::default()
            }),
        )
        .unwrap();
    let password = HostAuth::Password {
        password: Zeroizing::new("PASSWORD-SECRET".into()),
    };
    let bastion = v.put(None, Item::Host(host("bastion", password))).unwrap();
    let mut app = host("app", HostAuth::Key { key_id: key });
    app.group_id = Some(group);
    app.jump_host_id = Some(bastion);
    app.ai_notes = "Logs are in /var/log/app.".into();
    v.put(None, Item::Host(app)).unwrap();
    let empty = HostAuth::Password {
        password: Zeroizing::new(String::new()),
    };
    v.put(None, Item::Host(host("Zeta", empty))).unwrap();

    let hosts = host_list(&v);
    let names: Vec<&str> = hosts.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, ["app", "bastion", "Zeta"]);
    assert_eq!(hosts[0].auth, AuthKind::Key);
    assert_eq!(hosts[0].group.as_deref(), Some("Production"));
    assert_eq!(hosts[0].jump.as_deref(), Some("bastion"));
    assert_eq!(hosts[0].ai_notes, "Logs are in /var/log/app.");
    assert_eq!(hosts[1].auth, AuthKind::Password);
    assert_eq!(hosts[2].auth, AuthKind::Ask);

    let json = serde_json::to_string(&hosts).unwrap();
    for secret in ["PRIVATE-KEY-SECRET", "PASSPHRASE-SECRET", "PASSWORD-SECRET"] {
        assert!(!json.contains(secret), "{json}");
    }
}

#[test]
fn a_missing_password_says_how_to_give_it() {
    let mut v = vault();
    let id = v.put(None, Item::Host(host("db", HostAuth::Ask))).unwrap();
    let db = v.get(&id).and_then(Item::as_host).cloned().unwrap();
    let error = ssh::build_config(&v, &db, Some(&id), Some(&Overrides::default()))
        .err()
        .unwrap();
    let message = config_error(&error, "db");
    assert!(message.starts_with("db has no saved password") && message.contains("--no-prompt"));
    let asking = Overrides {
        ask_password: true,
        ..Overrides::default()
    };
    let cfg = ssh::build_config(&v, &db, Some(&id), Some(&asking)).unwrap();
    assert!(matches!(cfg.auth, hatoba_ssh::AuthMethod::Ask));

    assert_eq!(config_error(&AppError::locked(), "db"), LOCKED);
}

#[test]
fn memory_commands_follow_the_memory_tools_rules() {
    use hatoba_ai::entry::ToolStatus;
    use hatoba_ai::tools::MemoryAction::{Delete, Edit, Read, Save};
    use hatoba_ai::tools::{MemoryAction, MemoryArgs, MemoryScope};
    use hatoba_core::model::SETTINGS_ID;

    let mut v = vault();
    let db = v
        .put(None, Item::Host(host("db", HostAuth::Agent)))
        .unwrap();
    v.put(
        None,
        Item::TelnetHost(TelnetHost {
            name: "Core Switch".to_owned(),
            address: "10.0.0.2".to_owned(),
            ..TelnetHost::default()
        }),
    )
    .unwrap();

    assert_eq!(
        memories::list(&v, "db", false).unwrap(),
        memories::Listing {
            text: String::new(),
            notice: Some("no memories of db are saved in Hatoba yet".into()),
        }
    );
    assert_eq!(
        memories::list(&v, "db", true).unwrap(),
        memories::Listing {
            text: "[]\n".into(),
            notice: None,
        }
    );

    let global = MemoryArgs {
        content: Some("Chinese.".into()),
        ..MemoryArgs::new(Save, MemoryScope::Global, "reply language")
    };
    assert_eq!(memory::run(&mut v, None, &global).0, ToolStatus::Ok);

    let on_host =
        |action: MemoryAction, name: &str| MemoryArgs::new(action, MemoryScope::Host, name);
    let mut change = |host: &str, action, name: &str, content: Option<&str>| {
        let args = MemoryArgs {
            content: content.map(str::to_owned),
            ..on_host(action, name)
        };
        memories::run(&mut v, host, args)
    };
    assert_eq!(
        change("DB", Save, "sudo use", Some("Uses doas.")).unwrap(),
        "Saved the host memory \"sudo use\" of db."
    );
    change(&db, Save, "sudo use", Some("Uses doas,\n\nnot sudo.")).unwrap();
    assert_eq!(
        change("db", Save, "empty", Some(" ")).unwrap_err(),
        "The memory is empty. To remove a memory, delete it."
    );
    assert!(
        change("nope", Save, "x", Some("y"))
            .unwrap_err()
            .contains("no saved host is named nope")
    );
    assert!(
        change("core switch", Save, "x", Some("y"))
            .unwrap_err()
            .contains("is a Telnet host")
    );
    assert_eq!(
        change("db", Delete, "reply language", None).unwrap_err(),
        "There is no host memory named \"reply language\" of db. The host memories of db: \
         \"sudo use\"."
    );
    assert_eq!(
        change("db", Read, "reply language", None).unwrap_err(),
        "There is no host memory named \"reply language\" of db. The host memories of db: \
         \"sudo use\"."
    );
    assert_eq!(
        change("db", Read, "sudo use", None).unwrap(),
        "Uses doas,\n\nnot sudo."
    );

    let stored: Vec<(String, Option<String>)> = v
        .ai_memories()
        .into_iter()
        .map(|(_, m)| (m.name, m.host_id))
        .collect();
    assert_eq!(
        stored,
        [
            ("reply language".into(), None),
            ("sudo use".into(), Some(db.clone()))
        ]
    );

    let day = memory::listed(&v, &memory::Scope::Host(db.clone()))[0]
        .updated
        .clone();
    assert_eq!(day.len(), 10, "{day}");
    assert_eq!(
        memories::list(&v, "db", false).unwrap(),
        memories::Listing {
            text: format!("sudo use ({day})\n  Uses doas,\n\n  not sudo.\n"),
            notice: None,
        }
    );
    let json: serde_json::Value =
        serde_json::from_str(&memories::list(&v, "db", true).unwrap().text).unwrap();
    assert_eq!(
        json,
        serde_json::json!([
            {
                "name": "sudo use",
                "updated": day,
                "content": "Uses doas,\n\nnot sudo.",
            },
        ])
    );

    // A memory with a description is listed by it, marked, and read when needed.
    let deploy = |v: &mut _| {
        let args = MemoryArgs {
            description: Some("How db is deployed".to_owned()),
            content: Some("Pull.\nRestart.".to_owned()),
            ..on_host(Save, "deploy")
        };
        memories::run(v, "db", args)
    };
    deploy(&mut v).unwrap();
    assert_eq!(
        memories::list(&v, "db", false).unwrap(),
        memories::Listing {
            text: format!(
                "sudo use ({day})\n  Uses doas,\n\n  not sudo.\n\ndeploy ({day}, read when \
                 needed)\n  How db is deployed\n"
            ),
            notice: Some(
                "For the text of a memory marked read when needed: hatoba memory read --host \
                 <host> <name>"
                    .into()
            ),
        }
    );
    let listing = memories::list(&v, "db", true).unwrap();
    assert!(
        listing
            .notice
            .unwrap()
            .ends_with("hatoba memory read --host <host> <name>")
    );
    let json: serde_json::Value = serde_json::from_str(&listing.text).unwrap();
    assert_eq!(
        json[1],
        serde_json::json!({
            "name": "deploy",
            "updated": day,
            "description": "How db is deployed",
        })
    );
    assert_eq!(
        memories::run(&mut v, "db", on_host(Read, "deploy")).unwrap(),
        "Pull.\nRestart."
    );

    // An edit changes the text, the description, or both, and keeps the rest.
    let edit = MemoryArgs {
        old_string: Some("Restart.".into()),
        new_string: Some("Restart caddy.".into()),
        ..on_host(Edit, "deploy")
    };
    assert_eq!(
        memories::run(&mut v, "db", edit).unwrap(),
        "Edited the host memory \"deploy\" of db."
    );
    let describe = MemoryArgs {
        description: Some("Release steps".into()),
        ..on_host(Edit, "deploy")
    };
    memories::run(&mut v, "db", describe).unwrap();
    let deployed = &memory::listed(&v, &memory::Scope::Host(db.clone()))[1];
    assert_eq!(deployed.description.as_deref(), Some("Release steps"));
    assert_eq!(
        memories::run(&mut v, "db", on_host(Read, "deploy")).unwrap(),
        "Pull.\nRestart caddy."
    );
    assert_eq!(
        memories::run(&mut v, "db", on_host(Edit, "reply language")).unwrap_err(),
        memories::run(&mut v, "db", on_host(Read, "reply language")).unwrap_err()
    );
    // A program reaches only a host's memories, whatever the scope it asks for.
    let global_edit = MemoryArgs {
        scope: MemoryScope::Global,
        old_string: Some("Chinese".into()),
        new_string: Some("English".into()),
        ..on_host(Edit, "reply language")
    };
    assert!(
        memories::run(&mut v, "db", global_edit)
            .unwrap_err()
            .starts_with("There is no host memory named \"reply language\" of db.")
    );
    assert_eq!(v.ai_memories()[0].1.content, "Chinese.");

    assert_eq!(
        memories::run(&mut v, "db", on_host(Delete, "deploy")).unwrap(),
        "Deleted the host memory \"deploy\" of db."
    );

    assert_eq!(
        memories::run(&mut v, "db", on_host(Delete, "sudo use")).unwrap(),
        "Deleted the host memory \"sudo use\" of db."
    );
    assert_eq!(v.ai_memories().len(), 1);

    let mut settings = v.settings();
    settings.ai.memory = false;
    v.put(Some(SETTINGS_ID), Item::Settings(settings)).unwrap();
    assert_eq!(memories::list(&v, "db", true).unwrap_err(), memory::OFF);
    let save = MemoryArgs {
        content: Some("y".into()),
        ..on_host(Save, "x")
    };
    assert_eq!(memories::run(&mut v, "db", save).unwrap_err(), memory::OFF);
    assert_eq!(v.ai_memories().len(), 1);
}

#[test]
fn remote_paths_join_with_one_slash() {
    assert_eq!(join_remote("/home/me", "a.txt"), "/home/me/a.txt");
    assert_eq!(join_remote("/tmp/", "a.txt"), "/tmp/a.txt");
}

#[test]
fn a_sudo_password_is_kept_for_its_host_until_unused_for_15_minutes() {
    let cli = CliAccess::default();
    cli.keep_sudo("h1\nv1".into(), Zeroizing::new("pw".into()));
    assert_eq!(
        cli.kept_sudo("h1\nv1").as_deref().map(String::as_str),
        Some("pw")
    );
    assert!(cli.kept_sudo("h1\nv2").is_none());
    cli.sudo.lock_unpoisoned().get_mut("h1\nv1").unwrap().used = SystemTime::now() - SUDO_KEPT;
    assert!(cli.kept_sudo("h1\nv1").is_none());
    assert_eq!(detail(true, "ls".into()), "sudo ls");
    assert_eq!(detail(false, "ls".into()), "ls");
}

#[test]
fn requests_for_one_host_find_its_sudo_password_one_at_a_time() {
    let cli = CliAccess::default();
    let first = cli.sudo_turn("h1\nv1").try_lock_owned().unwrap();
    assert!(cli.sudo_turn("h1\nv1").try_lock_owned().is_err());
    assert!(cli.sudo_turn("h2\nv1").try_lock_owned().is_ok());
    drop(first);
    assert!(cli.sudo_turn("h1\nv1").try_lock_owned().is_ok());
}

#[cfg(unix)]
#[tokio::test]
async fn a_connection_closed_before_it_is_accepted_is_still_the_users() {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;

    let dir = std::env::temp_dir().join(format!("hatoba-peer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("cli.sock");
    let listener = tokio::net::UnixListener::bind(&path).unwrap();
    let owner = std::fs::metadata(&path).unwrap().uid();
    let mut command = std::os::unix::net::UnixStream::connect(&path).unwrap();
    command.write_all(b"request and stdin").unwrap();
    drop(command);
    let (stream, _) = listener.accept().await.unwrap();
    let uid = peer_uid(&stream);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(uid.unwrap(), owner);
}

#[tokio::test]
async fn a_stdin_connection_passes_what_it_brings() {
    let (give, take) = oneshot::channel::<Input>();
    let (input, mut stdin) = mpsc::channel(4);
    assert!(give.send(Box::new(&b"echo ok\n"[..])).is_ok());
    assert!(pass_stdin(take, input).await);
    assert_eq!(stdin.recv().await.unwrap(), b"echo ok\n");
    assert!(stdin.recv().await.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_stdin_connection_that_does_not_come_is_not_an_empty_stdin() {
    let (_give, take) = oneshot::channel::<Input>();
    let (input, mut stdin) = mpsc::channel(4);
    let started = tokio::time::Instant::now();
    assert!(!pass_stdin(take, input).await);
    assert_eq!(started.elapsed(), REQUEST_WAIT);
    assert!(stdin.recv().await.is_none());
}
