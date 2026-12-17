// Issue #68: the popup's Drag button and "Drag file" menu entry ask the app for a drag tile by the pointer (job.drag),
// only for a finished download of this PC; the popup closes on success and explains an app too old for it.
const assert = require('node:assert/strict');
const test = require('node:test');
const { installDom, flush } = require('./dom-harness.cjs');
const { sendRuntimeMessage, answerNative, withBackground, capturingChrome, catching, ownPage } = require('./harness.cjs');

const JOB = '6f1c3c2e-8a4b-4c7d-9e2f-1a2b3c4d5e6f';
const finished = (overrides = {}) => ({
  id: JOB, target: 'local', fileName: 'report.pdf', state: 'completed', receivedBytes: 4, totalBytes: 4,
  url: 'https://files.example.test/report.pdf', createdAt: '2026-11-10T10:00:00Z', canPause: false, canResume: false, ...overrides,
});

test('issue #68: Drag is offered only for a finished download of this PC whose file is there', () => {
  const page = installDom('popup.html');
  try {
    const { rowMenuEntries, showsDragButton, jobCommandOutcome } = page.load('job-list.ts');
    const hasDrag = (job) => rowMenuEntries(job).some((entry) => entry.id === 'drag');
    assert.equal(showsDragButton(finished()), true);
    assert.equal(hasDrag(finished()), true);
    for (const job of [finished({ target: 'server' }), finished({ state: 'downloading' }), finished({ fileRemovedAfterExtraction: true })]) {
      assert.equal(showsDragButton(job), false, JSON.stringify(job));
      assert.equal(hasDrag(job), false, JSON.stringify(job));
    }
    assert.deepEqual(jobCommandOutcome('drag', { ok: false, message: 'The browser extension cannot send this message.' }),
      { ok: false, error: 'Update Inbound to drag files from here.' });
    assert.deepEqual(jobCommandOutcome('drag', { ok: false, message: 'Unknown message type job.drag' }),
      { ok: false, error: 'Update Inbound to drag files from here.' });
    assert.deepEqual(jobCommandOutcome('drag', { ok: false, message: 'Dragging files is not supported on this system.' }),
      { ok: false, error: 'Dragging files is not supported on this system.' });
  } finally { page.restore(); }
});

test('issue #68: the Drag button sits left of the folder button and calls its handler', () => {
  const page = installDom('popup.html');
  try {
    const { renderPopupRows } = page.load('popup-list.ts');
    const list = page.document.getElementById('jobs');
    const dragged = [];
    renderPopupRows(list, [finished(), finished({ id: 'run', fileName: 'run.zip', state: 'downloading', canPause: true })],
      { paired: false, serverName: '', groupsOk: {} },
      { onAction() {}, onOpen() {}, onReveal() {}, onDrag: (job, row) => dragged.push([job.id, row]), onMenu() {} });
    const buttons = (name) => [...[...list.querySelectorAll('.job')].find((row) => row.textContent.includes(name))
      .querySelectorAll('.job-actions button')];
    assert.deepEqual(buttons('report.pdf').map((button) => button.dataset.action), ['drag', 'reveal', 'remove']);
    assert.deepEqual(buttons('run.zip').map((button) => button.dataset.action), ['pause', 'remove']);
    const drag = buttons('report.pdf')[0];
    assert.equal(drag.title, 'Drag file');
    assert.equal(drag.getAttribute('aria-label'), 'Drag file report.pdf');
    drag.click();
    assert.equal(dragged.length, 1);
    assert.equal(dragged[0][0], JOB);
    assert.ok(dragged[0][1]?.classList.contains('job'), 'the row goes with it (review of #70, F10)');
  } finally { page.restore(); }
});

async function openPopup(jobs, handlers = {}, os = 'win', fileDrag) {
  const status = { ok: true, enabled: true, autoIntercept: true, automaticSending: true, connected: true, lastError: '', localMissing: false,
    server: null, automaticTarget: 'local', pauseUntil: 0, settings: { enabled: true, autoIntercept: true }, leftInBrowser: [], jobs, fileDrag };
  const page = installDom('popup.html', { handlers: {
    'dm.status': async () => status,
    'dm.jobs': async () => ({ ok: true, jobs }),
    'dm.askQueue': async () => ({ ok: true, items: [] }),
    ...handlers,
  } });
  page.window.chrome.runtime.getPlatformInfo = os === null ? undefined : async () => ({ os });
  page.load('popup.ts');
  await page.ready();
  await flush(12);
  return page;
}

