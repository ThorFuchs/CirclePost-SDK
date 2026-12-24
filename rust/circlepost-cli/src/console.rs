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
