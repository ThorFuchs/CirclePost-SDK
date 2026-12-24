// The interface of the chat. circlepost-chat decides everything and sends
// its whole state; this page only shows it and passes on what a person does.

import { copyable, h, named, replace, typed } from "./dom.js";
import { run, storage, watch } from "./transport.js";

const FAILURES = {
  alreadyOpen: "Der Chat ist schon in einem anderen Fenster offen.",
  closed: "Dieser Circle ist geschlossen. Es kann nichts mehr gesendet werden.",
  codePairingStopped: "Drei Versuche mit dieser Person sind fehlgeschlagen.",
  earlierMessagePending: "Ob die vorige Nachricht angekommen ist, steht noch nicht fest. Versuch es gleich noch einmal.",
  network: "Das lokale Netz lässt sich gerade nicht nutzen.",
  notACode: "Das ist kein gültiger Code. Er hat die Form NNN-PPPP-PPPP.",
  notClosed: "Ein Circle lässt sich erst entfernen, wenn er geschlossen ist.",
  refused: "Das geht in diesem Schritt nicht.",
  gone: "Das Programm mit dem Chat läuft nicht mehr. Starte es neu.",
  noSession: "Diese Seite hat keinen Zugang zum Chat. Öffne sie über das Programm neu, die Adresse gilt nur einmal und für eine Minute.",
  server: "Der Server ist nicht erreichbar oder hat abgelehnt.",
  textLength: "Eine Nachricht darf höchstens 4096 Byte lang sein.",
};
const DELIVERY = { notSent: "noch nicht gesendet", sending: "wird gesendet …", stored: "gespeichert", failed: "nicht angenommen" };
const LONGEST = 4096;

let state = null;
/** "create", "join" or the ID of a formation, which the Circle keeps. */
let selected = null;
/** Messages by Circle, with the revision they belong to. */
const logs = new Map();
/** The revision that was on the screen last, by Circle. */
const seen = new Map();
/** The question that waits for a second click. */
let asking = null;
/** Texts for pairing by hand, by slot or formation. */
const texts = new Map();

const byId = (id) => document.getElementById(id);

// Doing

let hiding;
function fail(error) {
  console.error(error);
  const box = byId("message");
  box.textContent = FAILURES[error?.code] ?? `Das hat nicht geklappt: ${error?.message ?? error}`;
  box.hidden = false;
  clearTimeout(hiding);
  hiding = setTimeout(() => { box.hidden = true; }, 8000);
}

/** Runs a command and returns its reply, or undefined after a failure. */
async function perform(command, properties = {}) {
  byId("message").hidden = true;
  try {
    return await run({ command, ...properties });
  } catch (error) {
    fail(error);
    return undefined;
  }
}

function select(id) {
  selected = id;
  asking = null;
  show();
}

/** A button that runs `action`. While that takes, it cannot be used again. */
const busy = new Set();
function button(key, label, action, look = "") {
  const click = async () => {
    if (busy.has(key)) return;
    busy.add(key);
    asking = null;
    show();
    try {
      await action();
    } finally {
      busy.delete(key);
      show();
    }
  };
  return h("button", { key, type: "button", class: look, disabled: busy.has(key), onclick: click }, label);
}

/** A button that asks once more before it runs `action`. */
function careful(key, label, question, sure, action) {
  if (asking !== key) {
    return h("button", { key, type: "button", class: "bad", onclick: () => { asking = key; show(); } }, label);
  }
  return h("div", { class: "card", role: "group" }, h("p", {}, question), h("div", { class: "row" },
    button(`${key}-sure`, sure, action, "bad"),
    h("button", { key, type: "button", onclick: () => { asking = null; show(); } }, "Zurück")));
}

// The list

const titleOf = (people) => people.filter((p) => !p.own).map((p) => p.name).sort((a, b) => a.localeCompare(b));
const names = (list) => list.length === 0 ? ["Neuer Circle"] : list.flatMap((name, i) => i ? [", ", named(name)] : [named(name)]);

const STAGES = {
  pairing: "Personen treten bei",
  checking: "Ziffern vergleichen",
  consent: "Wartet auf dich",
  waitingForOthers: "Wartet auf die anderen",
  settingUp: "Verschlüsselung wird eingerichtet",
  registering: "Wird beim Server angemeldet",
};

