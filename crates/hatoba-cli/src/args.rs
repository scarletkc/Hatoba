use std::ffi::OsString;

/// The name of the switch in Settings → General, as the English interface writes it.
pub const SWITCH: &str = "Let coding agents and scripts use saved hosts";

pub const HELP: &str = "\
hatoba: use the hosts saved in Hatoba from the command line

Usage:
  hatoba hosts [--json]                         List the saved SSH hosts
  hatoba exec [options] <host> [--] <command>   Run a command on a host
  hatoba cp [options] <source> <target>         Copy a file to or from a host
  hatoba memory --host <host> [--json]          List a host's memories
  hatoba memory read --host <host> <name>       Print a memory of a host
  hatoba memory save --host <host> [--description <line>] <name> [<text>]
                                                Save a memory of a host
  hatoba memory edit --host <host> [--description <line>] <name> [<old> [<new>]]
                                                Edit a memory of a host
  hatoba memory delete --host <host> <name>     Delete a memory of a host
  hatoba <name> | hatoba [user@]<address>       Open a terminal in Hatoba
  hatoba telnet <address> [<port>]              Open a Telnet terminal in Hatoba

<host> is the name or id of a saved SSH host, as hatoba hosts --json lists
them; <name> is the name of a saved host of any kind. Any other first word
also opens Hatoba, except that these fail with a hint: a word one letter off
a command, such as exce, a word for what a command does, such as list or run,
and an option that starts with --. A name of several words that starts with
one of them opens in quotes, such as hatoba \"run box\".
In cp, one side is <host>:<path> and the other a local path. A remote path is
from the home directory. A target that is a folder or ends with / gets the file
under its own name. A file already at the target is replaced; on the host, the
new file belongs to the login user and keeps the permissions of the file it
replaces, or gets the default ones. A copy that fails leaves the old file as it
was.

Options:
  --cwd <dir>    Start the command in <dir>, absolute or from the home directory
  --sudo         Run the command, or read or write the file on the host, as root
  --mode <mode>  Give the file copied to the host this octal mode, such as 600
  --no-prompt    Fail instead of asking in Hatoba for a host key, password or code
  --json         Print the hosts as JSON

exec runs the command with the host's login shell and without a terminal. A
stdin from a pipe or a file is the command's, as with ssh, so a script or a
file's content needs no quoting: hatoba exec db 'sh -s' < deploy.sh. From a
terminal or /dev/null, the command's stdin is empty. exec prints the command's
stdout and stderr as they come and exits with the command's exit status, or
with 255 when Hatoba failed, which may be after the command started. Ending
exec stops the command and what it started; on hosts without sh, such as
Windows, it may keep running. A command that ends by itself leaves what it
started in the background running. hosts and cp exit with 1 when they fail,
and a command line hatoba can't read exits with 2.

--sudo runs the command as root through sudo, which has to let the login user
run sh as root. The command starts in the same directory with the same shell,
but with the environment sudo sets, so ~ and $HOME in it are root's. cp --sudo
copies the file as root, as sudo cp would: a file already at the target keeps
its owner and permissions, a new one belongs to root, --mode sets the
permissions of either, and a copy to the host that fails while writing can
leave the file cut short. When sudo asks for a password, Hatoba tries the
host's saved password, then asks in its window and remembers the answer until
it locks or the host has had no --sudo for 15 minutes.

A host key not trusted yet, or a password or code that isn't saved, is asked in
the Hatoba window, and the command waits up to 10 minutes for the answer. A
jump host can't ask for a password: it needs a saved one, a key or the SSH
agent. Passwords and keys stay in Hatoba. A message the server sends while
signing in goes to stderr. Without --no-prompt, the command waits while the
server holds the login, as Tailscale SSH does until you sign in at the link it
prints.

memory reads and changes what Hatoba's AI assistant remembers about a host
between conversations: notes that it, the user and other programs save, such
as the host's paths, services and quirks. The assistant starts its
conversations on the host with them, and Settings > AI > Memory lists them.
save keeps <text>, or its stdin when there is none, under <name>, in place of
the host's memory of that name, and delete removes one. Keep a memory to a few
lines. Give a longer one, such as how the host is deployed, a --description:
the assistant then starts with the description instead of the text and reads
the text when it needs it. The list shows such a memory by its description,
marked read when needed, and read prints its text. edit sets a memory's
description to --description, or replaces <old>, which has to appear exactly
once in its text, with <new>, or does both, keeping the rest; without <new>,
it removes <old>. Save a fact about the host, or a correction of the user
about working on it, that will still matter later and can't be found by
looking. Leave out what only matters to the task at hand, what the host's
ai_notes already say, and passwords, keys or tokens. When a memory turns out
wrong or out of date, save it again or delete it instead of adding another.
Where a memory differs from the host's ai_notes, follow those.

