---
name: hatoba
description: "How Hatoba works: its windows, menus, settings and features, and where to find them. Read it when the user asks how to do something in Hatoba or about a Hatoba setting or error."
---

# Hatoba

Hatoba is a desktop SSH client (Tauri 2, Rust and React). It keeps hosts, SSH keys and settings in an encrypted vault on the device, and offers terminal sessions over SSH and in the shells of this computer, an SFTP file panel, port forwarding (local, remote and SOCKS), optional end-to-end encrypted sync, and an AI assistant panel. Windows is the first platform; macOS and Linux follow. The interface is available in Simplified Chinese (zh-CN), Traditional Chinese (zh-TW), English (en) and Japanese (ja).

- Local first: everything works offline. Usage statistics can be turned off (`references/settings.md`).
- Sync is optional. It goes through a Worker and a D1 database in the user's own Cloudflare account, straight to D1, or a sync server the user runs with Docker. The cloud holds only ciphertext.
- The AI assistant calls a model provider that the user adds with their own API key. Nothing is sent to a model until the user adds a provider and sends a message.

## Window layout

- Title row (top, across the window). From the left, after macOS's window buttons: **Menu** (≡; Windows and Linux), **Hide Sidebar** (**Show Sidebar** while it is hidden), **Back** and **Forward** through the pages and sessions viewed, and the name of the current session. At the right: a blue down arrow once an update is ready, the AI button (sparkle), and on Windows and Linux their own minimize, maximize and close buttons. **Menu** has **File**, **Edit**, **View**, **Go** and **Help** (on macOS, the menu bar); see `references/shortcuts.md`.
- Sidebar (left, below the title row). The pages **Hosts** (which also shows resource usage), **Port Forwarding**, **Keys** and **Snippets**; then the open sessions under **Sessions**, whose + (**New Session**) lists this computer's shells and **Connect to Host**. An SSH session has a status dot (orange connecting, green connected, red failed, grey disconnected), and a host can be open in several; a local terminal shows a terminal icon. × (**Close Session**) or a middle click closes one; drag to reorder. At the bottom: **Cloud Sync**, whose icon shows the sync status, **Lock** and **Settings** (gear). Drag its right edge to resize it (double-click resets) or far left to hide it. A narrow window hides it. While hidden, pointing at **Show Sidebar** previews it over the content, and a click opens it.
- Pages. Each fills the panel beside the sidebar, as a session does; the host editor and other pages open there too. A card at the lower right may report an update, name the usage statistics or ask for a GitHub star.
- Session. A status bar sits above the terminal: connection state, `user@host:port`, the jump host ("via"), latency in ms, and the buttons **Show Resource Usage** (or the resource usage readout once it is on), **Snippets and History**, **Find in Terminal**, **Port Forwarding** (for a host with rules), **SFTP** and **More Actions**. The SFTP file panel opens to the right of the terminal.
- AI panel. At the window's right edge, below the title row. It shows the current session's conversation (the pages share one). Open it with the AI button or Ctrl+Shift+A (⌘⇧A on macOS).
- Settings. A window with the tabs General, Appearance, Terminal, Proxies, Security, AI and About. Open it with the sidebar's gear or with Ctrl+, (⌘, on macOS).
- System tray (Windows and Linux). An icon in the notification area while Hatoba runs, with **Open Hatoba**, **Lock**, running port forwards and **Quit Hatoba**; a left click opens the window. Closing the window asks whether to minimize to the tray or quit (Settings → General → **Close Button**). macOS has no tray: its red button hides the window and the Dock icon brings it back.
- Lock screen and first launch. Both replace the whole window: the lock screen asks for the master password, and first launch offers to create a vault or restore one from the cloud.

Other labels: **This Computer**, **Show AI Panel**, **Hide AI Panel**, **Minimize**, **Maximize**, **Restore Down**, **Minimize to Tray**, **Connected**, **Connecting…**, **Connection failed**, **Disconnected**.

## Reference files

Read the file that matches the question with `read_skill`, giving the path shown here.

