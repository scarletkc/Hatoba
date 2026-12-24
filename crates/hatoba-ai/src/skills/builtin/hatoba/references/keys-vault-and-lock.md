# Keys, vault and lock

## The vault and the master password

Hosts, SSH keys, saved passwords, known host fingerprints, forwards, AI settings, skills and settings live in an encrypted vault on the device. Each item is encrypted with AES-256-GCM using a random vault key, and the vault key is encrypted with a key derived from the master password (Argon2id). The master password never leaves the device. Hatoba does not store it and cannot reset it.

On first launch the window offers two ways to start:

- **Create a New Vault** sets a master password (at least 8 characters, with a strength hint: Weak, Fair, Strong, Very strong; a password that is easy to guess gets a warning but can be used) and then shows a recovery code.
- **Restore from Cloud** is for a new device that should join an existing sync setup. A device that already has a vault joins from the Cloud Sync page. See `references/sync.md`.
- The recovery code is shown once. **Save as Text** or **Print** it, then tick the box to confirm it is saved; **Finish Setup** completes the setup. It is the only way back in if the master password is forgotten. A new code can be generated in Settings → Security (**Generate New Code**), and then the old one stops working.

Other labels: **Start**, **Connect**, **Save Your Recovery Code**.

## Locking and unlocking

Lock with the lock button at the bottom of the sidebar, Ctrl+Shift+L (⌘L on macOS), or Settings → Security → **Lock Now**. Hatoba also locks when the computer has had no keyboard or mouse input for the time set in **Auto-Lock** (on Linux, only input in Hatoba's window counts), and when the computer goes to sleep, unless **Lock when the computer sleeps** is off.

- Auto-Lock offers 1, 5, 15 (the default), 30 minutes, 1, 4 or 8 hours, or Never. Auto-Lock, **Lock when the computer sleeps** (on by default), **Disconnect all sessions when locked** and **Clear Clipboard** are kept on each device and do not sync.
- Open SSH sessions stay connected behind the lock screen ("N sessions stay connected in the background"), unless **Disconnect all sessions when locked** is on. The AI assistant stops working and MCP servers stop when the vault locks.
- The lock screen asks for the master password (**Unlock**). The eye button in the field shows what was typed, until the window loses focus. After wrong attempts the field is disabled for a growing delay, with a countdown such as "Too many attempts. Try again in 30 s."
- **Forgot it? Use your recovery code** opens **Reset with Recovery Code**: enter the recovery code (case and dashes do not matter) and a new master password, then **Reset and Unlock**. It works offline and loses no data.
- **Unlock with Windows Hello** (Windows) or **Unlock with Touch ID** (macOS) is a switch in Settings → Security. It appears only on a Windows PC where Windows Hello is set up or on a Mac with Touch ID, and asks for the master password once to turn on. The lock screen then shows a button for it, and asks on its own once per lock when the user comes back: at once when Hatoba starts in front, when its window gets the focus, or after an idle or sleep lock at the first mouse movement in the window. After a manual lock it waits until the window has been left and is focused again. Cancelling leaves the button and the password field. Touch ID can't be used while the Mac's lid is closed; the lock screen says so when the button is clicked. If the saved unlock stops working on the device (on a Mac, for example after fingerprints are added or removed), the lock screen says so and turns the switch off, and it can be turned on again in Settings → Security.
- **Unlock with PIN** is a switch in Settings → Security, on every platform. Turning it on asks for the master password and a PIN of at least 4 characters of any kind (**Set Up PIN**). After the first unlock of each launch, the lock screen asks for the PIN (**Enter your PIN to unlock the vault**), with **Use master password** to switch, and **Use PIN** to switch back. A wrong PIN says how many tries are left; after five wrong PINs in a row the lock screen asks for the master password, and the PIN works again after an unlock with it. To change the PIN, turn the switch off and on again.
- **Require the master password after a restart** appears under the PIN switch and is on by default. Turned off, the PIN also unlocks after Hatoba or the computer restarts: the vault key, wrapped by the PIN, is kept in the system credential store, so anyone who can read that store as the user can try PINs without the limit of five. The PIN and this switch are kept on each device and do not sync; joining a cloud vault that is a different vault turns the PIN off.

Other labels: **1 hour**, **Hatoba is locked**, **New Master Password**, **Confirm PIN**, **Turn On**.

## Master password, backup and clipboard

- Settings → Security → **Master Password** → **Change** re-encrypts only the vault key; saved hosts and keys are untouched. With Cloud Sync on, the other devices are signed out and need the new password. The Cloud Sync page has the same action.
- Settings → General → **Export Encrypted Backup** → **Export** saves the vault as one `hatoba-backup-YYYY-MM-DD.hatoba` file that only the master password opens. The app has no screen to import a backup file.
- **Copy Password** on a host clears the copied password from the clipboard after the time set in Settings → Security → **Clear Clipboard**: 90 seconds by default, or Never.

Other labels: **Change Master Password**.

## The Keys page

Open it with **Keys** in the sidebar. A switch beside the title shows **Your Keys** or **Known Hosts**. **Your Keys** lists the SSH keys in the vault, searchable (**Search keys**), with the buttons **Import** and **Generate Key**. Columns are Name, Type, Created and Used By (the first host using the key, plus how many more, or **Unused**). Selecting a key opens a detail panel with its fingerprint, creation date, last use, the public key (**Copy**), the hosts that use it, and the actions **Rename**, **Deploy to Host** and **Delete**. A key's right-click menu has these actions and **Copy Public Key**. Up and Down select a key, also from the search box, typing in the list starts a search, and Delete (⌘⌫ on macOS) deletes the selected key after asking.

Other labels: **Public Key**, **Used by**, **Last used**.

- **Import** opens **Import Private Key**. Choose a file (**Choose File**) or **Paste Text**, give the key a name, and enter its passphrase if it has one (the passphrase is saved encrypted with the key). OpenSSH, PEM and PuTTY (.ppk) formats are supported; the algorithms are Ed25519, ECDSA, RSA and the ML-DSA hybrids MLDSA44-Ed25519 and MLDSA87-P384. A key the vault already has isn't imported again; the message says which name it has. A key on a hardware security key (FIDO2: `ed25519-sk` or `ecdsa-sk`) can't be imported; use it through the SSH agent, with the host's method set to **SSH Agent**.
- **Generate Key** makes an Ed25519 key (recommended), an RSA 4096 key or an MLDSA44-Ed25519 key on this device, with a comment and an optional passphrase. RSA takes a few seconds.
- An ML-DSA hybrid key works only on servers that support it (OpenSSH 10.6 and later for MLDSA44-Ed25519).
- **Deploy to Host** picks a host, connects with that host's existing authentication (asking for a password or key passphrase that isn't saved, as a session does), and appends the key's public key to `~/.ssh/authorized_keys` on the server. After that the host can use **Key** authentication.
- **Delete** removes the key from the vault for good, on all synced devices. Hosts that used it fall back to **Ask Each Time**.
- The private key cannot be viewed or exported; only the public key can be copied. It is decrypted in memory only while connecting.

