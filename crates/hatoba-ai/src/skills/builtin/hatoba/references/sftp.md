# SFTP file panel

The SFTP panel is a remote file browser beside a terminal. It uses the session's SSH connection, so it needs a connected session and a server whose SFTP subsystem is enabled.

## Open it

Once the SSH session connects, click **SFTP** in the status bar to open the panel. Click it again to hide the panel. Each session has its own panel. It starts in the login (home) directory.

Other labels: **Show or hide the SFTP file panel**.

## Browsing

The header shows **SFTP**, the host name and three buttons. Under it, the path bar has a back arrow to the parent folder, the current path and the item count; click a folder in the path to open it. The list shows folders first, then files, with Name, Size and Modified. Modified shows the day of a change from the past six months and the year of an older one; as the panel gets wider, it adds the time or the full date, and a **Permissions** column appears (such as `-rw-r--r--`). A narrow panel leaves out Modified, and a very narrow one Size too, so names keep their room. Hover a row for permissions, exact size and modification time. Files that only the owner can read (private keys, `.env`) get a lock icon.

- **Width**: drag the panel's left edge to resize it, up to as wide as the terminal beside it, and double-click the edge for the default width. The width is kept on this device for every session.
- **Row height** follows **List Density** in Settings → Appearance.

Other labels: **Upload Files**, **New Folder**, **Refresh**, **Parent Folder**, **This folder is empty**, **Loading…**.

- Double-click a folder (or select it and press Enter) to open it. Backspace goes to the parent folder and selects the folder you were in. The arrow keys move the selection.
- Ctrl+click (⌘-click on macOS) adds a row to the selection or takes it out, Shift+click or Shift with the arrow keys selects the rows in between, and Ctrl+A (⌘A) selects all. Esc or a click on the empty area of the list selects none.
- A box dragged from the empty area of the list, or from a row beside its icon and name, selects the rows it touches; the list scrolls while the box is held near its top or bottom. With Shift the box adds the rows to the selection, and with Ctrl (⌘ on macOS) it adds each row it touches or takes it out. Esc while dragging puts back the selection from before.
- While the panel is open in the session in view and the window has focus, the current folder refreshes on its own when entries are added, removed or renamed, and again when the window gets focus back or you switch back to the session.
- **Can’t read this folder** (with Retry) means the server refused the listing, for example because of permissions.

## Files and folders

Right-click a file or folder, or the empty area of the list, for the menu. Keyboard: Enter opens, F2 renames, Delete (⌘⌫ on macOS) deletes.

- **Several selected rows**: right-clicking one of them gives a menu for all of them, with **Download** (only when they are all files), **Delete** and **New Folder**. Enter downloads several selected files, and Delete deletes the selected rows after one question ("Delete 2 items?"). Right-clicking a row outside the selection selects that row alone.
- **Download** is for files: for one file it asks where to save it locally; for several it asks for a folder, and a name that folder already has gets a number, such as "notes (1).txt". On Windows, characters a Windows file name can't hold, such as `:`, become `_`. Folders cannot be downloaded.
- **Edit** is for files: it opens the file in an editor on this computer and uploads every save; see "Edit files" below.
- **Upload Files** (or the upload button) picks local files, and dropping files from the desktop onto the panel uploads them to the folder that is open ("Drop to upload to …"). Only files are uploaded, not folders. An upload to an existing name replaces the file.
- **New Folder** adds a row where you type the name. **Rename** edits the name in place; Enter or leaving the field commits and Esc cancels. A name cannot be empty or contain `/`.
- **Delete** asks first, once for all the selected rows. A file is deleted for good; a folder is deleted with everything in it ("permanently deleted from the server. This can’t be undone"). The root directory cannot be deleted.
- **Copy Path** copies the full remote path to the clipboard.
- **Moving**: drag a file or folder by its icon or name onto a folder in the list, a folder in the path bar, or the **Parent folder** arrow, and let go to move it there; the folder it would go into is highlighted. Dragging one of several selected rows moves them all, and dragging a row outside the selection moves that row alone. A folder can't go into itself or a folder inside it. A name the target folder already has stays where it is, since the server won't replace it ("“folder” already has an item named “name”."). Esc while dragging moves nothing.

Other labels: **Path copied**.

Other messages:

- "The name can’t be empty or contain /."
- "This file will be permanently deleted from the server. This can’t be undone."
- "This folder and everything in it will be permanently deleted from the server. This can’t be undone."
- "These files will be permanently deleted from the server. This can’t be undone."
- "These items and everything in the selected folders will be permanently deleted from the server. This can’t be undone."

## Edit files

**Edit** in a file's menu opens the file in an editor on this computer. Hatoba downloads it into a folder of its own (under the app's data folder, keeping the file name so the editor picks the syntax by its extension), opens it, and uploads every save over the session's connection, once the file has not changed for half a second. Each upload shows under **Transfers**. Double-click still downloads.

