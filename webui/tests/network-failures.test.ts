import { describe, expect, it } from 'vitest';
import { postEnvelope } from '../src/lib/protocol';
import { requestJson } from '../src/lib/requestJson';
import { uploadTorrent } from '../src/lib/torrentIntake';

const offline = async (): Promise<never> => { throw new TypeError('Failed to fetch'); };

describe('A33: network failures name the operation and give a next step', () => {
  it('explains a failed torrent upload without exposing browser text', async () => {
    const file = Object.assign(new Blob(['test']), { name: 'sample.torrent' });
    await expect(uploadTorrent(file, offline)).rejects.toThrow(/^Couldn't upload the torrent file\. Check your connection to Inbound and try again\.$/);
  });

  it('checks the new password first when the response stream breaks after acceptance', async () => {
    const interrupted = async () => new Response(new ReadableStream({
      start(controller) { controller.error(new TypeError('Load failed')); },
    }));
    await expect(requestJson('/api/auth/password', "Couldn't confirm the password change.", { method: 'POST' }, interrupted))
      .rejects.toThrow(/^Couldn't confirm the password change\. Check whether the new password works before changing it again\.$/);
  });

  it.each(['not JSON', 'null', '{}', '{"ok":"yes"}'])('does not report a password change on a malformed 200: %s', async (body) => {
    await expect(requestJson('/api/auth/password', "Couldn't confirm the password change.", { method: 'POST' }, async () => new Response(body)))
      .rejects.toThrow(/Check whether the new password works before changing it again\.$/);
  });

  it('does not mistake an incomplete pairing reply for an active code', async () => {
    await expect(requestJson('/api/auth/pairing/code', "Couldn't get a pairing code.", { method: 'POST' }, async () => Response.json({ ok: true })))
      .rejects.toThrow(/Check Paired apps first/);
  });

  it('keeps a specific server refusal for a container upload', async () => {
    const refuse = async () => Response.json({ ok: false, error: 'File too large.' }, { status: 413 });
    await expect(requestJson('/api/upload/container', "Couldn't upload the container file.", { method: 'POST' }, refuse))
      .rejects.toThrow('File too large.');
  });

  it.each([
    ['settings.get', 'load settings'],
    ['remote.container.preview', 'preview the container file'],
  ])('allows retry for %s', async (type, action) => {
    await expect(postEnvelope(type, {}, offline)).rejects.toThrow(`Couldn't ${action}. Check your connection and try again.`);
  });

  it.each([
    ['settings.update', 'settings.result', 'Check the saved settings'],
    ['archive.settings.set', 'archive.settings.result', 'Check the saved settings'],
    ['remote.container.add', 'remote.container.addResult', "Check your provider's download list"],
    ['unknown.write', 'unknown.result', 'whether the action took effect'],
  ])('does not suggest repeating %s on a lost or malformed success reply', async (type, replyType, advice) => {
    const responses = [
      offline, async () => new Response('not JSON'), async () => Response.json(null), async () => Response.json({}),
      async () => Response.json({ error: 'Timeout. Try again.' }, { status: 504 }),
    ];
    if (type !== 'unknown.write') responses.push(async () => Response.json({ type: replyType, payload: { ok: true } }));
    for (const send of responses) {
      const result = await postEnvelope(type, {}, send).catch((error: Error) => error);
      expect(result).toBeInstanceOf(Error);
      expect(String(result)).toContain(advice);
      expect(String(result)).not.toMatch(/try again|retry/i);
    }
  });

  it('keeps a confirmed partial container submission and its individual outcomes', async () => {
    const payload = { ok: true, outcomes: [{ entryId: 1, ok: true }, { entryId: 2, ok: false, error: 'Unavailable.' }] };
    const send = async () => Response.json({ type: 'remote.container.addResult', payload });
    await expect(postEnvelope('remote.container.add', {}, send)).resolves.toMatchObject({ payload });
  });
});