test('issue #68: the popup sends drag and closes on success, and shows the refusal otherwise', async () => {
  let answer = { ok: true, message: 'Drag the file from the tile next to the pointer.' };
  const page = await openPopup([finished()], { 'dm.jobCommand': async () => answer });
  let closed = 0;
  // The harness closes the window on restore, so the popup's own close is counted, then put back.
  const realClose = page.window.close;
  page.window.close = () => { closed++; };
  try {
    const doc = page.document;
    const row = () => doc.querySelector('.job');
    row().querySelector('[data-action="drag"]').click();
    await flush();
    assert.deepEqual(page.sent.filter((m) => m.type === 'dm.jobCommand').at(-1), { type: 'dm.jobCommand', command: 'drag', jobId: JOB, target: 'local' });
    assert.equal(closed, 1);

    answer = { ok: false, error: 'Update Inbound to drag files from here.' };
    row().dispatchEvent(new page.window.MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 20, clientY: 20, button: 2 }));
    const item = [...doc.querySelectorAll('.popup-menu .menu-item')].find((entry) => entry.textContent === 'Drag file');
    assert.ok(item, 'the menu has Drag file');
    item.click();
    await flush();
    assert.equal(doc.getElementById('errorText').textContent, 'Update Inbound to drag files from here.');
    assert.equal(closed, 1, 'a refusal keeps the popup open');
  } finally { page.window.close = realClose; page.restore(); }
});

for (const [os, supported] of [[null, undefined], ['linux', undefined], ['mac', undefined], ['win', false], ['linux', false]]) {
  test(`issue #68: ${os} with fileDrag=${supported} offers file-manager reveal without Drag`, async () => {
    const page = await openPopup([finished()], { 'dm.jobCommand': async () => ({ ok: true }) }, os, supported);
    try {
      const row = page.document.querySelector('.job');
      assert.equal(row.querySelector('[data-action="drag"]'), null);
      assert.ok(row.querySelector('[data-action="reveal"]'));
      row.dispatchEvent(new page.window.MouseEvent('contextmenu',
        { bubbles: true, cancelable: true, clientX: 20, clientY: 20, button: 2 }));
      const items = [...page.document.querySelectorAll('.popup-menu .menu-item')];
      assert.equal(items.some((item) => item.textContent === 'Drag file'), false);
      assert.equal(page.sent.some((message) => message.type === 'dm.jobCommand'), false);
      items.find((item) => item.textContent === 'Open containing folder').click();
      await flush();
      assert.deepEqual(page.sent.filter((message) => message.type === 'dm.jobCommand'),
        [{ type: 'dm.jobCommand', command: 'reveal', jobId: JOB, target: 'local' }]);
    } finally { page.restore(); }
  });
}

test('issue #68: app-managed files keep Reveal but have no Drag button or menu action on a capable Host', async () => {
  const page = await openPopup([finished({ appManaged: true })], {}, 'linux', true);
  try {
    const row = page.document.querySelector('.job');
    assert.equal(row.querySelector('[data-action="drag"]'), null);
    assert.ok(row.querySelector('[data-action="reveal"]'));
    row.dispatchEvent(new page.window.MouseEvent('contextmenu', { bubbles: true, cancelable: true, button: 2 }));
    const labels = [...page.document.querySelectorAll('.popup-menu .menu-item')].map(item => item.textContent);
    assert.ok(labels.includes('Open containing folder'));
    assert.ok(!labels.includes('Drag file'));
  } finally { page.restore(); }
});

for (const os of ['linux', 'mac']) {
  test(`issue #68: ${os} sends job.drag when advertised and never falls back after a refusal`, async () => {
    const refusal = 'Dragging files is not supported on this system.';
    const page = await openPopup([finished()], { 'dm.jobCommand': async () => ({ ok: false, error: refusal }) }, os, true);
    try {
      const row = page.document.querySelector('.job');
      const buttons = row.querySelectorAll('[data-action="drag"]');
      assert.equal(buttons.length, 1);
      row.dispatchEvent(new page.window.MouseEvent('contextmenu',
        { bubbles: true, cancelable: true, clientX: 20, clientY: 20, button: 2 }));
      const items = [...page.document.querySelectorAll('.popup-menu .menu-item')];
      assert.equal(items.filter((item) => item.textContent === 'Drag file').length, 1);
      assert.equal(page.sent.some((message) => message.type === 'dm.jobCommand'), false);
      items.find((item) => item.textContent === 'Drag file').click();
      await flush();
      assert.deepEqual(page.sent.filter((message) => message.type === 'dm.jobCommand'),
        [{ type: 'dm.jobCommand', command: 'drag', jobId: JOB, target: 'local' }]);
      assert.equal(page.document.getElementById('errorText').textContent, refusal);
    } finally { page.restore(); }
  });
}

