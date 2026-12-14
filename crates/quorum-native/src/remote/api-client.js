// The device origin has its own narrow client and must never read the
// desktop credential store. The marker is a device id, not the cookie.
export function api(path, { marker, body, revision } = {}) {
  const headers = {};
  if (marker) headers['x-quorum-auth'] = marker;
  if (body) headers['content-type'] = 'application/json';
  if (revision != null && path === 'state') headers['x-quorum-revision'] = String(revision);
  return fetch('/api/' + path, {
    method: body ? 'POST' : 'GET',
    headers,
    credentials: 'same-origin',
    redirect: 'error',
    cache: 'no-store',
    body: body ? JSON.stringify(body) : undefined,
    signal: AbortSignal.timeout(path === 'studio/request' ? 50000 : 20000),
  });
}
