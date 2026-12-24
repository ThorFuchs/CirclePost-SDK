// The way from this page to circlepost-chat: inside the app or, in a
// browser, to the program on this computer. `run` rejects with
// { code, message }. `watch` calls `show` with the state now and each time it
// changes, and rejects when there will be no more. `storage` keeps what the
// person need not type again.

const inApp = () => {
  const { invoke, Channel } = window.__TAURI__.core;
  return {
    storage: localStorage,
    run: (command) => invoke("plugin:circlepost|run", { command }),
    async watch(show) {
      const states = new Channel();
      states.onmessage = show;
      await invoke("plugin:circlepost|watch", { states });
    },
  };
};

const inBrowser = () => {
  const failure = (code) => ({ code, message: code });

  /** A request to the program that served this page. */
  async function ask(path, headers, body) {
    let answer;
    try {
      answer = await fetch(path, { method: body === undefined ? "GET" : "POST", headers, body: body && JSON.stringify(body) });
    } catch {
      throw failure("gone");
    }
    if (answer.status === 401 || answer.status === 403) throw failure("noSession");
    return answer;
  }

  /**
   * The session. The token in the address is exchanged for it once. It stays
   * in this tab: unlike cookies, other ports of this computer do not get it.
   */
  const entering = (async () => {
    const token = location.hash.slice(1);
    if (token) {
      history.replaceState(null, "", "/");
      const { session } = await (await ask("/session", { "Content-Type": "application/json" }, { token })).json();
      sessionStorage.setItem("session", session);
    }
    return sessionStorage.getItem("session") ?? "";
  })();
  // Whoever waits for it hears of a failure.
  entering.catch(() => {});

  return {
    // The next program on this port may be another one.
    storage: sessionStorage,
    async run(command) {
      const answer = await ask("/api/run", { "Content-Type": "application/json", "CirclePost-Session": await entering }, command);
      const reply = await answer.json().catch(() => failure("failed"));
      if (!answer.ok) throw reply;
      return reply;
    },
    async watch(show) {
      const answer = await ask("/api/state", { "CirclePost-Session": await entering });
      // One state per line.
      let rest = "";
      const reader = answer.body.pipeThrough(new TextDecoderStream()).getReader();
      for (;;) {
        const { value, done } = await reader.read().catch(() => ({ done: true }));
        if (done) throw failure("gone");
        const lines = (rest + value).split("\n");
        rest = lines.pop();
        for (const line of lines) show(JSON.parse(line));
      }
    },
  };
};

export const { run, watch, storage } = window.__TAURI__ ? inApp() : inBrowser();
