#[cfg(test)]
mod tests {
    use super::super::*;

    /// The token stream is BOS (0), then one token per byte offset by 4, then EOS (2).
    #[test]
    fn test_simple_tokenize_wraps_bytes_with_bos_and_eos() {
        assert_eq!(simple_tokenize("ab", 10), vec![0, 101, 102, 2]);
    }

    /// Empty input gives only the two special tokens.
    #[test]
    fn test_simple_tokenize_empty_input_is_bos_then_eos() {
        assert_eq!(simple_tokenize("", 8), vec![0, 2]);
    }

    /// Each UTF-8 byte is its own token, so a two-byte character yields two tokens.
    #[test]
    fn test_simple_tokenize_is_byte_level_for_multibyte_input() {
        // "é" is the UTF-8 bytes 0xC3 0xA9 = 195 and 169; offset by 4 gives 199 and 173.
        assert_eq!(simple_tokenize("é", 8), vec![0, 199, 173, 2]);
    }

    /// Input longer than the budget stops at `max_len` total tokens, EOS included.
    #[test]
    fn test_simple_tokenize_truncates_to_max_len_including_eos() {
        let tokens = simple_tokenize("abcdef", 4);
        assert_eq!(tokens, vec![0, 101, 102, 2]);
        assert_eq!(tokens.len(), 4);
    }
}