Hatoba has to be running and unlocked, with Settings > General >
\"Let coding agents and scripts use saved hosts\" on.
";

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    Version,
    Hosts {
        json: bool,
    },
    Exec {
        host: String,
        command: String,
        cwd: Option<String>,
        prompt: bool,
        sudo: bool,
    },
    Copy {
        source: Place,
        target: Place,
        prompt: bool,
        sudo: bool,
        mode: Option<u32>,
    },
    Memories {
        host: String,
        json: bool,
    },
    MemorySave {
        host: String,
        name: String,
        description: Option<String>,
        content: Option<String>,
    },
    MemoryRead {
        host: String,
        name: String,
    },
    MemoryEdit {
        host: String,
        name: String,
        description: Option<String>,
        old: Option<String>,
        new: Option<String>,
    },
    MemoryDelete {
        host: String,
        name: String,
    },
    Open(Vec<OsString>),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Place {
    Local(String),
    Remote { host: String, path: String },
}

pub const COMMANDS: &[&str] = &[
    "hosts",
    "exec",
    "cp",
    "memory",
    "help",
    "-h",
    "--help",
    "--version",
];

/// Words that programs, coding agents above all, try in place of a command, with what to run
/// instead. As a first word, each would open a terminal to a host of that name, which fails and
/// stays open in Hatoba while the program gets no error to learn from.
const GUESSES: &[(&[&str], &str)] = &[
    (
        &["list", "ls", "status", "servers"],
        "To list the saved hosts: hatoba hosts",
    ),
    (
        &["run", "execute", "shell", "cmd", "command"],
        "To run a command on a host: hatoba exec <host> <command>",
    ),
    (
        &["copy", "scp", "upload", "download"],
        "To copy a file to or from a host: hatoba cp <source> <target>",
    ),
    (
        &["memories", "remember"],
        "For a host's memories: hatoba memory --host <host>",
    ),
    (
        &["connect", "open", "login", "terminal"],
        "To open a terminal in Hatoba: hatoba <name>",
    ),
    (&["version"], "For the version: hatoba --version"),
];

pub fn parse(args: Vec<OsString>) -> Result<Command, String> {
    let Some(first) = args.first().and_then(|a| a.to_str()) else {
        return Ok(Command::Open(args));
    };
    if !COMMANDS.contains(&first) {
        return match rejected(first) {
            Some(message) => Err(message),
            None => Ok(Command::Open(args)),
        };
    }
    let rest = args[1..]
        .iter()
        .map(|a| {
            a.to_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{} is not valid text", a.to_string_lossy()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    match first {
        "hosts" => hosts(&rest),
        "exec" => exec(rest),
        "cp" => copy(&rest),
        "memory" => memory(rest),
        "--version" => Ok(Command::Version),
        _ => Ok(Command::Help),
    }
}

/// Why a first word that is not a command fails instead of opening Hatoba, if it does: it is one
/// letter off a command, one of the [`GUESSES`], or an option that starts with `--`, which `ssh`
/// has none of.
pub fn rejected(first: &str) -> Option<String> {
    if let Some(command) = misspelled(first) {
        return Some(format!("{first} is not a command. Did you mean {command}?"));
    }
    if let Some(hint) = guess(first) {
        return Some(format!("{first} is not a command. {hint}"));
    }
    // An option has no spaces, so a quoted name of several words that starts with `--` opens.
    let option = first
        .strip_prefix("--")
        .filter(|o| !o.is_empty() && !o.contains(char::is_whitespace))?;
    Some(if COMMANDS.contains(&option) {
        format!("{first} is not an option. Did you mean {option}?")
    } else if let Some(hint) = guess(option) {
        format!("{first} is not an option. {hint}")
    } else {
        format!("{first} is not an option")
    })
}

fn guess(word: &str) -> Option<&'static str> {
    GUESSES
        .iter()
        .find(|(words, _)| words.contains(&word))
        .map(|(_, hint)| *hint)
}

