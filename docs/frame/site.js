// SPDX-License-Identifier: Apache-2.0
// Shared frame of the CirclePost sites. Adapted from Documentation/Site/site.js of Swift Content
// Collections and Docs/Site/site.js of Swift Math Engine (both Apache-2.0).
// Menu button on narrow screens, copy buttons and tabs. The page is complete without this script:
// every tab is then a link to a panel that is already visible.
document.documentElement.classList.add('js');
document.addEventListener('DOMContentLoaded', () => {
  const toggle = document.querySelector('.nav-toggle');
  const nav = document.getElementById('site-nav');
  if (toggle && nav) {
    const close = () => { nav.classList.remove('open'); toggle.setAttribute('aria-expanded', 'false'); };
    toggle.addEventListener('click', () => {
      const open = nav.classList.toggle('open');
      toggle.setAttribute('aria-expanded', String(open));
      if (open) nav.querySelector('a')?.focus();
    });
    nav.addEventListener('click', event => { if (event.target.closest('a')) close(); });
    document.addEventListener('keydown', event => {
      if (event.key === 'Escape' && nav.classList.contains('open')) { close(); toggle.focus(); }
    });
  }

  for (const button of document.querySelectorAll('button.copy')) {
    button.hidden = false;
    button.addEventListener('click', async () => {
      const source = document.getElementById(button.dataset.copy);
      try {
        await navigator.clipboard.writeText(source.textContent);
        button.textContent = 'Copied';
      } catch {
        button.textContent = 'Select and copy';
      }
      setTimeout(() => { button.textContent = 'Copy'; }, 1800);
    });
  }

  for (const list of document.querySelectorAll('.tabs')) {
    const tabs = [...list.querySelectorAll('a')];
    const panel = tab => document.getElementById(tab.hash.slice(1));
    const select = (tab, focus) => {
      for (const other of tabs) {
        const chosen = other === tab;
        other.setAttribute('aria-selected', String(chosen));
        other.tabIndex = chosen ? 0 : -1;
        panel(other).hidden = !chosen;
      }
      if (focus) tab.focus();
    };
    list.setAttribute('role', 'tablist');
    for (const tab of tabs) {
      tab.setAttribute('role', 'tab');
      tab.setAttribute('aria-controls', tab.hash.slice(1));
      panel(tab).setAttribute('role', 'tabpanel');
      panel(tab).setAttribute('aria-labelledby', tab.id);
      tab.addEventListener('click', event => {
        event.preventDefault();
        select(tab);
        history.replaceState(null, '', tab.hash);
      });
    }
    list.addEventListener('keydown', event => {
      const at = tabs.indexOf(document.activeElement);
      const to = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: tabs.length - 1 }[event.key];
      if (event.key === ' ') { event.preventDefault(); select(tabs[at]); return; }
      if (to === undefined) return;
      event.preventDefault();
      const tab = tabs[(to + tabs.length) % tabs.length];
      select(tab, true);
      history.replaceState(null, '', tab.hash);
    });
    const linked = () => tabs.find(tab => tab.hash === location.hash);
    select(linked() || tabs[0]);
    if (linked()) list.scrollIntoView();
    addEventListener('hashchange', () => { if (linked()) { select(linked()); list.scrollIntoView(); } });
  }
});
