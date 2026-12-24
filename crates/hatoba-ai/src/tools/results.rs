pub const MAX_RESULT_CHARS: usize = 30_000;
/// Servers such as documentation or database tools return long results by design. Results that show
/// an MCP tool's input schema get as much, since a schema cut in the middle is no use for a call.
pub const MAX_MCP_RESULT_CHARS: usize = 50_000;

#[must_use]
pub fn truncate_result(s: &str) -> String {
    truncate_result_to(s, MAX_RESULT_CHARS)
}

#[must_use]
pub fn truncate_result_to(s: &str, max: usize) -> String {
    let total = s.chars().count();
    if total <= max {
        return s.to_owned();
    }
    let head = max / 4;
    let tail = max - head;
    let left_out = total - head - tail;
    let head_end = char_byte_index(s, head);
    let tail_start = char_byte_index(s, total - tail);
    format!(
        "{}\n\n[… {left_out} characters left out …]\n\n{}",
        &s[..head_end],
        &s[tail_start..]
    )
}

fn char_byte_index(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(i, _)| i)
}

/// Streams text blocks while bounding memory to `O(max)` characters and producing the exact same
/// head+tail output as [`truncate_result_to`] over the joined text.
pub(crate) struct BoundedText {
    max: usize,
    head_cap: usize,
    tail_cap: usize,
    head: String,
    tail: String,
    tail_chars: usize,
    total_chars: usize,
    overflowed: bool,
}

impl BoundedText {
    pub(crate) fn new(max: usize) -> Self {
        let head_cap = max / 4;
        Self {
            max,
            head_cap,
            tail_cap: max - head_cap,
            head: String::new(),
            tail: String::new(),
            tail_chars: 0,
            total_chars: 0,
            overflowed: false,
        }
    }

    pub(crate) fn push_str(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let added = s.chars().count();
        if !self.overflowed {
            if self.total_chars + added <= self.max {
                self.head.push_str(s);
                self.total_chars += added;
                return;
            }
            self.overflowed = true;
            // `total_chars + added > max = head_cap + tail_cap`, so the retained tail starts
            // strictly after `head_cap` and never overlaps `head`.
            if self.total_chars < self.head_cap {
                let need = self.head_cap - self.total_chars;
                let split = char_byte_index(s, need);
                self.head.push_str(&s[..split]);
                self.push_tail(&s[split..], added - need);
            } else {
                let split = char_byte_index(&self.head, self.head_cap);
                self.tail.push_str(&self.head[split..]);
                self.tail_chars = self.total_chars - self.head_cap;
                self.head.truncate(split);
                self.push_tail(s, added);
            }
            self.total_chars += added;
            return;
        }
        self.push_tail(s, added);
        self.total_chars += added;
    }

    pub(crate) fn push_json(&mut self, value: &serde_json::Value) {
        let mut writer = BoundedUtf8Writer {
            out: self,
            carry: [0; 4],
            carry_len: 0,
        };
        let _ = serde_json::to_writer(&mut writer, value);
        writer.flush_carry();
    }

    fn push_tail(&mut self, s: &str, added: usize) {
        if self.tail_cap == 0 || added == 0 {
            return;
        }
        if added >= self.tail_cap {
            self.tail.clear();
            let start = char_byte_index(s, added - self.tail_cap);
            self.tail.push_str(&s[start..]);
            self.tail_chars = self.tail_cap;
            return;
        }
        self.tail.push_str(s);
        self.tail_chars += added;
        if self.tail_chars > self.tail_cap.saturating_mul(2) {
            let cut = char_byte_index(&self.tail, self.tail_chars - self.tail_cap);
            self.tail.drain(..cut);
            self.tail_chars = self.tail_cap;
        }
    }

    pub(crate) fn finish(mut self) -> String {
        if !self.overflowed {
            return self.head;
        }
        if self.tail_chars > self.tail_cap {
            let cut = char_byte_index(&self.tail, self.tail_chars - self.tail_cap);
            self.tail.drain(..cut);
        }
        let left_out = self.total_chars - self.head_cap - self.tail_cap;
        format!(
            "{}\n\n[… {left_out} characters left out …]\n\n{}",
            self.head, self.tail
        )
    }
}

struct BoundedUtf8Writer<'a> {
    out: &'a mut BoundedText,
    carry: [u8; 4],
    carry_len: usize,
}

impl BoundedUtf8Writer<'_> {
    fn flush_carry(&mut self) {
        if self.carry_len > 0 {
            let text = String::from_utf8_lossy(&self.carry[..self.carry_len]);
            self.out.push_str(&text);
            self.carry_len = 0;
        }
    }
}