test('issue #68: popup status carries only an explicit boolean capability from a successful local Host ping', async () => {
  const { harness } = capturingChrome(catching);
  await withBackground(harness, async () => {
    for (const [payload, expected] of [
      [{ ok: true, fileDrag: true }, true],
      [{ ok: true, fileDrag: false }, false],
      [{ ok: true }, undefined],
      [{ ok: true, fileDrag: 'true' }, undefined],
      [{ ok: false, fileDrag: true }, undefined],
    ]) {
      const status = sendRuntimeMessage(harness, { type: 'dm.status' }, ownPage('popup.html'));
      await answerNative(harness, 'host.ping', payload);
      assert.equal((await status).fileDrag, expected);
    }
  });
});

test('issue #68: the background sends job.drag with only the job id, never for the server', async () => {
  const { harness } = capturingChrome(catching);
  await withBackground(harness, async () => {
    const reply = sendRuntimeMessage(harness, { type: 'dm.jobCommand', command: 'drag', jobId: JOB, target: 'local', path: 'C:\\x' }, ownPage('popup.html'));
    const request = await answerNative(harness, 'job.drag', { ok: true, message: 'Drag the file from the tile next to the pointer.' });
    assert.deepEqual(request.payload, { jobId: JOB });
    assert.equal((await reply).ok, true);

    const old = sendRuntimeMessage(harness, { type: 'dm.jobCommand', command: 'drag', jobId: JOB }, ownPage('popup.html'));
    await answerNative(harness, 'job.drag', { ok: false, message: 'The browser extension cannot send this message.' });
    assert.deepEqual(await old, { ok: false, error: 'Update Inbound to drag files from here.' });

    const before = harness.nativeMessages.length;
    assert.equal((await sendRuntimeMessage(harness, { type: 'dm.jobCommand', command: 'drag', jobId: JOB, target: 'server' },
      ownPage('popup.html'))).ok, false);
    assert.equal(harness.nativeMessages.length, before);
  });
});

test('issue #68: with a live server pairing, a server download is still never dragged, and nothing is sent anywhere', async () => {
  const { harness } = capturingChrome(catching);
  harness.values.server = { address: 'http://192.168.1.20:8080', token: 'ibt_' + 'b'.repeat(43), id: 'p1', name: 'Chrome on Windows', pairedAt: 1 };
  const calls = [];
  const oldFetch = global.fetch;
  global.fetch = async (url, init) => {
    calls.push({ url, body: init?.body ? JSON.parse(init.body) : undefined });
    return { status: 200, async text() { return JSON.stringify({ v: 1, type: 'host.actionResult', payload: { ok: true } }); } };
  };
  try {
    await withBackground(harness, async () => {
      const before = harness.nativeMessages.length;
      const reply = await sendRuntimeMessage(harness, { type: 'dm.jobCommand', command: 'drag', jobId: JOB, target: 'server' }, ownPage('popup.html'));
      assert.deepEqual(reply, { ok: false, error: 'Files can be dragged only for downloads on this PC.' });
      assert.equal(harness.nativeMessages.length, before);
      assert.equal(calls.filter((call) => call.body?.type === 'job.drag').length, 0, 'nothing went to the server');
    });
  } finally { global.fetch = oldFetch; }
});

