// SPDX-License-Identifier: Apache-2.0
// Tries the built site in Chromium below its real path: narrow and wide, light and dark, keyboard, no script.
//   node frame/browser-check.cjs SITE /CirclePost/ SCREENSHOTS PAGE...
// A PAGE is an address below the site, such as tour/ or latest/api.html; the start page is always tried.
// Adapted from Scripts/Docs/browser-check.js of Swift Content Collections (Apache-2.0).
const assert = require('node:assert/strict');
const fs = require('node:fs');
const http = require('node:http');
const path = require('node:path');
let playwright;
try { playwright = require('playwright-core'); } catch { playwright = require('playwright'); }

const [site, base, shots, ...pages] = process.argv.slice(2);
const types = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.svg': 'image/svg+xml', '.json': 'application/json', '.png': 'image/png', '.webp': 'image/webp' };
const server = http.createServer((request, response) => {
  const url = new URL(request.url, 'http://x').pathname;
  let file = url.startsWith(base) ? path.join(site, path.normalize('/' + url.slice(base.length))) : '';
  if (file && fs.existsSync(file) && fs.statSync(file).isDirectory()) file = path.join(file, 'index.html');
  const found = file && fs.existsSync(file);
  response.writeHead(found ? 200 : 404, { 'content-type': `${types[path.extname(found ? file : '.html')]}; charset=utf-8` });
  response.end(fs.readFileSync(found ? file : path.join(site, '404.html')));
});

(async () => {
  fs.mkdirSync(shots, { recursive: true });
  await new Promise(done => server.listen(0, '127.0.0.1', done));
  const origin = `http://127.0.0.1:${server.address().port}`;
  const browser = await playwright.chromium.launch(process.env.BROWSER_CHANNEL ? { channel: process.env.BROWSER_CHANNEL } : {});
  const open = async (options, url) => {
    const context = await browser.newContext({ permissions: ['clipboard-read', 'clipboard-write'], ...options });
    const page = await context.newPage();
    page.on('pageerror', error => assert.fail(String(error)));
    page.on('response', r => assert.ok(r.status() < 400, `${r.status()} ${r.url()}`));
    await page.goto(url);
    return page;
  };
  const overflow = page => page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  const routes = Object.fromEntries(['', ...pages].map(page => [page.replace(/\.html$|\/$/, '').replaceAll('/', '-') || 'start', page]));
  for (const width of [375, 1280]) for (const colorScheme of ['light', 'dark']) for (const [name, route] of Object.entries(routes)) {
    const page = await open({ viewport: { width, height: 900 }, colorScheme, deviceScaleFactor: 2 }, origin + base + route);
    await page.reload();
    const label = `${name}-${width}-${colorScheme}`;
    assert.equal(await overflow(page), 0, `${label} scrolls sideways`);
    if (width === 375) {
      await page.setViewportSize({ width: 320, height: 900 });
      assert.equal(await overflow(page), 0, `${name} scrolls sideways at 320 px`);
      await page.setViewportSize({ width, height: 900 });
      await page.keyboard.press('Tab');
      assert.match(await page.evaluate(() => document.activeElement.className), /skip/);
      const toggle = page.locator('.nav-toggle');
      // Reference pages have a plain strip of links instead of the menu.
      if (await toggle.count()) {
        await toggle.focus();
        assert.notEqual(await toggle.evaluate(node => getComputedStyle(node).outlineStyle), 'none', 'no visible focus');
        await page.keyboard.press('Enter');
        assert.equal(await page.evaluate(() => document.activeElement.textContent), 'Playground');
        await page.keyboard.press('Escape');
        assert.equal(await toggle.getAttribute('aria-expanded'), 'false');
      }
    }
    await page.evaluate(() => scrollTo(0, 0));
    await page.evaluate(() => document.activeElement.blur());
    // The top is enough of a long reference page.
    const height = Math.min(await page.evaluate(() => document.documentElement.scrollHeight), 6500);
    await page.setViewportSize({ width, height });
    await page.screenshot({ path: path.join(shots, `${label}.png`) });
    if (width === 1280 && colorScheme === 'light') {
      const copies = async () => {
        for (const button of await page.locator('button.copy').all()) {
          if (!await button.isVisible()) continue;
          await button.click();
          const id = await button.getAttribute('data-copy');
          const expected = await page.locator(`#${id}`).evaluate(node => node.textContent);
          assert.equal(await page.evaluate(() => navigator.clipboard.readText()), expected);
          assert.doesNotMatch(expected, /^\$ /m);
          copied.add(id);
        }
      };
      const copied = new Set();
      await copies();
      // Each tab shows its panel. All blocks can be copied, in every tab.
      for (const tab of await page.locator('.tabs a').all()) {
        await tab.click();
        assert.equal(await tab.getAttribute('aria-selected'), 'true');
        assert.ok(await page.locator(await tab.getAttribute('href')).isVisible(), 'a tab without its panel');
        await copies();
      }
      assert.equal(copied.size, await page.locator('button.copy').count());
    }
    await page.context().close();
  }
  const plain = await open({ viewport: { width: 375, height: 900 }, javaScriptEnabled: false }, origin + base);
  assert.ok(await plain.locator('.site-nav a').first().isVisible(), 'no navigation without JavaScript');
  assert.equal(await plain.locator('.nav-toggle').isVisible(), false);
  assert.equal(await overflow(plain).catch(() => 0), 0);
  await plain.context().close();
  const missing = await fetch(`${origin}${base}no/such/page`);
  assert.equal(missing.status, 404);
  assert.match(await missing.text(), /Page not found/);
  await browser.close();
  console.log(`PASS browser: ${Object.keys(routes).length} pages at 375 and 1280 px, light and dark, keyboard, no JavaScript`);
})().catch(error => { console.error(error); process.exitCode = 1; }).finally(() => server.close());