function list() {
  const entry = (id, title, note) => h("button", {
    key: `entry-${id}`, type: "button", class: `entry${note === "Neue Nachrichten" ? " new" : ""}`,
    "aria-current": id === selected ? "page" : null, onclick: () => select(id),
  }, title, note && h("small", {}, note));
  const { circles, formations, network } = state;
  const connected = network.peers === 1 ? "1 Gerät im WLAN verbunden" : `${network.peers} Geräte im WLAN verbunden`;
  replace(byId("circles"),
    h("div", { class: "row" },
      h("button", { key: "create", type: "button", class: "main", onclick: () => select("create") }, "Neuer Circle"),
      h("button", { key: "join", type: "button", onclick: () => select("join") }, "Beitreten")),
    formations.map((f) => entry(f.id, names(titleOf(f.people)), f.stopped ? "Beendet" : f.problem ? "Unterbrochen" : STAGES[f.stage])),
    circles.map((c) => entry(c.id, names(titleOf(c.members)),
      c.id !== selected && seen.get(c.id) !== c.revision ? "Neue Nachrichten" : c.closed ? "Geschlossen" : c.offline ? "Offline" : null)),
    h("p", { class: "foot", role: "status" }, network.failed ? "Das WLAN lässt sich gerade nicht nutzen." : formations.length ? connected : ""));
}

// Starting and joining

function createView() {
  const submit = async (event) => {
    event.preventDefault();
    const [name, server] = ["name", "server"].map((key) => (typed.get(key) ?? "").trim());
    const others = (typed.get("others") ?? "").split("\n").map((line) => line.trim()).filter(Boolean);
    if (!others.length) return fail({ message: "Trag mindestens eine andere Person ein." });
    const reply = await perform("create", { name, others, server });
    if (!reply) return;
    storage.setItem("name", name);
    storage.setItem("server", server);
    typed.delete("others");
    select(reply.formation);
  };
  return page("Neuer Circle",
    h("form", { onsubmit: submit },
      h("label", {}, "Dein Name", h("input", { key: "name", required: true, maxlength: 64, autocomplete: "off" })),
      h("label", {}, "Die anderen, eine Person pro Zeile", h("textarea", { key: "others", required: true, rows: 3 })),
      h("label", {}, "Server", h("input", { key: "server", required: true, type: "url", placeholder: "https://…", spellcheck: "false" })),
      h("p", { class: "hint" }, "Wer dabei ist, steht danach fest. Über den Server laufen nur verschlüsselte Nachrichten."),
      h("div", { class: "row" }, h("button", { key: "create-go", class: "main" }, "Circle gründen"))));
}

const ENTRY = {
  waiting: "Noch kein Gerät mit diesem Code gefunden. Beide Geräte müssen im selben WLAN sein.",
  running: "Gerät gefunden. Der Code wird geprüft …",
  wrong: "Der Code war falsch und ist verbraucht. Lass dir einen neuen zeigen.",
  refused: "Dieser Code lässt sich auf diesem Computer nicht verwenden. Hat er in diesem Circle schon einmal geantwortet, braucht ihr einen neuen Circle.",
};

function joinView() {
  const entry = state.codeEntry;
  const running = entry === "waiting" || entry === "running";
  const submit = async (event) => {
    event.preventDefault();
    if (await perform("enterCode", { code: typed.get("code") ?? "" })) typed.delete("code");
    show();
  };
  const byText = async () => {
    const reply = await perform("acceptInvitation", { invitation: (typed.get("invitation") ?? "").trim() });
    if (!reply) return;
    typed.delete("invitation");
    texts.set(reply.answer.formation, reply.answer.answer);
    select(reply.answer.formation);
  };
  return page("Einem Circle beitreten",
    running
      ? h("div", { class: "card" }, h("p", { role: "status" }, ENTRY[entry]),
          h("div", { class: "row" }, button("cancel-code", "Abbrechen", () => perform("cancelCode"))))
      : h("form", { onsubmit: submit },
          entry && h("p", { class: "warn", role: "status" }, ENTRY[entry]),
          h("label", {}, "Code vom anderen Bildschirm",
            h("input", { key: "code", required: true, autocomplete: "off", spellcheck: "false", placeholder: "NNN-PPPP-PPPP" })),
          h("div", { class: "row" }, h("button", { key: "code-go", class: "main" }, "Weiter"))),
    nobodyFound(),
    h("details", { key: "by-text" }, h("summary", {}, "Ohne gemeinsames WLAN: mit einem Einladungstext"),
      h("div", { class: "stack" },
        h("label", {}, "Einladungstext", h("textarea", { key: "invitation", rows: 4, spellcheck: "false" })),
        h("div", { class: "row" }, button("invitation-go", "Einladung annehmen", byText)))));
}

