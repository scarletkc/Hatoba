//! A rough token count for text the provider has not counted yet.

/// As Codex counts. UTF-8 bytes rather than characters, because a Chinese or Japanese character is
/// three bytes and close to a token of its own, while Latin text has about four letters to one.
const BYTES_PER_TOKEN: usize = 4;

/// The panel's meter counts the same way (`estimateTokens` in `apps/desktop/src/lib/ai/meter.ts`),
/// so what it shows is what automatic compaction goes by.
#[must_use]
pub fn estimate_tokens(text: &str) -> u64 {
    tokens_of_bytes(text.len())
}

#[must_use]
pub(crate) fn tokens_of_bytes(bytes: usize) -> u64 {
    u64::try_from(bytes.div_ceil(BYTES_PER_TOKEN)).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chinese_character_counts_for_more_than_a_latin_letter() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("abcde"), 2);
        assert_eq!(estimate_tokens("重启服务"), 3);
    }
}