test('issue #68: the row\'s place on the screen, in physical pixels, only when the popup\'s place is known', () => {
  const page = installDom('popup.html');
  try {
    const { rowScreenBounds, validScreenBounds } = page.load('job-list.ts');
    const rect = { left: 8, top: 40.4, width: 344, height: 52 };
    // Chrome and Edge: the popup window's corner, scaled.
    assert.deepEqual(rowScreenBounds(rect, { screenX: 1500, screenY: 60, devicePixelRatio: 1.5 }), { x: 2262, y: 151, width: 516, height: 78 });
    // Firefox: the content area's corner wins over screenX.
    assert.deepEqual(rowScreenBounds(rect, { screenX: 1, screenY: 1, mozInnerScreenX: 100, mozInnerScreenY: 200, devicePixelRatio: 1 }),
      { x: 108, y: 240, width: 344, height: 52 });
    // A monitor left of the main one.
    assert.deepEqual(rowScreenBounds(rect, { screenX: -1200, screenY: 10 }), { x: -1192, y: 50, width: 344, height: 52 });
    assert.equal(rowScreenBounds(rect, { screenX: 0, screenY: 0, devicePixelRatio: 1 }), undefined, '0,0 is unknown');
    assert.equal(rowScreenBounds({ ...rect, width: 0 }, { screenX: 10, screenY: 10 }), undefined);
    assert.equal(rowScreenBounds({ ...rect, height: 5000 }, { screenX: 10, screenY: 10 }), undefined);
    assert.equal(rowScreenBounds(rect, { screenX: NaN, screenY: 10 }), undefined);
    assert.equal(validScreenBounds({ x: 1, y: 2, width: 3, height: 4 }), true);
    for (const bad of [null, [], { x: 1, y: 2, width: 3 }, { x: 1, y: 2, width: 3, height: 4, z: 1 }, { x: 1.5, y: 2, width: 3, height: 4 },
      { x: 1, y: 2, width: 0, height: 4 }, { x: 1, y: 2, width: 3, height: 4001 }, { x: '1', y: 2, width: 3, height: 4 }]) {
      assert.equal(validScreenBounds(bad), false, JSON.stringify(bad));
    }
  } finally { page.restore(); }
});

test('issue #68: the background sends the row\'s bounds, drops bad ones, and asks only once', async () => {
  const { harness } = capturingChrome(catching);
  const bounds = { x: 2262, y: 151, width: 516, height: 78 };
  await withBackground(harness, async () => {
    let reply = sendRuntimeMessage(harness, { type: 'dm.jobCommand', command: 'drag', jobId: JOB, target: 'local', bounds: { ...bounds, z: 1 } }, ownPage('popup.html'));
    let request = await answerNative(harness, 'job.drag', { ok: true });
    assert.deepEqual(request.payload, { jobId: JOB }, 'bounds with anything else are not sent');
    await reply;

    reply = sendRuntimeMessage(harness, { type: 'dm.jobCommand', command: 'drag', jobId: JOB, target: 'local', bounds }, ownPage('popup.html'));
    request = await answerNative(harness, 'job.drag', { ok: true });
    assert.deepEqual(request.payload, { jobId: JOB, bounds });
    assert.equal((await reply).ok, true);

    // An app of 0.9.1 knows no job.drag at all (job.drag never shipped without bounds): "Update Inbound", asked once.
    let before = harness.nativeMessages.length;
    reply = sendRuntimeMessage(harness, { type: 'dm.jobCommand', command: 'drag', jobId: JOB, target: 'local', bounds }, ownPage('popup.html'));
    await answerNative(harness, 'job.drag', { ok: false, message: 'The browser extension cannot send this message.' });
    assert.deepEqual(await reply, { ok: false, error: 'Update Inbound to drag files from here.' });
    assert.equal(harness.nativeMessages.length, before + 1);

    // Any other refusal is not asked again.
    before = harness.nativeMessages.length;
    reply = sendRuntimeMessage(harness, { type: 'dm.jobCommand', command: 'drag', jobId: JOB, target: 'local', bounds }, ownPage('popup.html'));
    await answerNative(harness, 'job.drag', { ok: false, message: 'Dragging files is not supported on this system.' });
    assert.deepEqual(await reply, { ok: false, error: 'Dragging files is not supported on this system.' });
    assert.equal(harness.nativeMessages.length, before + 1);
  });
});

