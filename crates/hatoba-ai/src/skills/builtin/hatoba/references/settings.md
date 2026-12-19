# Settings

Open Settings with the gear at the bottom of the sidebar or with Ctrl+, (⌘, on macOS). It is a window over the app with seven tabs. Changes apply at once; there is no Save button. Esc or the close button closes it. Terminal settings are in `references/terminal.md` and AI settings in `references/ai-settings.md`.

## General

Language and **Launch at login** come first, then three sections: **Window and Notifications** (**Notifications** on macOS), **Command Line** and **Host Monitoring**. **Export Encrypted Backup** is last.

- **Language**: **System Default** (the system language if it is Chinese, Japanese or English, otherwise English; Chinese for Taiwan, Hong Kong and Macau is Traditional), **简体中文**, **繁體中文**, **English** or **日本語**. It takes effect immediately. Host names, commands and terminal output are never translated.
- **Launch at login**: off by default. Opens Hatoba when you sign in to your computer. The switch shows what the system has: turning Hatoba off in Task Manager's Startup apps on Windows, or in the desktop's autostart settings on Linux, shows it off here. When macOS blocks it, turning it on says to allow Hatoba in Login Items in System Settings. Kept on this device.
- **Close Button** (Windows and Linux only): what the window's close button, Alt+F4 and the taskbar's Close do. **Ask every time** (default) asks whether to minimize Hatoba to the system tray or quit, and the question's **Remember my choice** sets this row. **Minimize to tray** hides the window while SSH sessions, port forwards and sync keep running; the tray icon brings it back. **Quit Hatoba** quits. Without a tray, on a Linux desktop with no StatusNotifier host such as GNOME without an extension, closing always quits. macOS has no such row: its red button hides the window, the Dock icon brings it back, and ⌘Q quits.
- **Notify when the AI assistant finishes or needs approval**: on by default. While Hatoba is not the active window, also while it is minimized or in the tray, a conversation that finishes a turn, stops on an error, or waits for approval of a tool call shows a system notification, also one in a session's background. Its title is the session's name (**AI Assistant** for the pages' chat), and its text says what happened and names the conversation. Clicking it brings the window back and shows the conversation with the AI panel open. The system's own notification settings for Hatoba, and Do Not Disturb, can still hide them.
- **Use the hatoba command in terminals**: off by default. Adds the `hatoba` command, which opens hosts in Hatoba from a terminal. **Let other programs use saved hosts**, shown while it is on and off by default, lets coding agents and scripts run commands and copy files on the saved hosts through it, and **Recent use** counts what they ran until Hatoba locks, with each one under **Details**. See `references/command-line.md`.
- **Show host reachability**: on by default. Every 60 seconds Hatoba tries a TCP connection to the hosts in the list (no login) and colors the dot. A host with a proxy is tried through it, and counts as reachable once its SSH server answers.
- **Refresh interval** (3 s by default) and the three thresholds below it (CPU, memory and disk use, 90% by default, or **Off**) belong to resource usage on the hosts page; see `references/resource-usage.md`.
- **Export Encrypted Backup** → **Export**: saves the vault as one file that only the master password opens. There is no import in the app.

## Appearance

- **Appearance**: **Light**, **Dark**, or **Auto** (follows the system and changes live).
- **List Density**: **Regular** or **Compact** rows in lists.
- **Reduce Motion**: **Auto** (follows the system's own setting), **On**, or **Off**. With it on, nothing in the window slides or grows; menus, dialogs, and pages only fade.
- **Zoom**: the size of the whole window, 67% to 200% (default 100%), kept on this device because the right size depends on the screen. Zooming in stops at the largest size whose smallest window still fits the screen, and a note under **Zoom** says which. Ctrl+= / Ctrl+- / Ctrl+0 (⌘ on macOS) change it too while neither a terminal nor the AI panel has focus; see `references/shortcuts.md`.
- **AI Panel** → **Text Size** (11 to 24, default 13, synced): the size of the conversation, the input and the approval cards in the AI panel; the panel's header keeps the window's size. Ctrl+= / Ctrl+- / Ctrl+0 (⌘ on macOS) change it too while the panel has focus.

The terminal's colors, font and size are in Settings → Terminal; see `references/terminal.md`.

## Proxies

SOCKS5 and HTTP proxies that hosts, and Hatoba's own connections, go through. Choosing one for a host is in `references/hosts-and-connecting.md`.

- **Default Proxy on This Device**: **No proxy** or a saved proxy. Hosts whose proxy is **Device default**, and quick connections, use it. The choice stays on this device and does not sync, so a proxy that runs on this computer (such as Clash on 127.0.0.1) can be the default here and not on the others.
- **Proxy for Hatoba**: **System proxy** or a saved proxy. Sync, the AI assistant (providers, web search, Fetch page, ChatGPT sign-in and `http` MCP servers) and the update check go through it; addresses on this computer (`localhost`, 127.0.0.1) are reached directly. **System proxy** is the proxy in the network settings of Windows or macOS, or the `HTTPS_PROXY`, `HTTP_PROXY` and `ALL_PROXY` environment variables, the only source on Linux, where an app started from the desktop often lacks them. MCP servers that are already connected keep their connection until they restart. Deleting the proxy, here or on another device, switches back to **System proxy**. The choice stays on this device.
- **Saved Proxies** lists each proxy with its type, address and the number of hosts that name it; the device's default has a **Default** badge. Click a row to edit it; the trash icon deletes it after showing which hosts switch to the device default. Proxies sync with their usernames and passwords, encrypted like the rest of the vault.
- **Add Proxy** asks for **Name**, **Type** (SOCKS5 or HTTP; an HTTP proxy must support CONNECT), **Address** and **Port**, and a **Username** and **Password** when the proxy needs a sign-in. Pasting a proxy URL such as `socks5://127.0.0.1:7890` or `http://user:pass@proxy.example.com:3128` into **Address** fills in the other fields. A saved password shows **Saved** and can be replaced but not viewed. SOCKS5 and HTTP send the proxy's username and password to the proxy in the clear.

Other labels: **Edit Proxy**.

## Security

Its sections are **Protection**, **Unlock** and **Password and Recovery**, with **Lock Now** last. They hold Auto-Lock (default 15 minutes, up to 8 hours or Never), **Lock when the computer sleeps** (on by default), **Disconnect all sessions when locked** (off by default), **Clear Clipboard** for copied host passwords (default 90 seconds), **Unlock with Windows Hello** (Windows) or **Unlock with Touch ID** (macOS), **Unlock with PIN** with **Require the master password after a restart** (on by default), the master password, the recovery code, and **Lock Now**. Details are in `references/keys-vault-and-lock.md`.

Other labels: **Master Password**, **Change**, **Recovery Code**, **Generate New Code**.

## About

- The page shows the version; click it to copy.
- **Software Update** → **Check for Updates** asks GitHub whether a newer version exists. The result is "Checking…", "Hatoba is up to date.", "Hatoba vX is available.", or an offline or failure message. A newer version's release notes show below the setting, with **View on GitHub** for its release page.
- **Download and Install** asks first only when SSH sessions are open or file transfers are running, and says how many closing Hatoba will end. After **Install and Restart** (or right away when nothing would end), Hatoba downloads the installer and checks its signature, then closes, which disconnects every session, and opens again once the installer finishes. An installer without a valid signature from Hatoba is refused and not run. Update error messages are in `references/troubleshooting.md`.
- **Automatically check for updates** is on by default. When on, Hatoba asks GitHub after the first unlock of each launch and then once a day while it keeps running, including hidden in the tray; when off, it contacts GitHub only when **Check for Updates** or **Download and Install** is pressed.
- **Automatically install updates** is on by default, and shows only while **Automatically check for updates** is on. Hatoba downloads a newer release in the background, shows "vX installs when you quit Hatoba.", and installs it after the user quits, without opening again; the next launch is the new version, unless the install failed (see below). Closing the window to the tray (on macOS, closing it at all) isn't quitting. **Install and Restart**, in place of **Download and Install**, installs it right away. When Windows or Linux shuts down or logs off instead, the update stays downloaded until the user quits. A newer release replaces the downloaded one, and a failed download is tried again with the next check. When the switch is off, the user installs each update with **Download and Install**. Copies installed from the deb package, whose install asks for an administrator's password, don't have the switch, and neither does an AppImage, or a Mac app, in a folder that the user can't change.
- After Hatoba updates, whichever way it was installed, a card in a page's lower right corner says "Hatoba updated to vX". **What’s New** opens the release page of the version now running and closes the card, as the × does. It shows in one launch per version, also after several versions were skipped, and not after a fresh install or a downgrade.
- If an update that was to install on quit didn't, the next launch still runs the old version, and the card says "Couldn’t update to vX" instead. **Install and Restart** on it opens the About tab and installs the newest release from there, asking first when sessions or transfers would end. The × closes the card. The next quit tries again while **Automatically install updates** is on, and the card returns if that fails too.
- When a newer release is found, the sidebar's gear shows a dot, its tooltip becomes **Settings (update available)**, and it opens the About tab. On Windows and Linux the tray menu also shows **Update to vX.Y.Z**, which opens the About tab and installs it. On Windows and Linux **Menu** (≡) in the title row and its **Help** show the dot too. In **Help**, as in the macOS menu bar, **Update to vX.Y.Z** takes the place of **Check for Updates**.
- A copy installed with Scoop or from the AUR package `hatoba-bin` (or another package manager that marks its install) is updated by that package manager, not by Hatoba, which only tells the user about a newer version. The **Software Update** row says how to update: "Installed with Scoop. Update it with scoop update hatoba." (with **Copy Command** once a newer version is found), or "Installed from the AUR package hatoba-bin. Update it with your AUR helper." It checks automatically and shows the dot and **Update to vX.Y.Z** like any other copy, but **Update to vX.Y.Z** only opens the About tab, and there is no **Download and Install** and no **Automatically install updates**. The package can get a new version some hours after GitHub has it. A copy installed with winget or from the Microsoft Store updates itself like one from the GitHub installer.
- **Website** opens https://hatoba.fog.moe, with downloads and these docs. **Source Code** and **MIT License** open the GitHub repository and the license. **Report a Problem** opens GitHub's bug report form with the Hatoba version and the operating system filled in; the user reviews and submits it.
- A card in a page's lower right corner (**Enjoying Hatoba?**) asks once for a GitHub star, a day after first use and after a session has connected. **Star** opens the repository, **Report a Problem** opens the bug form, and the × closes it for good.

Other labels: **Copy version**.

## Which settings sync

| Synced with the vault | Kept on this device |
|---|---|
| Terminal settings (font, size, cursor, scrollback, terminal colors, right-click, multi-line paste check, command suggestions), the default AI model, the judge of Auto mode, the search provider, the built-in skill's switch, the AI custom instructions and Terminal Screen default, the memory switch, the AI text size, saved proxies | Language, launch at login, appearance, list density, zoom, host reachability, the default proxy, the local terminal shell, the SFTP editor, the proxy for Hatoba, the Security tab's Auto-Lock, sleep, disconnect and clipboard settings, the PIN, the update switches, the AI permission mode, the saved AI approvals, the AI panel width and whether it is open, the SFTP panel width, MCP on/off and Always allow, the command history |
