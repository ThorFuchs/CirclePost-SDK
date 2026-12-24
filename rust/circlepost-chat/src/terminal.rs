//! For programs that show texts in a terminal.

/// Text from another person for the terminal: a control character could move
/// the cursor or change colors, a direction mark could make a name look like
/// another one.
pub fn visible(text: &str) -> String {
    let harmful = |c: char| c.is_control() || matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    text.chars().map(|c| if harmful(c) { '\u{fffd}' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_from_others_cannot_steer_the_terminal() {
        assert_eq!(visible("Grüße 👋"), "Grüße 👋");
        assert_eq!(visible("a\u{1b}[2Jb\nc\u{202e}d\u{9b}"), "a\u{fffd}[2Jb\u{fffd}c\u{fffd}d\u{fffd}");
    }
}