const nobodyFound = () => state.network.nobodyFound && h("p", { class: "hint", role: "status" },
  "Bisher ist niemand zu finden. Ein Gastnetz trennt seine Geräte oft voneinander, und eine Firewall kann die Verbindung verhindern.");

// Forming

function formationView(formation) {
  const id = { formation: formation.id };
  const others = formation.people.filter((p) => !p.own);
  if (formation.stopped) {
    return page(names(titleOf(formation.people)),
      h("p", {}, "Dieser Circle ist nicht zustande gekommen."), h("small", {}, formation.stopped),
      h("div", { class: "row" }, button("remove", "Entfernen", () => perform("remove", id))));
  }
  const parts = [];
  if (formation.problem) {
    parts.push(h("div", { class: "card" }, h("p", { class: "warn" }, "Es geht gerade nicht weiter."), h("small", {}, formation.problem),
      h("div", { class: "row" }, button("retry", "Noch einmal versuchen", () => perform("retry", id), "main"))));
  }
  if (formation.stage === "pairing") {
    parts.push(h("p", {}, "Lade eine Person nach der anderen ein. Am sichersten ist es, wenn ihr nebeneinander sitzt."));
    parts.push(...others.map((person) => personCard(formation, person)));
  } else if (formation.stage === "checking" || formation.stage === "consent") {
    parts.push(...invited(formation));
  } else {
    parts.push(h("p", { role: "status" }, `${STAGES[formation.stage]} …`));
    if (!formation.creator) parts.push(h("p", { class: "hint" }, "Du bist dabei. Lass die App offen, bis der Circle steht."));
  }
  parts.push(nobodyFound());
  if (formation.stage !== "consent") {
    parts.push(h("div", {}, careful("stop", "Abbrechen", "Den Circle nicht gründen? Das gilt für alle.", "Ja, abbrechen", () => perform("stop", id))));
  }
  return page(names(titleOf(formation.people)), ...parts);
}

/** Creator: where the pairing with one person stands. */
function personCard(formation, person) {
  const at = { formation: formation.id, slot: person.slot };
  const key = (name) => `${name}-${person.slot}`;
  const name = named(person.name);
  const offer = (label, look) => button(key("offer"), label, () => { texts.delete(person.slot); return perform("offerCode", at); }, look);
  const row = (...buttons) => h("div", { class: "row" }, buttons);
  const card = (...parts) => h("section", { class: "card" }, h("h2", {}, name), parts);
  if (person.joined) return card(h("p", { class: "hint" }, "ist dabei"));
  const pairing = person.pairing;
  switch (pairing?.state) {
    case "code": {
      const until = new Date(pairing.expiresAt * 1000).toLocaleTimeString("de", { hour: "2-digit", minute: "2-digit" });
      return card(h("p", {}, "Diesen Code auf dem anderen Gerät eintippen:"), h("p", { class: "code" }, pairing.code),
        h("p", { class: "hint" }, `Gültig bis ${until} Uhr und für einen Versuch. War er falsch eingetippt, zeig einen neuen.`),
        row(offer("Neuer Code")));
    }
    case "compare":
      return card(h("p", { class: "code" }, pairing.digits),
        h("p", {}, "Zeigt das andere Gerät dieselben vier Ziffern?"),
        row(button(key("confirm"), "Ja, dieselben Ziffern", () => perform("confirmCode", { slot: person.slot }), "main"),
          button(key("reject"), "Nein, andere Ziffern", () => perform("rejectCode", { slot: person.slot }), "bad")),
        h("p", { class: "hint" }, "Vergleicht direkt auf beiden Bildschirmen. Unterscheiden sich die Ziffern, hat womöglich ein anderes Gerät den Code benutzt."));
    case "failed":
      return card(h("p", { class: "warn" }, `Der Versuch ist fehlgeschlagen (${pairing.failures} von 3).`), row(offer("Neuen Code zeigen", "main")));
    case "stopped":
      return card(h("p", { class: "warn" }, "Drei Versuche sind fehlgeschlagen. Vielleicht hat jemand einen Code mitgelesen. Mach nur weiter, wenn du den Grund kennst."),
        row(button(key("continue"), "Trotzdem weiter", () => perform("continueCodePairing", at), "bad")));
  }
  const invite = async () => {
    const reply = await perform("invitation", at);
    if (reply) texts.set(person.slot, reply.text);
  };
  const answer = async () => {
    const reply = await perform("acceptAnswer", { formation: formation.id, answer: (typed.get(key("answer")) ?? "").trim() });
    if (!reply) return;
    typed.delete(key("answer"));
    texts.delete(person.slot);
  };
  const invitation = texts.get(person.slot);
  return card(row(offer("Code zeigen", "main")),
    h("details", { key: key("by-text") }, h("summary", {}, "Ohne gemeinsames WLAN: mit einem Einladungstext"),
      invitation == null
        ? row(button(key("invite"), "Einladungstext erstellen", invite))
        : h("div", { class: "stack" },
            h("p", { class: "hint" }, "Schick den Text nur dieser Person, auf einem Weg, dem ihr beide vertraut."),
            copyable(key("invitation"), "Einladungstext", invitation),
            h("label", {}, "Antwort der Person", h("textarea", { key: key("answer"), rows: 3, spellcheck: "false" })),
            row(button(key("answer-go"), "Antwort übernehmen", answer, "main")))));
}

