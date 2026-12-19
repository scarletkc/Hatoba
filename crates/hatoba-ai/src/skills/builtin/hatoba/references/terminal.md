# Terminal

Each SSH connection and local terminal (below) is a session with a full terminal (256 colors and truecolor, CJK wide characters and input methods, mouse support for programs such as vim and tmux). Sessions out of view keep running. There are no split panes and no automatic session logs; **Export Text** (see Menus below) saves what a session shows to a file.

## Local terminals

A local terminal runs a shell of this computer beside the SSH sessions: open one from the + after **Sessions** in the sidebar, which lists the shells under **Local Terminal**, or with Ctrl+Shift+` (⌃⇧` on macOS), which opens the shell chosen in Settings → Terminal → **Local Terminal Shell** (the system default unless changed). The shells:

- Windows: PowerShell (PowerShell 7, when installed), Windows PowerShell, Command Prompt, Git Bash (when Git for Windows is installed) and each installed WSL distribution. The system default is PowerShell 7, else Windows PowerShell.
- macOS and Linux: the login shell and the other shells in `/etc/shells`. The system default is the login shell; on macOS it starts as a login shell, as Terminal does.

A local terminal has the same settings, search, links, copy and paste as SSH sessions. Its status bar shows **This Computer** and the shell, and has no resource usage, port forwarding or SFTP. The shell starts in the home directory. Typing `exit` (a shell that exits with status 0) closes the session; a shell that exits with an error leaves it with the exit status and **Restart**, and one that cannot start shows why with **Retry**. **More Actions** has **Restart** in place of Reconnect, Disconnect and Edit Host. Locking does not end local shells, unless Settings → Security → **Disconnect all sessions when locked** is on; quitting Hatoba ends them. The AI assistant works there as in an SSH session: see `references/ai-tools.md`.

Other labels: **Connect to Host**, **Starting…**, **Running**, **Failed to start**, **Exited**.

## Telnet hosts

