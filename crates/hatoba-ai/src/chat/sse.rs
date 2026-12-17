//! A server-sent events parser (the WHATWG event stream format), fed with arbitrary chunks.
//!
//! Lines end with LF, CRLF or CR, also when the CR and LF arrive in different chunks. Bytes are
//! buffered until a line is complete, so a multi-byte character split across chunks decodes
//! correctly. A line that grows over many chunks is scanned for its end once, not again with every
//! chunk.

use crate::error::AiError;

/// A line or accumulated event larger than this is refused (a hostile server must not exhaust
/// memory).
const MAX_LINE: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

#[derive(Debug)]
pub(crate) struct SseParser {
    buf: Vec<u8>,
    /// The first `scanned` bytes of `buf` are known to hold no line end, so the next chunk is
    /// scanned from there.
    scanned: usize,
    /// The previous chunk ended with CR: a leading LF in the next one belongs to it.
    pending_cr: bool,
    event: Option<String>,
    data: Option<String>,
    max_bytes: usize,
}

impl Default for SseParser {
    fn default() -> Self {
        Self::with_limit(MAX_LINE)
    }
}

impl SseParser {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn with_limit(max_bytes: usize) -> Self {
        Self {
            buf: Vec::new(),
            scanned: 0,
            pending_cr: false,
            event: None,
            data: None,
            max_bytes,
        }
    }

    pub(crate) fn push(&mut self, chunk: &[u8], out: &mut Vec<SseEvent>) -> Result<(), AiError> {
        let mut chunk = chunk;
        if self.pending_cr && !chunk.is_empty() {
            self.pending_cr = false;
            if let Some(rest) = chunk.strip_prefix(b"\n") {
                chunk = rest;
            }
        }
        self.buf.extend_from_slice(chunk);
        let mut start = 0;
        let mut scan_from = self.scanned;
        while let Some(rel) = self.buf[scan_from..]
            .iter()
            .position(|&b| b == b'\n' || b == b'\r')
        {
            let end = scan_from + rel;
            if end - start > self.max_bytes {
                return Err(AiError::Protocol("a stream line is too long".into()));
            }
            let line = String::from_utf8_lossy(&self.buf[start..end]).into_owned();
            let mut next = end + 1;
            if self.buf[end] == b'\r' {
                match self.buf.get(next) {
                    Some(b'\n') => next += 1,
                    Some(_) => {}
                    None => self.pending_cr = true,
                }
            }
            self.line(&line, out)?;
            start = next;
            scan_from = next;
        }
        self.buf.drain(..start);
        self.scanned = self.buf.len();
        if self.buf.len() > self.max_bytes {
            return Err(AiError::Protocol("a stream line is too long".into()));
        }
        Ok(())
    }

    pub(crate) fn finish(&mut self, out: &mut Vec<SseEvent>) -> Result<(), AiError> {
        if !self.buf.is_empty() {
            if self.buf.len() > self.max_bytes {
                return Err(AiError::Protocol("a stream line is too long".into()));
            }
            let line = String::from_utf8_lossy(&self.buf).into_owned();
            self.buf.clear();
            self.scanned = 0;
            self.line(&line, out)?;
        }
        self.dispatch(out);
        Ok(())
    }

    fn line(&mut self, line: &str, out: &mut Vec<SseEvent>) -> Result<(), AiError> {
        if line.is_empty() {
            self.dispatch(out);
            return Ok(());
        }
        if line.starts_with(':') {
            return Ok(());
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "data" => match &mut self.data {
                Some(data) => {
                    if data.len().saturating_add(1).saturating_add(value.len()) > self.max_bytes {
                        return Err(AiError::Protocol("a stream event is too large".into()));
                    }
                    data.push('\n');
                    data.push_str(value);
                }
                None => {
                    if value.len() > self.max_bytes {
                        return Err(AiError::Protocol("a stream event is too large".into()));
                    }
                    self.data = Some(value.to_owned());
                }
            },
            "event" => {
                if value.len() > self.max_bytes {
                    return Err(AiError::Protocol("a stream event is too large".into()));
                }
                self.event = Some(value.to_owned());
            }
            _ => {}
        }
        Ok(())
    }

