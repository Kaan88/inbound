// Uploads only stage a file. Submitting its contents to a provider is a separate command.
function recovery(path: string, method: string): string {
  if (method === 'GET' || (method === 'POST' && (path === '/api/upload/torrent' || path === '/api/upload/container'))) {
    return 'Check your connection to Inbound and try again.';
  }
  if (path === '/api/auth/password') return 'Check whether the new password works before changing it again.';
  if (path === '/api/auth/pairing/code') return 'Check Paired apps first. A code may still be active until it expires.';
  if (path.startsWith('/api/auth/tokens/')) return 'Check Paired apps first to see whether the app is still listed.';
  return 'Check whether the change took effect first.';
}

/** A dropped connection can also interrupt the reply after the headers arrive. */
export async function requestJson<T>(path: string, problem: string, init?: RequestInit, send: typeof fetch = fetch): Promise<T> {
  const method = init?.method ?? 'GET';
  const uncertain = () => new Error(`${problem} ${recovery(path, method)}`);
  let response: Response;
  let body: T & { ok?: boolean; error?: string; code?: string; expiresAt?: string };
  try {
    response = await send(path, { credentials: 'same-origin', ...init });
    body = await response.json();
  } catch {
    throw uncertain();
  }
  if (response.status === 408 || [502, 503, 504].includes(response.status)) throw uncertain();
  if (!response.ok || body?.ok === false) throw new Error(body?.error ?? `The server answered ${response.status}.`);
  if (!body || typeof body !== 'object' || Array.isArray(body) || (method !== 'GET' && body.ok !== true)) throw uncertain();
  if (path === '/api/auth/pairing/code' && method === 'POST' &&
      (typeof body.code !== 'string' || !body.code || !body.expiresAt || !Number.isFinite(Date.parse(body.expiresAt)))) throw uncertain();
  return body;
}
