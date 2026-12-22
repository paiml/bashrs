//! Quoting on plain bytes, with no allocation, so that Kani can prove it.
//!
//! `text::in_double_quotes` and `text::in_here_document` run this code. The
//! proof at the end covers every input up to its fixed length, not all lengths.

/// What a backslash protects between double quotes.
pub(super) const DOUBLE_QUOTED: &[u8] = b"\\\"$`";
/// What a backslash protects in a here-document that expands variables.
pub(super) const HERE_DOCUMENT: &[u8] = b"\\$`";

/// Copy `input` to `out` with a backslash before every byte in `special`, and
/// return the length. `None` if `out` is too small; `2 * input.len()` always fits.
pub(super) fn escape_into(input: &[u8], special: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut at = 0;
    for &byte in input {
        if special.contains(&byte) {
            *out.get_mut(at)? = b'\\';
            at += 1;
        }
        *out.get_mut(at)? = byte;
        at += 1;
    }
    Some(at)
}

/// Read `text` as a POSIX shell reads it between double quotes (XCU 2.2.3).
/// `None` if it would end the string or expand something.
#[cfg(any(test, kani))]
fn read_double_quoted(text: &[u8], out: &mut [u8]) -> Option<usize> {
    let (mut from, mut to) = (0, 0);
    while from < text.len() {
        let mut byte = text[from];
        from += 1;
        match byte {
            b'"' | b'$' | b'`' => return None,
            b'\\' => match text.get(from) {
                Some(b'\n') => {
                    from += 1;
                    continue;
                }
                Some(&next) if DOUBLE_QUOTED.contains(&next) => {
                    byte = next;
                    from += 1;
                }
                Some(_) => {}
                None => return None,
            },
            _ => {}
        }
        *out.get_mut(to)? = byte;
        to += 1;
    }
    Some(to)
}

#[cfg(kani)]
mod proofs {
    use super::*;

    const N: usize = 4;

    /// KANI-PURIFICATION_PIPELINE-001: any string of up to `N` bytes, written
    /// between double quotes and read back by the shell's rules, is unchanged.
    #[kani::proof]
    #[kani::unwind(10)]
    fn verify_double_quoting_round_trip() {
        let raw: [u8; N] = kani::any();
        let len: usize = kani::any();
        kani::assume(len <= N);
        let mut written = [0u8; 2 * N];
        let size = escape_into(&raw[..len], DOUBLE_QUOTED, &mut written);
        assert!(size.is_some());
        let mut read = [0u8; 2 * N];
        let back = read_double_quoted(&written[..size.unwrap_or(0)], &mut read);
        assert!(back == Some(len));
        let at: usize = kani::any();
        kani::assume(at < len);
        assert!(read[at] == raw[at]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn test_1357_quote_reader_stops_where_a_shell_would_expand() {
        let mut out = [0; 8];
        for text in ["$x", "a\"b", "`a`", "a\\"] {
            assert_eq!(read_double_quoted(text.as_bytes(), &mut out), None);
        }
        assert_eq!(read_double_quoted(b"\\a\\\nb", &mut out), Some(3));
        assert_eq!(&out[..3], b"\\ab");
    }

    #[test]
    fn test_1357_quote_escape_reports_a_buffer_that_is_too_small() {
        assert_eq!(escape_into(b"$", DOUBLE_QUOTED, &mut [0; 1]), None);
        assert_eq!(escape_into(b"ab", DOUBLE_QUOTED, &mut [0; 1]), None);
        assert_eq!(escape_into(b"\"", HERE_DOCUMENT, &mut [0; 1]), Some(1));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(500))]
        #[test]
        fn prop_1357_quote_any_text_reads_back_unchanged(value in "[\\\\\"$`'\n a-c}é]{0,40}") {
            let mut written = vec![0; 2 * value.len()];
            let size = escape_into(value.as_bytes(), DOUBLE_QUOTED, &mut written).unwrap();
            let mut read = vec![0; size];
            let len = read_double_quoted(&written[..size], &mut read).unwrap();
            prop_assert_eq!(&read[..len], value.as_bytes());
        }
    }
}
