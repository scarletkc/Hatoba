# Snippets and command history

A snippet is a saved command with a name. Snippets belong to the vault: they sync like hosts and work in every SSH, local and Telnet session. Hatoba also keeps the commands you ran, on this device only.

## The Snippets page

**Snippets** in the sidebar lists them by name, each with its command and tags; with none yet it says "No snippets yet". **New Snippet** adds one, with these fields:

- **Name**: required, up to 128 characters.
- **Command**: required, up to 16 KB. It can have several lines.
- **Tags**: optional. They only help find the snippet; there are no folders.

**Search snippets** matches the name, the command and the tags. Double-click a row, press Enter or use the pencil to edit it (**Edit Snippet**); the copy button (**Copy Command**) copies the command, and the bin or the Delete key deletes the snippet after a confirmation. The right-click menu has the same actions. A snippet is plain text in the vault that shows on the page, so it is no place for a password. It has no variables to fill in, and it cannot run by itself when a host connects or on several hosts at once.

Other labels: **Edit**, **Delete**, **Add**, **Save**.

## Pick one in a terminal

**Snippets and History** in the status bar, or Ctrl+Shift+Space (⌘⇧Space on macOS), opens a list with what you typed as its search; the keys open it at the cursor. It shows **Snippets** first, then the **History** of commands you ran there.

- Typing in **Search commands** filters both, matching a snippet by its name, command or tags, and selects the first name or command that starts with it. ↑ and ↓ select, and Esc closes the list. With nothing to show it says "No matching commands".
- Enter, Tab or a click puts a command of one line in place of the line you typed without running it, so you can change it first; Enter in the terminal then runs it.
- A command of several lines goes in as a paste. A shell with bracketed paste, such as a current bash, zsh or fish, holds all the lines until you press Enter. Without it each line runs as it arrives, so Hatoba asks first, as for any paste of several lines, unless Settings → Terminal → **Confirm before pasting multiple lines** is off. It also asks in a full-screen program such as tmux, which hides whether the shell inside holds a paste.
- **Save as Snippet**, the disk button on the selected history row or Ctrl+S (⌘S on macOS), opens **New Snippet** with that command.
- Shift+Delete removes the selected command from the history. A snippet is deleted on its page.

## Command suggestions

While you type a command at a shell prompt, in an SSH, local or Telnet session, the rest of the newest command you ran there that starts with what you typed shows dimmed after the cursor, as in fish or PowerShell.

| Action | Windows / Linux | macOS |
|---|---|---|
| Take the dimmed command | → or End | → or End |
| Take its next word | Ctrl+→ | ⌥→ |

- The commands come from the history Hatoba keeps of each saved host and each local shell, on this device only, encrypted with the vault and not synced. A quick connection keeps its commands for the session only. Deleting a host deletes its history.
- When that history has no match, the suggestion comes from your snippets of one line, and then, in an SSH session, from the server: the shell's own history (`~/.bash_history`, `~/.zsh_history` and fish's `fish_history`), and for the first word of a command, the names of the commands on its `PATH`. They are read once when the session connects and kept in memory for it, and nothing on the server changes. A word that starts with `/` or `~/` completes the name of a file or folder on the server, listed through SFTP as you type; a relative path gets no suggestion. The list shows the server's commands after Hatoba's; Shift+Delete and **Clear Command History** remove them from the session, not from the files on the server. A server that refuses, or whose identification names FreeBSD, NetBSD or Windows, leaves the session with Hatoba's own history.
- A command is added when you press Enter at a prompt. It is read from the screen, so what the shell does not show, such as a password, is never kept, and a command that starts with a space is left out, as the shells leave it out of their own history.
- A prompt is a line that ends with `$`, `#`, `%`, `>` or `❯`, or one that starts like the line where Enter was last pressed (such as oh-my-zsh's `➜`). Nothing shows in a full-screen program (vim, htop), while the view is scrolled up, or while an input method is composing, and nothing shows where the shell already draws its own suggestion (fish, zsh-autosuggestions, PowerShell's predictions).
- Settings → Terminal → **Suggest commands** turns the dimmed command off; the list still opens. **Clear Command History** deletes the history of every host and shell on this device.