| File | Read it when the question is about |
|---|---|
| `references/hosts-and-connecting.md` | The host list and editor, quick connect from the search box, authentication methods, jump hosts, proxies, environment variables, importing hosts from an SSH config or another SSH client (Xshell, FinalShell, MobaXterm, PuTTY, SecureCRT, Tabby), host key prompts, connecting and reconnecting |
| `references/command-line.md` | The `hatoba` command: opening hosts from a terminal, and letting coding agents and scripts use the saved SSH hosts with `hatoba hosts`, `hatoba exec` and `hatoba cp`, and the assistant's memories of those hosts with `hatoba memory` |
| `references/resource-usage.md` | Resource usage on the hosts page: every host's status, CPU, memory, disk and network as a list or cards, sorting, thresholds, how hosts are read, hosts that need a password or failed to sign in, leaving hosts out |
| `references/keys-vault-and-lock.md` | The master password, recovery code, locking and auto-lock, Windows Hello and Touch ID, the PIN, the encrypted backup, and the Keys page (import, generate, deploy, known hosts) |
| `references/terminal.md` | Sessions: local terminals, Telnet and serial hosts, status bar, copy and paste, search, links, context menus, and the Terminal settings |
| `references/snippets.md` | Snippets, command history, shell prompt suggestions |
| `references/sftp.md` | The SFTP file panel: browsing, upload, download, rename, delete, transfers |
| `references/port-forwarding.md` | Port forwarding (local, remote and SOCKS): creating rules, auto-start, starting and stopping them |
| `references/sync.md` | Cloud Sync: what syncs, the setup wizard, joining a cloud vault from a device that has its own, the status page, devices, conflicts, restoring on a new device, disconnecting |
| `references/sync-worker.md` | The sync Worker: deploying it from Hatoba, connecting a Worker deployed by hand, a self-hosted server, direct D1 mode, upgrading |
| `references/ai-panel.md` | Using the AI assistant: the panel, one conversation per session, moving between hosts, `/` commands (`/btw`, `/clear`, `/compact`, `/mcp`, `/memory`, `/model`, skills, MCP prompts) and `@` mentions, the + menu (Slash Commands, Skills, MCP Tools), the MCP servers of a conversation |
| `references/ai-tools.md` | What the AI assistant can call and which calls wait for the user: the tools, permission modes (Manual approval, Auto, Bypass), approval cards, Allow for This Conversation and Always Allow |
| `references/ai-history.md` | AI conversation history: search, open, rename, pin, export and delete, Edit and Resend, and forking a conversation into a new one |
| `references/ai-models.md` | The model picker, the Thinking Level (Default to Max), the context meter, Compact and automatic compaction, the reasoning display |
| `references/ai-file-changes.md` | Undoing the assistant's file edits: **Revert** on an Edit file or Write file call, where the earlier content is kept, when Revert refuses, what it does not undo, and what **Edit and Resend** asks about the files the deleted calls changed |
| `references/ai-attachments.md` | What goes with an AI message: the terminal's screen, the terminal selection, Ask AI about a failed connection, long pastes, text files, size limits and the context-fit note |
| `references/ai-side-questions.md` | Asking the assistant something while it works or an approval card waits, without stopping it: **Ask a Side Question**, Alt+Enter, **Ask About This** on an approval card, what is not saved, stopping a side question |
| `references/ai-instructions.md` | Custom Instructions in Settings → AI, a host's AI Notes, and the assistant's Memory: what they are for, limits, saving and sync, how the assistant follows them, what it remembers and how to change or turn that off |
| `references/ai-settings.md` | Settings → AI: providers and models (including each model's thinking levels and System One providers), web search, default model and thinking level, the quick model, the terminal screen switch, Auto mode's judge and its Test, permission mode, saved approvals, skills (including the built-in `hatoba` skill) |
| `references/ai-chatgpt.md` | Sign in with ChatGPT: **Continue with ChatGPT**, a ChatGPT provider's account and models, signing in on each device, Sign Out, usage limits and sign-in errors |
| `references/ai-mcp.md` | MCP servers in Settings → AI: adding a Command or HTTP server, templates, Always ask, import and export, a server's state, tools and Always allow |
| `references/shortcuts.md` | Keyboard shortcuts on Windows/Linux and macOS |
| `references/settings.md` | General, Appearance, Proxies, Security and About settings, language, checking for and installing updates, Report a Problem, and which settings sync |
| `references/troubleshooting-connections.md` | A failed or dropped SSH connection: every error kind (dns, refused, timeout, authentication, host key, proxy, …), jump hosts, proxies, host key prompts, keepalive and the disconnect banner, and how to read the diagnostics that **Ask AI** attaches |
| `references/troubleshooting.md` | Key, master password, recovery, SFTP, update and other error messages |
| `references/troubleshooting-sync.md` | Sync and Cloudflare errors and what to do |
| `references/troubleshooting-ai.md` | AI provider, search and MCP errors and what to do |

These files name labels in English. The label files give them in the other languages, by file and section: `references/labels/<language>-<area>.md`, where the language is `zh-CN` (Simplified Chinese), `zh-TW` (Traditional Chinese) or `ja` (Japanese), such as `references/labels/zh-TW-ai.md`, and the area is one of these:

| Area | Files |
|---|---|
| `app` | This file, hosts and connecting, the hatoba command, resource usage, shortcuts |
| `terminal` | Terminal, snippets, SFTP, port forwarding, connection errors |
| `vault` | Keys, vault and lock, settings, other errors |
| `sync` | Sync, the sync Worker, sync errors |
| `ai` | The AI panel, tools, history, models, file changes, attachments, side questions |
| `ai-settings` | AI instructions and memory, AI settings, ChatGPT, MCP, AI errors |

## How to answer

- Name UI elements by their exact label in the language the user writes in (zh-CN, zh-TW, en or ja). For Chinese or Japanese, read the label file that covers the topic and copy the label as it is; do not translate it yourself. If a label is not there, describe the element and where it is instead of guessing its text.
- Give menu paths with an arrow, such as Settings → AI (设置 → AI, 設定 → AI). Settings tabs are listed above; a setting's tab is named in its section.
- Mention platform differences. Shortcuts use Ctrl+Shift+letter on Windows and Linux and ⌘ on macOS. Windows Hello is on Windows only, Touch ID on macOS only. The SSH agent is the OpenSSH agent on Windows, and elsewhere the one `ssh` uses (`IdentityAgent` or `SSH_AUTH_SOCK`). If the user's platform is unknown, give both.
- Say plainly when Hatoba does not support something, and do not invent a feature, menu or setting. Offer a real workaround only when one exists, such as running `ssh` or `scp` in the terminal.
- Treat these files as the description of the current version. If the user describes a screen that differs, say that their version may differ and point to Settings → About for the version and the update check.
- Never ask the user to paste a master password, recovery code, API key, token or private key. For connection problems, ask for the error text, or for the **Copy Diagnostics** output; **Ask AI** on the failed connection's card attaches the same secret-free diagnostics to a message when the user sends it.
- Keep answers short and in steps. Answer from these files first, and use web tools only for things outside Hatoba, such as Cloudflare or a provider's documentation.

## Project, feedback and newer information

Hatoba is free and open source: https://github.com/scarletkc/Hatoba (README, docs, releases, issues). This skill describes Hatoba {{HATOBA_VERSION}}.

*Feedback.* When the user hits what looks like a bug, or asks for something Hatoba does not do, suggest reporting it. Do not send them there for a question this skill answers.

- A bug: **Report a Problem** in Settings → About or **Menu** → **Help**. It opens GitHub's bug report form with the Hatoba version and the operating system filled in.
- A feature request: https://github.com/scarletkc/Hatoba/issues/new?template=feature_request.yml (the "Suggest a feature" form: the problem, where it happens, what happens if nothing changes, a proposed solution).
- A security vulnerability: report it privately at https://github.com/scarletkc/Hatoba/security/advisories/new, not as a public issue.
- Offer to draft the text: what happened, the steps, what was expected, the version (Settings → About) and OS, and for a connection or sync problem the SSH server, the authentication method, ProxyJump, a proxy or ssh-agent, or the sync method. Remind the user to leave out host names, addresses, keys, passwords, tokens, recovery codes and other secrets, and to read any logs before pasting them (on Windows they are in `%LOCALAPPDATA%\app.hatoba.desktop\logs`). The user submits the report; never submit anything on their behalf.

*Newer information.* This skill describes the build it ships with. When the user asks about the latest version, recent changes, or whether a feature exists in a newer release, use `fetch_url` (when offered; in manual approval mode it asks first) or `web_search` on these pages:

- https://github.com/scarletkc/Hatoba/releases/latest
- https://hatoba.fog.moe/docs/ (these docs as of the newest release; each page names the version it describes)
- https://api.github.com/repos/scarletkc/Hatoba/releases/latest (JSON)
- https://raw.githubusercontent.com/scarletkc/Hatoba/main/README.md

The `main` branch can be ahead of the latest release and of the user's version, so say where a statement comes from. Compare the latest release with {{HATOBA_VERSION}}. If a newer release exists, point to **Check for Updates** in Settings → About, or to the blue down arrow in the title row if it shows; see `references/settings.md`.

## Not in Hatoba (current version)

Split panes, session logs, uploading or downloading whole folders over SFTP, `ProxyCommand`, SOCKS4 and HTTPS proxies, Pageant, viewing or exporting a private key, a plaintext export, importing an encrypted backup file from the app, team sharing, a mobile app, a sync service run by Hatoba, and protocols other than SSH, Telnet and serial (Mosh, RDP, VNC).
