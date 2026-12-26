//! Size limit on diagnostics, which a harness stores in the session transcript every time they are reported.

const HEAD_BYTES: usize = 2048;
const TAIL_BYTES: usize = 2048;

/// Returns `text` whole when it fits, otherwise its first and last bytes (cut on character boundaries) around a note of how many were omitted. The result is never longer than `text`.
#[must_use]
pub fn head_and_tail(text: &str) -> String {
    let mut head_end = HEAD_BYTES.min(text.len());
    while !text.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let mut tail_start = text.len().saturating_sub(TAIL_BYTES);
    while !text.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    let omitted = tail_start.saturating_sub(head_end);
    let marker = format!("\n[hookloom: {omitted} bytes omitted]\n");
    if omitted <= marker.len() {
        return text.to_owned();
    }
    let (head, tail) = (&text[..head_end], &text[tail_start..]);
    format!("{head}{marker}{tail}")
}
