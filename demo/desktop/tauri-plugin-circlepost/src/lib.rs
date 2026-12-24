//! Gives the page of a Tauri app the commands and the state of
//! `circlepost-chat` (SDK-D26 §3.2). It adds nothing to them.
//!
//! ```js
//! const { invoke, Channel } = window.__TAURI__.core;
//! const states = new Channel();
//! states.onmessage = (state) => show(state);
//! await invoke("plugin:circlepost|watch", { states });
//! await invoke("plugin:circlepost|run", { command: { command: "enterCode", code } });
//! ```
//!
//! A command that fails rejects with `{ code, message }`.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use circlepost_chat::{ChatDevice, Command, Error, Failure, Reply, State};
use tauri::ipc::Channel;
use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, RunEvent, Runtime};
use tokio::sync::watch;

/// Longest time to send what is queued for others when the app ends.
const FAREWELL: Duration = Duration::from_secs(3);

type Opened = Option<Result<Arc<ChatDevice>, Failure>>;

/// `None` while the chat is being opened.
struct Chat(watch::Sender<Opened>);

impl Chat {
    async fn device(&self) -> Result<Arc<ChatDevice>, Failure> {
        let mut opened = self.0.subscribe();
        let opened = opened.wait_for(Option::is_some).await.map(|o| o.clone());
        opened.ok().flatten().unwrap_or(Err(Failure { code: "closed", message: "the app is ending".into() }))
    }
}

#[tauri::command]
async fn run(chat: tauri::State<'_, Chat>, command: Command) -> Result<Reply, Failure> {
    chat.device().await?.run(command).await.map_err(|e| Failure::from(&e))
}

/// Sends the state now and each time it changes, until the page is gone.
/// Fails if the chat could not be opened.
#[tauri::command]
async fn watch(chat: tauri::State<'_, Chat>, states: Channel<State>) -> Result<(), Failure> {
    let mut state = chat.device().await?.state();
    tauri::async_runtime::spawn(async move {
        loop {
            let now = state.borrow_and_update().clone();
            if states.send(now).is_err() || state.changed().await.is_err() {
                return;
            }
        }
    });
    Ok(())
}

/// `open` opens the chat; it runs in the background from the start of the app.
/// Its failure goes to the page.
pub fn init<R: Runtime>(open: impl Future<Output = Result<ChatDevice, Error>> + Send + 'static) -> TauriPlugin<R> {
    Builder::new("circlepost")
        .invoke_handler(tauri::generate_handler![run, watch])
        .setup(|app, _| {
            app.manage(Chat(watch::Sender::new(None)));
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let opened = open.await.map(Arc::new).map_err(|e| Failure::from(&e));
                app.state::<Chat>().0.send_replace(Some(opened));
            });
            Ok(())
        })
        .on_event(|app, event| {
            if let RunEvent::Exit = event {
                let opened = app.state::<Chat>().0.borrow().clone();
                if let Some(Ok(device)) = opened {
                    tauri::async_runtime::block_on(async { tokio::time::timeout(FAREWELL, device.close()).await }).ok();
                }
            }
        })
        .build()
}
