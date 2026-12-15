// Run with node tools/DesktopParity/capture-reference.mjs from the worktree.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const root = new URL('../../', import.meta.url);
const require = createRequire(new URL('webui/package.json', root));
const { chromium } = require('playwright');
const source = 'docs/plans/mdshared-port-antigravity/mockup-alt-b.html';
const mockup = new URL(source, root);
const deviceScaleFactor = process.env.INBOUND_PARITY_150 === '1' ? 1.5 : 1;
const out = new URL(`artifacts/desktop-parity${deviceScaleFactor === 1 ? '' : '-150'}/reference/`, root);
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const sourceHash = hash(await readFile(mockup));
const canvas = { width: 1600, height: 1000 };
const axes = {
  'options-local': ['optPage'],
  'options-server': ['srvOptPage'],
  'main-http': ['httpTab'],
  'main-torrent': ['torTab'],
  'main-package': ['pkgTab', 'pkgFile'],
  'torbox-full': ['tbTab', 'tbFilter'],
  'sites-twopane': ['diffFilter'],
  'sites-transfers': ['xferTab'],
  scheduler: ['schedQueue', 'schedTab'],
};

// Discover choices from the mockup's own controls, including the default
// choice already represented by each top-level scene.
function choices(keys) {
  return keys.map(key => {
    const values = [...document.querySelectorAll('#stage [onclick]')]
      .map(el => el.getAttribute('onclick').match(/^STATE\.(\w+)='([^']+)'/))
      .filter(m => m?.[1] === key).map(m => m[2]);
    if (!values.includes(STATE[key])) throw Error(`Missing default for ${key}`);
    return [key, STATE[key], ...new Set(values.filter(v => v !== STATE[key]))];
  });
}

function measure() {
  const stage = document.querySelector('#stage');
  const origin = stage.getBoundingClientRect();
  const box = r => [r.x - origin.x, r.y - origin.y, r.width, r.height];
  const elements = [], text = [];
  function visit(el, parent) {
    const r = el.getBoundingClientRect();
    const style = getComputedStyle(el);
    if (style.display === 'none') return;
    const index = elements.length;
    const item = { parent, tag: el.localName, class: el.getAttribute('class'), box: box(r) };
    if (el.matches('input,textarea,select')) {
      item.value = el.type === 'password' ? '•'.repeat(el.value.length)
        : el.selectedOptions?.[0]?.text ?? el.value;
      item.placeholder = el.placeholder;
      item.checked = el.checked;
    }
    elements.push(item);
    if (el.matches('svg,select,textarea')) return;
    for (const child of el.childNodes) {
      if (child.nodeType === Node.ELEMENT_NODE) visit(child, index);
      if (child.nodeType !== Node.TEXT_NODE || !child.data.trim()) continue;
      const range = document.createRange();
      range.selectNodeContents(child);
      const boxes = [...range.getClientRects()].map(box);
      if (boxes.length) text.push({ parent: index, text: child.data.trim(), boxes,
        font: style.font, color: style.color });
    }
  }
  visit(stage, null);
  return { elements, text, innerText: stage.innerText };
}

await mkdir(out, { recursive: true });
const browser = await chromium.launch();
try {
  const page = await browser.newPage({ viewport: canvas, deviceScaleFactor, colorScheme: 'dark' });
  const errors = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.goto(mockup.href);
  const harness = await page.locator('#harness').boundingBox();
  await page.setViewportSize({ width: canvas.width, height: canvas.height + harness.height });
  const scenes = await page.evaluate(() => SCENES);
  assert.equal(new Set(scenes.map(s => s.id)).size, 52);
  assert.equal(scenes.length, 52);
  const states = [], images = new Map();
  const clip = { x: 0, y: harness.height, ...canvas };
  for (const scene of scenes) {
    const keys = axes[scene.id] ?? [];
    const pending = [{}];
    for (const variant of pending) {
      // Scene initializers only reset part of STATE; start with pristine fixtures.
      await page.reload();
      await page.evaluate(async ({ id, variant }) => {
        if (STATE.showQol) toggleQol();
        go(id);
        for (const [key, value] of Object.entries(variant)) {
          const control = [...document.querySelectorAll('#stage [onclick]')]
            .find(el => el.getAttribute('onclick').startsWith(`STATE.${key}='${value}'`));
          control.click();
        }
        await document.fonts.ready;
        if (STATE.scene !== id || document.documentElement.dataset.theme !== 'dark'
            || document.body.classList.contains('show-qol')) throw Error(id);
      }, { id: scene.id, variant });
      // The Extraction tab replaces the package file picker.
      const options = await page.evaluate(choices, variant.pkgTab === 'Extraction' ? ['pkgTab'] : keys);
      const selection = Object.fromEntries(options.map(([k, current]) => [k, current]));
      for (const [k, v] of Object.entries(variant)) assert.equal(selection[k], v);
      if (variant === pending[0]) {
        if (scene.id === 'options-local') assert.equal(options[0].length - 1, 13);
        if (scene.id === 'options-server') assert.equal(options[0].length - 1, 7);
        for (const [key, , ...others] of options) {
          for (const value of others) pending.push({ [key]: value });
        }
        if (scene.id === 'scheduler') {
          for (const schedQueue of options[0].slice(2))
            for (const schedTab of options[1].slice(2)) pending.push({ schedQueue, schedTab });
        }
      }
      const id = [scene.id, ...Object.values(variant).map(v =>
        v.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/-$/, ''))].join('--');
      assert(!states.some(s => s.id === id), id);
      assert.deepEqual(errors, [], id);
      assert.deepEqual(await page.locator('#stage').boundingBox(), clip);
      const geometry = await page.evaluate(measure);
      assert(geometry.innerText.trim(), id);
      const png = await page.screenshot({ clip, animations: 'disabled', caret: 'hide' });
      assert.equal(png.readUInt32BE(16), canvas.width * deviceScaleFactor);
      assert.equal(png.readUInt32BE(20), canvas.height * deviceScaleFactor);
      const sha256 = hash(png);
      assert(!images.has(sha256), `${id} duplicates ${images.get(sha256)}`);
      images.set(sha256, id);
      const screenshot = `${id}.png`, layout = `${id}.json`;
      await Promise.all([writeFile(new URL(screenshot, out), png),
        writeFile(new URL(layout, out), JSON.stringify(geometry))]);
      states.push({ id, scene: scene.id, selection, screenshot, layout, sha256 });
    }
  }
  assert.equal(hash(await readFile(mockup)), sourceHash);
  const manifest = { source, sourceHash, chromium: browser.version(),
    playwright: require('playwright/package.json').version, platform: process.platform,
    theme: 'dark', qolHighlights: false, deviceScaleFactor, clip,
    coordinates: 'Stage-relative CSS pixels [x,y,width,height]; parent indexes elements. DOM boxes before clipping.',
    scenes, states };
  await writeFile(new URL('manifest.json', out), JSON.stringify(manifest, null, 2) + '\n');
  console.log(`${scenes.length} scenes, ${images.size} unique ${canvas.width*deviceScaleFactor}x${canvas.height*deviceScaleFactor} PNGs: ${fileURLToPath(out)}`);
} finally {
  await browser.close();
}
