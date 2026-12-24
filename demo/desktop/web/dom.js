// Elements without a framework. Text from others only ever becomes a text
// node, never markup.

/** What was typed, by the key of its field, so that a new view keeps it. */
export const typed = new Map();
/** Which <details> are open, by key. */
const open = new Set();

/**
 * An element. `on…` are listeners, `key` names it across views, other
 * properties are attributes; false and null leave them out.
 */
export function h(tag, properties, ...children) {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(properties ?? {})) {
    if (name.startsWith("on")) element.addEventListener(name.slice(2), value);
    else if (name === "key") element.dataset.key = value;
    else if (value !== false && value != null) element.setAttribute(name, value === true ? "" : value);
  }
  element.append(...children.flat().filter((child) => child != null && child !== false));
  const key = properties?.key;
  if (tag === "input" || tag === "textarea") {
    if (!element.readOnly) {
      element.value = typed.get(key) ?? "";
      element.addEventListener("input", () => typed.set(key, element.value));
    }
  } else if (tag === "details") {
    element.open = open.has(key);
    element.addEventListener("toggle", () => (element.open ? open.add(key) : open.delete(key)));
  }
  return element;
}

/** A name of a person, apart from the direction of the text around it. */
export const named = (name) => h("bdi", {}, name);

/** A text to copy by hand or with a button. */
export function copyable(key, label, text) {
  const area = h("textarea", { key, readonly: true, rows: 3, spellcheck: "false" }, text);
  const copy = async () => {
    area.select();
    // The fallback is for engines that refuse the first way.
    await navigator.clipboard?.writeText(text).catch(() => document.execCommand("copy"));
  };
  return h("div", { class: "stack" }, h("label", {}, label, area),
    h("div", { class: "row" }, h("button", { key: `${key}-copy`, type: "button", onclick: copy }, "Kopieren")));
}

/** Puts a new view in place and keeps the focus, the cursor and the scrolling. */
export function replace(parent, ...children) {
  const old = parent.contains(document.activeElement) ? document.activeElement : null;
  const [key, start, end] = [old?.dataset.key, old?.selectionStart, old?.selectionEnd];
  const scrolled = new Map([...parent.querySelectorAll("[data-scroll]")].map((e) =>
    [e.dataset.scroll, { top: e.scrollTop, end: e.scrollHeight - e.scrollTop - e.clientHeight < 40 }]));
  parent.replaceChildren(...children.flat());
  for (const element of parent.querySelectorAll("[data-scroll]")) {
    const before = scrolled.get(element.dataset.scroll);
    // A log starts at its end and stays there, unless somebody reads above.
    const follow = element.dataset.follow != null && (before?.end ?? true);
    element.scrollTop = follow ? element.scrollHeight : before?.top ?? 0;
  }
  const next = key && [...parent.querySelectorAll("[data-key]")].find((e) => e.dataset.key === key);
  if (next) {
    next.focus({ preventScroll: true });
    if (start != null && next.setSelectionRange) next.setSelectionRange(start, end);
  }
}