For switches, routers and other devices that offer Telnet. **New Host** opens the editor with **Protocol** at the top: choose **Telnet** there (a host's protocol is set when it is created). A Telnet host has a name, address and port (23 by default), a **Login** section with a username and password, group, tags, proxy, note and AI notes; no authentication method, keys, jump host or environment variables. It is listed with the SSH hosts, marked **Telnet**, and connects, duplicates, favorites and deletes the same way.

- Telnet has no login of its own: the device prints its `login:` (or `Username:`) and `Password:` prompts. Hatoba types the saved username and password at them, once each, within the first two minutes and while Hatoba stays unlocked. A prompt that comes back after a wrong password is left to the user, and so is every prompt once the user has typed two lines of their own, or one after the saved username went in. Leave either empty to type it by hand.
- Telnet is not encrypted: the password and everything in the terminal travel as plain text, which the editor says.
- A server that doesn't echo, such as a mail server on port 25, gets a line at a time: Hatoba shows what is typed, except at a password prompt, and edits it with Backspace, Ctrl+U and Ctrl+W until Enter. On a port other than 23, Hatoba waits for the server to start the Telnet negotiation.
- Quick connect reads `telnet host [port]` and `telnet://host[:port]`: the session connects through this device's default proxy and the user logs in by hand. A saved Telnet host at that address and port connects instead.
- A Telnet session's status bar shows `telnet address:port`, with no resource usage, port forwarding or SFTP, and its row a network icon. A refused connection usually means Telnet is off on the device or the port is wrong.

## Serial hosts

For the console port of a switch, router or board, through a USB serial adapter or the computer's own serial port. Choose **Serial** as the **Protocol** of a new host. It has a name, a port, the **Serial Settings**, group, tags, note and AI notes; the device asks for any login itself, and the user types it.

- **Serial Port** is `COM3` on Windows, `/dev/cu.usbserial-0001` on macOS or `/dev/ttyUSB0` on Linux, for example. **Choose Port** lists the ports the computer has now; any other can be typed. The port stays on this device, while the rest of the host syncs: another device asks for its own port at the first connection and remembers it.
- **Serial Settings**: **Baud Rate** (9600 unless changed; **Common Rates** lists the usual ones, and any other can be typed), **Data Bits**, **Parity**, **Stop Bits** and **Flow Control**. They have to match the device's, and most use 8, **None**, 1 and **None** (8N1). Garbled text usually means another baud rate.
- An empty screen after connecting is normal, as many devices print nothing until a key is pressed: press Enter.
- **Send Break** in **More Actions** sends the break signal, which some devices take as a request for their boot loader or password recovery.
- A port is open in one session or program at a time. On Linux and macOS, a program that opened it earlier without locking it goes unnoticed and takes part of the output, so close it when output is missing. The connection-failed card says when it is in use, missing or not allowed, and its **Choose Port** picks another one. On Linux the user has to be in the port's group, usually `dialout` or `uucp`, and to sign in to the system again after joining it.
- Unplugging the adapter disconnects the session; plug it in again and use **Reconnect**.
- The status bar shows the port and settings, as `COM3 · 9600 8N1`, with no resource usage, port forwarding or SFTP, and the row has a USB icon. Quick connect has no form for a serial port.

## The status bar

The bar above the terminal shows the connection state, the target `user@host:port`, "via" and the jump host's name when one is used, and the latency in ms once connected. The buttons on the right:

- **Show Resource Usage** turns on the resource usage readout described below. It is enabled only when connected.
- **Snippets and History** lists the saved snippets and the commands you ran; see `references/snippets.md`. It is enabled only when connected.
- **Find in Terminal** opens the find bar.
- **Port Forwarding** (a badge shows how many forwards run) opens the forwards popover; see `references/port-forwarding.md`. It shows only for a host with forwarding rules, and is enabled only when connected.
- **SFTP** shows or hides the file panel beside the terminal; see `references/sftp.md`. It is enabled only when connected.
- **More Actions** (the … button) opens the menu below.

Other labels: **Connecting…**, **Connected**, **Connection failed**, **Disconnected**, **Show or hide the SFTP file panel**.

## Resource usage

For a Linux or macOS server, the status bar can show CPU, memory and network rates (↓ received, ↑ sent). It is off until **Show Resource Usage** turns it on, and the choice is remembered for the host on this device; a quick connection keeps it only for its session. A narrow window drops the rates, then everything but the gauge icon.

Clicking the readout opens a popover: CPU over the last 3 minutes with the number of cores and the load averages, memory and swap, network rates over the last 3 minutes with the interfaces counted (those of the default route), the disk usage of `/`, and the uptime. Pointing at a chart (or the arrow keys once it has focus) shows every value as it was at that moment. A meter turns orange at 80% and red at 95%. **Hide Resource Usage** at the bottom turns it off for the host.

Hatoba reads `/proc` on the server (on macOS, `iostat`, `vm_stat`, `sysctl`, `netstat` and `df`) every 2 seconds over the session's own connection, by running `sh` on a separate channel; nothing is installed, and the process shows on the server (for example in `ps`) while the readout is sampled. Sampling pauses while the session is out of view or the vault is locked, and goes on while the window is minimized; a pause shows as a gap in the charts. The first reading after a pause has no CPU or network rate yet ("—"); the next one, 2 seconds later, does.

- On macOS, memory in use is counted as Activity Monitor counts it (app memory, wired and compressed), and the disk is the APFS container of `/`, used as Finder shows it: its size less what is available.
- FreeBSD, NetBSD, Windows and other systems show "Resource usage is available only for Linux and macOS servers." with the system's name when known.
- If the readings stop (for example the server refused to run the command, or `sh` exited), the popover shows the reason and **Retry**.
- In a container, `/proc` describes the host machine, so CPU and memory are the host's, not the container's.

Other labels: **Memory**, **Swap**, **No swap**, **Network**, **Disk**, **Reading…**.

## Menus

**More Actions** and the right-click menu share most entries. Right-click shows the menu when **Right-Click in Terminal** is set to **Show context menu** (see Settings below), the default on macOS; elsewhere right-click by default copies the selection, or pastes when nothing is selected. A program that tracks the mouse (vim, tmux) gets the right click itself unless Shift is held. It gets drags too: hold Shift (⌥ on macOS) to select text.

- Right-click menu: Copy, Paste, Select All, Ask AI, Clear Scrollback, Find, Export Text
- **More Actions** menu: Reconnect, Disconnect, Copy, Paste, Clear Scrollback, Select All, Find, Export Text, Ask AI, Edit Host. A quick connection (see `references/hosts-and-connecting.md`) has **Save as Host** instead of Edit Host.
- **Ask AI** is enabled when text is selected. It opens the AI panel with the selection attached; see `references/ai-attachments.md`.
- **Export Text** saves the session's text, the scrollback and the screen, as a plain text file at a place you choose, without colors. It works after a disconnect too, until the session is closed. Output that has left the scrollback (**Scrollback** in Settings → Terminal sets its length) is no longer there to save.

## Copy, paste, search and links

Plain Ctrl+letter always reaches the remote shell (Ctrl+L, Ctrl+W, Ctrl+K and so on). Hatoba's own shortcuts add Shift. See `references/shortcuts.md` for the full list.

| Action | Windows / Linux | macOS |
|---|---|---|
| Copy the selection | Ctrl+C when text is selected (otherwise Ctrl+C is ^C for the remote), Ctrl+Shift+C, or Ctrl+Insert | ⌘C |
| Paste | Ctrl+V, Ctrl+Shift+V, or Shift+Insert | ⌘V |
| Find in the terminal | Ctrl+Shift+F | ⌘F |

- Pasting a single line drops its trailing line breaks, so a copied command waits for Enter instead of running. Text with line breaks inside is pasted unchanged, after **Paste multiple lines?** with a preview; **Paste** confirms. The check can be turned off in Settings → Terminal (**Confirm before pasting multiple lines**). Pasting needs a connected session.
- A program can copy text to the clipboard with OSC 52, as Codex and tmux do on a server. An OSC 52 request to read it gets no answer.
- The find bar searches the visible screen and the scrollback. Enter goes to the next match, Shift+Enter to the previous one, Esc closes the bar. It shows "No results" or the position as i/n.
- HTTP and HTTPS links in the output open in the default browser with Ctrl+click (⌘+click on macOS), including local HTTP services. Other schemes are not opened. A plain click only selects text.

Other labels: **Previous**, **Next**, **Close Find**, **Copy if selected, otherwise paste**.

## Terminal settings

All of them are in Settings → Terminal and sync with the vault, except **Local Terminal Shell** and **Editor**. The page has four sections: **Text and Cursor**, with a preview under it of the font, size, cursor and color scheme, then **Colors**, **Behavior** and **SFTP**.

Other labels: **Decrease font size**, **Increase font size**.

- **Font**: the name of an installed font family (default Cascadia Mono, or Menlo on macOS). A font that is not installed falls back to the system monospace font.
- **Font Size**: 10 to 24 (default 13), changed with the minus and plus buttons, or in any terminal with Ctrl+= / Ctrl+- / Ctrl+0 (⌘ on macOS) and Ctrl+wheel, which change every terminal; see `references/shortcuts.md`.
- **Cursor Style**: Block (default), Bar or Underline.
- **Colors** → **Mode**: **Always Dark** (default), **Always Light**, or **Match Appearance**, which follows the app's light or dark theme. Below it, the built-in color schemes show as small terminal previews; click one to use it:
  - Dark: Hatoba Dark (default), Dracula, Tokyo Night, Catppuccin Mocha, One Half Dark, Nord, Gruvbox Dark, Solarized Dark, Rosé Pine, Kanagawa, GitHub Dark.
  - Light: Hatoba Light (default), GitHub Light, One Half Light, Catppuccin Latte, Solarized Light, Gruvbox Light, Rosé Pine Dawn.
  - With **Match Appearance** both lists show, under **In Dark Appearance** and **In Light Appearance**, and the terminal switches between the two picks with the theme. Open terminals take a new pick when the Settings window closes.
  - Light schemes darken colors that would be hard to read on a light background, such as white or yellow text from programs written for dark terminals.
  - There are no custom schemes and no import from other terminals.
- **Right-Click in Terminal**: **Copy if selected, otherwise paste** (default, except on macOS) or **Show context menu** (default on macOS).
- **Confirm before pasting multiple lines**: on by default.
- **Suggest commands**: on by default; see `references/snippets.md`.
- **Command history** → **Clear Command History**: deletes the command history of every host and local shell on this device, after **Clear the command history?**.
- **Scrollback**: 1,000, 5,000, 10,000 (default), or 50,000 lines.
- **Local Terminal Shell**: the shell new local terminals run, kept on this device only; see "Local terminals" above.
- **SFTP** → **Editor**: the program that opens files edited from the SFTP panel, kept on this device only: **System Default** (the system's app for each kind of file) or a program picked with **Choose a Program**; see `references/sftp.md`.
- The language is in Settings → General, and the theme, list density and window zoom in Settings → Appearance; see `references/settings.md`.

## Session states

A session can be connecting (orange dot, "Connecting to …" overlay), connected (green), failed (red, with a card to retry or edit the host), or disconnected (grey, with a banner to reconnect). See `references/hosts-and-connecting.md`. While a conversation of the AI assistant runs or waits for approval, the session's row shows a sparkle or a hand.
