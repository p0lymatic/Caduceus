//! Strip terminal bracketed-paste leaks and repeated artifact tails from
//! composer text before it is submitted to the gateway.

const DESKTOP_PASTE_ARTIFACT: &str = "~[[e";

fn is_start_boundary(prev: Option<char>) -> bool {
    prev.is_none_or(|c| c.is_whitespace() || matches!(c, '>' | ':' | ']' | ')'))
}

fn is_end_boundary(next: Option<char>) -> bool {
    next.is_none_or(|c| {
        c.is_whitespace() || matches!(c, '<' | '[' | '(' | ')' | ':' | ';' | '.' | ',' | '!' | '?')
    })
}

fn strip_boundary_marker(input: &str, marker: &str, at_start: bool) -> String {
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        let rest = &input[i..];
        if let Some(after) = rest.strip_prefix(marker) {
            let matches_boundary = if at_start {
                is_start_boundary(out.chars().next_back())
            } else {
                is_end_boundary(after.chars().next())
            };
            if matches_boundary {
                i += marker.len();
                continue;
            }
        }
        let ch = rest.chars().next().expect("valid utf-8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Strip leaked bracketed-paste wrapper markers from user-visible input.
pub fn strip_leaked_bracketed_paste_wrappers(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let cleaned = text
        .replace("\x1b[200~", "")
        .replace("\x1b[201~", "")
        .replace("^[[200~", "")
        .replace("^[[201~", "");
    let cleaned = strip_boundary_marker(&cleaned, "[200~", true);
    let cleaned = strip_boundary_marker(&cleaned, "[201~", false);
    let cleaned = strip_boundary_marker(&cleaned, "00~", true);
    strip_boundary_marker(&cleaned, "01~", false)
}

/// Drop a trailing run of the desktop `~[[e` corruption signature.
pub fn collapse_repeated_input_artifacts(text: &str, min_repeats: usize) -> String {
    if text.is_empty() {
        return String::new();
    }
    let marker = DESKTOP_PASTE_ARTIFACT;
    let mut end = text.len();
    let mut repeats = 0;
    while end >= marker.len() && text[..end].ends_with(marker) {
        repeats += 1;
        end -= marker.len();
    }
    if repeats < min_repeats {
        return text.to_string();
    }
    if text[..end].ends_with("[e") {
        end -= 2;
    } else if text[..end].ends_with('[') {
        end -= 1;
    }
    text[..end].to_string()
}

/// Normalize composer text before submission.
pub fn sanitize_composer_input(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    collapse_repeated_input_artifacts(&strip_leaked_bracketed_paste_wrappers(text), 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_ordinary_unicode_code_and_midword_tokens_alone() {
        let samples = [
            "Привет, мир! 🌍",
            "foo00~bar baz01~qux",
            "```\nlet x = \"[200~keep\";\n```",
            "https://example.com/a[201~b",
        ];
        for sample in samples {
            assert_eq!(sanitize_composer_input(sample), sample);
        }
    }

    #[test]
    fn strips_escape_and_caret_bracketed_paste_wrappers() {
        assert_eq!(
            sanitize_composer_input("\x1b[200~hello world\x1b[201~"),
            "hello world"
        );
        assert_eq!(sanitize_composer_input("^[[200~привет^[[201~"), "привет");
    }

    #[test]
    fn strips_boundary_anchored_degraded_markers_and_preserves_neighbors() {
        assert_eq!(sanitize_composer_input("[200~hello[201~"), "hello");
        assert_eq!(sanitize_composer_input(">00~hello01~."), ">hello.");
        assert_eq!(
            sanitize_composer_input("first line\n[200~pasted block[201~\nnext"),
            "first line\npasted block\nnext"
        );
    }

    #[test]
    fn collapses_four_or_more_trailing_paste_artifacts() {
        assert_eq!(sanitize_composer_input("hi~[[e~[[e~[[e"), "hi~[[e~[[e~[[e");
        assert_eq!(sanitize_composer_input("hi~[[e~[[e~[[e~[[e"), "hi");
        assert_eq!(sanitize_composer_input("hi[e~[[e~[[e~[[e~[[e"), "hi");
        assert_eq!(sanitize_composer_input("hi[~[[e~[[e~[[e~[[e"), "hi");
    }
}
