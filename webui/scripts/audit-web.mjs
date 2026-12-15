// From webui: node scripts/audit-web.mjs
import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { chromium } from '@playwright/test';
import { createServer } from 'vite';

const out = 'artifacts/audit-web';
const base = 'http://127.0.0.1:18942';
const other = 'https://audit.invalid';
await mkdir(out, { recursive: true });
const server = await createServer({
  cacheDir: `${out}/cache`,
  server: { host: '127.0.0.1', port: 18942, strictPort: true, hmr: false },
  plugins: [{
    name: 'audit-fixture',
    configResolved(config) { config.server.proxy = undefined; },
    resolveId(id) { if (id === '/audit-bars.js') return id; },
    // Render both states of the production component with the app's actual CSS.
    load(id) {
      if (id === '/audit-bars.js') return `
        import { mount } from 'svelte';
        import Bar from '/src/components/ProgressBar.svelte';
        const target = document.querySelector('main');
        for (const value of [null, 42]) mount(Bar, {target, props: { value }});
      `;
    },
  }],
});

async function check(name, test, reducedMotion = 'reduce') {
  const page = await browser.newPage({ colorScheme: 'dark', reducedMotion, serviceWorkers: 'block' });
  page.setDefaultTimeout(4000);
  const dialogs = [], errors = [];
  page.on('dialog', async d => { dialogs.push(d.type()); await d.dismiss(); });
  page.on('pageerror', e => errors.push(e.message));
  let send;
  await page.routeWebSocket('**/api/ws', socket => {
    send = (type, payload, replyTo) => socket.send(JSON.stringify({ v: 1, type, payload, replyTo }));
    socket.onMessage(raw => {
      const { type, id } = JSON.parse(raw);
      send(type === 'archive.list' ? 'archive.listResult' : 'host.actionResult', { ok: true, sets: [] }, id);
    });
    send('server.hello', { hostKind: 'server', capabilities: ['remote', 'uploads'] });
    send('jobs.snapshot', { jobs: [], settings: { queues: [], categories: [], autoResume: true } });
  });
  await page.route('**/*', route => {
    const url = new URL(route.request().url());
    if (url.origin === other) return route.fulfill({ contentType: 'text/html', body: '<title>Mock server</title>' });
    if (url.origin !== base) return route.abort();
    if (!url.pathname.startsWith('/api/')) return route.continue();
    if (url.pathname === '/api/auth/status') return route.fulfill({ json: { signInRequired: true, signedIn: true } });
    if (url.pathname === '/api/auth/tokens' && name.startsWith('settings-')) {
      return route.fulfill({ json: { tokens: [{ id: 'fixture', name: 'Test browser', role: 'extension', createdAt: '2026-01-01T00:00:00Z' }] } });
    }
    if (url.pathname === '/api/ipc') return route.fulfill({ json: { v: 1, type: 'host.actionResult', payload: { ok: true } } });
    return route.abort('internetdisconnected');
  });
  await page.addInitScript(origin => {
    localStorage.setItem('inbound.hosts', JSON.stringify([{ id: '1', name: 'Test server', origin }]));
  }, other);
  const capture = () => page.screenshot({ path: `${out}/${name}.png` });
  try {
    await page.goto(`${base}/#/${name.startsWith('host') || name.startsWith('settings') ? 'settings' : 'all'}`);
    await page.locator('[data-host-switcher]').waitFor();
    await test(page, capture, (...args) => send(...args));
    assert.deepEqual(dialogs, []);
    assert.deepEqual(errors, []);
    console.log('PASS', name);
  } catch (e) {
    process.exitCode = 1;
    console.error('FAIL', name, e.message, { dialogs, errors });
    if (new URL(page.url()).origin === base) await capture();
  } finally { await page.close(); }
}

async function host(page, capture) {
  const toggle = page.getByTitle('Switch to another server');
  const field = page.getByRole('checkbox').first();
  await field.click();
  const edited = await field.isChecked();
  await page.getByText('You have changes that are not saved.').waitFor();
  for (const choice of ['Stay', 'Leave without saving']) {
    await toggle.click();
    await page.locator('#host-list a').click();
    const dialog = page.getByRole('dialog', { name: 'Unsaved changes' });
    await dialog.waitFor();
    if (choice === 'Stay') await capture();
    await dialog.getByRole('button', { name: choice, exact: true }).click({ button: 'left' });
    if (choice === 'Stay') {
      await dialog.waitFor({ state: 'hidden' });
      await page.locator('#host-list').waitFor({ state: 'hidden' });
      // Check after the menu and dialog have both finished restoring focus.
      assert.ok(await toggle.evaluate(async button => {
        await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        return document.activeElement === button;
      }), 'Stay must return keyboard focus to the persistent server switcher button');
      assert.equal(await field.isChecked(), edited);
      assert.equal(page.url(), `${base}/#/settings`);
    }
  }
  await page.waitForURL(`${other}/#inbound-hosts=*`);
  assert.equal(await page.title(), 'Mock server');
}