**Known Hosts** lists the servers whose host key was trusted on a first connection, jump hosts and quick connections included, one row per address and port. It is searchable (**Search known hosts**), also by fingerprint or by the name of a saved host. Columns are Host, Type (the first key type, plus how many more), Trusted and Used By (the saved hosts at that address and port, or **Unused**). Selecting one shows each of its keys with the fingerprint, the date it was trusted and the public key (**Copy**), and those hosts; the right-click menu copies all its public keys. **Remove**, also in the right-click menu or with Delete, forgets all of the server's keys without asking, and other devices forget them when they next sync. The next connection to it then asks to trust its key as a first connection does.

**Import** (in the header or the empty list) opens **Import Known Hosts**. It reads `~/.ssh/known_hosts` (on Windows `%USERPROFILE%\.ssh\known_hosts`), or another file with **Choose File**, lists the host keys in it and imports the ones you tick, so those servers don't ask on the first connection. A key already saved is marked **Already trusted**. Where another key of the same type is trusted for that address and port, the row is marked **Different key trusted** and can't be ticked: the trusted key stays, and importing the file's key means removing the server's keys first. A hashed host name or a wildcard pattern is read only for the saved hosts it matches, so importing the hosts first recovers more of a hashed file. Certificate authorities, revoked keys, key types Hatoba never checks (such as DSA and security keys) and lines that don't parse are left out, and the dialog counts them.

Other labels: **Choose File**, **Passphrase (optional)**, **Comment**, **Confirm Passphrase**, **Rename Key**, **Deploy Public Key to Host**, **Delete Key**.

For key errors (unsupported format, wrong passphrase) see `references/troubleshooting.md`.
