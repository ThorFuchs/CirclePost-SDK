//! The chat in the normal browser: a program on this computer that serves the
//! page of `../web` to it, and to nobody else. For computers where the app
//! with a window is not an option.

use std::convert::Infallible;
use std::io::{self, Write};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use circlepost_chat::{ChatDevice, Command, Failure};
use circlepost_chat_setup::{open, Options, USAGE};
use circlepost_localhost::{File, Shell, Tokens, TOKEN_LIFETIME};
use futures_util::stream;
use tokio::io::{AsyncBufReadExt, BufReader};

/// Longest time to send what is queued for others when the program ends.
const FAREWELL: Duration = Duration::from_secs(3);

macro_rules! file {
    ($name:literal, $media_type:literal) => {
        File { name: $name, media_type: $media_type, content: include_bytes!(concat!("../../web/", $name)) }
    };
}

const FILES: &[File] = &[
    file!("index.html", "text/html; charset=utf-8"),
    file!("style.css", "text/css; charset=utf-8"),
    file!("app.js", "text/javascript; charset=utf-8"),
    file!("dom.js", "text/javascript; charset=utf-8"),
    file!("transport.js", "text/javascript; charset=utf-8"),
];

#[tokio::main]
async fn main() {
    let mut show = true;
    let arguments = std::env::args_os().skip(1).filter(|a| {
        let quiet = a == "--no-browser";
        show &= !quiet;
        !quiet
    });
    let options = Options::parse(arguments.collect::<Vec<_>>()).unwrap_or_else(|wrong| {
        eprintln!("not understood: {wrong}\n{USAGE}\n  --no-browser            only print the address");
        std::process::exit(2);
    });
    if let Err(e) = run(options, show).await {
        eprintln!("{e}");
        std::process::exit(1);
    }
    // Returning would wait for the next line from the terminal.
    std::process::exit(0);
}

async fn run(options: Options, show: bool) -> Result<(), Box<dyn std::error::Error>> {
    let device = Arc::new(open(options).await?);
    let shell = Shell::bind().await?;
    let tokens = shell.tokens();
    let routes = Router::new().route("/run", post(run_command)).route("/state", get(states)).with_state(device.clone());
    let served = tokio::select! {
        served = shell.serve(FILES, routes) => served,
        lost = invite(&tokens, show) => lost,
        stopped = tokio::signal::ctrl_c() => stopped,
    };
    let _ = tokio::time::timeout(FAREWELL, device.close()).await;
    Ok(served?)
}

/// Opens the page now and each time the person presses Enter.
async fn invite(tokens: &Tokens, show: bool) -> io::Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    loop {
        let address = tokens.address();
        println!("The chat is open in your browser until you end this program with Ctrl-C.");
        println!("If no page appears, open this address within a minute. It works once:\n{address}");
        println!("Enter opens another page.");
        let mut file = show.then(|| leading_to(&address)).and_then(|file| match file {
            Ok(file) => Some(file),
            Err(e) => {
                eprintln!("the browser cannot be opened: {e}");
                None
            }
        });
        let pressed = lines.next_line();
        tokio::pin!(pressed);
        // The file goes when the token does, or with the program.
        let line = match tokio::time::timeout(TOKEN_LIFETIME, &mut pressed).await {
            Ok(line) => line,
            Err(_) => {
                file = None;
                pressed.await
            }
        };
        if line?.is_none() {
            // Without a terminal: until the program is ended.
            tokio::time::sleep(TOKEN_LIFETIME).await;
            drop(file);
            std::future::pending::<()>().await;
        }
    }
}

/// Opens a file that only the user can read and that leads to the address.
/// The address itself would be an argument of the browser, and other users of
/// the computer can read those.
fn leading_to(address: &str) -> io::Result<tempfile::NamedTempFile> {
    let mut file = tempfile::Builder::new().prefix("circlepost-chat-").suffix(".html").tempfile()?;
    // The address has no characters that mean something in HTML.
    write!(file, "<!doctype html><meta charset=utf-8><meta name=referrer content=no-referrer><title>CirclePost Chat</title>")?;
    write!(file, "<meta http-equiv=refresh content=\"0;url={address}\"><a href=\"{address}\">CirclePost Chat</a>")?;
    file.flush()?;
    opener::open_browser(file.path()).map_err(io::Error::other)?;
    Ok(file)
}

async fn run_command(State(device): State<Arc<ChatDevice>>, Json(command): Json<Command>) -> Response {
    match device.run(command).await {
        Ok(reply) => Json(reply).into_response(),
        Err(e) => (StatusCode::UNPROCESSABLE_ENTITY, Json(Failure::from(&e))).into_response(),
    }
}

/// The state now and each time it changes, one per line.
async fn states(State(device): State<Arc<ChatDevice>>) -> Response {
    let lines = stream::unfold((device.state(), true), |(mut state, first)| async move {
        if !first {
            state.changed().await.ok()?;
        }
        let mut line = serde_json::to_vec(&*state.borrow_and_update()).ok()?;
        line.push(b'\n');
        Some((Ok::<_, Infallible>(Bytes::from(line)), (state, false)))
    });
    ([(header::CONTENT_TYPE, "application/x-ndjson")], Body::from_stream(lines)).into_response()
}