async function networkError(page, capture, ambiguousWrite = false) {
  const alert = page.getByRole('alert').first();
  await alert.waitFor();
  const message = await alert.innerText();
  console.log(message);
  await capture();
  assert.doesNotMatch(message, /failed to fetch|TypeError|NetworkError/i);
  if (ambiguousWrite) {
    assert.match(message, /couldn.t confirm|cannot confirm|can.t confirm|may have|might have|not sure|unknown/i);
    assert.match(message, /check(?! your connection)|verify|refresh|reload|sign in|review|look for|see whether/i);
    assert.match(message, /before.*(?:try|retr|repeat|again)|check paired apps first to see whether the app is still listed/is);
    assert.doesNotMatch(message, /check your connection[^.]*and try again/i);
  } else {
    assert.match(message, /server|connection|network|reach|try again/i);
  }
}

async function motion(page, capture, send) {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.getByRole('grid').waitFor();
  await page.evaluate(async () => {
    await import('/audit-bars.js');
    window.fade = [];
    const animate = Element.prototype.animate;
    Element.prototype.animate = function (...args) {
      const animation = animate.apply(this, args);
      if (this.getAttribute('role') === 'status') window.fade.push(animation.effect.getTiming().duration);
      return animation;
    };
  });
  send('archive.changed', { set: { id: 'archive', jobIds: [], name: 'Example.zip', needsPassword: true, updatedAt: new Date().toISOString() } });
  await page.getByText(/Example.zip.*password/).waitFor();
  await page.getByRole('button', { name: 'Dismiss', exact: true }).click();
  await page.getByText(/Example.zip.*password/).waitFor({ state: 'hidden' });
  await page.getByRole('button', { name: 'Menu', exact: true }).click();
  const observed = await page.evaluate(() => {
    const style = selector => getComputedStyle(document.querySelector(selector));
    const moves = s => s.transitionProperty !== 'none' && parseFloat(s.transitionDuration) > 0;
    return {
      pulse: style('[role=progressbar]:not([aria-valuenow]) > div').animationName !== 'none',
      fill: moves(style('[aria-valuenow="42"] > div')),
      drawer: moves(style('nav[aria-label=Views]')),
      fade: window.fade.some(ms => ms > 0),
    };
  });
  console.log(observed);
  await capture();
  const expected = await page.evaluate(() => !matchMedia('(prefers-reduced-motion: reduce)').matches);
  assert.deepEqual(observed, { pulse: expected, fill: expected, drawer: expected, fade: expected });
}

let browser;
try {
  await server.listen();
  browser = await chromium.launch({ channel: 'chromium' });
  await check('host', host);
  await check('motion-normal', motion, 'no-preference');
  await check('motion-reduced', motion);
  await check('settings', async (page, capture) => {
    await page.getByText('Sign-in and browsers', { exact: true }).filter({ visible: true }).click();
    await networkError(page, capture);
  });
  for (const action of ['password', 'unpair']) {
    await check(`settings-${action}`, async (page, capture) => {
      await page.getByText('Sign-in and browsers', { exact: true }).filter({ visible: true }).click();
      await page.getByText('Test browser', { exact: true }).waitFor();
      if (action === 'password') {
        await page.locator('#pw-current').fill('fixture-current');
        await page.locator('#pw-new').fill('fixture-next');
        await page.locator('#pw-repeat').fill('fixture-next');
        await page.getByRole('button', { name: 'Change password' }).click();
      } else {
        await page.getByRole('button', { name: 'Remove', exact: true }).click();
        await page.getByRole('dialog').getByRole('button', { name: 'Remove', exact: true }).click();
      }
      await networkError(page, capture, true);
    });
  }
  for (const [kind, input, suffix] of [['torrent', '#torrent-files', 'torrent'], ['container', '#container-file', 'ccf']]) {
    await check(kind, async (page, capture) => {
      await page.getByLabel('More ways to add').click();
      await page.getByRole('menuitem', { name: `Import ${kind} file` }).click();
      await page.locator(input).setInputFiles({ name: `sample.${suffix}`, mimeType: 'application/octet-stream', buffer: Buffer.from('fixture') });
      await networkError(page, capture);
    });
  }
} finally {
  await browser?.close();
  await server.close();
}