/// The command `word` is one letter off, by a typo or two letters swapped, as `exce` is from
/// `exec`. `cp` is left out: a two-letter host name is as likely as a typo of it.
fn misspelled(word: &str) -> Option<&'static str> {
    const LONG: [&str; 5] = ["hosts", "exec", "memory", "help", "telnet"];
    let word = word.to_ascii_lowercase();
    LONG.into_iter()
        .find(|command| word != *command && one_letter_off(&word, command))
}

fn one_letter_off(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[start..], &b[start..]);
    match (a.len(), b.len()) {
        (m, n) if m == n => {
            a[1..] == b[1..] || (m >= 2 && a[0] == b[1] && a[1] == b[0] && a[2..] == b[2..])
        }
        (m, n) if m == n + 1 => a[1..] == *b,
        (m, n) if m + 1 == n => *a == b[1..],
        _ => false,
    }
}

fn hosts(args: &[String]) -> Result<Command, String> {
    let mut json = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "-h" | "--help" => return Ok(Command::Help),
            other => return Err(format!("hosts does not take {other}")),
        }
    }
    Ok(Command::Hosts { json })
}

/// Options until the host, and after it until the command, which starts at the first other
/// argument or after `--` and takes the rest, joined with spaces as `ssh` joins them.
fn exec(args: Vec<String>) -> Result<Command, String> {
    let mut cwd = None;
    let mut prompt = true;
    let mut sudo = false;
    let mut host = None;
    let mut args = args.into_iter();
    let mut command = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--" if host.is_some() => {
                command.extend(args.by_ref());
                break;
            }
            "--cwd" => cwd = Some(args.next().ok_or("--cwd needs a directory")?),
            "--no-prompt" => prompt = false,
            "--sudo" => sudo = true,
            "-h" | "--help" => return Ok(Command::Help),
            a if a.starts_with("--cwd=") => cwd = Some(a["--cwd=".len()..].to_owned()),
            a if a.starts_with('-') && a != "-" => {
                return Err(format!(
                    "exec does not take {a}; put -- before a command that starts with -"
                ));
            }
            _ if host.is_none() => host = Some(arg),
            _ => {
                command.push(arg);
                command.extend(args.by_ref());
                break;
            }
        }
    }
    let host = host.ok_or("exec needs a host and a command: hatoba exec <host> <command>")?;
    let command = command.join(" ");
    if command.trim().is_empty() {
        return Err(format!(
            "exec needs a command: hatoba exec {host} <command>"
        ));
    }
    Ok(Command::Exec {
        host,
        command,
        cwd: cwd.filter(|d| !d.is_empty()),
        prompt,
        sudo,
    })
}

fn copy(args: &[String]) -> Result<Command, String> {
    let mut prompt = true;
    let mut sudo = false;
    let mut mode = None;
    let mut paths = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--no-prompt" => prompt = false,
            "--sudo" => sudo = true,
            "--mode" => {
                mode = Some(octal(
                    args.next().ok_or("--mode needs a mode, such as 600")?,
                )?)
            }
            a if a.starts_with("--mode=") => mode = Some(octal(&a["--mode=".len()..])?),
            "-h" | "--help" => return Ok(Command::Help),
            "--" => {
                paths.extend(args.by_ref().map(String::as_str));
                break;
            }
            a if a.starts_with('-') && a.len() > 1 => {
                return Err(format!(
                    "cp does not take {a}; put -- before a path that starts with -"
                ));
            }
            _ => paths.push(arg.as_str()),
        }
    }
    let [source, target] = paths[..] else {
        return Err("cp needs a source and a target: hatoba cp <source> <target>".into());
    };
    let (source, target) = (place(source), place(target));
    match (&source, &target) {
        (Place::Remote { .. }, Place::Local(_)) if mode.is_some() => {
            Err("--mode is for a copy to a host".into())
        }
        (Place::Local(_), Place::Remote { .. }) | (Place::Remote { .. }, Place::Local(_)) => {
            Ok(Command::Copy {
                source,
                target,
                prompt,
                sudo,
                mode,
            })
        }
        _ => Err(
            "one of the source and the target has to be <host>:<path>, the other a local path"
                .into(),
        ),
    }
}

pub const SAVE_USAGE: &str =
    "hatoba memory save --host <host> [--description <line>] <name> [<text>]";

const EDIT_USAGE: &str =
    "hatoba memory edit --host <host> [--description <line>] <name> [<old> [<new>]]";

