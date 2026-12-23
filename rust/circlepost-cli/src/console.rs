//! What the person reads and types. Results go to standard output, status
//! and questions to standard error. There is no log.

use std::io::{self, Write};

use tokio::sync::mpsc;

use crate::Failure;

/// The lines of standard input, read on a thread of its own so that the
/// program can wait for a line and for something else.
pub struct Console {
    lines: Option<mpsc::UnboundedReceiver<io::Result<String>>>,
}

impl Console {
    pub fn new() -> Self {
        Console { lines: None }
    }

    /// Prints `question` and waits for a line.
    pub async fn ask(&mut self, question: &str) -> Result<String, Failure> {
        eprint!("{question} ");
        let _ = io::stderr().flush();
        let lines = self.lines.get_or_insert_with(|| {
            let (sender, receiver) = mpsc::unbounded_channel();
            std::thread::spawn(move || {
                for line in io::stdin().lines() {
                    if sender.send(line).is_err() {
                        break;
                    }
                }
            });
            receiver
        });
        match lines.recv().await {
            Some(line) => Ok(line?.trim().to_string()),
            None => Err(Failure::new("standard input ended before an answer")),
        }
    }

    /// Asks until the answer is yes or no.
    pub async fn confirm(&mut self, question: &str) -> Result<bool, Failure> {
        loop {
            match self.ask(&format!("{question} [y/n]")).await?.to_ascii_lowercase().as_str() {
                "y" | "yes" => return Ok(true),
                "n" | "no" => return Ok(false),
                _ => {}
            }
        }
    }
}

/// Prints one line of a result. An error, such as a closed pipe, means that
/// nobody has read it.
pub fn print(line: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{line}")?;
    out.flush()
}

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
