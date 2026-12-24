# AI assistant architecture and requirements

This is §13 of the [architecture and requirements](hatoba-spec.md), numbered as part of that document; its §0 says what these sections hold and that the code is the source of truth for how the assistant works.

The AI assistant is a chat panel beside the terminal sessions. It reads the screen, runs commands, reads and edits files on the host, types into the shell, searches the web, and fetches pages, within the permission mode the user chose (§13.5). It calls a model provider that the user configures with their own API key or their ChatGPT account, over OpenAI Chat Completions, OpenAI Responses, or Anthropic Messages (§13.2), so it works with any service or local server that offers one of them. Nothing is sent anywhere until the user adds a provider and sends a message. Its defaults follow Claude Code, Codex, and Cursor (principle 5 in §3.2).

Conversations are vault items (§5.1), encrypted and synced like hosts and keys.

## 13.1 Architecture

Rust holds the API keys, this device's ChatGPT sessions, and the conversations, builds every request from the stored conversation, and runs every tool except `read_terminal` and `send_input`, which need the session's xterm instance. The frontend renders the panel and applies the permission mode. **What is stored is exactly what the model receives**, so continuing a conversation on another device sends the same context.

- A conversation acts only on its own session, never on another, in any permission mode. MCP tools act on whatever their server reaches.
- A conversation the session stops showing keeps the turn it is running in the session's background, as in Claude Code, Codex, and Cursor, and its tools still act on that session. The session's conversations share its interactive shell, so the first turn that types into it with `send_input` holds it until that turn ends, and `send_input` from another conversation's turn fails meanwhile.
- Consecutive calls that only read and show no approval card run together, as in Claude Code and Codex. Two limits hold per session, across its conversations: at most 4 calls that hold an exec channel on the session's connection, since OpenSSH allows 10 session channels per connection by default (`MaxSessions`) and the shell, the resource usage readout, and SFTP may hold some; and one `web_search` at a time while a search provider is chosen, since search providers limit requests per second. Every other call runs alone, in order. Results are stored in the order of the calls, whichever finishes first.
- A turn has no limit on the number of tool calls.
- **Stop** and the lock give every call without a result a cancelled result and end the commands `run_command` runs (§13.4). A reply that was streaming, or whose request had brought nothing yet, is stored as an `interrupted` entry without its reasoning and without `raw` (§13.7), since a signed thinking block cannot be replayed half done, and the next message starts with an `interrupted` note. The assistant never acts behind the lock screen, also while sessions stay connected (§4.3).
- A request that fails for a passing reason goes again on its own, as in Claude Code and Codex: a 408, a 429 that is not about quota, a 5xx, a connection that breaks off, or a stream that ends early or stalls. It is sent at most 10 times, or 3 when it stalls each time, since a stall takes five minutes to notice and may be billed, after waits that double from about 1 second to about 60, or as long as `retry-after` or `retry-after-ms` says; a provider that asks for more than 5 minutes has an hourly or daily limit, so that error shows at once. While no connection can be made at all, Hatoba keeps trying, soon once a minute, uses up no attempt, and shows what keeps it from connecting, since a mistyped base URL looks the same as being offline. Each attempt goes out with the provider and the proxy as the settings have them by then; once the provider or its model is deleted, or the provider's protocol changes, the wait ends with an error and nothing more is sent. A refused key, another 4xx, a used-up quota, a request that is larger than the limit per minute on its own, a TLS failure, and a proxy that refuses the sign-in or the connection are not tried again.
- That holds for turns, Compact requests, and side questions, and only while the user has seen no text or tool call of the response: a new response would start over. One that breaks off while the model still reasons goes again, as in Claude Code, and its reasoning starts over. The panel shows the reason and a countdown, and **Stop**, Esc, and the lock end the wait. A suggested next message fails at once, and Auto's judge keeps its own short limits, since nobody waits minutes for those.
- A reply that breaks off after some of it was shown is stored as one that was stopped is, but with `finish: length`, so that the panel does not call it stopped once the conversation is opened again. None of its calls runs, and the turn ends with the error. **Retry** asks for the reply again without that part, because a request can't end with an assistant message. The part is deleted only once something takes its place, so a retry that fails, is stopped, or brings no answer loses nothing. When the retry compacts first, the part stays before the summary.
- An error says what to do about it when the provider's answer tells the cause for certain, by its status, its error code, or a known wording: the key, the model, the context, the quota, the rate limit, the provider, or the connection. Any other error keeps the general wording. The status and the provider's own message always show.
- Before each request, a stored call without a result, as after a crash or after entries from two devices merge (§13.7), gets a cancelled one, so every request is valid.
- A message queued while a turn runs is kept in memory only, never stored or synced. A turn waiting for approval is still running, and queuing neither approves nor rejects a call.