#[derive(Clone, Copy, PartialEq, Eq)]
enum MemoryAction {
    List,
    Read,
    Save,
    Edit,
    Delete,
}

/// `list` (or nothing), `read`, `save`, `edit` or `delete`, then the name, then for a save its
/// text, which starts at the first other argument after the name and takes the rest, joined with
/// spaces, and for an edit the text to replace and the new text, one argument each. Options come
/// anywhere before a save's text. `--host` is needed: other programs get only a host's memories.
///
/// An edit's new text has no stdin fallback: some shells drop an empty `""` argument, and leaving
/// it out removes the old text all the same. A blank `--description` leaves an edit's description
/// as it is, as the memory tool does.
fn memory(args: Vec<String>) -> Result<Command, String> {
    use MemoryAction::{Delete, Edit, List, Read, Save};
    let mut host = None;
    let mut json = false;
    let mut description = None;
    let mut action = None;
    let mut name: Option<String> = None;
    let mut text = Vec::new();
    let mut options = true;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if options {
            match arg.as_str() {
                "--" => {
                    options = false;
                    continue;
                }
                "--host" => {
                    host = Some(args.next().ok_or("--host needs a host")?);
                    continue;
                }
                "--json" => {
                    json = true;
                    continue;
                }
                "--description" => {
                    description = Some(args.next().ok_or("--description needs a line")?);
                    continue;
                }
                "-h" | "--help" => return Ok(Command::Help),
                a if a.starts_with("--host=") => {
                    host = Some(a["--host=".len()..].to_owned());
                    continue;
                }
                a if a.starts_with("--description=") => {
                    description = Some(a["--description=".len()..].to_owned());
                    continue;
                }
                a if a.starts_with('-') && a != "-" => {
                    return Err(format!(
                        "memory does not take {a}; put -- before a name or a text that starts \
                         with -"
                    ));
                }
                _ => {}
            }
        }
        match action {
            None => {
                action = Some(match arg.as_str() {
                    "list" => List,
                    "read" => Read,
                    "save" => Save,
                    "edit" => Edit,
                    "delete" => Delete,
                    other => {
                        return Err(format!(
                            "memory takes list, read, save, edit or delete, not {other}"
                        ));
                    }
                });
            }
            Some(List) => return Err(format!("memory list does not take {arg}")),
            Some(_) if name.is_none() => name = Some(arg),
            Some(Save) => {
                text.push(arg);
                text.extend(args.by_ref());
            }
            Some(Edit) if text.len() < 2 => text.push(arg),
            Some(Edit) => {
                return Err(format!(
                    "edit takes a name, the text to replace and the new text; put quotes around \
                     a text with spaces, such as \"{} {arg}\"",
                    text[1]
                ));
            }
            Some(action @ (Read | Delete)) => {
                return Err(format!(
                    "{} takes one name; put quotes around a name with spaces, such as \
                     \"{} {arg}\"",
                    if action == Read { "read" } else { "delete" },
                    name.unwrap_or_default()
                ));
            }
        }
    }
    if host.as_deref().is_some_and(|h: &str| h.trim().is_empty()) {
        return Err("--host needs a host".into());
    }
    let action = action.unwrap_or(List);
    if json && action != List {
        return Err("--json is for listing memories".into());
    }
    if description.is_some() && !matches!(action, Save | Edit) {
        return Err("--description is for saving or editing a memory".into());
    }
    let (word, usage) = match action {
        List => ("memory", "hatoba memory --host <host> [--json]"),
        Read => ("read", "hatoba memory read --host <host> <name>"),
        Save => ("save", SAVE_USAGE),
        Edit => ("edit", EDIT_USAGE),
        Delete => ("delete", "hatoba memory delete --host <host> <name>"),
    };
    let Some(host) = host else {
        return Err(format!("{word} needs --host <host>: {usage}"));
    };
    match (action, name) {
        (List, _) => Ok(Command::Memories { host, json }),
        (Read, Some(name)) => Ok(Command::MemoryRead { host, name }),
        (Save, Some(name)) => Ok(Command::MemorySave {
            host,
            name,
            description,
            content: (!text.is_empty()).then(|| text.join(" ")),
        }),
        (Edit, Some(name)) => {
            let description = description.filter(|d| !d.trim().is_empty());
            let mut text = text.into_iter();
            let old = text.next();
            if description.is_none() && old.is_none() {
                return Err(format!(
                    "edit needs --description or the text to replace: {usage}"
                ));
            }
            let new = old.as_ref().map(|_| text.next().unwrap_or_default());
            Ok(Command::MemoryEdit {
                host,
                name,
                description,
                old,
                new,
            })
        }
        (Delete, Some(name)) => Ok(Command::MemoryDelete { host, name }),
        (_, None) => Err(format!("{word} needs a name: {usage}")),
    }
}

