// The way from this page to circlepost-chat. `run` rejects with
// { code, message }.

const { invoke, Channel } = window.__TAURI__.core;

export const run = (command) => invoke("plugin:circlepost|run", { command });

/** Calls `show` with the state now and each time it changes. */
export async function watch(show) {
  const states = new Channel();
  states.onmessage = show;
  await invoke("plugin:circlepost|watch", { states });
}
