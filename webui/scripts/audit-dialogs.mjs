// From webui: node scripts/audit-dialogs.mjs. No backend or sign-in required.
import { chromium, expect } from '@playwright/test';
import { createServer } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import tailwindcss from '@tailwindcss/vite';
import { mkdir } from 'node:fs/promises';
import { resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const out = resolve(root, 'artifacts/audit-dialogs');
await mkdir(out, { recursive: true });
const origin = 'http://127.0.0.1:18941';
const server = await createServer({
  root, configFile: false, cacheDir: resolve(out, 'vite'), plugins: [tailwindcss(), svelte()],
  server: { host: '127.0.0.1', port: 18941, strictPort: true, hmr: false, watch: null },
});
const site = {
  id: 'demo', name: 'Archive', kind: 'sftp', host: 'archive.invalid', port: 22, user: 'demo',
  authMethod: 'password', hasPassword: true, hostKeys: [], stars: [], trustedCertificates: [],
  remoteFolder: '/', localFolder: '/data', capabilities: ['newFolder'],
};
const job = {
  id: 'sample', url: 'https://example.invalid/sample.zip', fileName: 'sample.zip',
  destinationDirectory: '/data', finalFilePath: '/data/sample.zip', state: 'completed',
  receivedBytes: 1024, totalBytes: 1024, queueId: 0, createdAt: '2026-12-01T00:00:00Z', updatedAt: '2026-12-01T00:01:00Z',
};
const message = (type, payload, replyTo) => ({ v: 1, type, payload, id: crypto.randomUUID(), replyTo });
const replies = {
  'archive.list': ['archive.listResult', { sets: [] }],
  'speed.history': ['speed.historyResult', { start: job.createdAt, intervalSeconds: 1, bytesPerSecond: [] }],
  'changelog.get': ['changelog.result', { entries: [] }],
  'folders.browse': ['folders.browseResult', { ok: true, roots: ['/data'], path: '/data', folders: [], files: [], truncated: false }],
  'sites.get': ['sites.status', { enabled: true, rclone: 'running' }],
  'sites.list': ['sites.listResult', { sites: [site] }],
  'sites.transfer.list': ['sites.transfer.listResult', { transfers: [] }],
  'sites.kinds': ['sites.kindsResult', { kinds: [] }],
  'sites.browse': ['sites.browseResult', { ok: true, path: '/', total: 2, items: [
    { name: 'notes.txt', isFolder: false, size: 12 },
    { name: 'report-B.txt', isFolder: false, size: 24 },
  ] }],
  'sites.preview': ['sites.previewResult', { ok: true, kind: 'text', mimeType: 'text/plain', name: 'notes.txt', data: btoa('Sample notes'), size: 12, truncated: false }],
  'sites.remember': ['sites.result', { ok: true }],
  'sites.count': ['sites.countResult', { ok: true, files: 1, folders: 0, bytes: 12, sizeUnknown: false }],
};
const failures = [];
const requests = new Set();
function reply({ type, id }) {
  requests.add(type);
  if (!replies[type]) failures.push(`Unmocked request: ${type}`);
  const [result, payload] = replies[type] ?? ['host.actionResult', { ok: false }];
  return message(result, payload, id);
}

let browser;
try {
  await server.listen();
  browser = await chromium.launch();
  const page = await browser.newPage({ colorScheme: 'dark', viewport: { width: 1440, height: 880 }, serviceWorkers: 'block' });
  page.setDefaultTimeout(6000);
  page.on('pageerror', e => failures.push(e.stack));
  await page.addInitScript(() => localStorage.setItem('inbound.hosts', JSON.stringify([
    { id: 'saved', name: 'Backup', origin: 'https://backup.invalid' },
  ])));
  await page.route('**/*', route => {
    const url = new URL(route.request().url());
    if (url.origin !== origin) return route.abort();
    if (url.pathname === '/api/auth/status') return route.fulfill({ json: { authenticated: true } });
    if (url.pathname === '/api/ipc') return route.fulfill({ json: reply(route.request().postDataJSON()) });
    if (url.pathname.startsWith('/api/')) return route.abort();
    return route.continue();
  });
  await page.routeWebSocket('**/*', ws => {
    if (ws.url() !== 'ws://127.0.0.1:18941/api/ws') return ws.close();
    ws.onMessage(data => ws.send(JSON.stringify(reply(JSON.parse(data)))));
    ws.send(JSON.stringify(message('server.hello', { protocolVersion: 1, hostVersion: '0.9.3', capabilities: ['sites'] })));
    ws.send(JSON.stringify(message('jobs.snapshot', {
      jobs: [job], settings: { queues: [], schedules: [], downloadGroups: [], categories: [], defaultDirectory: '/data' },
      status: { totalJobs: 1, hostVersion: '0.9.3' },
    })));
  });
  const button = name => page.getByRole('button', { name, exact: typeof name === 'string' });
  const dialog = page.getByRole('dialog');
  async function check(name, run) {
    const before = failures.length;
    try {
      await run();
      if (before === failures.length) console.log(`${name}: PASS`);
    } catch (e) {
      failures.push(`${name}: ${e.message}`);
      await page.screenshot({ path: `${out}/${name}-failed.png` });
      await page.keyboard.press('Escape');
    }
  }
  async function menu(opener, item, key = 'Tab') {
    await opener.press('Enter');
    await item.waitFor();
    for (let i = 0; i < 20 && !await item.evaluate(el => el === document.activeElement); i++) {
      await page.keyboard.press(key);
    }
    await expect(item).toBeFocused();
    await page.keyboard.press('Enter');
  }
  async function inspect(name, opener, primary) {
    await dialog.waitFor();
    await page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done()))));
    const state = await dialog.evaluate(el => ({
      buttons: [...el.querySelectorAll('footer button')].map(b => b.innerText.trim()),
      inside: el.contains(document.activeElement),
      focus: document.activeElement.id || document.activeElement.getAttribute('aria-label') || document.activeElement.innerText?.slice(0, 24) || document.activeElement.tagName,
    }));
    console.log(name, state);
    await dialog.screenshot({ path: `${out}/${name}.png` });
    if (!state.inside) failures.push(`${name}: focus outside dialog`);
    if (primary && state.buttons.join('|') !== `${primary}|Cancel`) failures.push(`${name}: incorrect order`);
    if (primary && !await dialog.locator('footer button:focus').filter({ hasText: /^Cancel$/ }).count()) failures.push(`${name}: unsafe focus`);
    if (name === 'AddMenu' && state.focus !== 'url-box') failures.push(`${name}: URL not focused`);
    if (name === 'RemoteColumn' && !await dialog.locator('footer button:focus').filter({ hasText: /^Close$/ }).count()) failures.push(`${name}: Close not focused`);
    await page.keyboard.press(primary && state.focus === 'Cancel' ? 'Enter' : 'Escape');
    await dialog.waitFor({ state: 'hidden' });
    if (opener) await expect(opener).toBeFocused({ timeout: 1000 });
  }
  await page.goto(origin);
  await check('AddMenu', async () => {
    const opener = button('More ways to add');
    await menu(opener, page.getByRole('menuitem', { name: /^Add URL/ }));
    await inspect('AddMenu', opener);
  });
  await check('HostSwitcher', async () => {
    const opener = button(/Switch to another server/);
    await menu(opener, button('Remove Backup'));
    await inspect('HostSwitcher', opener, 'Remove');
  });
  await check('ListScreen', async () => {
    await page.getByText('sample.zip', { exact: true }).first().click();
    await page.keyboard.press('Delete');
    await inspect('ListScreen', null, 'Delete');
  });
  await page.goto(`${origin}/#/sites/demo`);
  await check('BackgroundMenu', async () => {
    const list = page.getByRole('listbox', { name: 'Files in /', exact: true });
    const fileB = list.getByRole('option').filter({ hasText: 'report-B.txt' });
    await fileB.click();
    await expect(fileB).toHaveAttribute('aria-selected', 'true');
    const position = await list.evaluate(el => {
      const box = el.getBoundingClientRect();
      const x = Math.floor(box.width / 2), y = Math.floor(box.height) - 4;
      if (document.elementFromPoint(box.left + x, box.top + y) !== el) throw Error('No empty list space below B');
      return { x, y };
    });
    const popup = page.getByRole('menu');
    async function backgroundOnly() {
      await expect(popup).toHaveAccessibleName('Actions for /');
      await expect(popup.getByRole('menuitem')).toHaveText([/^\s*New folder/, /^\s*Upload/, /^\s*Refresh/, /^\s*Paste address/]);
      await expect(list.getByRole('option', { selected: true })).toHaveCount(0);
    }
    await list.click({ button: 'right', position });
    await backgroundOnly();
    await page.keyboard.press('Escape');
    await expect(popup).toBeHidden();
    await expect(list).toBeFocused();
    await page.keyboard.press('Shift+F10');
    await backgroundOnly();
    await popup.screenshot({ path: `${out}/BackgroundMenu.png` });
    await page.keyboard.press('Escape');
    await expect(list).toBeFocused();
  });
  await check('SiteBrowser', async () => {
    const opener = button('Actions for notes.txt');
    await menu(opener, page.getByRole('menuitem', { name: /^Delete on server/ }), 'ArrowDown');
    await inspect('SiteBrowser', opener, 'Delete on server');
  });
  await check('RemoteColumn', async () => {
    await button('Two panes').click();
    await page.getByLabel('What the left pane shows').selectOption('remote:demo');
    const opener = page.getByRole('region', { name: /Left pane/ }).getByRole('button', { name: 'Actions for notes.txt' });
    await menu(opener, page.getByRole('menuitem', { name: /^Preview/ }), 'ArrowDown');
    await expect(dialog).toHaveAccessibleName('Preview notes.txt');
    await expect.poll(() => requests.has('sites.preview')).toBe(true);
    await expect(dialog.locator('pre')).toHaveText('Sample notes');
    await inspect('RemoteColumn', opener);
  });
  if (failures.length) {
    console.error(failures.join('\n'));
    process.exitCode = 1;
  }
} finally {
  await browser?.close();
  await server.close();
}