fn octal(text: &str) -> Result<u32, String> {
    let valid = (3..=4).contains(&text.len()) && text.bytes().all(|b| (b'0'..=b'7').contains(&b));
    match u32::from_str_radix(text, 8) {
        Ok(mode) if valid => Ok(mode),
        _ => Err(format!(
            "--mode takes three or four octal digits, such as 600 or 0755, not {text}"
        )),
    }
}

/// `host:path` is remote. A local path may hold `:` after a start that tells it apart: a drive
/// letter on Windows, `/`, `\`, `.` or `~`.
fn place(arg: &str) -> Place {
    let bytes = arg.as_bytes();
    let drive =
        cfg!(windows) && bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if drive || arg.starts_with(['/', '\\', '.', '~']) {
        return Place::Local(arg.to_owned());
    }
    match arg.split_once(':') {
        Some((host, path)) if !host.is_empty() => Place::Remote {
            host: host.to_owned(),
            path: path.to_owned(),
        },
        _ => Place::Local(arg.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_words(words: &[&str]) -> Result<Command, String> {
        parse(words.iter().map(OsString::from).collect())
    }

    #[test]
    fn other_command_lines_open_hatoba() {
        for words in [
            &[][..],
            &["root@db"],
            &["My Server"],
            &["-p", "2222", "db"],
            &["ssh", "db"],
        ] {
            assert_eq!(
                parse_words(words),
                Ok(Command::Open(words.iter().map(OsString::from).collect()))
            );
        }
    }

    #[test]
    fn a_misspelled_command_fails_instead_of_opening_hatoba() {
        for (word, command) in [
            ("exce", "exec"),
            ("exe", "exec"),
            ("exex", "exec"),
            ("eexec", "exec"),
            ("host", "hosts"),
            ("hsots", "hosts"),
            ("hlep", "help"),
            ("telent", "telnet"),
            ("memroy", "memory"),
            ("memor", "memory"),
        ] {
            assert_eq!(
                parse_words(&[word, "db", "ls"]),
                Err(format!("{word} is not a command. Did you mean {command}?"))
            );
        }
        for word in ["db", "cpp", "ghost", "web1", "exec.example.com", "Help"] {
            assert!(
                matches!(parse_words(&[word]), Ok(Command::Open(_))),
                "{word}"
            );
        }
    }

    #[test]
    fn a_word_for_what_a_command_does_names_the_command() {
        for (words, command) in [
            (&["list"][..], "hatoba hosts"),
            (&["ls", "-la"], "hatoba hosts"),
            (&["status"], "hatoba hosts"),
            (&["run", "db", "uptime"], "hatoba exec <host> <command>"),
            (&["scp", "a", "db:"], "hatoba cp <source> <target>"),
            (&["memories"], "hatoba memory --host <host>"),
            (&["connect", "db"], "hatoba <name>"),
            (&["version"], "hatoba --version"),
        ] {
            let message = parse_words(words).unwrap_err();
            assert!(
                message.starts_with(&format!("{} is not a command. ", words[0])),
                "{message}"
            );
            assert!(message.ends_with(command), "{message}");
        }
        for word in ["me@list", "list.example.com", "status:2222", "List"] {
            assert!(
                matches!(parse_words(&[word]), Ok(Command::Open(_))),
                "{word}"
            );
        }
        // Without the vault, a saved name of several words can't be told from a guess with
        // arguments, so it opens in quotes.
        assert!(matches!(
            parse_words(&["status dashboard"]),
            Ok(Command::Open(_))
        ));
        assert!(parse_words(&["status", "dashboard"]).is_err());
        assert!(matches!(parse_words(&["--ops box"]), Ok(Command::Open(_))));
    }

    #[test]
    fn an_option_ssh_does_not_have_fails() {
        assert_eq!(
            parse_words(&["--hosts"]),
            Err("--hosts is not an option. Did you mean hosts?".into())
        );
        assert_eq!(
            parse_words(&["--list"]),
            Err("--list is not an option. To list the saved hosts: hatoba hosts".into())
        );
        assert_eq!(
            parse_words(&["--json", "db"]),
            Err("--json is not an option".into())
        );
        for words in [&["-p", "2222", "db"][..], &["-v", "db"], &["--", "db"]] {
            assert!(
                matches!(parse_words(words), Ok(Command::Open(_))),
                "{words:?}"
            );
        }
    }

    #[test]
    fn exec_takes_options_then_the_host_then_the_command() {
        let exec = |host: &str, command: &str, cwd: Option<&str>, prompt| {
            Ok(Command::Exec {
                host: host.into(),
                command: command.into(),
                cwd: cwd.map(Into::into),
                prompt,
                sudo: false,
            })
        };
        assert_eq!(
            parse_words(&["exec", "db", "ls", "-la", "/tmp"]),
            exec("db", "ls -la /tmp", None, true)
        );
        assert_eq!(
            parse_words(&[
                "exec",
                "--cwd",
                "/srv",
                "db",
                "--no-prompt",
                "make",
                "--jobs=4"
            ]),
            exec("db", "make --jobs=4", Some("/srv"), false)
        );
        assert_eq!(
            parse_words(&["exec", "My Server", "--cwd=app", "--", "-x", "--cwd"]),
            exec("My Server", "-x --cwd", Some("app"), true)
        );
        assert_eq!(
            parse_words(&["exec", "db", "cd /app && make"]),
            exec("db", "cd /app && make", None, true)
        );
        assert_eq!(
            parse_words(&["exec", "--sudo", "db", "systemctl", "restart", "nginx"]),
            Ok(Command::Exec {
                host: "db".into(),
                command: "systemctl restart nginx".into(),
                cwd: None,
                prompt: true,
                sudo: true,
            })
        );
        assert_eq!(
            parse_words(&["exec", "db", "ls", "--sudo"]),
            exec("db", "ls --sudo", None, true)
        );
        assert!(parse_words(&["exec", "db"]).is_err());
        assert!(parse_words(&["exec"]).is_err());
        assert!(parse_words(&["exec", "db", "--cwd"]).is_err());
        assert!(parse_words(&["exec", "db", "-x"]).is_err());
        assert_eq!(parse_words(&["exec", "--help"]), Ok(Command::Help));
    }

    #[test]
    fn cp_takes_one_remote_and_one_local_side() {
        assert_eq!(
            parse_words(&["cp", "build/app.tar", "db:/tmp/"]),
            Ok(Command::Copy {
                source: Place::Local("build/app.tar".into()),
                target: Place::Remote {
                    host: "db".into(),
                    path: "/tmp/".into()
                },
                prompt: true,
                sudo: false,
                mode: None,
            })
        );
        assert_eq!(
            parse_words(&[
                "cp",
                "--no-prompt",
                "My Server:logs/a.log",
                "--sudo",
                "./a:b.log"
            ]),
            Ok(Command::Copy {
                source: Place::Remote {
                    host: "My Server".into(),
                    path: "logs/a.log".into()
                },
                target: Place::Local("./a:b.log".into()),
                prompt: false,
                sudo: true,
                mode: None,
            })
        );
        assert_eq!(
            parse_words(&["cp", "--", "-report.txt", "db:"]),
            Ok(Command::Copy {
                source: Place::Local("-report.txt".into()),
                target: Place::Remote {
                    host: "db".into(),
                    path: String::new()
                },
                prompt: true,
                sudo: false,
                mode: None,
            })
        );
        for words in [
            &["cp", "--mode", "600", "wg0.conf", "db:/etc/wireguard/"][..],
            &["cp", "wg0.conf", "--mode=0600", "db:/etc/wireguard/"],
        ] {
            assert!(
                matches!(
                    parse_words(words),
                    Ok(Command::Copy {
                        mode: Some(0o600),
                        ..
                    })
                ),
                "{words:?}"
            );
        }
        for words in [
            &["cp", "--mode", "rw", "a", "db:"][..],
            &["cp", "--mode", "800", "a", "db:"],
            &["cp", "--mode=60", "a", "db:"],
            &["cp", "--mode", "600", "db:a", "a"],
            &["cp", "a", "db:", "--mode"],
        ] {
            assert!(parse_words(words).is_err(), "{words:?}");
        }
        assert!(parse_words(&["cp", "-report.txt", "db:"]).is_err());
        assert!(parse_words(&["cp", "a", "b"]).is_err());
        assert!(parse_words(&["cp", "db:a", "web:b"]).is_err());
        assert!(parse_words(&["cp", "db:a"]).is_err());
        if cfg!(windows) {
            assert_eq!(place(r"C:\x\y"), Place::Local(r"C:\x\y".into()));
        }
    }

    #[test]
    fn memory_lists_reads_saves_edits_and_deletes_the_memories_of_a_host() {
        let list = |host: &str, json| {
            Ok(Command::Memories {
                host: host.into(),
                json,
            })
        };
        assert_eq!(
            parse_words(&["memory", "--host", "My Server"]),
            list("My Server", false)
        );
        assert_eq!(
            parse_words(&["memory", "--json", "--host=db", "list"]),
            list("db", true)
        );

        assert_eq!(
            parse_words(&["memory", "read", "--host", "db", "deploy steps"]),
            Ok(Command::MemoryRead {
                host: "db".into(),
                name: "deploy steps".into(),
            })
        );

        let save = |host: &str, name: &str, content: Option<&str>| {
            Ok(Command::MemorySave {
                host: host.into(),
                name: name.into(),
                description: None,
                content: content.map(Into::into),
            })
        };
        assert_eq!(
            parse_words(&["memory", "save", "--host", "db", "sudo"]),
            save("db", "sudo", None)
        );
        assert_eq!(
            parse_words(&["memory", "save", "--host", "db", "sudo use", "Uses doas."]),
            save("db", "sudo use", Some("Uses doas."))
        );
        assert_eq!(
            parse_words(&[
                "memory",
                "--host",
                "db",
                "save",
                "logs",
                "--host=web",
                "in",
                "--json"
            ]),
            save("web", "logs", Some("in --json"))
        );
        assert_eq!(
            parse_words(&["memory", "save", "--host", "db", "--", "-x", "--host"]),
            save("db", "-x", Some("--host"))
        );
        let described = |description: &str| {
            Ok(Command::MemorySave {
                host: "db".into(),
                name: "deploy".into(),
                description: Some(description.into()),
                content: None,
            })
        };
        assert_eq!(
            parse_words(&[
                "memory",
                "save",
                "--host",
                "db",
                "--description",
                "How db is deployed",
                "deploy"
            ]),
            described("How db is deployed")
        );
        assert_eq!(
            parse_words(&[
                "memory",
                "save",
                "--description=How db is deployed",
                "--host=db",
                "deploy"
            ]),
            described("How db is deployed")
        );

        let edit = |description: Option<&str>, old: Option<&str>, new: Option<&str>| {
            Ok(Command::MemoryEdit {
                host: "db".into(),
                name: "deploy".into(),
                description: description.map(Into::into),
                old: old.map(Into::into),
                new: new.map(Into::into),
            })
        };
        assert_eq!(
            parse_words(&["memory", "edit", "--host", "db", "deploy", "nginx", "caddy"]),
            edit(None, Some("nginx"), Some("caddy"))
        );
        assert_eq!(
            parse_words(&["memory", "edit", "deploy", "Restart nginx.", "--host=db"]),
            edit(None, Some("Restart nginx."), Some(""))
        );
        assert_eq!(
            parse_words(&[
                "memory",
                "edit",
                "--host",
                "db",
                "deploy",
                "--",
                "- Uses nginx.",
                "- Uses caddy."
            ]),
            edit(None, Some("- Uses nginx."), Some("- Uses caddy."))
        );
        assert_eq!(
            parse_words(&[
                "memory",
                "edit",
                "--host",
                "db",
                "--description",
                "How db is deployed",
                "deploy"
            ]),
            edit(Some("How db is deployed"), None, None)
        );
        assert_eq!(
            parse_words(&[
                "memory",
                "edit",
                "--host=db",
                "deploy",
                "nginx",
                "--description=Release steps",
                "caddy"
            ]),
            edit(Some("Release steps"), Some("nginx"), Some("caddy"))
        );
        assert_eq!(
            parse_words(&[
                "memory",
                "edit",
                "--host=db",
                "--description",
                " ",
                "deploy",
                "nginx"
            ]),
            edit(None, Some("nginx"), Some(""))
        );
        assert!(HELP.contains(EDIT_USAGE));

        assert_eq!(
            parse_words(&["memory", "delete", "sudo use", "--host", "db"]),
            Ok(Command::MemoryDelete {
                host: "db".into(),
                name: "sudo use".into(),
            })
        );

        // Without --host, nothing: the global memories are the assistant's own.
        assert_eq!(
            parse_words(&["memory"]),
            Err("memory needs --host <host>: hatoba memory --host <host> [--json]".into())
        );
        assert_eq!(
            parse_words(&["memory", "save", "sudo", "Uses doas."]),
            Err(format!("save needs --host <host>: {SAVE_USAGE}"))
        );
        assert!(HELP.contains(SAVE_USAGE));
        for words in [
            &["memory", "list", "--json"][..],
            &["memory", "save", "sudo"],
            &["memory", "save", "--", "-x", "--host"],
            &["memory", "delete", "sudo"],
            &["memory", "sudo"],
            &["memory", "list", "sudo"],
            &["memory", "save"],
            &["memory", "save", "--host", "db"],
            &["memory", "save", "--json", "--host", "db", "sudo", "x"],
            &["memory", "save", "-x", "y"],
            &["memory", "delete", "--host", "db"],
            &["memory", "delete", "--host", "db", "sudo", "use"],
            &["memory", "delete", "--json", "--host", "db", "sudo"],
            &["memory", "read", "--host", "db"],
            &["memory", "read", "--host", "db", "deploy", "steps"],
            &["memory", "read", "--json", "--host", "db", "deploy"],
            &[
                "memory",
                "read",
                "--description",
                "x",
                "--host",
                "db",
                "deploy",
            ],
            &["memory", "--description", "x", "--host", "db"],
            &[
                "memory",
                "delete",
                "--description=x",
                "--host",
                "db",
                "deploy",
            ],
            &["memory", "save", "--host", "db", "deploy", "--description"],
            &["memory", "edit", "deploy", "a", "b"],
            &["memory", "edit", "--host", "db", "deploy", "-x"],
            &["memory", "edit", "--json", "--host", "db", "deploy", "a"],
            &["memory", "edit", "--host", "db", "deploy", "--description"],
            &["memory", "--host"],
            &["memory", "--host", " "],
            &["memory", "--host="],
        ] {
            assert!(parse_words(words).is_err(), "{words:?}");
        }
        assert_eq!(
            parse_words(&["memory", "delete", "--host", "db"]),
            Err("delete needs a name: hatoba memory delete --host <host> <name>".into())
        );
        assert_eq!(
            parse_words(&["memory", "read", "--host", "db", "deploy", "steps"]),
            Err(
                "read takes one name; put quotes around a name with spaces, such as \
                 \"deploy steps\""
                    .into()
            )
        );
        for words in [
            &["memory", "edit", "--host", "db", "deploy"][..],
            &["memory", "edit", "--host", "db", "--description=", "deploy"],
        ] {
            assert_eq!(
                parse_words(words),
                Err(format!(
                    "edit needs --description or the text to replace: {EDIT_USAGE}"
                ))
            );
        }
        assert_eq!(
            parse_words(&[
                "memory",
                "read",
                "--description=x",
                "--host",
                "db",
                "deploy"
            ]),
            Err("--description is for saving or editing a memory".into())
        );
        assert_eq!(
            parse_words(&["memory", "edit", "--host", "db", "deploy", "a", "b", "c"]),
            Err(
                "edit takes a name, the text to replace and the new text; put quotes around a \
                 text with spaces, such as \"b c\""
                    .into()
            )
        );
        assert_eq!(
            parse_words(&["memory", "forget", "--host", "db", "deploy"]),
            Err("memory takes list, read, save, edit or delete, not forget".into())
        );
        assert_eq!(
            parse_words(&["memory", "save", "--help"]),
            Ok(Command::Help)
        );
    }

    #[test]
    fn hosts_and_help() {
        assert_eq!(parse_words(&["hosts"]), Ok(Command::Hosts { json: false }));
        assert_eq!(
            parse_words(&["hosts", "--json"]),
            Ok(Command::Hosts { json: true })
        );
        assert!(parse_words(&["hosts", "db"]).is_err());
        for word in ["help", "-h", "--help"] {
            assert_eq!(parse_words(&[word]), Ok(Command::Help));
        }
        assert_eq!(parse_words(&["--version"]), Ok(Command::Version));
        assert!(HELP.contains(SWITCH));
    }
}
