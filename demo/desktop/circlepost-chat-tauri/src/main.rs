//! The chat as an app with a window. Everything it does is in
//! `circlepost-chat`, everything it shows in `../web`.

// No terminal window beside the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use circlepost_chat_setup::{open, Options, USAGE};

fn main() {
    let options = Options::parse(std::env::args_os().skip(1)).unwrap_or_else(|wrong| {
        eprintln!("not understood: {wrong}\n{USAGE}");
        std::process::exit(2);
    });
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_circlepost::init(open(options)))
        .plugin(only_own_pages())
        .build(tauri::generate_context!());
    match app {
        Ok(app) => app.run(|_, _| {}),
        Err(e) => {
            eprintln!("the app cannot start: {e}");
            std::process::exit(1);
        }
    }
}

/// The window never shows a page that is not part of the app.
fn only_own_pages<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("only-own-pages")
        .on_navigation(|_, url| {
            url.scheme() == "tauri" || (matches!(url.scheme(), "http" | "https") && url.host_str() == Some("tauri.localhost"))
        })
        .build()
}
