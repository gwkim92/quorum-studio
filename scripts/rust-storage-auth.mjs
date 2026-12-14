// All auth material is generated inside a disposable instance. No CLI login,
// real dialog, external tunnel, or dependency on the user's active server.
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { mintCliToken, mintTerminalCode, openLocalAuth } from '../lib/local-auth.js';
import { createRemoteAccess } from '../lib/remote-access.js';
import { createRustStorage } from '../lib/rust-storage.js';
import { rustLibrary } from './rust-binary.mjs';

const { createAuthPolicy } = createRustStorage(rustLibrary('quorum-storage'));
function sandbox(t) {
  const baseDir = mkdtempSync(join(tmpdir(), 'quorum-auth-rust-'));
  t.after(() => rmSync(baseDir, { recursive: true, force: true }));
  return { baseDir, dataDir: join(baseDir, 'data'), env: {}, presenter: null };
}

test('기존 브라우저 인증과 Rust 발급 기록은 양방향 호환되고 읽기 표로 쓸 수 없다', async t => {
  const paths = sandbox(t);
  for (const nativeFirst of [true, false]) {
    let code;
    const original = openLocalAuth({ ...paths, authPolicy: nativeFirst ? createAuthPolicy() : null,
      presenter: input => { code = input.code; return { close() {} }; } });
    await original.requestCode();
    const { token, ticket, device } = await original.redeemCode(code);
    assert.equal(await original.redeemCode(code), null);
    original.close();
    const next = openLocalAuth({ ...paths, authPolicy: nativeFirst ? null : createAuthPolicy() });
    const access = (method, header, query) => next.authorize({ method, headers: { 'x-quorum-auth': header } },
      new URL('http://127.0.0.1/api/rooms?qa=' + encodeURIComponent(query || '')));
    assert.equal(access('POST', token)?.device.id, device.id);
    assert.equal(access('GET', null, ticket)?.readOnly, true);
    assert.equal(access('GET', token, ticket)?.readOnly, false);
    assert.equal(access('GET', ticket), null);
    assert.equal(access('POST', null, ticket), null);
    assert.equal(access('GET', null, token), null);
    assert.equal(access('GET', token + 'x'), null);
    assert.equal(access('GET', token.replace('qa1.', 'qt1.')), null);
    const saved = readFileSync(next.paths.stateFile, 'utf8');
    for (const secret of [token, ticket]) assert.ok(!saved.includes(secret.split('.')[2]));
    next.close();
  }
});

test('Rust 인증은 터미널 접근권의 발급, 교체, 만료를 재시작 없이 반영한다', async t => {
  const paths = sandbox(t);
  let now = Date.now();
  const auth = openLocalAuth({ ...paths, authPolicy: createAuthPolicy(), now: () => now });
  const issue = () => mintCliToken({ ...paths, now });
  const token = issue();
  assert.equal(auth.verifyToken(token)?.kind, 'cli');
  assert.equal(auth.verifyTicket(token.replace('qa1.', 'qt1.')), null);
  for (let i = 0; i < 5; i++) issue();
  assert.equal(auth.verifyToken(token), null);
  const fresh = issue();
  now += 86400000;
  assert.equal(auth.verifyToken(fresh), null);
  const { code } = await mintTerminalCode({ ...paths, now });
  const attempts = await Promise.all([auth.redeemCode(code), auth.redeemCode(code)]);
  assert.equal(attempts.filter(Boolean).length, 1);
  assert.equal(auth.verifyToken(attempts.find(Boolean).token)?.kind, 'browser');
  auth.close();
});

test('Rust 대화상자 코드는 틀린 입력 5회, 만료, 재발급과 다른 인스턴스를 구분한다', async t => {
  const paths = sandbox(t);
  let code, now = Date.now();
  const open = dataDir => openLocalAuth({ ...paths, dataDir, authPolicy: createAuthPolicy(), now: () => now,
    presenter: input => { code = input.code; return { close() {} }; } });
  const auth = open(paths.dataDir);
  const other = open(paths.dataDir + '-other');
  await auth.requestCode();
  assert.equal(await other.redeemCode(code), null);
  for (let i = 0; i < 5; i++) assert.equal(await auth.redeemCode('00000000'), null);
  assert.equal(await auth.redeemCode(code), null);
  await auth.requestCode();
  now += 600000;
  assert.equal(await auth.redeemCode(code), null);
  await auth.requestCode();
  const { token } = await auth.redeemCode(code);
  assert.equal(other.verifyToken(token), null);
  auth.close();
  other.close();
});

test('기존 원격 쿠키와 Rust 페어링은 재시작, 갱신, 전체 해제 후에도 같은 권한을 적용한다', t => {
  const { dataDir } = sandbox(t);
  const file = join(dataDir, 'remote.json');
  const open = native => createRemoteAccess({ dataDir, port: 0, authPolicy: native ? createAuthPolicy() : null });
  for (const nativeFirst of [false, true]) {
    const original = open(nativeFirst);
    const codes = Array.from({ length: 20 }, () => original.createPairingCode({ label: '테스트 기기' }).code);
    assert.ok(original.getPairingEntry(codes[0]));
    const { code } = original.createPairingCode({ label: '테스트 기기' });
    assert.equal(original.getPairingEntry(codes[0]), null);
    const { device, cookieValue } = original.redeemPairingCode(code);
    assert.equal(original.redeemPairingCode(code), null);
    assert.equal(device.name, '테스트 기기');
    original.shutdown();
    const state = JSON.parse(readFileSync(file, 'utf8'));
    assert.ok(!JSON.stringify(state).includes(cookieValue.split('.')[1]));
    state.devices[0].lastSeenAt = new Date(Date.now() - 90000000).toISOString();
    writeFileSync(file, JSON.stringify(state));
    const remote = open(!nativeFirst);
    const headers = new Map();
    const auth = value => remote.authenticate({ headers: { cookie: 'quorum_device=' + value } },
      { getHeader: key => headers.get(key), setHeader: (key, val) => headers.set(key, val) }, { secure: true });
    assert.equal(auth(cookieValue + 'x'), null);
    assert.equal(headers.size, 0);
    assert.equal(auth(cookieValue)?.id, device.id);
    assert.match(headers.get('Set-Cookie'), /HttpOnly.*Secure/);
    const waiting = remote.createPairingCode();
    remote.revokeAllDevices();
    assert.equal(auth(cookieValue), null);
    assert.equal(remote.redeemPairingCode(waiting.code), null);
    remote.shutdown();
  }
});
