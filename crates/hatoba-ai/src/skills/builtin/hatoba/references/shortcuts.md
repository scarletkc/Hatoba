# Keyboard shortcuts

On Windows and Linux every app shortcut uses Ctrl+Shift, so that plain Ctrl+letter always reaches the remote shell (Ctrl+L, Ctrl+W, Ctrl+K, Ctrl+C and so on). The few exceptions are Ctrl+Tab, Ctrl+,, the zoom keys (below), and Ctrl+K and Alt+← / Alt+→ while focus is outside the terminal. On macOS the shortcuts use ⌘. If the user's platform is unknown, give both columns. Resting the pointer on an icon button shows its name and, if it has one, its shortcut, except on the sidebar toggle while the sidebar is hidden and on maximize on Windows.

## App shortcuts

| Action | Windows / Linux | macOS |
|---|---|---|
| Search hosts (opens the host list and focuses the search box) | Ctrl+Shift+K (Ctrl+K also works when the terminal does not have focus) | ⌘⇧K (⌘K also works when the terminal does not have focus, and clears the terminal while it has) |
| Connect to a host (opens the host list and focuses the search box; connecting a host opens a new session) | Ctrl+Shift+T | ⌘T |
| New local terminal (the shell chosen in Settings → Terminal) | Ctrl+Shift+` | ⌃⇧` |
| Close the session in view (pages cannot be closed) | Ctrl+Shift+W | ⌘W |
| Next / previous session (the current page comes before the first) | Ctrl+Tab / Ctrl+Shift+Tab | ⌃Tab / ⌃⇧Tab |
| Open Settings | Ctrl+, | ⌘, |
| Lock the vault | Ctrl+Shift+L | ⌘L |
| Show or hide the AI panel | Ctrl+Shift+A | ⌘⇧A |
| Show or hide the sidebar | Ctrl+Shift+S | ⌃⌘S |
| Back / Forward through the pages and sessions viewed | Alt+← / Alt+→ when the terminal does not have focus (in the terminal they reach the shell) | ⌘[ / ⌘] |

Other labels: **Connect to Host**, **Close Session**, **Show AI Panel**, **Hide AI Panel**, **Search hosts or ssh user@host**.

## Terminal

| Action | Windows / Linux | macOS |
|---|---|---|
| Copy the selection | Ctrl+C when text is selected (otherwise it is ^C for the remote), Ctrl+Shift+C, or Ctrl+Insert | ⌘C |
| Paste | Ctrl+V, Ctrl+Shift+V, or Shift+Insert | ⌘V |
| Find in the terminal | Ctrl+Shift+F | ⌘F |
| Open a link in the output | Ctrl+click | ⌘+click |
| Take the dimmed command suggestion | → or End | → or End |
| Take the suggestion's next word | Ctrl+→ | ⌥→ |
| List the snippets and the commands you ran | Ctrl+Shift+Space | ⌘⇧Space |

In the find bar, Enter goes to the next match, Shift+Enter to the previous one, and Esc closes the bar. Right-click either copies or pastes, or opens a menu, depending on **Right-Click in Terminal** (see `references/terminal.md`).

## Zoom

The same keys change the size of what has focus: in a terminal the font size of every terminal (Settings → Terminal → **Font Size**), in the AI panel the size of its conversation and input (Settings → Appearance → AI Panel → **Text Size**), and anywhere else the zoom of the whole window (Settings → Appearance → **Zoom**). Ctrl+wheel over a terminal changes its font size, also while a program there reads the mouse; it changes nothing else. A short label in the middle of what changed shows the new size.

| Action | Windows / Linux | macOS |
|---|---|---|
| Larger | Ctrl+= or Ctrl++ (also on the number pad); over a terminal also Ctrl+wheel up | ⌘= or ⌘+ |
| Smaller | Ctrl+- (also on the number pad); over a terminal also Ctrl+wheel down | ⌘- |
| Default size | Ctrl+0 (also on the number pad) | ⌘0 |

The default sizes are 100% for the window and 13 px for the terminal and the AI text. macOS has no wheel zoom. Ctrl+Shift+- still sends `^_` (readline's undo) to the terminal.

## In pages and panels

| Where | Keys |
|---|---|
| Hosts, port forwards, keys, known hosts, snippets and SFTP files | Shift+F10 or the Menu key opens the menu of the selected row, or of all the selected ones, as a right-click does |
| Host list | Up / Down select, Enter connects, Alt+Up / Down (⌥↑ / ⌥↓) move the selected hosts, typing starts a search |
| Key list | Up / Down select, also from the search box; typing starts a search; Delete (⌘⌫) deletes |
| Host editor | Ctrl+S (⌘S) saves, Enter in a text field saves, Esc leaves a form that has no changes |
| SFTP panel | Up / Down select, Shift+Up / Down select the rows in between, Ctrl+A (⌘A) selects all, Esc selects none, Enter opens a folder or downloads the selected files, F2 renames, Delete (⌘⌫) deletes the selected rows, Backspace goes to the parent folder |
| AI panel | Enter sends, or queues the message while a turn or a compaction runs; Ctrl+Enter (⌘↩) sends at once, stopping it; Alt+Enter (⌥↩) asks a side question; Shift+Enter adds a line; Up in the empty box edits the queued message; Esc stops a running turn or compaction, then sends the queued message |
| Settings | Esc closes the window (a dialog or menu inside it takes Esc first); Left / Right switch tabs when the tab bar has focus |
| Sessions in the sidebar | Up / Down switch sessions; a middle click closes one |

## Menus

On Windows and Linux, **Menu** (≡, at the left of the title row) opens Hatoba's menus; on macOS they are in the menu bar. An item shows its shortcut from the tables above, and one with nothing to act on is greyed out.

| Menu | Items |
|---|---|
| **File** | **Connect to Host**, **New Local Terminal**, **Close Session**; on Windows and Linux also **Settings**, **Lock** and **Exit** (**Quit Hatoba** on Linux); on macOS **Close Window** (⌘⇧W) |
| **Edit** | **Undo**, **Redo**, **Cut**, **Copy**, **Paste**, **Select All**, for the text field or terminal that had focus, or text selected on a page |
| **View** | **Show Sidebar** or **Hide Sidebar**, **Show AI Panel** or **Hide AI Panel**, **Zoom In**, **Zoom Out**, **Actual Size** (as the zoom keys); on macOS also **Enter Full Screen** |
| **Go** | **Back**, **Forward**; on Windows and Linux also **Next Session** and **Previous Session** |
| **Help** | **Check for Updates** (**Update to vX.Y.Z**, **Downloading vX.Y.Z…** or **Restart and Update to vX.Y.Z**, once a newer release is found), **Report a Problem**, **About Hatoba**; on macOS only **Report a Problem** |

On macOS the menu named Hatoba has **About Hatoba**, **Settings**, **Check for Updates**, **Lock** and **Quit Hatoba**, and **Window** has **Minimize**, **Zoom**, **Previous Session** and **Next Session**.

## Not available

There are no user-defined shortcuts and no shortcut to switch to session number N.
