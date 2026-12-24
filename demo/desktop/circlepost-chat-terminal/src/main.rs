//! The chat of the CirclePost demo apps in a terminal, for computers without
//! a graphical desktop (SDK-D27).

mod app;
#[cfg(test)]
mod tests;
mod text;
mod view;

use std::io::{self, Write};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use circlepost_chat::{visible, Failure};
use circlepost_chat_setup::{open, Options, USAGE};
use ratatui::crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyEventKind};
use ratatui::crossterm::terminal::{Clear, ClearType};
use ratatui::crossterm::{cursor, execute};
use ratatui::layout::{Position, Rect};
use tokio::sync::mpsc;

use app::{Alone, App};

/// Longest time to send what is queued for others when the program ends.
const FAREWELL: Duration = Duration::from_secs(3);

#[tokio::main]
async fn main() {
    let options = Options::parse(std::env::args_os().skip(1)).unwrap_or_else(|wrong| {
        eprintln!("not understood: {wrong}\n{USAGE}");
        std::process::exit(2);
    });
    if let Err(e) = run(options).await {
        eprintln!("{e}");
        std::process::exit(1);
    }
    // Returning would wait for the next key.
    std::process::exit(0);
}

/// Resolves when the system wants the program to end.
async fn terminated() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let (Ok(mut end), Ok(mut gone)) = (signal(SignalKind::terminate()), signal(SignalKind::hangup())) {
            tokio::select! {
                _ = end.recv() => {}
                _ = gone.recv() => {}
            }
            return;
        }
    }
    std::future::pending::<()>().await;
}

async fn run(options: Options) -> Result<(), String> {
    let device = Arc::new(open(options).await.map_err(|e| app::failure(&Failure::from(&e)))?);
    let mut states = device.state();
    let mut app = App::new();
    app.changed(states.borrow_and_update().clone());

    let mut terminal = ratatui::try_init().map_err(|e| format!("Dieses Programm braucht ein Terminal: {e}"))?;
    let restore = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        let _ = execute!(io::stdout(), DisableBracketedPaste);
        restore(panic);
    }));
    // Not every terminal can tell what is pasted.
    let _ = execute!(io::stdout(), EnableBracketedPaste);

    let (keys, mut typed) = mpsc::unbounded_channel();
    std::thread::spawn(move || {
        while let Ok(event) = event::read() {
            if keys.send(event).is_err() {
                break;
            }
        }
    });
    let (answers, mut replies) = mpsc::unbounded_channel();
    // A code gets older on the screen.
    let mut clock = tokio::time::interval(Duration::from_secs(15));
    let ended = terminated();
    tokio::pin!(ended);

    let mut alone: Option<Alone> = None;
    let result = loop {
        app.now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut resized = false;
        for task in app.tasks() {
            let (device, answers) = (device.clone(), answers.clone());
            tokio::spawn(async move {
                let result = device.run(task.command.clone()).await.map_err(|e| Failure::from(&e));
                let _ = answers.send((task, result));
            });
        }
        if app.alone.is_none() {
            if alone.take().is_some() {
                // Draws everything anew. Terminal::clear would ask the terminal
                // for its cursor, and the thread above gets the answer.
                if let Err(e) = terminal.size().and_then(|size| terminal.resize(Rect::from((Position::ORIGIN, size)))) {
                    break Err(e);
                }
            }
            if let Err(e) = terminal.draw(|frame| view::draw(frame, &mut app)) {
                break Err(e);
            }
        }
        tokio::select! {
            event = typed.recv() => match event {
                // The terminal is gone.
                None => break Ok(()),
                Some(Event::Key(key)) if key.kind != KeyEventKind::Release => app.key(key),
                Some(Event::Paste(text)) => app.paste(&text),
                Some(Event::Resize(..)) => resized = true,
                Some(_) => {}
            },
            Some((task, result)) = replies.recv() => app.replied(task, result),
            changed = states.changed() => match changed {
                Ok(()) => {
                    let state = states.borrow_and_update().clone();
                    app.changed(state);
                }
                Err(_) => break Ok(()),
            },
            _ = clock.tick() => {}
            _ = &mut ended => break Ok(()),
        }
        if app.quit {
            break Ok(());
        }
        if app.alone.is_some() && (resized || app.alone != alone) {
            alone.clone_from(&app.alone);
            if let Err(e) = app.alone.as_ref().map_or(Ok(()), show_alone) {
                break Err(e);
            }
        }
    };
    let _ = execute!(io::stdout(), DisableBracketedPaste);
    ratatui::restore();
    let _ = tokio::time::timeout(FAREWELL, device.close()).await;
    result.map_err(|e| e.to_string())
}

/// The text with nothing beside it and without line breaks of our own: so
/// the terminal copies it as one line.
fn show_alone(alone: &Alone) -> io::Result<()> {
    let mut out = io::stdout();
    execute!(out, Clear(ClearType::All), cursor::MoveTo(0, 0))?;
    write!(out, "{}\r\nMarkieren und kopieren geht mit der Maus, zurück geht es mit Enter.\r\n\r\n{}", alone.note, visible(&alone.text))?;
    out.flush()
}