    fn dispatch(&mut self, out: &mut Vec<SseEvent>) {
        let event = self.event.take();
        if let Some(data) = self.data.take() {
            out.push(SseEvent { event, data });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_all(chunks: &[&[u8]]) -> Vec<SseEvent> {
        let mut parser = SseParser::new();
        let mut out = Vec::new();
        for chunk in chunks {
            parser.push(chunk, &mut out).unwrap();
        }
        parser.finish(&mut out).unwrap();
        out
    }

    fn ev(event: Option<&str>, data: &str) -> SseEvent {
        SseEvent {
            event: event.map(str::to_owned),
            data: data.to_owned(),
        }
    }

    const STREAM: &str = ": comment\r\nevent: message_start\r\ndata: {\"a\":\"日本\"}\r\n\r\n\
        data: line1\ndata:line2\nid: 5\nretry: 10\n\n\
        event: ping\rdata: {}\r\r\
        data: [DONE]\n\n";

    #[test]
    fn parses_fields_line_endings_and_multiline_data() {
        let expected = vec![
            ev(Some("message_start"), "{\"a\":\"日本\"}"),
            ev(None, "line1\nline2"),
            ev(Some("ping"), "{}"),
            ev(None, "[DONE]"),
        ];
        assert_eq!(parse_all(&[STREAM.as_bytes()]), expected);
    }

    #[test]
    fn any_chunking_gives_the_same_events() {
        let bytes = STREAM.as_bytes();
        let whole = parse_all(&[bytes]);
        for split in 0..=bytes.len() {
            let (a, b) = bytes.split_at(split);
            assert_eq!(parse_all(&[a, b]), whole, "split at {split}");
        }
        let singles: Vec<&[u8]> = bytes.chunks(1).collect();
        assert_eq!(parse_all(&singles), whole);
    }

    #[test]
    fn a_long_line_in_many_small_chunks_is_scanned_once() {
        // 1 MiB in single bytes: rescanning the buffered part with every chunk would take
        // minutes (about 5 * 10^11 byte comparisons).
        const LEN: usize = 1024 * 1024;
        let payload = "x".repeat(LEN);
        let stream = format!("data: {payload}\n\n");
        let mut parser = SseParser::new();
        let mut out = Vec::new();
        for (i, byte) in stream.as_bytes().chunks(1).enumerate() {
            parser.push(byte, &mut out).unwrap();
            if i < LEN {
                assert_eq!(parser.scanned, parser.buf.len());
            }
        }
        parser.finish(&mut out).unwrap();
        assert_eq!(out, vec![ev(None, &payload)]);
        assert!(parser.buf.is_empty());
        assert_eq!(parser.scanned, 0);
    }

    #[test]
    fn a_long_line_ends_correctly_wherever_the_chunks_split() {
        let long = "y".repeat(10_000);
        let stream = format!("data: {long}\r\ndata: tail\r\n\r\nevent: e\rdata: z\r\r");
        let whole = parse_all(&[stream.as_bytes()]);
        assert_eq!(
            whole,
            vec![ev(None, &format!("{long}\ntail")), ev(Some("e"), "z")]
        );
        // Chunk sizes that put every line end (CR, LF, CRLF) on a chunk boundary somewhere,
        // after a long run of bytes without one.
        for size in [1, 2, 3, 7, 64, 4096, 10_006, 10_007, 10_008] {
            let chunks: Vec<&[u8]> = stream.as_bytes().chunks(size).collect();
            assert_eq!(parse_all(&chunks), whole, "chunks of {size}");
        }
    }

    #[test]
    fn flushes_an_unterminated_last_event() {
        assert_eq!(parse_all(&[b"data: tail"]), vec![ev(None, "tail")]);
        assert_eq!(parse_all(&[b"event: x\n\n"]), Vec::<SseEvent>::new());
        assert_eq!(parse_all(&[b"data\n\n"]), vec![ev(None, "")]);
    }

    #[test]
    fn rejects_oversized_multiline_events_and_lines() {
        // Many short data lines without a blank line must not grow an event past the cap.
        let mut parser = SseParser::with_limit(32);
        let mut out = Vec::new();
        parser.push(b"data: 1234567890\n", &mut out).unwrap();
        parser.push(b"data: 1234567890\n", &mut out).unwrap();
        let err = parser.push(b"data: 123456789012\n", &mut out).unwrap_err();
        assert_eq!(err, AiError::Protocol("a stream event is too large".into()));

        // A single terminated line longer than the cap is rejected before allocating it.
        let mut parser = SseParser::with_limit(16);
        let err = parser
            .push(b"data: 12345678901234567890\n", &mut out)
            .unwrap_err();
        assert_eq!(err, AiError::Protocol("a stream line is too long".into()));

        // Unterminated data flushed by finish() enforces the accumulated event cap too.
        let mut parser = SseParser::with_limit(16);
        parser.push(b"data: 1234567890\n", &mut out).unwrap();
        parser.push(b"data: 123456789", &mut out).unwrap();
        let err = parser.finish(&mut out).unwrap_err();
        assert_eq!(err, AiError::Protocol("a stream event is too large".into()));

        // Separate events within the cap succeed across dispatches.
        let mut parser = SseParser::with_limit(20);
        let mut out = Vec::new();
        parser
            .push(b"data: 1234567890\n\ndata: 1234567890\n\n", &mut out)
            .unwrap();
        parser.finish(&mut out).unwrap();
        assert_eq!(out, vec![ev(None, "1234567890"), ev(None, "1234567890")]);
    }
}