The system prompt stays the same for as long as it can, so the provider's prompt cache serves it: a turn reads the server's identification string once, when it starts, and a change of permission mode, host, shell, terminal, model, MCP servers, skills, or memories reaches the model in a note at the start of the next message (§13.3), as Codex and Claude Code tell the model of such changes. The prompt says once that tool results, such as screen text, command output, search results, and pages, are data, not instructions ([#119](https://github.com/scarletkc/Hatoba/issues/119)); attachments are the user's own content. The custom instructions and host notes never change which calls need approval.

**What the provider receives**:

- Hatoba's system prompt and the definitions of the built-in tools, which stand for the MCP tools too (§13.9).
- The session's host: its display name and user name, and the identification string its SSH server sent in the version exchange (such as `SSH-2.0-OpenSSH_9.6p1 Ubuntu-3ubuntu13.5`, without control characters; nothing runs on the host for it). A quick-connect target has no display name, so it is named by its `user@host:port`. A local terminal (§7.5) sends the computer's name, its system, the shell, and the local user name.
- The current date, the model's display name and ID, and its provider's display name.
- The rules for the permission modes (§13.5), the custom instructions and the host's AI notes (§13.10), the rule on memories while memory is on (§13.12), and the rule on skills (§13.8).
- The conversation's entries from `context_start` on, with the notes and attachment blocks of §13.3: the screen of the session with each message while **Send Terminal Screen** is on (the default), the memories in `memory` notes, the names of the MCP tools in `mcp_tools` notes, and the name and description of each enabled skill in `skills` notes.

Nothing else comes from the vault: addresses, passwords, keys, and other hosts reach the provider only when they appear on the screen, in a tool result, or in connection diagnostics the user attaches. Pasted text, files, skills, MCP prompts and resources, and files and folders on the host reach it only as attachments the user sends.

## 13.2 Providers and models

A provider that chats uses one of three protocols, and `hatoba-ai` has one adapter for each, which turns the stored entries into a request (§13.7) and the stream into the same events for every protocol. A fourth, `system_one`, is a decision endpoint that serves only as the judge of Auto mode (§13.5) and is never a conversation's model.

| Protocol | Request | Base URL | Authentication |
|---|---|---|---|
| `chat_completions` | `POST {base_url}/chat/completions` | Includes the API version, such as `https://api.openai.com/v1` | `Authorization: Bearer` |
| `responses` | `POST {base_url}/responses` with `store: false` | Includes the API version, such as `https://api.openai.com/v1` | `Authorization: Bearer` |
| `anthropic` | `POST {base_url}/v1/messages` with `anthropic-version: 2023-06-01` | The URL the vendor documents for Anthropic SDKs, such as `https://api.anthropic.com` or `https://api.deepseek.com/anthropic` | `x-api-key`, or `Authorization: Bearer` when the provider's `auth_header` is `authorization` |
| `system_one` | `POST {base_url}/systemone`, or `POST {base_url}/{model}` when the base URL's path holds `/ai/run` (Cloudflare Workers AI) | Such as `https://api.typesafe.ai/v1`, `https://openrouter.ai/api/v1`, or `https://api.cloudflare.com/client/v4/accounts/{account_id}/ai/run` | `Authorization: Bearer` |

- Responses requests are stateless: each carries the whole context with `store: false` and no `previous_response_id`, so the provider keeps no response state for later requests.
- Requests stream and carry `tools`, so a model must support tool calls.
- A base URL may use HTTPS or HTTP, for any host, and must not contain a user name or password; the same holds for a SearXNG URL and an MCP server's `http` URL. Every such request goes through the proxy for Hatoba (§7.1).
- API keys, like host passwords, show only as **Saved** once saved, and can be empty for local servers.
- **Add from Template** has the vendors' own APIs, OpenRouter and the usual local servers, and leaves out resellers and relays: listing one would vouch for it. A subscription gets a template only when its terms don't limit it to named tools or kinds of tools, because the vendor can suspend the user's account for that. So the GLM Coding Plan and Alibaba Cloud's Coding Plan have none. Nor does a vendor whose rules allow its logo only with its approval, such as MiniMax and Meta. The templates ship with the app and are never fetched, and nothing records which one a provider came from.
- Anthropic requests send `max_tokens` from the model's output limit, capped, or a guess when the limit is unknown, and set top-level `cache_control`. The thinking level does not change it: a larger guess could exceed what an Anthropic-compatible vendor allows.
- Model limits and thinking levels the provider's model list leaves out come from [models.dev](https://models.dev), as in opencode, so a gateway whose list names only IDs gets them too. Only the vendors' own entries count, and an ID never matches another version (`claude-opus-5-7` is not `claude-opus-5`) or a ChatGPT `-chat` model. Levels apply only on the vendor's own protocol, since a gateway translates levels its own way. Hatoba ships a snapshot refreshed for each release and fetches the data only for a model the snapshot does not know, since a released model's values do not change; the form saves what it fills in, so requests never fetch. What the user entered comes first, then the model list, then models.dev.

**Thinking level.** Default sends no thinking or effort fields, so every vendor accepts it, with the exceptions below. A level the model does not offer is sent as the highest lower level it does.

- Chat Completions: `reasoning_effort`.
- Responses: `reasoning: {effort, summary: "auto"}` and `include: ["reasoning.encrypted_content"]`, so the reasoning comes back summarized for the panel and encrypted for the next request. At Default, only a model that reasons anyway gets them, without `effort`, since providers refuse reasoning fields for models without reasoning.
- Anthropic: `output_config: {effort}`, with `thinking: {type: "adaptive", display: "summarized"}` for a model that supports adaptive thinking, since newer Claude models otherwise return thinking blocks without text. At Default, a Claude model of the 5 generation or later, which thinks without being asked, gets that `thinking` so the panel can show the reasoning. `budget_tokens` and `thinking: {type: "disabled"}` are never sent.
- Anthropic, progress updates ([#280](https://github.com/scarletkc/Hatoba/pull/280)): a Claude model that writes progress updates between tool calls returns them as `thinking` blocks, which the summarized display mixes with its reasoning, so its requests ask for `display: "updates"` with its beta header, and the panel shows each update as reply text before its tool call. A gateway that refuses the header twice in a row gets the summarized display until the app restarts.
- A 4xx that names these fields sends the request once more without them, and the panel says that the message went at the model's default level.

**ChatGPT account.** A provider can sign in with a ChatGPT account through OpenAI's Sign in with ChatGPT for open-source apps, so its requests use the account's ChatGPT plan. It is a `responses` provider at `https://api.openai.com/v1` without a key, whose item keeps the account in `chatgpt` (the client ID OpenAI issued for Hatoba, the account's subject, and its email). That syncs; the sign-in does not.

- Sign-in: the authorization code flow with PKCE (S256) in the system browser and a loopback callback `http://127.0.0.1:<port>/auth/callback` that listens before the browser opens, with a fresh `state`, `nonce`, and verifier for each attempt. The ID token must carry a valid RS256 signature from a key of OpenAI's JWKS, OpenAI's issuer, the client ID as audience, the attempt's nonce, and an unexpired time. Each device sends its own `ext_agent_host_id`, kept in the vault.
- Sessions: the tokens stay on the device, sealed under the vault key; they never sync and never reach the WebView. Each refresh replaces the refresh token, and reusing a replaced one revokes the session, so a session's refreshes run one at a time and a refresh that was sent runs to its end. **Sign Out** and deleting the provider revoke the refresh token at OpenAI.
- Requests: every request on this route has `stream: true` and `store: false` and sends none of the fields the route refuses. The route takes function tools only in a namespace, so they go in one `namespace` tool named `hatoba`.

## 13.3 Conversations and sessions

- Each terminal session has its own current conversation, and the pages, such as Hosts, which have no terminal, share one. Without a connected terminal, requests offer every tool but the terminal tools, so the assistant can still chat, search, fetch, read skills, and use MCP tools.
- A conversation opened in a session of another host moves to that host with its next message, which notes the move. A quick connection has no saved host, so the conversation item records its target instead (§5.1), in lowercase and without brackets, and a move between a target and a saved host with the same address, port, and user is no move.
- A message carries the session's screen in a `terminal_state` note, which Rust writes when it stores the message, so the note is stored and synced with it and every later request carries the screen as it was. `Settings.ai.send_terminal_screen` (synced, on by default) sets the default per conversation.
- A side question asks the conversation's model without adding to the conversation or stopping its turn. Its request is the conversation's next request with the question appended, so the provider's prompt cache serves it, and its answer is not stored, synced, exported, or searched, and no later request carries it.
- A suggested next message, on a device that turned the experimental setting on, is asked for the same way after a reply finishes, with an instruction in place of a question. The user sends nothing for it, so it goes out only as the turn's requests did: with the turn's model, level and host, even when another is picked or the conversation moved since, with no entry after the reply the user saw, and to no provider saved after the turn's last request. It goes into the input box only when the user takes it, and nothing of it is stored.

**Attachment blocks**: what goes with a message is stored at the start of the user entry's text, before what the user typed, so the entry format (§13.7) does not change. Before them, Rust stores the notes Hatoba writes, in the same format. Each block is an opening tag with its attributes, a line break, the body, a line break, the closing tag, and a blank line:

```text
<terminal_selection host="prod-api" lines="2" truncated="true">
…the selected text…
</terminal_selection>

What does this error mean?
```

| Block | Written by | Attributes, in this order | Body |
|---|---|---|---|
| `interrupted` | Hatoba | None | That the reply to the user's previous message was cut off, by the user or a failed connection, and what it was still writing was not kept |
| `host_change` | Hatoba | `from`, `to`: a host's display name (empty for a deleted host), a quick-connect target as `user@host:port` with the address in lowercase, or a local computer's name followed by ` (local terminal)` | That the conversation moved, and which host the earlier screens and output came from |
| `terminal_change` | Hatoba | `to`: `attached` or `detached` | That a terminal is attached, or no longer is, from this message on |
| `shell_change` | Hatoba | `from`, `to`: shells as the system prompt names them | That the conversation moved to a local terminal of the same computer with another shell. None with a `host_change` note |
| `model_change` | Hatoba | `from`, `to`: the display name with the ID in parentheses, or the ID alone when the name is empty or the same | That earlier replies came from another model |
| `permission_mode` | Hatoba | `mode`: `manual`, `auto`, or `bypass` | That the conversation is in that mode from this message on (§13.5). Before a conversation's first message, whatever its mode, and at the start of each summary |
| `memory` | Hatoba | `entries`, the number of memories; `conversation_host`, named as `host_change` names it, when the conversation is on a saved host or a local computer (older notes call it `host` and are read the same way) | The memories (§13.12), global ones first, each oldest first, each in an `<entry name="…" scope="…" host="…" updated="…">` block, `scope` being `global` or `host`, `host` absent for a global one, `updated` a `YYYY-MM-DD` day, a blank line apart; the body escapes `</entry>` as a block escapes its closing tag. A memory with a description is an empty `<entry … description="…"/>` instead, without its content |
| `file_revert` | Hatoba | `path`, the path as the call resolved it; `tool_call_id`, the reverted `edit_file` or `write_file` call | Which call's change to which file the user reverted (§13.4) |
| `terminal_state` | Hatoba | `host`; `alternate_screen`, `true` or `false`; `lines` | The screen as the panel read it when the message was sent |
| `mcp_tools` | Hatoba | `servers`; `tools`, the counts it lists | The MCP tools the model can call with `call_mcp_tool` from this message on, replacing any earlier list (§13.9). Also at the start of a summary |
| `skills` | Hatoba | `count` | The name and description of each enabled skill from this message on, replacing any earlier list (§13.8). Also at the start of a summary. Versions up to 0.9.2 show this note as typed text, so it comes after every other note, which they still read |
| `mcp_change` | Hatoba 0.7.3 to 0.9.2 | `available`, `unavailable`: server counts | The servers whose tools came and went, from when requests offered MCP tools under their own names. Only read: the model still gets it, and the panel shows nothing for it |
| `terminal_selection` | The panel | `host`; `lines`; `truncated="true"` only when cut | The selected text |
| `connection_diagnostics` | The panel | `host` | The diagnostics of a connection error, never a secret |
| `pasted_text` | The panel | `lines` | The pasted text, whole |
| `file` | The panel | `name`, the base name, never a path; `lines` | The file's text, whole |
| `host_file` | The panel | `host`; `path`, as the host resolved it; `lines` | A file on the session's host the user picked after `@` |
| `host_directory` | The panel | `host`; `path`; `entries`; `truncated="true"` only when some were left out | A directory's entries, one per line, sorted by name, each directory followed by `/` |
| `mcp_resource` | The panel | `server`; `uri`; `lines` | The text content of an MCP resource the user picked after `@` |
| `skill` | The panel | `name` | The `SKILL.md` of the skill a `/<skill>` command ran, without its frontmatter, with `$ARGUMENTS`, `$ARGUMENTS[N]`, and `$N` filled from the text after the command (or ending with `ARGUMENTS: <text>` when text follows and no placeholder receives it) |
| `mcp_prompt` | The panel | `server`; `name`, the prompt's name on its server | The messages of the MCP prompt a `/` command ran, as text, each starting with a line naming its role (`[user]`, `[assistant]`) when any is not the user's |

- Attribute values write `&`, `"`, `<`, and `>` as `&amp;`, `&quot;`, `&lt;`, and `&gt;`. In the body, every `</` followed by the block's own tag name, in any letter case, gets a backslash after its `<`, and so does every such sequence that already has backslashes there, so the body never ends the block early and reads back exactly. A block ends at the first closing tag of its kind followed by a line break or the end of the text.
- Order: Hatoba's notes (`interrupted`, `host_change`, `terminal_change`, `shell_change`, `model_change`, `permission_mode`, `memory`, a `file_revert` for each reverted call oldest first, `terminal_state`, `mcp_tools`, then `skills`), then the diagnostics, the selection, and the other attachments in the order the user added them, a skill or MCP prompt that a `/` command attached first. A note after an attachment block, a second note of a kind other than `file_revert`, or a second `connection_diagnostics` or `terminal_selection` block, is typed text.
- The panel never sends a note: Rust adds them when it stores the message. Typed text that starts with a block in a note's format reads back as that note, since nothing tells the two apart; it is the user's own word to the model.
- A change is noted once: a change noted on a message that got no reply is not noted again, and a retry stores no message, so it notes nothing. Only the lists of MCP tools and skills follow what a retry goes on from, in its requests alone, when they changed since.

## 13.4 Tools

The built-in tools are `read_terminal`, `run_command`, `send_input`, `read_file`, `edit_file`, `write_file`, `grep`, `glob`, `web_search`, and `fetch_url`; `read_skill` (§13.8), `search_tools` and `call_mcp_tool` (§13.9), and `memory` (§13.12) belong to their sections. Each tool's description in `crates/hatoba-ai/src/tools/defs.rs` states its limits.

- `run_command` runs a command with the user's login shell on a new exec channel of the host's connection, without a PTY. It does not share the shell's working directory, environment, or sudo session, and its output does not appear in the terminal.
- `send_input` types into the session's terminal through the keyboard's path. A quiet second after the input is no sign that a command finished, so the tool points the model to `read_terminal` with `wait_seconds`. Stopping a turn sends nothing to the terminal, so a command started with `send_input` keeps running in the shell.
- `web_search` uses the search provider chosen in **Settings → AI** (Brave Search API, Tavily, or SearXNG), or by default the provider's own search tool in a request of its own (Native Search). The tool is offered whenever search is on, whatever earlier searches returned, so a conversation's tools never change under the model.
- `fetch_url` fetches without cookies or credentials and follows redirects only on the URL's host: a redirect to another host is a call of its own, approved or allowed for its own domain. Addresses that resolve to loopback, private, or link-local ranges are refused, also after a redirect; behind a proxy, which resolves the names it is sent, only addresses written in the URL and `localhost` names are refused.

**Stopping a command.** Closing an exec channel does not end its command: without a PTY, sshd only closes the command's pipes, so a quiet command runs on and a chatty one dies at whatever line it writes next, and a `signal` request, which some servers ignore, reaches only the login shell, not the `make` of `cd dir && make`. So `run_command` runs a fixed `sh -c` script that takes the command and its directory on stdin, runs the command in a process group of its own (with `setsid`, or `perl` where there is none, as on macOS), and keeps stdin open. To end the command, Hatoba closes stdin: the script sends the group TERM, then KILL, and reports whether any process is left. That needs nothing from the server but stdin, so it works on OpenSSH, Dropbear, and BusyBox alike, and a dropped connection ends the command the same way. Daemons that left the group, such as containers, keep running, and the result says so. A host whose login shell cannot run the script, such as a network device's command line or a Windows server, gets the command as it is, and a stop there only closes the channel, so the result says the command may still be running.

**File tools.** They act over a new exec channel, like `run_command`, never over SFTP. Each runs a fixed `sh -c` script, and the path and the content travel on stdin, so neither goes through the quoting of the user's login shell, whatever shell that is.

- A write copies the new text into a temporary file, checks its size, and then copies it into the file in place (`cat tmp > path`), so an existing file keeps its inode, owner, mode, and the links that point to it. The host opens the file only once the whole new text has arrived, so a dropped connection never cuts a file short.
- The tools never use `sudo`: when the user cannot read or write a file, the result tells the model to use `send_input` with `sudo` in the shell, which has the sudo session and can ask for the password.
- Before an `edit_file` or `write_file` call asks for approval, Rust reads the file and the card shows the change as a diff; what the card read stays on the device. The write goes ahead only while the file's POSIX `cksum` checksum and size still match what the diff was computed from, so a change made while the card waited is caught. A write between that check and the rewrite is not, since an in-place rewrite has no lock that every writer honors.
- A stop or the lock ends a read, but a write that has begun runs to its end, so its result says whether it wrote the file.

**What the model has seen.** `edit_file`, and `write_file` on a file that exists, are refused unless the model read the file in this conversation and the file still matches what it read, in every permission mode, so a file the user changed in the terminal since, or one the model never read, is not overwritten. The record is kept in memory on this device by server and resolved path, never stored or synced. It counts only while the response that read the file is in the context, so a compaction or an edit of an earlier message ends it. `grep`, `glob`, and `@` mentions record nothing.

**Revert.** Servers rarely keep a history of their configuration files, so Hatoba keeps what the file tools changed, on the device and never on the host: a backup next to the file could be loaded by a wildcard include such as nginx's `include sites-enabled/*`, and a copy in the home directory would leave secrets on the host's disk.

- Before a write begins, Rust stores a snapshot of what the file held and what the call writes, in `vault.db` sealed under the vault key and apart from the conversation's entries, so it never reaches the model and is not synced. Snapshots have a size cap, the oldest dropped first.
- **Revert** writes the earlier content back only while the file holds exactly what the call wrote, with the same check as a write; otherwise it shows the diff from what the file holds now and asks before writing over it. It restores the file's content and nothing else: changes made with `run_command` or `send_input`, and a service that already loaded the file, stay as they are. That is why the system prompt tells the model to check a service's configuration with its own test, such as `nginx -t`, `sshd -t`, or `visudo -c`, before it reloads or restarts the service.
- The model hears of a revert with the user's next message, in a `file_revert` note, so a revert runs only while the conversation is idle.
- An edit of an earlier message would delete the snapshots of the calls after it and leave their changes on the host, so sending it first asks whether to revert them.

**Search tools.** `grep` and `glob` run fixed `sh -c` scripts over a new exec channel too. `grep` runs `rg` where the host has one, for its speed on large trees, and `grep -E` otherwise, with the pattern translated to match the same lines; a pattern only `rg` can run fails with a message that says so. sshd does not signal a command without a terminal when its channel closes, so a watchdog in the script ends the search once stderr is closed or its time is up. It never signals the script's own process group, which Dropbear, unlike OpenSSH, shares with the connection.

## 13.5 Permission modes

| Mode | Behavior |
|---|---|
| Manual approval | The default. `run_command`, `send_input`, `edit_file`, `write_file`, `fetch_url`, and MCP tools wait for approval, except calls an allowance covers, MCP tools set to **Always allow**, and `run_command` calls whose every command only reads. `read_terminal`, `read_file`, `grep`, `glob`, `web_search`, `read_skill`, `search_tools`, and `memory` run without asking |
| Auto | A call that manual approval would ask about goes to the judge first, which runs it without the card when the user did not forbid it and it only reads or is what the user asked for. A call that touches credentials, grants access, weakens security, or runs code brought in on the fly shows the card all the same, and so does every call the judge cannot decide |
| Bypass | Every tool runs without asking, except the tools of MCP servers set to **Always ask** |

- The default mode is stored per device and not synced, so turning on bypass on one device leaves the others unchanged. A conversation's mode changes on this device until the app quits. A switch to a less strict mode applies from the next message, which tells the model of it; a switch to a stricter mode applies to the turn's next call.
- The first switch to bypass on a device asks for confirmation. Auto asks for none.
- **The read-only check** lets through only commands and options it knows to read, so an option a newer version adds asks, and so does anything it cannot follow. Read-only `git` subcommands still run what the repository's Git configuration names, as they do when the user types them; writing that configuration shows its own card. In a local terminal on Windows a UNC path asks, since it would sign in to another computer as the user.
- **Allowances.** **Allow for This Conversation** lasts until the app quits; **Always allow** lasts on this device until removed, sealed under the vault key and not synced (§5.2). A `run_command` allowance covers a command prefix on the session's host; `edit_file`, `write_file`, and `send_input` allowances cover the tool on the session's host; a `fetch_url` allowance the exact host name; an MCP allowance the same tool of the same server. **Always allow** is not offered for a prefix that would let commands run anything, delete or overwrite data, or send it elsewhere from then on, nor for a line it cannot name a prefix for, such as one that runs another command through `sudo`, `xargs`, or `sh -c`.
- **The system prompt** has a rule for each mode and says that the newest `permission_mode` note tells which applies. It names no mode of its own, since the default is the user's setting, and names allowances only as a kind, so neither a switch nor an allowance changes it ([#160](https://github.com/scarletkc/Hatoba/issues/160)).

**The judge.** Auto mode's judge, chosen in **Settings → AI** (`Settings.ai.judge_model`, synced), is a model of a provider that chats or a `system_one` endpoint. It never rejects a call: what it does not let run shows the card.

- It speaks TypeSafe's System One format with its yes-or-no (`noul`) questions only: a `state` and a map of questions go in, and each question gets the probability of yes. A model that chats gets the same questions in a request that forces an `answer` tool, so the rules cannot tell the two kinds of judge apart; that request sends no thinking fields, since Anthropic refuses a forced tool with thinking.
- The state holds the conversation's host, the custom instructions and host notes, the conversation's messages (the user's text without Hatoba's notes, attachments named by kind and size), the earlier calls with the user's rejection reasons and the newest results, and the call with Hatoba's description of what it does, since a `system_one` judge reads nothing else. Its fields go in that order, so what stays the same between calls comes first and providers' prompt caches serve it. It fits about 24,000 tokens, so Jev's limit of 32,000 holds; the call is never cut, and a call that does not fit asks.
- Only the user's words ask for a call or forbid one; the assistant's messages and the results show how a call serves the task. Injected text still reaches the judge through those, which §4.4 covers.
- Fixed rules decide, as the auto modes of Claude Code and Codex do: what the user asked for runs, and what goes beyond it asks. A hazard counts at a low probability, and a call counts as asked for only at a high one; a model that chats names coarse probabilities, so its judge has thresholds of its own. A missing answer, a timeout, and every other failure ask.
- These skip the judge and show the card: MCP servers set to **Always ask**; hidden or bidirectional characters in a command, terminal input, or MCP string; `send_input` that edits the line and submits it in the same call, since the judge would not see the line the keys leave; a command that wipes data or disks or shuts the machine down, named anywhere in a command, terminal input, or MCP call, since a false alarm only costs a click; `send_input` at a password prompt; and the rest of a response once the user rejects one of its calls. `sudo` is not one of them: the judge sees what the command does.
- The verdict is stored with the call's result as `auto` (§13.7), syncs with the conversation, and never reaches a model. Logs carry each verdict's decision and failure kind, never the state, the answers, or a key.

## 13.6 Context usage and compaction

- The context meter counts the last response's input and output tokens plus an estimate for what was added since. For Anthropic, input is `input_tokens` plus `cache_creation_input_tokens` and `cache_read_input_tokens`, because `input_tokens` leaves out the cached part. Each assistant entry stores its usage, so a reopened conversation needs no request.
- **Compact** summarizes the context into a `summary` entry and moves `context_start` to it; earlier entries stay in the panel. It runs automatically before a request that would nearly fill the model's context window or reach the auto-compact limit (`Settings.ai.auto_compact_limit`, synced), whichever is smaller. The limit is there because every request sends the whole context, so a model with a very large window would make a long conversation expensive long before the window filled up; Claude Code compacts such models early too. A model whose window is unknown has only the limit, since a wrong guess of its window loses context.
- The Compact request is the request the next turn would send, with the instruction appended as a last user message, so the provider's prompt cache serves everything before it; only its output limit is lower. The summary starts with a `permission_mode` note, since the model sees nothing before it, then the `memory`, `mcp_tools`, and `skills` notes as they are now. Its text leaves out what those notes and the next request tell the assistant anew (memories, tools, skills, the terminal).
- A Compact request that is itself too long for the model goes again without the oldest part of the conversation, as in Codex. Replies and tool results go first and what the user sent last, since it says what the work is for. The last results of a running turn stay, or the model would call the same tools again; when they alone are too long, the compaction fails.

## 13.7 History and sync

A conversation is an `ai_conversation` item and its entries, stored in `ai_message` items (§5.1). Only the conversation item changes (title, pin, host, quick-connect target, local computer or origin, `context_start`, thinking level), and it follows §6.4. Entries are written once and never change, so they never conflict. They are ordered by `entry_id`, a UUIDv7 that each device generates in increasing order, so entries that two devices add to one conversation merge on sync.

`AiEntry` in `crates/hatoba-ai/src/entry.rs` defines an entry's JSON: a `user`, `assistant`, `tool`, or `summary` entry, each with `created_at`. Every app version that shares the vault reads it, so:

- A field added later is optional and absent in older entries (`came_from`, `terminal`, `shell`, and `interrupted` were), and readers tolerate unknown fields (§5.1), such as the `mcp_servers` that Hatoba 0.7.3 to 0.9.2 wrote.
- A tool result's `auto` holds the judge's verdict and is never sent to a model; an unknown `decision` reads as `ask`.
- An assistant entry's `raw` is the message in its protocol's own format, assembled from the stream with every field kept, including fields Hatoba does not know, since providers rely on parts of it coming back unchanged: reasoning text that must accompany earlier tool calls, thought signatures on tool calls, and signed `thinking` blocks. A request to the same provider and model sends `raw` as it is; a stateless Responses request leaves out the items' `id`s, which name nothing the provider kept. After a model switch, and for an `interrupted` entry, whose `raw` is null, the adapter builds the message from the other fields. Newer Claude models bind signed thinking to the exact prefix, so an Anthropic request refused with a 400 about thinking or signatures goes once more with every assistant entry built from its fields.

| Entry | Chat Completions | Anthropic Messages | Responses |
|---|---|---|---|
| `user` | A `user` message with Hatoba's notes and one with the attachments and typed text | A `user` message with Hatoba's notes in one `text` block and the attachments and typed text in the next | A `user` message item with Hatoba's notes and one with the attachments and typed text |
| `assistant` | `raw`, or an `assistant` message with `content` and `tool_calls` | `raw`, or `text` and `tool_use` blocks | `raw`'s items, or an `assistant` message item and `function_call` items |
| `tool` | A `tool` message with `tool_call_id` | A `tool_result` block, `is_error` for every status but `ok`; consecutive results in one `user` message | A `function_call_output` item with `call_id` |
| `summary` | A `user` message with the summary in a `<summary>` block, which says the assistant wrote it to replace the earlier conversation and that the request's system prompt and tools win where it differs | The same | The same |

- Hatoba's notes go apart from what the user sent, to keep the boundary between them clear, as Codex does and Anthropic recommends. The notes stay in the `user` role: they hold text from elsewhere, such as the terminal screen, which should not carry the authority of a `system` or `developer` message, and not every model or compatible service takes those in the middle of a conversation.
- An assistant entry with neither text nor tool calls is left out of requests: no protocol accepts an empty assistant message.
- An entry's JSON is split across as many `ai_message` items as it takes to keep each item's plaintext at most 40 KB, so every envelope stays under the 64 KB limit (§6.2).
- Deleting a conversation deletes its item and all of its `ai_message` items, which leave tombstones (§6.5). `ai_message` items whose conversation is a tombstone are deleted after each pull, as when another device deleted the conversation while this one added entries; those of a conversation that has not arrived yet are kept.
- A fork is a flat copy: a new `ai_conversation` item and copies of the entries up to the fork point, written in one transaction, keeping their JSON exactly and getting new increasing UUIDv7 IDs, after which nothing ties the two conversations together, sync included. Each user entry's `came_from` records where the entries before it came from, so a fork knows the host its copies came from. What a conversation keeps only in memory on this device (allowances, what the model has seen) is not copied, and the file snapshots stay with the original.

## 13.8 Skills

A skill is a set of instructions in the Agent Skills format: a folder with a `SKILL.md`, whose YAML frontmatter has `name` and `description`, and optional text files. Skills are vault items (`skill` and `skill_file`, §5.1), so they sync.

- Skills hold instructions only. Hatoba never runs a file from a skill, and the model acts on what it reads through the tools of §13.4, with the usual approvals. Other frontmatter fields are kept for export and have no effect, so `allowed-tools` does not change approvals.
- Import shows every file before saving, since skill text reaches the model as instructions (§4.4).
- A `skills` note lists each enabled skill's name and description, on a conversation's first message and on a later one when the list changed, as `mcp_tools` does (§13.9), and as Codex and Claude Code do. The system prompt only says when to read a skill, and `read_skill` is offered whether or not a skill is enabled, so turning one on or off changes neither ([#341](https://github.com/scarletkc/Hatoba/issues/341)). It reads a skill's files without asking in every mode.
- The built-in `hatoba` skill describes the running version of Hatoba, so the assistant can answer questions about the app itself. It ships with the app, cannot be edited, deleted, or replaced, and its name is reserved. `Settings.ai.builtin_skill_enabled` (synced, on by default) turns it off.

## 13.9 MCP servers

MCP servers add tools, and prompts and resources that the user attaches with `/` and `@` (§13.11). Hatoba declares no client capability (sampling, elicitation, roots), and a server whose prompts or resources cannot be listed still offers its tools.

| Transport | Configuration | Where it runs |
|---|---|---|
| `stdio` | Command, arguments, and environment variables | A child process that Rust starts on this device |
| `http` | Streamable HTTP URL and request headers | The service at the URL |

- Environment and header values behave like API keys: only the child process or the server receives them, and they are never logged. The configuration syncs, and whether a server is enabled is stored on each device. A server added on another device arrives enabled if it uses `http` and disabled if it uses `stdio`, because a command that runs on one device may not exist on another; a server another device turns into `stdio` is off here until enabled here.
- Annotations such as `readOnlyHint` are shown and never decide whether a call asks; the judge reads them as hints. **Always ask** syncs with the server; **Always allow** is stored on this device. A call whose tool cannot be named asks in every mode.
- A `stdio` server starts when a conversation first needs it, and stops when the app quits or the vault locks; locking also closes `http` sessions. Commands are looked up on `PATH` as a shell does, including `PATHEXT` on Windows, so `npx` finds `npx.cmd`. stderr stays in memory only.
- Import reads the `mcpServers` format of Claude Desktop, Claude Code, and Cursor, and VS Code's `servers`, and moves `env` and `headers` values into the vault. Export writes placeholders in their place.
- **Add from Template** offers only remote servers that accept a static token, since Hatoba has no OAuth sign-in for MCP servers (§1.2). The templates ship with the app and are never fetched, and nothing records which template a server came from.

**Deferred MCP tools.** A provider's prompt cache serves a request up to the first part that differs from an earlier one, and the tool definitions come first (Anthropic puts them before the system prompt), so each server turned on or off, and each `tools/list_changed`, makes the next request a miss from its start; many MCP tools also fill the context of every request. Anthropic's own API and OpenAI's Responses API can add a tool's definition at the end of the context when the model needs it, but Chat Completions servers, Anthropic-compatible vendors, and local servers such as Ollama cannot, so Hatoba does the same on its own side for every protocol: the tool definitions stay fixed, a tool's definition reaches the model in a tool result, and the model calls the tool through a fixed tool.

- Every request offers `search_tools` and `call_mcp_tool` and no MCP tool's own definition, however few the tools are, so there is one way to get right ([#340](https://github.com/scarletkc/Hatoba/issues/340)). Both are there without any MCP server too, so the first server turned on does not change the definitions either.
- An `mcp_tools` note lists the tools on a conversation's first message, and again on a later one when the list differs from the newest note in the context. No note counts as an empty list, so a conversation without MCP tools is told of none. The tools of each server are in name order, so a server that lists them in another order changes nothing. A summary starts with the list as it is then, so a message after it has the note only when the list changed since. A retry whose lists changed since the message carries them in its requests, without storing a message.
- A list too long for its share of the context window gives the largest servers by their count alone. An unknown context window counts as 32,000 tokens here, unlike everywhere else, because a server listed by its count only costs a search.
- Conversations from before Hatoba deferred every MCP tool hold calls under the tools' own names. They are sent as they are, since providers accept calls of tools a request does not offer, and a model that goes on calling a tool that way still reaches it. Such a history shows tools without a list, so its next message has the note even when there are none.
- `call_mcp_tool` resolves the tool from the names the model was told, in the newest message or its latest `search_tools` call, so a name keeps its meaning when a server goes away during a turn. It counts as a call of that tool for approvals and allowances, and arguments that do not match the tool's input schema fail without asking, since nothing would run.
- Anthropic's own API could take deferred tools natively (`defer_loading` and `tool_reference` blocks), but a request whose history references a tool no longer offered then fails with a 400, so Hatoba does not use it.

## 13.10 Custom instructions and host notes

Custom instructions (`Settings.ai.custom_instructions`, synced) apply to every conversation; AI notes (`ai_notes` on the host item) apply to conversations on that host and sync, back up, and duplicate with it. Both go into every request's system prompt, Compact's included, so they reach the provider and use context in every request; long procedures belong in a skill, which the model reads only when it needs it. They keep their text as written, and only a closing tag of their own section is escaped.

## 13.11 Commands and mentions

The input box takes commands and mentions as Claude Code does: `/` at the start runs a command, and `@` at the start of a word attaches context.

- Each enabled skill is a command, and so is each prompt of a running MCP server.
- A skill command attaches the skill's `SKILL.md` in a `skill` block, filling `$ARGUMENTS`, `$ARGUMENTS[N]`, and `$N` from the text after the command (shell-style quoting for positional arguments; values are not expanded again; write `\$1` for a literal `$1` such as in `awk`; or appending `ARGUMENTS: <text>` when none receives it), which saves a `read_skill` round trip and leaves the system prompt and tools as they were.
- `@` lists files and folders on the session's host over an exec channel with a fixed script that never uses `sudo`, and the resources of the conversation's running MCP servers. A picked item is read when it is picked.
- Opening the menu starts the conversation's MCP servers, as its next message would. Logs carry whether a prompt or resource was fetched, never its arguments, URI, or text, nor a path on the host.

## 13.12 Memory

The assistant keeps notes for later conversations, as Claude Code's auto memory does: corrections, preferences, and facts about the user's hosts and setup. Custom instructions are what the user writes; memories are what the assistant saves, and the user can read and change them.

- A memory is an `ai_memory` item (§5.1) with a `name`, a `content` and an optional `description`, one item each, so memories saved on different devices never conflict. Its scope is global, a saved host (`host_id`), or a computer's local terminal (`local`). Memories saved before scopes existed are global, and deleting a host deletes its memories.
- A conversation sees the global memories and those of its saved host or local computer, so memories of other hosts stay out of its context; on a quick-connect target or nowhere it sees only the global ones.
- While `Settings.ai.memory` is on (synced, on by default), requests offer the `memory` tool, which runs without asking in every mode.
- A memory with a description is listed in the note by it, and the tool's `read` returns its content, so a long memory, such as how a host is deployed, takes no room in the conversations that don't need it, and its `edit` changes part of the content or the description without saving the whole memory again. One without a description shows in full, because a correction or preference only works while it is in the context. Each scope's limit counts what its note shows.
- The memories go in a `memory` note before a conversation's first message and at the start of each summary, so a memory saved during a conversation changes neither its system prompt nor the context before it. Where a memory differs from the custom instructions or host notes, those win.
- `hatoba memory` gives other programs a saved host's memories only. The global memories stay in the app, as the custom instructions do, since they are for the assistant and coding agents keep their own.

## 13.13 Command suggestions

A model can suggest the rest of a command at a shell prompt, as Copilot and Cursor complete code in an editor, after the history, the snippets, and the server's history found nothing.

- The model is `Settings.ai.suggest_model` (synced), none at first.
- Each request is one of its own, outside every conversation, with no tools and the lowest thinking level the model offers. It carries the line as typed, the session's kind (SSH, Telnet, serial, or local with its shell), the server's OS and the shell's directory when known, the session's recent commands, and the last lines of the screen, unless a full-screen program runs. Those lines can hold secrets typed or printed there, which §4.4 covers.
- After an authentication or quota error, no request is sent for a while, or until the model, its provider, or its ChatGPT sign-in changes.