/** Invitee: the digits, then the question whether to join. */
function invited(formation) {
  const id = { formation: formation.id };
  const answer = texts.get(formation.id);
  const parts = [];
  if (formation.digits) {
    parts.push(h("div", { class: "card" }, h("p", {}, "Vergleicht diese vier Ziffern auf beiden Bildschirmen."), h("p", { class: "code" }, formation.digits)));
  }
  if (formation.stage === "checking") {
    if (formation.byText && answer) parts.push(h("div", { class: "card" }, copyable("answer-text", "Schick diese Antwort zurück", answer)));
    else parts.push(h("p", { role: "status" }, "Die einladende Person bestätigt die Ziffern jetzt auf ihrem Gerät."));
    return parts;
  }
  const others = formation.people.filter((p) => !p.own).map((p) => h("li", {}, named(p.name), p.joined && formation.people.length > 2 ? " (lädt dich ein)" : ""));
  parts.push(h("div", { class: "card" }, h("h2", {}, "Mit diesen Personen:"), h("ul", {}, others), h("p", {}, "Über den Server ", named(formation.server ?? "unbekannt"))));
  const decline = button("decline", "Nicht beitreten", () => perform("decline", id), "bad");
  if (!formation.digits && !formation.byText) {
    parts.push(h("p", { class: "warn" }, "Nach dem Neustart steht nicht mehr fest, ob ihr die vier Ziffern verglichen habt. Ohne den Vergleich ist kein Beitritt möglich. Brich ab und lass dich zu einem neuen Circle einladen."));
    parts.push(h("div", { class: "row" }, decline));
  } else {
    if (formation.digits) parts.push(h("p", {}, "Tritt nur bei, wenn das andere Gerät dieselben Ziffern zeigt."));
    parts.push(h("div", { class: "row" }, button("consent", "Beitreten", () => perform("consent", id), "main"), decline));
  }
  return parts;
}

// Chatting

/** Reads the messages if they have changed. One request at a time for each Circle. */
const reading = new Set();
async function read(circle) {
  const { id, revision } = circle;
  if (logs.get(id)?.revision === revision || reading.has(id)) return;
  reading.add(id);
  try {
    const { messages } = await run({ command: "messages", formation: id });
    logs.set(id, { revision, messages });
  } catch (error) {
    fail(error);
    // Not again and again: with the next change.
    logs.set(id, { revision, messages: logs.get(id)?.messages ?? [] });
  } finally {
    reading.delete(id);
  }
  show();
}