- **The editor** is set in Settings → Terminal → **SFTP** → **Editor**, on this device only (not synced): **System Default** opens each file with the app the system opens that kind of file with, and **Choose a Program** picks a program (an `.exe` on Windows, an app on macOS). A file the system has no app for, such as `nginx.conf` or `.bashrc`, opens in the platform's text editor: Notepad on Windows, TextEdit (or the default text editor) on macOS, the desktop's text editor on Linux. Scripts, programs and web pages (`.sh`, `.py`, `.bat`, `.ps1`, `.js`, `.exe`, `.html`, `.svg` and similar) always open in the text editor rather than in the app that would run them, such as a browser.
- **Editing** above the transfers lists the session's files with their state: **Saved** (the server has the last save), **Waiting to upload**, **Uploading…**, **Changed on the server**, or the server's error in red. Click a file's name to open it in the editor again (**Open in Editor**). **Upload Again** retries a failed upload, and × is **Stop Editing**.
- **A change on the server**: before each upload Hatoba compares the server's file with what it last downloaded or uploaded (size and modification time). When it changed, it asks "“name” changed on the server": **Overwrite** uploads your copy over it; **Discard My Changes** downloads the server's file into the copy again (editors that watch their files reload it). Esc leaves the question for later; **Resolve Conflict** on the file's row asks again, and so does the next save.
- **How the file is written**: through a temporary `.part` file next to it that replaces it when complete, so a dropped connection never leaves a half-written file. The new file keeps the owner, group and permissions the file has on the server, so a script keeps its execute bit and a file a service reads through its group stays readable; a `chmod` made on the server while editing stays too. When the `.part` file cannot be made that way (the folder isn't writable, or the file belongs to another user and the login user isn't root), the save is written into the file itself, which keeps its owner and permissions; a connection dropped during that write leaves the file partly written until the next upload, which writes it again. Until then the copy is the only complete one, and a question that offers **Discard Changes** says so. Editing a symlink writes the file it points to, so the link stays a link. A file the login user cannot write shows the server's error (such as "Permission denied"); to edit it, use `sudo` with an editor in the terminal.
- **While the session is disconnected**, saves wait and upload once it reconnects, as does a save whose upload failed while the connection was dropping.
- **Locking Hatoba pauses editing**: nothing uploads while it is locked, and the editor keeps the file open. After the unlock, a file whose last save did not upload, such as one saved behind the lock screen, asks "Upload the changes to “name”?": **Upload**, or **Discard Changes**, which downloads the server's file into the copy again. Editing goes on either way, except that discarding ends it when there is no complete file to download: the session is disconnected, or an upload stopped partway.
- **Editing ends** with **Stop Editing**, closing the session, quitting Hatoba or installing an update, and the copy is deleted then. A file whose last save did not upload asks first: **Upload**, **Discard Changes** (the save is lost, since the copy goes too), or **Cancel** to keep editing. Quitting while Hatoba is locked asks "Discard changes and quit?" without naming the files, since keeping the changes needs the unlock. Logging out of the computer or shutting it down doesn't ask, and neither does Quit in the Dock icon's menu on macOS, so the save is lost. Copies left behind by a crash are deleted at the next start.
- **When Hatoba's window reloads**, its sessions close, and editing ends once each file's last save has uploaded. A save that can't upload, or that waited for an answer, is asked about in the reloaded window, and its session stays open in the background until then. Discarding ends the editing here, also for a change on the server. **Cancel**, or Esc for a change on the server, puts the question off: the file is under **Editing** in a new session with the same host, and quitting asks again. Only the question about a save that waited for the unlock can't be put off. When the session has ended too, the question is "Can’t upload the changes to “name”", with **Open in Editor** to save the file somewhere else before **Discard Changes**.

Other labels: **Edit**, **Editing**, **Upload**, **Discard Changes**.

Other messages:

- "Its last save hasn’t uploaded to … yet. Discarding also deletes the temporary local copy, so the changes are lost."
- "Its last save hasn’t uploaded to …, and the session isn’t connected. Reconnect to upload it. Discarding also deletes the temporary local copy, so the changes are lost."
- "Its last save hasn’t uploaded to … yet. Nothing uploads while Hatoba is locked. Discarded changes aren’t kept on this computer either." (after the unlock)
- "The session with … has ended. To keep the changes, open the file in the editor and save it somewhere else. Discarding deletes the temporary local copy, so the changes are lost." (after the window reloaded)
- "An upload stopped partway and left an incomplete file on the server. Discarding loses the only complete copy." (**Upload** writes the whole file again)
- "Couldn’t open “name” in an editor. You can choose one in Settings → Terminal." (no editor started: check the program chosen in Settings, or choose one)
- "The file didn’t upload." / "… files didn’t upload." (closing the session or stopping the edit found an upload that failed; the session stays open)

## Transfers

Uploads and downloads show in a **Transfers** section at the bottom of the panel, one row each, with a progress bar, percentage, speed and time left. Uploads and downloads started in the panel run one at a time for each session, in the order they started, and the rest show **Waiting** until their turn. Opening and saving an edited file doesn't wait for them. The × cancels a running or waiting transfer, or dismisses a finished one (**Cancel Transfer** and **Dismiss**). If a transfer fails, the row shows the error in red. The destination folder refreshes after an upload if it is still open.

Other labels: **Cancelled**, **Done**.

## Not supported

A built-in editor, editing a file the login user cannot write (through `sudo`), uploading or downloading folders, and changing permissions. For those, use commands in the terminal (`sudo`, `scp`, `rsync`, `chmod`) or an editor on the server.

The error "The SFTP subsystem isn’t available." is explained in `references/troubleshooting-connections.md`, and other file errors in `references/troubleshooting.md`.