impl std::io::Write for BoundedUtf8Writer<'_> {
    fn write(&mut self, mut buf: &[u8]) -> std::io::Result<usize> {
        let total = buf.len();
        if self.carry_len > 0 {
            while self.carry_len < 4 && !buf.is_empty() {
                self.carry[self.carry_len] = buf[0];
                self.carry_len += 1;
                buf = &buf[1..];
                if let Ok(s) = std::str::from_utf8(&self.carry[..self.carry_len]) {
                    self.out.push_str(s);
                    self.carry_len = 0;
                    break;
                }
            }
            if self.carry_len == 4 {
                self.flush_carry();
            }
        }
        while !buf.is_empty() {
            match std::str::from_utf8(buf) {
                Ok(s) => {
                    self.out.push_str(s);
                    break;
                }
                Err(err) => {
                    let valid = err.valid_up_to();
                    if valid > 0 {
                        // Safety: `from_utf8` verified `&buf[..valid]` is valid UTF-8.
                        let prefix = std::str::from_utf8(&buf[..valid]).unwrap_or_default();
                        self.out.push_str(prefix);
                        buf = &buf[valid..];
                    }
                    match err.error_len() {
                        Some(bad) => {
                            self.out.push_str("\u{fffd}");
                            buf = &buf[bad..];
                        }
                        None => {
                            self.carry[..buf.len()].copy_from_slice(buf);
                            self.carry_len = buf.len();
                            break;
                        }
                    }
                }
            }
        }
        Ok(total)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The frontend reads the status from that first line, so keep its wording.
#[must_use]
pub fn format_exec_result(exit_status: Option<u32>, stdout: &str, stderr: &str) -> String {
    let mut out = match exit_status {
        Some(code) => format!("exit status: {code}\n"),
        None => "exit status: none (killed by a signal, or the channel closed without a status)\n"
            .to_owned(),
    };
    push_streams(&mut out, stdout, stderr);
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandStop {
    User,
    Timeout(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoppedCommand {
    NotStarted,
    Ended,
    MayRun,
}

/// The stop did not wait for it, as locking the vault does, or the command did not report in time.
pub const COMMAND_STOP_UNCONFIRMED: &str = "The command was still running when the turn stopped. \
     Hatoba told it to end but could not confirm that it did, so it may still be running on the \
     host.";

#[must_use]
pub fn stopped_command_result(
    stop: CommandStop,
    state: StoppedCommand,
    stdout: &str,
    stderr: &str,
) -> String {
    let mut out = match (stop, state) {
        (CommandStop::User, StoppedCommand::NotStarted) => {
            return "The user stopped the call before the command reached the host, so it did \
                    not run."
                .to_owned();
        }
        (CommandStop::Timeout(secs), StoppedCommand::NotStarted) => {
            return format!(
                "The command did not reach the host within {secs} seconds, so Hatoba gave up on \
                 it; it did not run."
            );
        }
        (CommandStop::User, StoppedCommand::Ended) => "The user stopped the command while it \
             ran. Hatoba ended it and the processes it started, so none of them is running on \
             the host now, apart from any it started as a daemon or a service, such as a \
             container.\n"
            .to_owned(),
        (CommandStop::User, StoppedCommand::MayRun) => "The user stopped the command while it \
             ran. Hatoba told it to end but could not confirm that it did, so it may still be \
             running on the host.\n"
            .to_owned(),
        (CommandStop::Timeout(secs), StoppedCommand::Ended) => format!(
            "The command did not finish within {secs} seconds, so Hatoba ended it and the \
             processes it started; none of them is running on the host now, apart from any it \
             started as a daemon or a service, such as a container.\n"
        ),
        (CommandStop::Timeout(secs), StoppedCommand::MayRun) => format!(
            "The command did not finish within {secs} seconds. Hatoba told it to end but could \
             not confirm that it did, so it may still be running on the host.\n"
        ),
    };
    push_streams(&mut out, stdout, stderr);
    out
}

fn push_streams(out: &mut String, stdout: &str, stderr: &str) {
    if stdout.is_empty() && stderr.is_empty() {
        out.push_str("(no output)\n");
        return;
    }
    for (name, stream) in [("stdout", stdout), ("stderr", stderr)] {
        if !stream.is_empty() {
            out.push_str(&format!("--- {name} ---\n{stream}"));
            if !stream.ends_with('\n') {
                out.push('\n');
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_results_stay_and_long_ones_keep_head_and_tail() {
        let exact = "a".repeat(MAX_RESULT_CHARS);
        assert_eq!(truncate_result(&exact), exact);
        assert_eq!(truncate_result(""), "");

        let long = format!(
            "{}{}{}",
            "h".repeat(7_500),
            "m".repeat(5_000),
            "t".repeat(22_500)
        );
        let out = truncate_result(&long);
        assert!(out.starts_with(&"h".repeat(7_500)));
        assert!(out.ends_with(&"t".repeat(22_500)));
        assert!(out.contains("[… 5000 characters left out …]"));
        assert!(!out.contains('m'));

        let wide = "日".repeat(MAX_RESULT_CHARS + 1);
        let out = truncate_result(&wide);
        assert!(out.contains("[… 1 characters left out …]"));
        assert_eq!(out.chars().filter(|&c| c == '日').count(), MAX_RESULT_CHARS);

        let mcp = "x".repeat(MAX_MCP_RESULT_CHARS);
        assert_eq!(truncate_result_to(&mcp, MAX_MCP_RESULT_CHARS), mcp);
        let out = truncate_result_to(&format!("{mcp}yz"), MAX_MCP_RESULT_CHARS);
        assert!(out.starts_with(&"x".repeat(12_500)) && out.ends_with("xyz"));
        assert!(out.contains("[… 2 characters left out …]"));
    }

    #[test]
    fn exec_results_are_formatted() {
        assert_eq!(
            format_exec_result(Some(0), "a\n", ""),
            "exit status: 0\n--- stdout ---\na\n"
        );
        assert_eq!(
            format_exec_result(Some(2), "out", "err"),
            "exit status: 2\n--- stdout ---\nout\n--- stderr ---\nerr\n"
        );
        assert_eq!(
            format_exec_result(Some(0), "", ""),
            "exit status: 0\n(no output)\n"
        );
        // The frontend's status chip matches this first line; keep the wording.
        assert!(format_exec_result(Some(127), "", "not found").starts_with("exit status: 127\n"));
        assert!(
            format_exec_result(None, "", "").starts_with("exit status: none (killed by a signal")
        );
    }

    #[test]
    fn stopped_command_results_say_what_became_of_the_command() {
        use CommandStop::{Timeout, User};
        use StoppedCommand::{Ended, MayRun, NotStarted};
        assert_eq!(
            stopped_command_result(User, Ended, "partial\n", ""),
            "The user stopped the command while it ran. Hatoba ended it and the processes it \
             started, so none of them is running on the host now, apart from any it started as \
             a daemon or a service, such as a container.\n--- stdout ---\npartial\n"
        );
        assert_eq!(
            stopped_command_result(User, MayRun, "", "err"),
            "The user stopped the command while it ran. Hatoba told it to end but could not \
             confirm that it did, so it may still be running on the host.\n--- stderr ---\nerr\n"
        );
        assert_eq!(
            stopped_command_result(Timeout(30), Ended, "", ""),
            "The command did not finish within 30 seconds, so Hatoba ended it and the processes \
             it started; none of them is running on the host now, apart from any it started as a \
             daemon or a service, such as a container.\n(no output)\n"
        );
        assert_eq!(
            stopped_command_result(Timeout(120), MayRun, "a", "b"),
            "The command did not finish within 120 seconds. Hatoba told it to end but could not \
             confirm that it did, so it may still be running on the host.\n--- stdout ---\na\n\
             --- stderr ---\nb\n"
        );
        assert_eq!(
            stopped_command_result(User, NotStarted, "", ""),
            "The user stopped the call before the command reached the host, so it did not run."
        );
        assert_eq!(
            stopped_command_result(Timeout(5), NotStarted, "", ""),
            "The command did not reach the host within 5 seconds, so Hatoba gave up on it; it \
             did not run."
        );
        // No first line the frontend would read as an exit status.
        for state in [Ended, MayRun] {
            let text = stopped_command_result(User, state, "exit status: 0\n", "");
            assert!(!text.starts_with("exit status"), "{text}");
        }
    }

    #[test]
    fn bounded_text_matches_truncate_result_to_exactly() {
        let cases: &[(&[&str], usize)] = &[
            (&[], 12),
            (&[""], 12),
            (&["hello"], 12),
            (&["1234", "5678", "9012"], 12),
            (&["1234", "5678", "90123"], 12),
            (&["a", "bcdefghijklmnopqrstuvwxyz"], 12),
            (&["abcdefghijklm", "nopqrstuvwxyz"], 12),
            (&["日", "本語テスト", "文字列", "終端"], 8),
            (&["0123456789abcdefghijklmnopqrstuvwxyz"], 8),
            (&["ab", "cd", "ef", "gh", "ij", "kl", "mn", "op", "qr"], 8),
            (&["abcdef"], 0),
        ];
        for &(chunks, max) in cases {
            let mut bounded = BoundedText::new(max);
            let mut joined = String::new();
            for chunk in chunks {
                bounded.push_str(chunk);
                joined.push_str(chunk);
            }
            assert_eq!(
                bounded.finish(),
                truncate_result_to(&joined, max),
                "chunks={chunks:?}, max={max}"
            );
        }

        let value = serde_json::json!({"title": "日本語", "body": "a".repeat(200)});
        let mut bounded = BoundedText::new(40);
        bounded.push_json(&value);
        assert_eq!(bounded.finish(), truncate_result_to(&value.to_string(), 40));
    }
}
