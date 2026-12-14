// Rust owns the loopback port. Never fall back to a
// public Node port if its private Unix socket or handshake cannot start.
import { spawn } from 'node:child_process';
import { randomBytes, timingSafeEqual } from 'node:crypto';
import { once } from 'node:events';
import { isAbsolute } from 'node:path';
import { createInterface } from 'node:readline';

export async function startRustHttp({ executable, attachmentsRoot, staticFiles, versionedIndexHtml, proxyHeaderNames, onLost, port: requestedPort = 0 }) {
  if (!isAbsolute(executable)) throw Error('Expected an absolute HTTP server path');
  if (!Number.isInteger(requestedPort) || requestedPort < 0 || requestedPort > 65535) throw Error('Invalid HTTP port');
  const secret = randomBytes(32).toString('hex');
  const assets = Array.from(staticFiles, ([route, [path, mime]]) =>
    route === '/' && versionedIndexHtml ? { route, mime, text: versionedIndexHtml } : { route, mime, path });
  const child = spawn(executable, [], { env: {}, stdio: ['pipe', 'pipe', 'inherit'], detached: true });
  const lines = createInterface({ input: child.stdout });
  let closing = false;
  let active = false;
  const exited = new Promise(resolve => {
    child.once('error', resolve);
    child.once('close', resolve);
  });
  const closed = exited.then(() => {
    lines.close();
    if (active && !closing) onLost();
  });
  function close() {
    if (!closing) {
      closing = true;
      child.stdin.end();
      const force = setTimeout(() => child.kill('SIGKILL'), 3500);
      force.unref();
      closed.then(() => clearTimeout(force));
    }
    return closed;
  }
  child.stdin.on('error', () => child.kill('SIGTERM'));
  const startup = new AbortController();
  const timeout = setTimeout(() => startup.abort(), 10_000);
  try {
    const line = once(lines, 'line', { signal: startup.signal });
    child.stdin.write(JSON.stringify({ version: 1, port: requestedPort, secret, assets, attachmentsRoot, proxyHeaders: proxyHeaderNames }) + '\n');
    const result = await Promise.race([line, exited.then(() => [])]);
    const { version, port, socket } = JSON.parse(result[0] || '{}');
    if (version !== 1 || !Number.isInteger(port) || port <= 0 || port > 65535 || (requestedPort && port !== requestedPort) ||
        !/^\/tmp\/quorum-http-[A-Za-z0-9]{12}\/api\.sock$/u.test(socket)) {
      throw Error('Invalid HTTP handshake');
    }
    return {
      port, socket, close,
      ready() {
        if (closing || child.exitCode !== null || child.signalCode) throw Error('Rust HTTP server unavailable');
        active = true;
        child.stdin.write('ready\n');
      },
      // Keep the authorized inode alive until Rust has opened and checked
      // its own handle. The private response closes when Rust drops the relay.
      async attachment(res, file, room, name, mime) {
        const close = () => file.close().catch(() => {});
        res.once('close', close);
        try {
          const { dev, ino, size } = await file.stat({ bigint: true });
          if (res.destroyed) return await close();
          const grant = JSON.stringify({ room, name, dev: String(dev), ino: String(ino), size: String(size) });
          res.writeHead(200, { 'content-type': mime, 'x-quorum-attachment': grant });
          res.flushHeaders();
        } catch (error) {
          await close();
          if (!res.destroyed) throw error;
        }
      },
      accepts(req) {
        const value = req.headers['x-quorum-bridge'];
        delete req.headers['x-quorum-bridge'];
        return active && typeof value === 'string' && /^[0-9a-f]{64}$/u.test(value)
          && timingSafeEqual(Buffer.from(value), Buffer.from(secret));
      },
    };
  } catch {
    await close();
    throw Error('Rust HTTP 서버를 시작하지 못했습니다.');
  } finally {
    clearTimeout(timeout);
    startup.abort();
  }
}
