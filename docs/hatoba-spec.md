# Hatoba architecture and requirements

## 0. Scope and conventions

This document holds what the code can't show: the core principles, the security and threat model, the formats and protocols that older apps and separately deployed Workers depend on, what is out of scope, and why a decision was made, with its issue link where there is one.

The code is the source of truth for what Hatoba does. When this document describes a behavior differently, the code wins: fix or delete the description. The rules are the opposite case: code that breaks a core principle, the security model, or a format or protocol here is a bug in the code. How a feature works is not written here; the code, its tests, and the built-in `hatoba` skill (`crates/hatoba-ai/src/skills/builtin/hatoba`), which describes the app to its users, say it.

The visuals come from the design tokens and shared components in `packages/ui` (`@hatoba/ui`), which the component gallery shows in each state ([development guide](development.md#run)). New pages and elements are built from them in the same style.

**Windows is the first platform.** §9.1 covers what it does differently, and §9.2 what macOS does differently.

Section numbers stay as they are, since code and other documents refer to them.

---

## 1. Product overview

Hatoba is an open-source desktop SSH client, similar in scope to Termius: it keeps hosts, keys, and terminal sessions in one place, with an AI assistant beside each terminal (§13). It differs from similar products in three ways:

1. **The sync backend runs in the user's own Cloudflare account** (Worker + D1), with no dependency on any official Hatoba server.
2. **End-to-end encryption.** All data is encrypted on the client before it leaves the device. A leak of the Worker, the D1 database, or even the whole Cloudflare account exposes no plaintext.
3. **A minimal, Apple-style interface** built for developers who use it heavily every day, with medium-to-high information density.

### 1.1 Target users

Individual developers, indie developers, and operators who manage several VPSs.

### 1.2 Out of scope

- Team sharing and multi-user vaults, and a sync service hosted by Hatoba.
- Mobile apps for now; principle 4 in §3.2 keeps room for them.
- Protocols other than SSH, Telnet, and serial: RDP, VNC, and FTP are not planned, and [#60](https://github.com/scarletkc/Hatoba/issues/60) tracks Mosh.
- SSH agent forwarding and X11 forwarding. Quick connect accepts `-A`, `-X`, and `-Y` and connects without forwarding, as `ssh` does when forwarding is not possible.
- OAuth sign-in for MCP servers: the templates offer only services that accept a static token.

---

## 2. Tech stack

- Desktop shell: Tauri 2 on Windows (WebView2), macOS (WKWebView), and Linux (WebKitGTK). Frontend: React, TypeScript, Vite, Zustand, and `@xterm/xterm`.
- Backend: Rust stable with tokio. IPC types are generated from Rust with tauri-specta, never written by hand.
- SSH and SFTP: `russh` and `russh-sftp`. Local terminal: `portable-pty` (ConPTY on Windows).
- Cryptography, all in Rust: `argon2`, `hkdf`, `sha2`, `aes-gcm`, `getrandom`, `subtle`, `zeroize`.
- HTTP: `reqwest` with rustls. MCP client: `rmcp`, the official Rust SDK, with client features only.
- Sync service: a Cloudflare Worker in TypeScript (Hono) with D1.

---

## 3. Architecture

### 3.1 Overview

The Rust backend holds every secret and does all decryption; the WebView renders what Rust sends it. What leaves the device is ciphertext to the user's own Cloudflare account (through the Worker, or through the D1 REST API in direct mode), SSH and Telnet traffic to the user's servers, what a serial session sends to its device, and the AI assistant's requests to the model and search providers and MCP servers the user configured.

`hatoba-core` (crypto, vault, data model, local store, sync engine), `hatoba-ai` (model providers, web tools, MCP client), and `hatoba-assistant` (the assistant's runtime) do not depend on Tauri, and `hatoba-ai` does not depend on `hatoba-ssh` either.

### 3.2 Core principles

1. **Secrets exist only inside the Rust process.** The WebView never receives the vault key or private keys in plaintext, and a saved password, API key, or MCP environment or header value only while the user asks to see it. The frontend receives only the metadata it displays (host names, addresses, tags, fingerprints, and booleans such as `has_password`). A password typed into a form goes one way to Rust. The one way back is the Show button of a saved SSH, Telnet, or proxy password, a chat or search provider's API key, or an MCP server's environment or header value: a command returns that one secret, and the frontend keeps it only while it is shown, never in a store, a log, or the AI assistant's context.
2. **Local first.** Every read and write goes to the local SQLite database first, and sync runs in the background. Without a network, or without sync configured, every feature works.
3. **Local and cloud data use the same ciphertext format.** The local database also stores only ciphertext, which is decrypted in memory after unlock.
4. **`hatoba-core` does not depend on Tauri**, so a future mobile app (Tauri 2 mobile, or Flutter through flutter_rust_bridge) can reuse it. It takes on no desktop-only dependency, and platform capabilities such as the keychain and biometrics are injected through traits.
5. **No Hatoba-only restrictions** ([#119](https://github.com/scarletkc/Hatoba/issues/119)). Defaults match comparable tools: Claude Code, Codex, and Cursor for the AI assistant, and OpenSSH, Termius, Tabby, Windows Terminal, 1Password, and Bitwarden for the rest of the app. Hatoba adds no safeguard, approval, confirmation, or limit that they don't have. Text shown up front stays only when the user needs it to finish a task or it prevents real data loss; requirements go into links, defaults, or error messages.

---

## 4. Security model and encryption

### 4.1 Key hierarchy

```
master password
 └─ Argon2id(kdf_salt, m=64 MiB, t=3, p=4) → master_key (32B)
     ├─ HKDF-SHA256(info="hatoba/enc/v1")  → enc_key  (32B)  used only on the client
     └─ HKDF-SHA256(info="hatoba/auth/v1") → auth_key (32B)  sent to the Worker to sign in

vault_key (32B, random)
 ├─ AES-256-GCM(enc_key)      → protected_vault_key   stored locally and in the cloud
 └─ AES-256-GCM(recovery_key) → recovery_vault_key    stored locally and in the cloud

recovery_code (128 random bits, shown to the user once)
 ├─ HKDF-SHA256(info="hatoba/recovery/v1")      → recovery_key
 └─ HKDF-SHA256(info="hatoba/recovery-auth/v1") → recovery_auth

each item → AES-256-GCM(vault_key)
```

- KDF parameters are stored as JSON in `kdf_params` (including the algorithm name and version), so the parameters can change later without old data getting stuck.
- The client enforces minimum KDF parameters and rejects anything below them, whether it comes from the Worker or the local database. `KdfFloor::PRODUCTION` in `crates/hatoba-core/src/crypto.rs` defines the minimums.
- The recovery code gets a 32-bit checksum and is shown as 8 groups of 4 Crockford Base32 characters, which is easy to write down and lets the app check what the user types. `crates/hatoba-core/src/recovery.rs` implements the format.
- Changing the master password only generates a new salt and re-encrypts `protected_vault_key`. **No data item is re-encrypted.**
- The server stores only `SHA-256(auth_key)` and `SHA-256(recovery_auth)`. Both inputs have high entropy, so SHA-256 is enough. Getting the master password back from them still means trying candidates through Argon2id one by one.

### 4.2 Encryption format (envelope)

```json
{ "v": 1, "n": "<base64, 12-byte random nonce>", "c": "<base64, ciphertext + GCM tag>" }
```

- Every encryption generates a new random nonce.
- The AAD of an item is the UTF-8 string `hatoba/item/v1/{item_id}`, so ciphertext moved onto a different item fails to decrypt. A device name has `hatoba/device/v1/{device_id}`, `protected_vault_key` has `hatoba/vault-key/v1`, and `recovery_vault_key` has `hatoba/recovery-vault-key/v1`.
- The plaintext is the item's JSON (§5.1), which includes the `type` field. **The item type never appears in plaintext in any storage.**

### 4.3 Runtime security

- After unlock, vault_key and decrypted items live only in Rust memory, and they are cleared with zeroize on lock.
- The vault locks after a time without keyboard or mouse input anywhere on the system, when the system sleeps (on by default), and on demand. Windows and macOS report the system's idle time; on Linux only input in Hatoba's window counts. Both settings are per device.
- By default, established SSH, Telnet, and serial sessions and local shells stay connected while locked, and the UI is covered: dialogs are hidden, pending confirmations are cancelled, and sessions take no input, no keystrokes, no SFTP commands, no resource usage readings, and no file drops, until unlocked. A device-local setting disconnects them on lock instead.
- Logs never contain passwords, private keys, the vault key, session tokens, terminal content, AI provider API keys, MCP server environment and header values, MCP server stderr, or AI conversation content (messages, tool inputs, and tool results). Each SSH connection attempt is logged at the info level with its host, port, user name, and kind of authentication, and a failure with its error code and kind but not the error's text, so that a reported connection problem can be traced.
- Tauri hardening: CSP `default-src 'self'`, no remote content, least-privilege capabilities, devtools disabled in release builds, and no shell plugin.
- Local unlock failures add a delay: none for the first 3, then doubling each time up to 1 minute. The failure count survives a restart, and Argon2id does not run during the delay.
- Windows Hello unlock is bound to vault_key cryptographically: a Hello credential (`KeyCredentialManager`) signs a fixed challenge, HKDF derives a wrapping key from the signature, and the wrapped vault_key goes to Credential Manager. A `UserConsentVerifier` prompt alone is not enough, because it has no cryptographic binding to vault_key. A stored unlock that no longer works (credential gone, ciphertext that no longer opens, another vault's key) is removed, and the lock screen says that Windows Hello was turned off, never that the password is wrong.
- Touch ID unlock (macOS) uses a Secure Enclave P-256 key with `privateKeyUsage` and `biometryCurrentSet` access control that is not stored in the keychain: HKDF over the ECDH of that key and an ephemeral P-256 key gives the wrapping key, and the key blob, the ephemeral public key, and the wrapped vault_key are kept in one file (mode 0600) in the app data directory. The ad-hoc signed build has no keychain access group, so the data protection keychain and its biometric access control are not available to it; once the build is signed with a Developer ID, this moves to a data protection keychain item with a biometric access control, with a one-time re-enroll. An `LAContext` prompt alone is not enough, for the same reason as above. A record that no longer opens is removed as for Windows Hello.
- A copied password is cleared from the clipboard, if it is still there, after a delay chosen per device.
- The master password needs at least 8 characters; strength (zxcvbn) only warns.
- PIN unlock, per device: Argon2id with the vault's KDF parameters and the PIN's own salt, then HKDF, gives the PIN key. `meta.pin` keeps the salt, the parameters, the PIN key sealed under vault_key, and the failure count. vault_key wrapped by the PIN key is held in memory across a lock and never written to SQLite. Five wrong PINs in a row drop it, and only a full unlock (master password, recovery code, Windows Hello, Touch ID) brings the PIN back. **Require the master password after a restart** is on by default; turned off, the wrapped vault_key also goes to the system credential store.

### 4.4 Threat model

| Scenario | Outcome |
|---|---|
| The Cloudflare account, Worker, or D1 is stolen or exported | The attacker gets only ciphertext and KDF parameters and has to brute-force the master password through Argon2id |
| Network man-in-the-middle | Traffic uses HTTPS. Even if that is broken, the content is ciphertext |
| Maliciously modified Worker code | It cannot decrypt data, but it can delete data, roll it back to an older version, or deny service. Local copies are unaffected. There is no rollback detection |
| The Cloudflare sign-in or API token used for in-app deployment leaks | Either can change or delete every Worker and D1 database in the accounts it reaches, including the sync data, and can replace the Worker with modified code (the row above). The app holds it only in memory during a deployment (§6.7) and never stores it, so a stolen device or local database does not expose it. A sign-in's access token is issued for an hour, and the app asks Cloudflare to revoke it when the deployment ends. The hour is what bounds a leaked one: Cloudflare does not apply a revocation everywhere at once (§6.7). An API token is safest with only the two permissions in §6.7, one account, and a short expiry, or deleted after the deployment |
| A malicious Worker reads `auth_key` during sign-in | `enc_key` and `vault_key` cannot be derived from `auth_key` (the one-way derivation in §4.1) |
| A malicious Worker returns weakened KDF parameters from `/v1/prelogin` | The client refuses to sign in, per the minimums in §4.1 |
| Someone holds a valid full session token | They can change the master password (`PUT /v1/vault/password` does not ask for the old one). After losing a device, revoke it from another device and consider changing the master password |
| Someone holds the recovery code | That equals holding the whole vault: the code decrypts `vault_key` and can reset the master password through `/v1/recover` |
| Someone holds an encrypted backup and the master password it was exported under | They can read everything in the backup, also after the master password changes. The `recovery_auth` in it (§8.1) lets them reset the cloud vault's master password through `/v1/recover` and read newer data too, once they know the Worker's URL, which the backup does not hold; in D1 direct mode they need the API token instead. After such a leak, create a new recovery code as well as changing the master password: the backup's `recovery_auth` then no longer works |
| Text on the screen, in command output, or in a fetched page steers the AI assistant (prompt injection) | In manual approval mode, commands that only read, `read_file`, `grep`, `glob`, and what the user allowed run without asking, and every other command, terminal input, file change, and URL waits for the user; without asking, data leaves only in `web_search` queries, to the search provider the user chose or the model's provider, and in URLs on domains the user allowed. A command, terminal input, or URL that runs without the approval it needs, such as a command the read-only check (§13.5) wrongly lets through, is a bug, fixed like any other, not a breach of this model. In Auto mode, a call runs without asking when the judge (§13.5) finds that the user did not forbid it and that it only reads or is what the user asked for, so a change, a deletion, and data sent elsewhere run when the user asked for them. A command, terminal input, or MCP call asks all the same when it touches credentials, grants access, weakens security, or runs code brought in on the fly (packages and images from a package manager's or container tool's configured sources do not count), and a file change asks all the same when it touches credentials, writes a file that controls logins, privileges, scheduled jobs, or startup, or writes text that grants access or weakens security. Only the user's words count as asking, but injected text reaches the judge through tool results, screen lines, MCP descriptions and annotations, and the messages and calls of an assistant it has steered, and can still move its answers. The hard rules, the hazards that ask whatever the user asked for, and the card for every unsure answer bound this. In bypass mode the assistant can run what it is steered to on the session's host, and `fetch_url` can carry data out in the URL it fetches. Auto and bypass are chosen per device and per conversation |
| The judge of Auto mode leaks or keeps what it receives | It holds what each judge request carried (§13.5), the assistant's replies and the newest results of the conversation's calls included. A judge that is a model of the conversation's own provider adds no recipient, unless that provider is a gateway that hands each model's requests to that model's operator: then the judge's operator may be one more. A System One endpoint or another provider's model is one more, and so is its operator |
| The model of command suggestions leaks or keeps what it receives | It holds what each request carried (§13.13): the line being typed, the session's recent commands, and the last lines of the screen, which can hold secrets typed or printed there. Its provider and that provider's operator are recipients as the assistant's are (the row below) |
| The AI model provider leaks or keeps conversation data | It holds what the assistant sent it, which "What the provider receives" in [§13.1](ai-assistant.md#131-architecture) lists: messages and their attachments, screen text, tool results, and the few vault fields named there. The quick model can add recipients of what the user typed in each conversation's first message: its provider, when that is another one, and its operator, when its provider is a gateway that hands each model's requests to that model's operator. The identification string the session's SSH server sent names the server's software and often its OS |
| A `stdio` MCP server, or an imported skill, is malicious | A `stdio` server runs with the user's privileges, so adding one is like installing software. MCP tool descriptions and skill text reach the model as instructions, so the settings show them and skill import lists every file it saves, and MCP tool results are treated as data like terminal output (§13.8, §13.9) |
| Someone can run programs as the user while Touch ID is on | The record only works on this Mac's Secure Enclave, but on the ad-hoc signed build a program that restores the key from the file can use it without Touch ID, so Touch ID protects the vault about as well as the user's OS account does. The keychain design for a Developer ID build closes this |
| Someone can read the system credential store as the user, while the PIN works after a restart | The store holds vault_key wrapped by the PIN key, so they can try PINs offline without the limit of five; such a PIN protects the vault about as well as the user's OS account does. A PIN that needs the master password after a restart is only in memory, and is gone when the app quits |
| The device is compromised while unlocked | Out of scope |
| The master password is forgotten and the recovery code is lost | The data cannot be recovered. This is by design, and the UI must say so clearly |

### 4.5 Data visible to the server

The columns the server stores are defined by the migrations in §5.3, where items and device names are §4.2 envelopes.

**The server cannot see**: the master password, `master_key`, `enc_key`, `vault_key`, the recovery code, any item plaintext, or item types (the type is inside the encrypted plaintext).

**Metadata the server can see**: the number of items, their IDs, ciphertext sizes, modification times, the number of devices, sign-in and sync times, and the IP addresses Cloudflare sees anyway. AI conversations add items as they grow (§13.7), so these numbers also show when and how much the assistant is used.

---

## 5. Data model

### 5.1 Item types (plaintext before encryption)

`Item` in `crates/hatoba-core/src/model/item.rs` defines each item's plaintext JSON. Synced data is read by every app version that shares the vault, so changes to it follow these rules:

- Item IDs are UUIDv7, except the single settings item, whose ID is `settings`.
- The `type` field names the item type.
- Reading tolerates unknown and missing fields, so different app versions can read each other's data. A field added later is optional, has a default when it is missing, and is left out while it holds that default.
- Each item carries `updated_at`, milliseconds since the epoch, which conflict resolution compares (§6.4).
- Something an older version must not misread gets a type of its own rather than a new variant of an existing one: Telnet and serial hosts are `telnet_host` and `serial_host` items, not protocols on `host`, so a version that lacks these types skips them instead of reading them as SSH hosts.
- A value an older version does not know in a field that has no fallback, such as a key's `algorithm`, makes the whole item unreadable to that version. It skips the item and keeps the row, as it does for an item type it lacks.
- An item's envelope must stay under the Worker's 64 KB limit (§6.2). Items that can grow past it are split (AI conversation entries, §13.7) or limited where the user edits them.
- Device-local data such as the last connection time, the panel widths, and the port of a serial host is **not synced**. Otherwise every connection would cause a write and a potential conflict.

`terminal.right_click` and `terminal.confirm_multiline_paste` in the settings item were device-local in earlier versions. Each device moves its own values once into those fields while they are still absent: right after unlock with sync off, and with sync on only after the first successful sync round, so the move changes the latest settings the server had and does not outdate edits other devices had uploaded (§6.4).

### 5.2 Local SQLite

The local database is `vault.db` in the app's local data directory, with SQLite's `vault.db-wal` and `vault.db-shm` beside it:

| Platform | Location |
|---|---|
| Windows | `%LOCALAPPDATA%\app.hatoba.desktop\vault.db`, next to the `logs` folder |
| macOS | `~/Library/Application Support/app.hatoba.desktop/vault.db` |
| Linux | `$XDG_DATA_HOME/app.hatoba.desktop/vault.db`, by default `~/.local/share/app.hatoba.desktop/vault.db` |

The database holds device-local data (the device ID, the sync cursor, the local preferences), so it must not live in a directory that roams with the user profile. On Windows that rules out `%APPDATA%`: roaming profiles copy it to other machines, which would then share one device ID, and it is often redirected to a network share, where SQLite's WAL is unreliable.

- `MIGRATIONS` in `crates/hatoba-core/src/store.rs` defines the tables. A schema change adds a migration and never edits an existing one. Device-local columns and tables (`LOCAL_COLUMNS`, `LOCAL_TABLES`) are added without changing the schema version, which the synced vault shares.
- The database holds no secret and no host name in plaintext. Items are §4.2 envelopes, and device-local data that names hosts or holds secrets is sealed under the vault key: the recent quick-connect targets, the AI approvals saved on this device, this device's ChatGPT sessions, the command history, and the AI file snapshots. The logs do name the hosts connected to (§4.3).
- The sync session token, the Cloudflare API token of D1 direct mode, vault_key wrapped by the PIN key (while the PIN works after a restart), and vault_key wrapped for Windows Hello live in the system credential store (Windows Credential Manager, the macOS Keychain, or the Secret Service on Linux). They are never written to SQLite and never synced. The Cloudflare sign-in or API token for in-app deployment and the setup token are not stored anywhere (§6.7).

### 5.3 D1 schema

One Worker deployment serves one user (a single vault). The migrations in `workers/sync/migrations/`, applied in file-name order starting with `0001_init.sql`, define the schema, which the Worker and D1 direct mode share:

- `meta`: a single row (`id = 1`) with the KDF parameters, `SHA-256(auth_key)`, `SHA-256(recovery_auth)`, the two wrapped vault keys, the global `seq`, and `created_at`, the time of setup, by which a client tells this database from another one that holds the same vault (§6.3).
- `items`: item envelopes, `revision`, `seq`, the deletion flag, and the update time. `seq` increases globally and drives incremental pulls.
- `sessions`: used only in Worker mode. It stores `SHA-256(session_token)`, the device ID, the device name encrypted with vault_key, and the session `scope` (full session or recovery session).

---

## 6. Sync

### 6.1 Two sync backends

The sync engine talks to either backend through the `SyncBackend` trait.

**Worker mode (recommended)**: the user deploys `workers/sync` to their own Cloudflare account, and the client calls the §6.2 API over HTTPS. The user can instead run the same code on their own machine as the self-hosted server (`workers/sync/node`, the `ghcr.io/scarletkc/hatoba-sync` image), which keeps the database in SQLite. The client talks to it as to a Worker, and the app offers no deployment or upgrade for it.

**D1 direct mode**: the user enters an Account ID and an API token and picks one of the account's D1 databases, and the client runs SQL through `POST https://api.cloudflare.com/client/v4/accounts/{account_id}/d1/database/{database_id}/query`. The schema is the same as in Worker mode, without the `sessions` table, and concurrent writes are detected by running `UPDATE ... WHERE revision = ?` and checking whether the statement returned the row. Such a token usually has edit access to every D1 database in the account, which the setup says, and it is stored only in the device's credential store.

D1 has no sessions to revoke, so direct mode gives a password or recovery change the effect of `PUT /v1/vault/password` in another way. The change applies only while the remote still holds the hash of the password or recovery code that the client proved and, for the password, still holds the `recovery_vault_key` that the client has, so a device that missed an earlier change cannot undo it. If a Worker serves the same database, the change also deletes its sessions, so the devices that sync through it sign in again too. Every round first compares the remote's salt, KDF parameters, and wrapped vault keys with the local ones, and when they differ the device has to sign in again, as after a revoked session: a round never takes over new metadata by itself, because without the password nothing shows that it wraps this vault's key (§4.4).

### 6.2 Worker API

All endpoints live under `/v1`. Requests and responses are JSON (`Content-Type: application/json`, anything else gets `415`). Endpoints that need a session take `Authorization: Bearer <session_token>`. Within one `api` number (§6.7), changes are additive, so a newer Worker keeps serving older apps.

#### Conventions

- All timestamps are Unix milliseconds (matching `updated_at` in item plaintext), including `created_at`, `last_seen`, and `expires_at`.
- `auth_key`, `recovery_auth`: 32 bytes in **standard base64 (with `=` padding)**. The client sends the raw value, and the server stores its `SHA-256` (hex).
- `kdf_params`: a **JSON string** (the client serializes the parameter object to a string). The server stores and returns it unchanged without interpreting it. It must be a JSON object of at most 1 KB.
- `kdf_salt`: an opaque string of 16 to 256 characters (`A-Za-z0-9+/_=-`). The server does not decode it.
- `protected_vault_key`, `recovery_vault_key`, `device_name`, and item `envelope`: opaque strings stored as is, at most 4 KB, 4 KB, 4 KB, and 64 KB respectively (in UTF-8 bytes).
- `device_id` and item `id`: `[A-Za-z0-9_-]`, 1 to 64 characters (UUIDs and the literal `settings` both qualify).
- Error responses: `{ "error": "<code>", "message": "..." }`. `message` may be omitted and never echoes submitted values.

#### Endpoints

| Method | Path | Auth | Description |
|---|---|---|---|
| GET | `/v1/health` | None | `{ service: "hatoba-sync", version, api: 1, initialized }`, plus `self_hosted: true` from the self-hosted server. `503 database_unavailable` when D1 is unavailable or not migrated |
| GET | `/v1/prelogin` | None | `{ kdf_salt, kdf_params }`. `404 not_initialized` before setup |
| POST | `/v1/setup` | Setup token | Initializes meta for the first time. `201 { initialized: true }` on success, `409 already_initialized` if already set up, `401 invalid_setup_token` for a wrong token, `503 setup_token_not_configured` when none is configured |
| POST | `/v1/login` | None | `{ auth_key, device_id, device_name }` → `{ session_token, expires_at }` |
| POST | `/v1/recover` | None | `{ recovery_auth, device_id, device_name }` → `{ recovery_vault_key, kdf_salt, kdf_params, session_token, expires_at }` (recovery session) |
| GET | `/v1/vault` | Full session | `{ schema_version, kdf_salt, kdf_params, protected_vault_key, recovery_vault_key, seq, created_at }`. Workers before 0.1.7 send no `created_at` |
| GET | `/v1/items?since=&limit=` | Full session | Incremental pull: `{ items, next_since, has_more }` |
| POST | `/v1/items` | Full session | Batch push: `{ changes: [...] }` → `{ results: [...] }` |
| PUT | `/v1/vault/password` | Full or recovery session | Changes the master password: atomically updates meta and revokes sessions. `200 { ok, relogin_required }` on success |
| GET | `/v1/devices` | Full session | `{ devices: [{ device_id, device_name, created_at, last_seen, expires_at, current }] }` |
| DELETE | `/v1/devices/:device_id` | Full session | Revokes that device's session with `204`. A device can revoke itself, and an unknown device also gets `204` |

#### Server requirements

- **Setup token**: the Worker secret `SETUP_TOKEN`, set at deployment with `wrangler secret put SETUP_TOKEN` or by the app (§6.7). It stops someone else from initializing a freshly deployed, unconfigured Worker before you do. Without the token, `/v1/setup` always refuses (`401`), and it returns `503` when the secret is not configured. The secret can be deleted after initialization. The comparison runs in constant time, and so does the `auth_hash` comparison.
- **Sessions**: a token is 32 random bytes (base64url), and D1 stores only its SHA-256. It is valid for 30 days and slides forward on use (the renewal is written at most once a minute). Each device (`device_id`) keeps only one session of each kind. The insert checks again, in the same transaction, that the credential the session is issued for still matches `meta`, so a sign-in or recovery that overlaps a password change gets `401` instead of a session that outlives the change.
- **Recovery sessions**: a session issued by `/v1/recover` is valid for 15 minutes and can call only `PUT /v1/vault/password`. Other endpoints return `403`.
- **Rate limits**: `/v1/setup`, `/v1/login`, and `/v1/recover` allow 10 requests per minute for each source IP and endpoint, through the Workers Rate Limiting binding, and return `429` beyond that. Each Cloudflare data center counts separately.
- **Size limits**: at most 100 changes per push, and at most 64 KB per envelope.
- **No CORS headers**: client requests come from Rust, not a browser, so third-party web pages in a browser cannot call the Worker cross-origin.
- **No secrets in logs**: tokens, `auth_key`, envelopes, and request bodies are never logged. Every response carries `Cache-Control: no-store`.

#### POST /v1/setup

```http
POST /v1/setup
Authorization: Bearer <SETUP_TOKEN>
Content-Type: application/json

{
  "schema_version": 1,
  "kdf_salt": "<opaque salt>",
  "kdf_params": "{\"alg\":\"argon2id\",\"version\":19,\"m_kib\":65536,\"t\":3,\"p\":4}",
  "auth_key": "<base64, 32 bytes>",
  "protected_vault_key": "<envelope>",
  "recovery_vault_key": "<envelope>",
  "recovery_auth": "<base64, 32 bytes>"
}
```

#### GET /v1/items

Incremental pull by `seq`: the items with `seq > since`, in `seq` order. `since` defaults to 0. `limit` defaults to 500 with a maximum of 1000 (larger values are capped at 1000). Invalid values return `400`.

```json
{
  "items": [
    { "id": "0192...", "envelope": "{\"v\":1,...}", "revision": 4, "seq": 1207, "deleted": false, "updated_at": 1790000000000 }
  ],
  "next_since": 1207,
  "has_more": false
}
```

`next_since` is the `seq` of the last item on the page (the given `since` for an empty page). Deleted items are tombstones: `deleted: true, envelope: null`.

#### POST /v1/items

```json
{ "changes": [
  { "id": "0192...", "base_revision": 3, "deleted": false, "envelope": "{\"v\":1,...}", "updated_at": 1790000000000 }
]}
```

- `base_revision = 0` means create. Otherwise it must equal the item's revision on the server (optimistic concurrency).
- Delete: `deleted: true` with `envelope` set to `null` (or omitted). A change that is not a deletion needs a non-empty `envelope` string.
- `updated_at` is optional. The server time is used when it is omitted.
- At most 100 changes per request, and more return `413 too_many_changes`. The same `id` cannot appear twice in one request.
- Structural errors (missing fields, wrong types, invalid IDs, `deleted` inconsistent with `envelope`, duplicate IDs) make the **whole request** return `400`, and nothing is written.

The valid changes of a request are one D1 batch, which D1 runs as a transaction: it raises `meta.seq`, starting from the larger of `meta.seq` and the highest item `seq`, and gives each change a `seq` of its own. A create gets `revision = 1`, and an update raises `revision` by one. A create of an item that exists, or an update whose `base_revision` is not the item's `revision`, is a conflict: it changes nothing, and the server returns the item's row.

`results` follow the request order:

```json
{ "results": [
  { "id": "0192...", "status": "ok", "revision": 4, "seq": 1207 },
  { "id": "0193...", "status": "conflict",
    "server": { "revision": 6, "seq": 1190, "deleted": false, "envelope": "...", "updated_at": 1790000000000 } },
  { "id": "0194...", "status": "error", "error": "too_large" },
  { "id": "0195...", "status": "error", "error": "not_found" }
]}
```

| status | Meaning |
|---|---|
| `ok` | Written. Returns the new `revision` and `seq` |
| `conflict` | `base_revision` does not match the server (including a create whose ID already exists). `server` is the item's state on the server (`envelope` is `null` for a tombstone). The client resolves it per §6.4 and retries |
| `error` / `too_large` | A single envelope exceeds 64 KB. **Only this change is affected**, so one oversized item does not block the whole push queue |
| `error` / `not_found` | `base_revision > 0`, but the server has no such item (for example after a database reset). The client can upload it again as a new item (`base_revision = 0`) |

`seq` increases monotonically across the vault but may have gaps (a conflicting attempt also uses up a seq). The client relies only on it increasing.

D1 direct mode writes the same tables without the Worker, assigning `seq` inside each `INSERT` or `UPDATE` statement and catching `meta.seq` up at the end of each batch. Both modes allocate the next `seq` the same way, so devices on the two modes can share one database without two changes getting the same `seq`. A change that shares its `seq` with another one can still be missed by a device whose pull cursor already passed that number; turning sync off and on again on that device resets its cursor, and the next sync pulls every item again.

#### PUT /v1/vault/password

```json
{
  "kdf_salt": "...", "kdf_params": "{...}",
  "auth_key": "<base64, 32 bytes>",
  "protected_vault_key": "<envelope>",
  "recovery_vault_key": "<envelope>", "recovery_auth": "<base64, 32 bytes>"
}
```

`recovery_vault_key` and `recovery_auth` are either both present (rotating the recovery code) or both absent. Updating `meta` and revoking sessions happen in one transaction:

- Full session: revokes **all other** sessions, and the caller stays signed in (`relogin_required: false`).
- Recovery session: revokes **all** sessions, including the caller's (`relogin_required: true`), and the client must sign in again with the new password.

When the caller's session no longer exists by the time the transaction runs, for example because another password change revoked it, the transaction changes nothing and the request gets `401`.

#### Error codes

| HTTP | `error` | When |
|---|---|---|
| 400 | `invalid_request` / `invalid_json` | Missing field, wrong type or format / JSON that cannot be parsed |
| 401 | `unauthorized` / `invalid_session` | No token / unknown or expired token |
| 401 | `invalid_credentials` | Wrong `auth_key` or `recovery_auth` |
| 401 | `invalid_setup_token` | Missing or wrong setup token |
| 403 | `insufficient_scope` | A recovery session called an endpoint other than `PUT /v1/vault/password` |
| 404 | `not_initialized` / `not_found` | Not set up yet / unknown path |
| 409 | `already_initialized` | Setup called again |
| 413 | `too_many_changes` / `payload_too_large` | More than 100 changes / request body too large |
| 415 | `unsupported_media_type` | The request body is not JSON |
| 429 | `rate_limited` | Rate limit hit (with `Retry-After: 60`) |
| 500 | `internal_error` | Unexpected error (details are not returned to the client) |
| 503 | `setup_token_not_configured` / `database_unavailable` | Secret not set / D1 unavailable or not migrated |

### 6.3 Client sync flow

- A round pulls from the saved cursor until `has_more` is false, then pushes every dirty item. A failed sync never affects local use, and the next trigger retries with exponential backoff.
- The client never sends an envelope over 64 KB: the server would refuse it with `too_large`, and a few of them in one request could pass the Worker's request body limit and fail the whole push. Such an item stays dirty while the other items sync, and the sync status page names it until it is shortened or deleted.
- Locking the vault, **Disconnect**, and installing another backend end the current connection: its rounds are cancelled, drop their request in flight, and no longer change the local vault, and its backend forgets its credentials. **Disconnect** waits for the running round to stop before it deletes the session, the API token, and the configuration, so nothing writes the cursor, revisions, or the last sync time afterwards. A request already sent may still be applied by the server; the next round on that remote adopts the result like a lost response, without a conflict.
- Revisions mean something only to the remote they came from, so the client keeps that remote's `created_at` with them, and **Disconnect** keeps both. Setting up sync again resumes from them (Flows A and C, §6.6) only on a remote that sends the same `created_at`. Any other remote gets every item marked dirty with revision 0 and a pull from the start: another database, or one that sends no `created_at`. Signing in again to a remote that sends a `created_at` does the same unless it is the one kept: the remote refused the session, which a server set up again at the same address also does, so nothing else shows that it is the same one. A client that kept none, having set up sync before it kept one or through a Worker that sent none, asks the remote once per connection until it has one.

### 6.4 Conflict resolution

1. Default rule: decrypt both versions and keep the one with the newer `updated_at` in the plaintext (last writer wins).
2. **Key items (`type = "key"`) are never dropped silently.** The losing version is saved as a new item, with a localized conflict-copy suffix added to its name.
3. When one side deletes an item and the other modifies it, the modification wins (the item comes back), to avoid accidental deletion. A copy that was only queued again when sync was set up (§6.6) is not a modification, so a deletion made in the cloud vault stands. A tombstone that a device uploaded as one (revision 1) is not such a deletion: nothing shows that it is newer than the copy.
4. The server can return the very version this device sent in a push whose answer never arrived, at the revision that push made. That is no conflict: what was edited or deleted here since then replaces it. Until this device syncs again, though, the version counts as an unpushed modification, so if another device has pulled it and deleted it meanwhile, rule 3 brings the item back.
5. Every automatic resolution is written to the local conflict log, and the sync status page lets the user review each one: keep the automatic result, or restore the other version.

The settings item resolves as a whole, so an edit to it saves only the fields it changes over the stored settings, and values a sync pull brought in meanwhile stay.

### 6.5 Tombstones

Deleted items keep their tombstones forever (`envelope = NULL, deleted = 1`), which costs little space. A later version may purge tombstones older than 180 days, and a device offline for longer than that would then need a full resync.

### 6.6 Key flows

**Flow A, enable sync on the first device.** The local vault exists first, and the app works fully offline. Setup calls `/v1/setup`, signs in, and pushes every item. A failure after `/v1/setup` succeeded, including a lost response, leaves the remote initialized while sync is not configured locally; retrying resumes when `/v1/prelogin` returns this vault's salt and parameters (the client skips `/v1/setup`, signs in, checks that the remote's wrapped vault keys are the local ones, and finishes the upload). A remote that holds any other vault stops with `remote_initialized`, and the wizard offers Flow C.

**Flow B, add a new device.** After sign-in, the client reads the cloud's settings item before it saves anything. Settings resolve as a whole (§6.4), so a settings edit made before the first pull would otherwise start from the defaults and, being newer, replace the cloud's settings on every device. The local vault, that settings item (clean, at the cloud's revision), and the sync configuration are saved in one transaction; a failure before it leaves no local vault, and a retry signs in under the same device ID, so the server replaces the failed attempt's session instead of listing another device. An interrupted first pull resumes from the saved cursor.

**Flow C, connect an existing local vault to an initialized cloud vault.**

- It needs no setup token. Its submit is the explicit confirmation that this device's data is merged into the cloud vault and that the cloud's master password and recovery code replace this device's; once submitted, it runs to its end unless the vault locks or sync is disconnected. Only one sync setup runs at a time (`sync_setup_busy`), and the join checks again in its commit that sync is still off (`sync_already_configured`).
- The session (and in D1 mode the API token) is stored before anything local changes, so a credential store that fails leaves the local vault as it was.
- In one local transaction: when the cloud vault_key opens the local vault (the same vault) on the remote this device last synced with (§6.3), the items keep their revisions and the pull starts over, so the next round treats what each side changed meanwhile as it would for a device that had stayed connected: an item deleted on either side stays deleted unless the other side edited it (§6.4). When the same vault is on any other remote, every item is marked dirty with revision 0, so the next round reconciles each one and identical items converge without a conflict entry. An item that had no unpushed edit before the join is then queued as a copy, not as a modification, so one that was deleted in the cloud vault while this device was away stays deleted, and one edited here meanwhile still comes back (§6.4). When the cloud holds another vault, every live item is re-encrypted with the cloud vault_key under the same ID, revision 0 and dirty, tombstones and items that cannot be decrypted are dropped, and the conflict log is cleared. The settings are the exception: the cloud's settings item replaces the local one as it is, and only when the cloud has none that opens is the local one queued, dated at the epoch (`updated_at` 0), so the settings of any of the cloud vault's own devices win over it. Device-local data sealed with the old vault_key is sealed again with the cloud's.
- The local meta takes the cloud's salt, KDF parameters, and wrapped vault keys, so the master password and the recovery code become the cloud's; the sealed recovery auth stays only when the cloud's `recovery_vault_key` is the one stored here. When the vault_key changed, Windows Hello, Touch ID, and the PIN, which wrap the old key, are turned off. Once the transaction has committed, a failure to reload the items locks the vault instead of keeping the old key.

**Worker deployment**: the steps are in [Deploy the sync Worker](../workers/sync/README.md). The app can also deploy the Worker itself (§6.7) or open the Deploy to Cloudflare page.

### 6.7 In-app deployment

The app deploys `workers/sync` to the user's Cloudflare account through the Cloudflare API, initializes it, and upgrades it later, so the user needs neither a Git account nor a command line. It uses the same names, bindings, and migration records as the wrangler path in the [deployment guide](../workers/sync/README.md), so wrangler can maintain an in-app deployment and the app can upgrade a deployment made with wrangler: a migration applied by either tool is recorded in D1's `d1_migrations` table by file name, with wrangler's columns.

- The app never overwrites a Worker it does not recognize or a database that holds data (below).
- Every step checks the current state before it writes, so a retry continues a failed deployment. Cleanup deletes only what the deployment created, in this attempt or an earlier one that a retry continued; nothing from the vault is uploaded before `/v1/setup` succeeds, so a failed deployment leaves no user data behind.
- The app generates the setup token (32 random bytes, base64url), passes it to `/v1/setup` itself, and deletes the `SETUP_TOKEN` secret once setup succeeds. A failed delete does not fail the setup, because `/v1/setup` cannot change an initialized vault.
- The Cloudflare credential (the access token of a sign-in, or an API token) and the setup token live only in zeroizing Rust memory for the length of the deployment, dropped when it finishes, is cancelled, or the vault locks. They are never written to SQLite, the credential store, or a file, never appear in a DTO, an event, an error, or a log, and the WebView refers to the deployment by an opaque handle. The Cloudflare credential goes only to `https://api.cloudflare.com`, and a sign-in's authorization code and access token also to `https://dash.cloudflare.com`, which issues and revokes the access token; the setup token goes only to the Cloudflare API and the new Worker's `/v1/setup`.

#### Worker bundle

Release builds embed the Worker bundle: the single ES module that `wrangler deploy --dry-run` produces (the bundling step Cloudflare documents for uploads through the API), every migration in file-name order, and a manifest with the Worker version, the `wrangler.toml` settings, and the `DB` and `AUTH_LIMITER` bindings. `scripts/worker/bundle.mjs` (`pnpm worker:bundle`) makes it; it is generated and never committed, and a build without it still compiles, its deploy commands returning an error that says so.

**Versions.** The Worker version is `version` in `workers/sync/package.json`, which a test keeps equal to `VERSION` in `workers/sync/src/config.ts`, and `/v1/health` reports it as `version`. It is separate from the app version, so an app release that does not touch the Worker asks nobody to redeploy. Any change that alters the bundle or adds a migration (the source, its dependencies, `wrangler.toml`, or `migrations/`) raises the Worker version in the same pull request, and CI fails a change to these files that leaves the Worker version unchanged. The self-hosted server has the same version, so a change to `workers/sync/node` or its `Dockerfile` raises it too, and CI publishes its image under each new version. The app knows two Worker versions: the bundled version, which is the newest it can deploy, and the minimum version it can sync with, `MIN_WORKER_VERSION` in `crates/hatoba-core/src/sync/compat.rs`.

**Compatibility.** Within one `api` number, Worker changes are additive. A new Worker version still serves apps built against older Worker versions, and a new migration works with the previous Worker code, because an upgrade applies migrations before it uploads the new code.

#### Cloudflare sign-in

The wizard offers the sign-in first. The app is a public OAuth client of Cloudflare, `CLIENT_ID` in `crates/hatoba-core/src/sync/deploy/oauth.rs`: the system browser opens Cloudflare's consent page, so the app never sees the Cloudflare password, and the answer comes back to a listener on a random port of `127.0.0.1` that takes one sign-in and closes.

- The flow is the authorization code grant with PKCE (S256) and a `state` value, without a client secret.
- The app asks for the scopes `workers-scripts.write` and `d1.write` and for no refresh token. When the access token ends during a deployment, the user signs in again and the deployment continues with what it created.
- The access token is issued for an hour. The app asks Cloudflare to revoke it when the deployment finishes, is cancelled, or the vault locks. Cloudflare does not apply a revocation everywhere at once: its account and Workers endpoints refuse the token right away, while its D1 API can still accept it. So the revocation shortens the token's life where Cloudflare honors it, and the hour is what ends it.
- The client is registered with the redirect `http://127.0.0.1:47823/callback`, and Cloudflare accepts any port of `127.0.0.1` for it. Its scopes can be set only through Cloudflare's API, not in the dashboard's form.

#### API token

The other way, for a user who would rather not sign in from the app. The user creates the token in the Cloudflare dashboard, and the wizard's **Create token** link opens the form with both permissions filled in. A missing permission shows up in the read-only checks before anything is written.

| Permission in the dashboard | Name in the API reference | Used for |
|---|---|---|
| Account · Workers Scripts · Edit | Workers Scripts Write | Reading the workers.dev subdomain and an existing Worker's settings, creating a workers.dev subdomain, uploading the Worker, setting and deleting its secret, enabling its workers.dev route, and deleting it during cleanup |
| Account · D1 · Edit | D1 Write | Listing, creating, and querying databases (checks and migrations), and deleting a database during cleanup |

The link's template allows every account, so narrowing **Account Resources** to one account and setting a short expiry, or deleting the token after deploying, keeps a leaked token's reach small (§4.4). An account-owned token with the same permissions also works.

#### Existing Workers and databases

A Worker counts as a Hatoba Worker when its settings show a `d1` binding named `DB` and a `ratelimit` binding named `AUTH_LIMITER`. A database holds a vault when its `meta` table has the row `id = 1`.

- A Hatoba Worker whose database holds no vault, as an earlier attempt that stopped before `/v1/setup` leaves it, is deployed over, with the database bound as `DB`.
- A Hatoba Worker whose database holds a vault is left alone: the wizard offers to join that vault (Flow C, §6.6) through its workers.dev URL, or a different Worker name. A joined Worker is recorded as deployed by hand.
- Any other Worker stops the deployment and asks for a different name.
- A new database is created, or an existing one is used only when it is empty or holds only the bundled migrations' tables without a vault. Any other database (a vault, a D1 direct mode database, other tables) is left alone, and the first free name of `{db}-2`, `{db}-3`, and so on is used.

#### Upgrades

In Worker mode the app reads `/v1/health` on the first sync round after unlock, on every round while sync is paused, and whenever the sync status page opens:

| `/v1/health` reports | What the app does |
|---|---|
| A higher `api` than the app speaks | Sync pauses, with a message to update Hatoba |
| The app's `api`, and a version at or above the bundled one | Nothing. The app never deploys its bundle over a newer Worker, which another device's newer app may have deployed |
| The app's `api`, and a version below the bundled one but at or above the minimum | Sync continues, and the sync status page offers a Worker update. The user can dismiss its notice until the next bundled version |
| A lower `api`, or a version below the minimum | Sync pauses until the Worker is upgraded, and the notice cannot be dismissed. Local use continues (§3.2), and local changes are pushed after the upgrade |

An upgrade runs the same deployment, with a sign-in or an API token: it requires a Hatoba Worker whose database holds a vault, applies only the new migrations before it uploads the new code, never sets a setup token, and keeps the Worker's secrets. A failed upgrade leaves the old code with some or all of the new migrations, or the new code, and each of these works. A Worker deployed with the Deploy to Cloudflare button is deployed again from the user's repository on its next push, which replaces an in-app upgrade, and the dialog says so.

---

## 7. SSH requirements

### 7.1 Connection and authentication

- Host keys are trusted on first use, when the user confirms the fingerprint, or imported from a `known_hosts` file the user picks, which adds only keys of a type not yet saved for that address and port. Each is saved per host, port, and key type as a `known_host` item that syncs, for each ProxyJump hop too. A key of a type not yet saved needs the same confirmation. A changed key of a saved type **blocks the connection** with a warning that shows the previous key, and continues only when the user explicitly updates that type's fingerprint.
- After a disconnect the session offers **Reconnect** instead of reconnecting on its own.
- A server that holds the login until the user acts on its message, as Tailscale SSH's check mode does, gets its message shown with its links, and the wait does not count toward the connection timeout, except for connections made without the user.
- ssh-agent: each hop uses the agent `ssh` would use for it (`IdentityAgent` from `~/.ssh/config`, read as `ssh` reads it except that `Match` and `Include` are not followed, or `SSH_AUTH_SOCK`; on Windows the OpenSSH agent's named pipe). An app started from Finder or a desktop launcher does not inherit the `SSH_AUTH_SOCK` a shell startup file sets, so the login shell's is tried first.
- Imports from `~/.ssh/config` and other clients read private key files only when the user ticks the option that lists them, and only those files. Saved passwords, keys a client keeps itself, and `ProxyCommand` are not imported, and the import says so.
- Proxies (SOCKS5 and HTTP CONNECT) carry the first hop's TCP connection, with the server's name sent unresolved. The default proxy is chosen per device, because a proxy such as one on `127.0.0.1` exists only on some devices. A host whose proxy was deleted fails to connect instead of connecting around it. Hatoba's own connections (sync, the assistant's requests, the update check) use the system proxy or the saved proxy this device chooses, and reach addresses on this computer directly.
- Per-host environment variables are sent as `env` requests before the shell starts, like OpenSSH's `SetEnv`. Only the terminal's shell gets them, not the commands Hatoba runs itself or SFTP. Their limits keep a host within what sync accepts (§6.2).
- One connection per saved host on this device, which its sessions and port forwards share, so a password asked every time or a second factor is asked once. Another connection opens for every four sessions, since OpenSSH allows 10 session channels per connection by default (`MaxSessions`) and each session may also hold SFTP and the resource usage readout. A connection made before the host's connection settings changed takes no new sessions. A quick connection keeps a connection of its own per session.

### 7.2 Terminal

- Chinese and Japanese wide characters render correctly, and Windows input methods such as Microsoft Pinyin and the Microsoft Japanese IME place their candidate window and commit text correctly.
- A single-line paste drops its trailing line breaks, so the command does not run. A multi-line paste asks first, unless the user turned that off.
- A program can copy text to the clipboard with OSC 52, as Codex, tmux, and Neovim do on a server. A query gets no answer, so OSC 52 gives no program what the clipboard holds.
- Only `http` and `https` links open, in the system browser, on Ctrl+click (⌘-click on macOS).
- Ctrl+wheel over a terminal changes its font size, also while a program reads the mouse, as in Windows Terminal; nothing else zooms on the wheel, since a stray Ctrl+wheel or touchpad pinch would resize the whole window. The interface zoom is kept per device, because the right size depends on the screen.
- Resource usage is read by a script sent on the stdin of `sh -s` over the session's own connection, so nothing is installed on the server and the login shell only has to start `sh`. It runs only while the readout is shown and the vault is unlocked, and a server whose identification string names another system is not asked.
- Command suggestions read the command from the screen when Enter goes to the shell, not from the keys, so nothing the shell does not echo, such as a password, is kept. A command that starts with a space is left out, as `HISTCONTROL=ignorespace` leaves it out of the shell's history, and a line that ends with a word such as Password, Token, Secret, or Key before `>` is no prompt. The history is kept per device, sealed, and not synced (§5.2). The server's own history is read once per session, and removing a command removes it from Hatoba's copy, never from the server's files. Where the shell draws its own suggestion, as fish, zsh-autosuggestions, and PSReadLine do, Hatoba draws none.
- A design that isn't built ([#270](https://github.com/scarletkc/Hatoba/issues/270), [#364](https://github.com/scarletkc/Hatoba/issues/364)): shell integration reads the marks of OSC 133 and VS Code's OSC 633 and the directory of OSC 7 when a shell sends them. Hatoba types nothing into an SSH, Telnet, or serial shell and changes no startup file on a server to get them. The local shells it starts load its integration script after the user's own startup files, as VS Code does.

### 7.3 SFTP

- **Edit** opens a remote file in an editor on this computer. Scripts, programs, installers, shortcuts, and web pages open in the platform's text editor unless the user chose an editor, since the system's app for them would run the copy.
- A save is uploaded once it has stayed unchanged for half a second (editors write in steps) and differs from what the server has. When the remote file's size or modification time changed since the last download or upload, the user chooses to overwrite or discard.
- The upload goes through a temporary `.part` file that gets the file's owner, group, and permission bits before any content goes in, and then replaces the file, so a script keeps its execute bit and a `chmod` made on the server meanwhile stays. When the `.part` file cannot be made or cannot get the owner and group, the content is written into the file itself, once the open file is checked to be the one the upload compared and not a symlink put in its place. A symlink is resolved when the file opens, so the link stays a link.
- Nothing uploads behind the lock screen. The local copies are deleted when editing ends, when the session closes, and when Hatoba quits, and copies a crash left are deleted at the next start.

### 7.4 Port forwarding

- Forwarding rules run on the host's shared connection. They keep running with the window in the tray and behind the lock screen (unless the lock disconnects sessions) until stopped, the connection ends, or Hatoba quits, and nothing reconnects on its own. A forward that stops on its own says so, with a system notification when the window is not focused.
- A remote forward binds to `localhost` by default; the server's `GatewayPorts` decides whether another address is honored. A local or dynamic forward listening beyond loopback shows a warning.
- A dynamic forward (SOCKS5 `CONNECT` without authentication, SOCKS4, and SOCKS4a) opens a `direct-tcpip` channel per request, so the server resolves names and makes the connections.

### 7.5 Local terminal

A local terminal session runs a shell of this computer next to the SSH sessions, so local work needs no second terminal app, and the AI assistant can help with it.

- The shell starts with `TERM=xterm-256color`, `COLORTERM=truecolor`, and `TERM_PROGRAM=Hatoba`. On macOS it is a login shell, as Terminal and VS Code start it, and on macOS and Linux it gets a UTF-8 `LANG` when none is set, since an app started from the Dock or a launcher may have none.
- WSL distributions are listed without Docker Desktop's and Rancher Desktop's own, as Windows Terminal leaves them out.
- The assistant's tools: a shell with `sh` behind it (macOS, Linux, a WSL distribution) runs the same exec scripts as a host, so the tools behave as on a host. A Windows shell cannot run them, so the file tools, `glob`, and `grep` run inside Hatoba with the scripts' results and refusals, and `run_command` runs in a Job Object, so a stop or the timeout ends the command and every process it started. Approvals in a local terminal cover this computer's local terminals, in all of its shells.

### 7.6 Telnet

- Telnet hosts are items of their own (§5.1), and the editor says that Telnet is not encrypted.
- On port 23 the client opens the option negotiation, as PuTTY does; on another port it waits for the server, as the `telnet` command does, so a service such as SMTP gets no Telnet commands. An option is answered only when its state changes, so negotiation never loops (RFC 854).
- The saved user name and password are typed only at a matching prompt that ends the output, each once. Typing stops once the password is typed, at the user's second Enter or the first one after the saved user name was typed, two minutes after connecting, or on lock, so a later `su`, `enable`, or `sudo` never gets the password. A prompt that comes back after a wrong password is left to the user.
- Of the AI assistant's tools for the session, only `read_terminal` and `send_input` work in a Telnet session, as Telnet has no exec channel or file access.

### 7.7 Serial

- Serial hosts are items of their own (§5.1). Their line settings sync, and the port stays on the device, because the same adapter is `COM3` on one computer and `/dev/ttyUSB0` on another. A device without a port for a host asks for one at the first connection, and keeps it.
- A port is opened for Hatoba alone, so neither a second session nor another program opened later takes part of the output. On Linux and macOS, a program that already has the port open is noticed only when it locked the port. Opening turns DTR and RTS on, as terminal programs do, since many devices send nothing until they see DTR.
- A break lasts 400 ms, as PuTTY's does: longer than one character at any usual rate, which a device would otherwise read it as.
- Of the AI assistant's tools for the session, only `read_terminal` and `send_input` work, as in a Telnet session.

---

## 8. Vault, host, and key management requirements

### 8.1 Vault

- The recovery code is shown once, and setup continues only after the user confirms it is saved.
- An encrypted backup is a single JSON file whose items are envelopes (§4.2). It includes `recovery_auth`, encrypted with the vault key, because setting up sync uploads it (§6.2); a vault restored from a file without it needs a new recovery code first. Any plaintext export or view of a private key must ask for the master password again.

### 8.2 Hosts

- A saved host or proxy password, API key, or MCP environment or header value shows as a fixed number of dots, whatever its length, until the user presses Show, which, like Copy Password, asks for nothing more while the vault is unlocked. Typing in the field, over the dots or over the shown secret, replaces it on save, and an emptied field saves none, or is refused where one is required.
- The server's operating system comes only from the identification string it sends in the SSH version exchange; no command runs on the server for it. It is device-local data, so it never changes the host's `updated_at` or syncs.
- The online status probe is a TCP connect only, through the proxy the connection would use. Through a proxy it also waits for the first byte of the server's identification string, because some proxies confirm a connection before they reach the server.
- Quick connect authenticates like the `ssh` command: ssh-agent, then the server's keyboard-interactive prompts, or a password asked and never stored; saved keys are not tried. Recent targets are kept on this device only, sealed (§5.2).
- Only one Hatoba runs at a time: launching it again hands the arguments to the running app. The `hatoba` command is off by default. On Windows an uninstall takes it off the `PATH` and an update keeps it. On macOS putting the launcher back would ask for an administrator's password again, so the launcher holds no list of the command's own commands and asks the app's executable instead.
- Other programs use the saved SSH hosts through `hatoba` only while a second switch, off by default, is on. The running app listens on a named pipe (Windows) or a Unix socket only the user can open, and `hatoba` checks that the pipe's server runs as the same user. The vault must be unlocked, and prompts appear in the app's window (`--no-prompt` fails instead). A sudo password reaches sudo on stdin (`sudo -S -k`), never on a command line, and is kept until the lock or 15 minutes after the host's last `--sudo`. A `--sudo` download comes back over the exec channel, so no copy is left on the host. The command shares host-scoped data only (AI notes, host memories), not the custom instructions or global memories. A first word that is a misspelling or a word programs guess for a command fails instead of opening a terminal ([#476](https://github.com/scarletkc/Hatoba/pull/476)).
- Resource usage on the hosts page signs in to hosts in the background without ever prompting: it accepts only trusted host keys and answers no keyboard-interactive prompt. A failed sign-in is not repeated on its own before the next unlock, as tools like fail2ban watch for, unless the user retries or the host's connection settings change. At most 8 background connections are set up at once, which keeps 30 hosts behind one jump host under OpenSSH's default `MaxStartups` of 10, and hosts behind a jump host try it one at a time until it lets one through, so a rejected password is not sent for each of them. Changed settings are compared by keyed hashes with a salt that the lock replaces. Readings stay in memory and are never stored or synced.

### 8.3 Keys

- Key items are never dropped by a sync conflict (§6.4).
- Before a key is deleted, the hosts that use it are listed.

---

## 9. UI requirements

The design tokens and shared components define the visuals (§0); the pages and their states are in the code and the component gallery.

- Input methods: the Enter that commits an input method candidate never submits, saves, or sends.
- The theme follows the system by default, and every token has a light and a dark value.
- Narrow pages: a page in the main area is at its narrowest beside the AI panel, where it keeps `CONTENT_MIN` (in [`features/ai/panelSize.ts`](../apps/desktop/src/features/ai/panelSize.ts)), and nothing on it may run under the AI panel or make the page scroll sideways at that width. Its controls go in `PageHeader`, which moves them under the title and then wraps them onto more rows; controls that would take several rows can show only their icons in a narrow page. A table drops its last columns instead of scrolling sideways: with container queries when its columns are fixed, as in `HostsPage.module.css`, or with `fitColumns` in `features/dashboard/logic.ts` when the user picks them.
- Internationalization: all copy is externalized, with no hard-coded strings. Simplified Chinese, Traditional Chinese, Japanese, and English, with the default following the system language. MCP server errors stay in English under a translated label.
- The AI panel renders messages as Markdown with no raw HTML and no remote images, and links open in the system browser.
- **Report a Problem** opens GitHub's bug report form with only the app version and the operating system filled in, and the star prompt decides when to show from device-local state only.

### 9.1 Windows adaptation

Windows has its own title bar, fonts, backdrop, and shortcuts. The rest of the interface, its whitespace, hierarchy, corner radii, and colors, is the same on every platform.

- A custom title bar (`decorations: false`) that runs across the window above the sidebar, with Windows-style buttons, dragging, double-click to maximize, and Snap Layouts on the maximize button.
- While the terminal has focus, Ctrl+letter reaches the remote side unchanged (Ctrl+L, Ctrl+W, Ctrl+K, and so on), so every app-level shortcut adds Shift. Ctrl+C copies when text is selected and sends `^C` otherwise. Right-click copies or pastes by default, the PuTTY habit.
- The installer embeds the WebView2 bootstrapper. Mica backs the title bar and the sidebar on Windows 11, in the app's light or dark mode rather than Windows'.
- On Windows and Linux a tray icon shows while Hatoba runs, and the close button asks whether to minimize to the tray, where sessions, forwards, and sync keep running, or to quit. On a Linux desktop without a StatusNotifier host, the close button quits.

### 9.2 macOS

The macOS version keeps the native traffic-light buttons, the system fonts, and the translucent title bar and sidebar.

- The traffic lights sit over the window content (`TitleBarStyle::Overlay`) and stay put as the interface zooms in.
- A vault created on macOS starts with the terminal font `Menlo`, because WebKit cannot use SF Mono by name.
- App shortcuts use ⌘, so Ctrl+letter always reaches the remote side unchanged.
- Secondary click in the terminal opens the menu by default. The default applies only while the setting is unset, so an explicit choice still syncs between devices.
- The close button hides the window and keeps the app running with its sessions and the unlocked vault; the idle auto-lock still applies. There is no tray icon.
- An app opened from Finder or the Dock has no shell environment, so MCP `stdio` servers get the login shell's `PATH` and signing in with the agent uses the `SSH_AUTH_SOCK` it exports.
- The vault locks when macOS announces sleep, before the Mac sleeps.

---

## 10. IPC conventions

### 10.1 Commands (frontend calls Rust)

tauri-specta generates the commands and their signatures into `apps/desktop/src/ipc/bindings.ts`, and the frontend calls them through `HatobaApi` (`apps/desktop/src/ipc/api.ts`), derived from them.

DTOs returned to the frontend never contain secret fields; a saved secret the user asks to see is the whole result of its own command (§3.2). For example, `HostView` has only `has_password: bool`, and `KeyView` has only the public key and the fingerprint.

### 10.2 Events (Rust pushes to the frontend)

tauri-specta generates the events into the same file. Event names are grouped by prefixes such as `vault://`, `sync://`, `ssh://`, and `ai://`.

### 10.3 Terminal data flow

- Each session has its own Tauri `Channel`, and output bytes take the raw binary path of Tauri 2 channels (an `ArrayBuffer` in the WebView). Serializing them as JSON arrays would ruin throughput.
- When a session falls behind its output, the local terminal and Telnet stop reading until it catches up, and lose nothing. A serial session stops reading too, but only flow control stops its device, so without it what the system cannot buffer is lost. An SSH shell keeps reading, so that a stalled session does not hold up the other channels of its connection: within a bounded buffer it keeps the output next in line and the newest output, drops what comes between them, and marks the gap, with its size, in the terminal and in the output the assistant reads.

---

## 11. Non-functional requirements

| Category | Requirement |
|---|---|
| Performance | Cold start to the unlock screen under 1 second (on a mainstream Windows laptop). Unlock (Argon2id) under 1.5 seconds. The UI does not freeze during sustained heavy output (such as `cat` on a 50 MB file). Keystroke echo latency under 50 ms. Search results appear instantly with 1,000 hosts |
| Reliability | A failed sync does not affect local use. Sync must never lose a private key, under any circumstances |
| Platforms | Windows 10 (21H2+) and Windows 11 on x64, macOS 13+, and Linux (AppImage, deb) |
| Distribution | Windows: a per-user NSIS installer (no administrator rights) in a GitHub Release. The Release workflow code-signs the installer and the programs it installs with Azure Artifact Signing ([Release Hatoba](releasing.md#set-up-windows-code-signing)). Artifact Signing offers its individual tier only in the US and Canada, so the certificate profile belongs to a company's account, and the signatures name that company. SmartScreen may still warn on the first install of a new version; an update the app installs itself usually does not trigger it. Linux: a deb package and an AppImage for x86_64. macOS: an app bundle for Apple Silicon in a DMG, ad-hoc signed and not notarized, since the project has no Apple Developer ID. Updates go through the Tauri updater: each release carries the installers, their minisign signatures from the update signing key, and a `latest.json` ([Release Hatoba](releasing.md#set-up-update-signing)). The app installs an update only when its signature matches the public key built into the app and it names the announced version, and asks first when sessions or transfers would stop. By default it downloads a newer release in the background and installs it when the user quits, as Tabby does, after checking the signature again, because the download waits on disk. Windows shutting down or logging off installs nothing, since that would end the installer halfway. The deb package is always installed by hand, because it needs an administrator's password, and so is an AppImage or a Mac app in a folder the user can't change. A stable version is offered only stable releases; a prerelease (`-alpha`, `-beta`, `-rc`) moves on to the next prerelease or the final release. A copy installed by a package manager checks for a newer release and tells the user, but leaves the update to the package manager: the package writes a file named `managed-by-package-manager`, holding the package manager's name, into Hatoba's resource folder (beside `Hatoba.exe` on Windows, `/usr/lib/Hatoba` on Linux), as the Scoop manifest (`scoop`) and the AUR package `hatoba-bin` (`aur`) do, and the app then never downloads or installs updates itself. winget runs the NSIS installer, so its installs update like the installer's, and so do the Microsoft Store's, which runs an installer of its own from a release ([Release Hatoba](releasing.md#microsoft-store)) |
| Privacy | Usage statistics are on by default on each device, because few people turn on a setting they have to look for, and a notice says so first: until the user closes it or uses the switch in Settings, nothing is recorded or sent. A device sends at most one report per UTC day, only while the window is in use, to a Worker of the project's own ([`workers/telemetry`](../workers/telemetry/README.md)), which keeps daily totals and no reports. A report holds no identifier of the user, the device or a host, and nothing the user typed: every value is one of a fixed list, or a version or language. [PRIVACY.md](../PRIVACY.md#usage-statistics) lists what it holds, and collecting more needs a new notice. Turning the statistics off deletes what has not been sent. The automatic update check (on by default) asks GitHub for the latest release after the first unlock of each launch and then every hour while Hatoba runs, and the automatic install (on by default, and only with the check) downloads a newer release from GitHub. Both send no identifiers. Local logs roll daily, are kept for 7 days, and name the SSH servers the app connected to (§4.3) |
| Open source | Public repository under the MIT license ([LICENSE](../LICENSE)) |

---

## 12. Testing

The [development guide](development.md#testing) has the commands that run each test suite; CI runs the suites that a pull request can affect. `hatoba-ssh` is platform independent, and its integration tests, which start a throwaway local OpenSSH `sshd`, run on Linux.

Checked by hand before a release:

- **Windows**: installation, the title bar, input methods, high DPI, and Windows Hello, on real Windows 10 and Windows 11 machines.
- **Linux**: the deb package installed on Ubuntu and the AppImage run on another distribution, checking the title bar, window resizing, input methods, the clipboard, and that sync stores its credentials in the Secret Service.
- **Security**: scan the local database file, the D1 export, and the log files for plaintext, and confirm that none of the passwords or private keys from the test data appear in them, and none of the host names in the database file or the D1 export. The logs name the hosts that were connected to (§4.3).

---

## 13. AI assistant

§13.1 to §13.13 are in [AI assistant architecture and requirements](ai-assistant.md).