function chatView(circle) {
  const id = { formation: circle.id };
  const people = new Map(circle.members.map((m) => [m.id, m.name]));
  const draft = `draft-${circle.id}`;
  read(circle);
  seen.set(circle.id, circle.revision);

  const line = (m) => {
    const unsent = m.delivery === "notSent" || m.delivery === "failed";
    return h("li", { class: m.own ? "own" : "" },
      !m.own && h("h2", {}, named(people.get(m.sender) ?? "Unbekannt")),
      m.text == null ? h("p", { class: "hint" }, "Diese Nachricht ist kein Text.") : h("p", { class: "text", dir: "auto" }, m.text),
      m.own && h("small", {}, DELIVERY[m.delivery],
        unsent && !circle.closed && button(`again-${m.id}`, "Noch einmal senden", () => perform("sendAgain", { ...id, message: m.id }))));
  };
  const send = async () => {
    const text = typed.get(draft) ?? "";
    if (!text.trim()) return;
    if (new TextEncoder().encode(text).length > LONGEST) return fail({ code: "textLength" });
    typed.delete(draft);
    show();
    await perform("send", { ...id, text });
  };
  const enter = (event) => {
    if (event.key !== "Enter" || event.shiftKey || event.isComposing) return;
    event.preventDefault();
    send();
  };
  const notices = [
    circle.closed && "Dieser Circle ist geschlossen.",
    circle.leaving && "Du verlässt diesen Circle. Der Server hat es noch nicht bestätigt.",
    circle.blocked && "In diesem Circle lässt sich nichts mehr lesen oder senden.",
    circle.historyIncomplete && "Hier fehlen Nachrichten. Sie lassen sich nicht mehr lesen.",
    circle.offline && !circle.closed && "Der Server ist gerade nicht erreichbar.",
    circle.problem && `Es gibt ein Problem: ${circle.problem}`,
  ].filter(Boolean);
  const over = circle.closed || circle.leaving || circle.blocked;
  return [
    h("header", {}, h("h1", {}, names(titleOf(circle.members))),
      circle.closed
        ? careful("remove", "Entfernen", "Den Circle und seine Nachrichten von diesem Computer löschen?", "Ja, löschen", () => perform("remove", id))
        : !circle.leaving && careful("leave", "Verlassen", "Wer einen Circle verlässt, schließt ihn für alle. Danach kann niemand mehr schreiben.", "Verlassen und schließen", () => perform("leave", id))),
    ...notices.map((text) => h("p", { class: "notice hint", role: "status" }, text)),
    h("ol", { id: "log", "aria-label": "Nachrichten", "data-scroll": circle.id, "data-follow": true, tabindex: 0 }, (logs.get(circle.id)?.messages ?? []).map(line)),
    !over && h("form", { class: "compose", onsubmit: (event) => { event.preventDefault(); send(); } },
      h("textarea", { key: draft, rows: 1, "aria-label": "Nachricht", placeholder: "Nachricht", dir: "auto", onkeydown: enter }),
      h("button", { key: "send", class: "main" }, "Senden")),
  ].filter(Boolean);
}

// Showing

const page = (title, ...parts) => [h("div", { class: "page", "data-scroll": selected ?? "" }, h("h1", {}, title), parts)];

/**
 * A new view would swallow a click or an accent that has only begun, so it
 * waits for their end.
 */
let held = false;
let waiting = false;
const hold = () => { held = true; };
const release = () => setTimeout(() => {
  held = false;
  if (waiting) show();
});
for (const begin of ["pointerdown", "compositionstart"]) document.addEventListener(begin, hold);
for (const end of ["pointerup", "pointercancel", "compositionend"]) document.addEventListener(end, release);
window.addEventListener("blur", release);

function show() {
  waiting = held;
  if (!state || held) return;
  const circle = state.circles.find((c) => c.id === selected);
  const formation = state.formations.find((f) => f.id === selected);
  let view;
  if (circle) view = chatView(circle);
  else if (formation) view = formationView(formation);
  else if (selected === "create") view = createView();
  else if (selected === "join") view = joinView();
  else view = page("CirclePost Chat", h("p", {}, "Gründe einen Circle oder tritt einem bei. Dafür sind eure Geräte am besten im selben WLAN."));
  replace(byId("view"), ...view);
  list();
}

function changed(next) {
  const before = new Set([...(state?.formations ?? []), ...(state?.circles ?? [])].map((x) => x.id));
  // What was there when the program started is not new.
  if (!state) for (const c of next.circles) seen.set(c.id, c.revision);
  // A typed code has led somewhere: go there.
  const joined = state && selected === "join" && next.formations.find((f) => !f.creator && !before.has(f.id));
  state = next;
  for (const id of logs.keys()) if (!next.circles.some((c) => c.id === id)) logs.delete(id);
  if (joined) select(joined.id);
  else show();
}

for (const key of ["name", "server"]) typed.set(key, storage.getItem(key) ?? "");
// It fails when the chat cannot be opened, or in a browser when the program has
// ended.
watch(changed).catch((error) => {
  state = null;
  byId("circles").replaceChildren();
  const text = FAILURES[error?.code] ?? `Der Chat lässt sich nicht öffnen: ${error?.message ?? error}`;
  replace(byId("view"), h("div", { class: "page" }, h("h1", {}, "CirclePost Chat"), h("p", { class: "warn", role: "alert" }, text)));
});