test('review of #70, F10: the button and the menu both send the row bounds when the popup place is known', async () => {
  const page = await openPopup([finished()], { 'dm.jobCommand': async () => ({ ok: false, error: 'kept open' }) });
  try {
    const win = page.window;
    for (const [name, value] of [['screenX', 500], ['screenY', 300], ['devicePixelRatio', 2]]) Object.defineProperty(win, name, { value, configurable: true });
    const doc = page.document;
    const row = () => doc.querySelector('.job');
    row().getBoundingClientRect = () => ({ left: 4, top: 10, width: 300, height: 48, right: 304, bottom: 58 });
    const last = () => page.sent.filter((m) => m.type === 'dm.jobCommand').at(-1);
    row().querySelector('[data-action="drag"]').click();
    await flush();
    assert.deepEqual(last().bounds, { x: 1008, y: 620, width: 600, height: 96 });
    assert.equal(last().anchor, undefined, 'a keyboard press (detail 0) has no pointer');
    // A real click: the pointer's place in the row, in physical pixels.
    row().querySelector('[data-action="drag"]').dispatchEvent(new win.MouseEvent('click', { bubbles: true, detail: 1, clientX: 254, clientY: 30 }));
    await flush();
    assert.deepEqual(last().anchor, { x: 500, y: 40 });
    // The popup's place unknown (0,0): the size still goes with the anchor, as the app places the row from the pointer.
    for (const name of ['screenX', 'screenY']) Object.defineProperty(win, name, { value: 0, configurable: true });
    row().querySelector('[data-action="drag"]').dispatchEvent(new win.MouseEvent('click', { bubbles: true, detail: 1, clientX: 254, clientY: 30 }));
    await flush();
    assert.deepEqual([last().bounds, last().anchor], [{ x: 8, y: 20, width: 600, height: 96 }, { x: 500, y: 40 }]);
    for (const [name, value] of [['screenX', 500], ['screenY', 300]]) Object.defineProperty(win, name, { value, configurable: true });
    row().dispatchEvent(new win.MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 20, clientY: 20, button: 2 }));
    [...doc.querySelectorAll('.popup-menu .menu-item')].find((entry) => entry.textContent === 'Drag file').click();
    await flush();
    assert.equal(page.sent.filter((m) => m.type === 'dm.jobCommand').length, 4);
    assert.deepEqual(last().bounds, { x: 1008, y: 620, width: 600, height: 96 });
    assert.equal(last().anchor, undefined, 'the menu has no pointer on the row');
  } finally { page.restore(); }
});

test('review of #70: the pointer place in the row for a click, and the background passes only a sane anchor', async () => {
  const page = installDom('popup.html');
  try {
    const { rowAnchor, validAnchor } = page.load('job-list.ts');
    const rect = { left: 4, top: 10, width: 300, height: 48 };
    assert.deepEqual(rowAnchor(rect, { clientX: 254, clientY: 30, detail: 1 }, 2), { x: 500, y: 40 });
    assert.deepEqual(rowAnchor(rect, { clientX: 4.4, clientY: 57.9, detail: 1 }, 1.25), { x: 0, y: 59 });
    assert.equal(rowAnchor(rect, { clientX: 254, clientY: 30, detail: 0 }, 2), undefined, 'keyboard');
    assert.equal(rowAnchor(rect, { clientX: 400, clientY: 30, detail: 1 }, 1), undefined, 'outside the row');
    assert.equal(rowAnchor(rect, undefined, 1), undefined);
    const b = { x: 0, y: 0, width: 600, height: 96 };
    assert.equal(validAnchor({ x: 599, y: 95 }, b), true);
    for (const bad of [null, { x: 600, y: 1 }, { x: 1, y: 96 }, { x: -1, y: 1 }, { x: 1.5, y: 1 }, { x: 1 }, { x: 1, y: 1, z: 1 }]) {
      assert.equal(validAnchor(bad, b), false, JSON.stringify(bad));
    }
  } finally { page.restore(); }

  const { harness } = capturingChrome(catching);
  const bounds = { x: 2262, y: 151, width: 516, height: 78 };
  await withBackground(harness, async () => {
    let reply = sendRuntimeMessage(harness, { type: 'dm.jobCommand', command: 'drag', jobId: JOB, bounds, anchor: { x: 10, y: 20 } }, ownPage('popup.html'));
    assert.deepEqual((await answerNative(harness, 'job.drag', { ok: true })).payload, { jobId: JOB, bounds, anchor: { x: 10, y: 20 } });
    await reply;
    reply = sendRuntimeMessage(harness, { type: 'dm.jobCommand', command: 'drag', jobId: JOB, bounds, anchor: { x: 516, y: 20 } }, ownPage('popup.html'));
    assert.deepEqual((await answerNative(harness, 'job.drag', { ok: true })).payload, { jobId: JOB, bounds }, 'outside the row');
    await reply;
    reply = sendRuntimeMessage(harness, { type: 'dm.jobCommand', command: 'drag', jobId: JOB, anchor: { x: 10, y: 20 } }, ownPage('popup.html'));
    assert.deepEqual((await answerNative(harness, 'job.drag', { ok: true })).payload, { jobId: JOB }, 'no anchor without bounds');
    await reply;
  });
});
