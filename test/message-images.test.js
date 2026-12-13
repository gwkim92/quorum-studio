import assert from 'node:assert/strict';
import { link, mkdir, mkdtemp, readFile, realpath, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { attachmentFilePattern } from '../lib/http-assets.js';
import { archiveMessageImages, recoverMessageImage } from '../lib/message-images.js';
import { projectMediaFile, projectMediaPath } from '../public/markdown-text.js';

const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/w8AAwMCAO+jRZkAAAAASUVORK5CYII=', 'base64');
async function fixture(t) {
  const dir = await realpath(await mkdtemp(join(tmpdir(), 'quorum-images-')));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const store = join(dir, 'attachments'), workspace = join(dir, 'workspace');
  await mkdir(store);
  await mkdir(workspace);
  const run = { id: 'run', taskIds: ['task'] };
  const reply = text => ({ runId: run.id, author: 'codex', text });
  const room = { id: 'room', workspace, messages: [], tasks: [{ id: 'task', messages: [] }] };
  const archive = () => archiveMessageImages(store, room, run, workspace);
  return { dir, store, workspace, room, run, reply, archive };
}

test('대화 이미지와 표 안의 이미지, 비교 링크를 실행별로 한 번만 저장하며 원본 삭제 후에도 보존한다', async t => {
  const { store, workspace, room, run, reply, archive } = await fixture(t);
  for (const name of ['얼굴 전후.png','test.png','all.PNG']) await writeFile(join(workspace,name), png);
  const step = reply('![얼굴](<./얼굴 전후.png>)\n\n| 훈련 |\n|---|\n| ![장면](test.png) |\n\n[전체](all.PNG)');
  room.messages.push(step);
  room.tasks[0].messages.push(step);
  const files = await archive();
  assert.deepEqual(files.map(f => f.path), ['얼굴 전후.png','test.png','all.PNG']);
  for (const { file, path } of files) {
    assert.match(file, attachmentFilePattern);
    assert.equal(file, await projectMediaFile(room.id, run.id, path));
    assert.notEqual(file, await projectMediaFile(room.id, 'other', path));
  }
  await writeFile(join(workspace,'test.png'), Buffer.concat([png,png]));
  await archive();
  await rm(workspace, {recursive:true});
  for (const { file } of files) assert.deepEqual(await readFile(join(store, room.id, file)), png);
});

test('외부 주소와 경로 이탈, 비밀 폴더, 실행 콘텐츠, 잘못된 인코딩을 이미지로 처리하지 않는다', () => {
  for (const path of ['https://host/a.jpg', 'file:///a.jpg', '//host/a.jpg', '/root/img.png', '../a.gif',
    './%2E%2e/x.png', 'image%5Cfile.jpg', 'data:abc.png', 'a.svg', 'image.png?x.jpg', '%xx.png',
    '.env/x.png', '.git/data.png', 'dir/.ssh/secret.png', 'a%00.png', 'node_modules/image.jpeg']) {
    assert.equal(projectMediaPath(path), '');
  }
  assert.equal(projectMediaPath('./folder/my%20image.webp'), 'folder/my image.webp');
});

test('등록되지 않은 사본, 링크, 가짜 이미지와 사용자·다른 실행의 지시는 보관하지 않는다', async t => {
  const { dir, store, workspace, room, run, reply, archive } = await fixture(t);
  await writeFile(join(dir, 'private.png'), png);
  await writeFile(join(workspace, 'visible.png'), png);
  await writeFile(join(workspace, 'invalid.png'), 'invalid content');
  await symlink(join(dir, 'private.png'), join(workspace, 'alias.png'));
  await link(join(dir, 'private.png'), join(workspace, 'linked.png'));
  room.messages.push(reply('![x](alias.png) ![x](linked.png) ![x](invalid.png) `![x](visible.png)`'));
  for (const change of [{author:'user'},{author:'system'},{runId:'other'},{pending:true}]) {
    room.messages.push({ ...reply('![x](visible.png)'), ...change });
  }
  assert.deepEqual(await archive(), []);
  room.messages.push(reply('![x](private.png)'));
  assert.deepEqual(await archiveMessageImages(store, room, run, dir), []);
});

test('누락된 과거 첨부는 원래 실행의 실제 이미지 참조로만 복구한다',async t => {
  const {store,workspace,room,run,reply} = await fixture(t);
  await writeFile(join(workspace,'portrait.png'),png);
  await writeFile(join(workspace,'hidden.png'),png);
  room.history=[run];
  room.messages.push(reply('![얼굴](portrait.png)'));
  const file=await projectMediaFile(room.id,run.id,'portrait.png');
  const hidden=await projectMediaFile(room.id,run.id,'hidden.png');
  assert.equal(await recoverMessageImage(store,room,run.id,hidden),false);
  assert.equal(await recoverMessageImage(store,room,'other',file),false);
  assert.equal(await recoverMessageImage(store,room,run.id,file),true);
  assert.deepEqual(await readFile(join(store,room.id,file)),png);
});

test('영상은 이미지와 별개로 검증하고 원문에 없는 파일과 경로 이탈은 차단한다', async t => {
  const {store,workspace,room,run,reply,archive} = await fixture(t);
  const header = Buffer.from('000000206674797069736f6d0000020069736f6d69736f32617663316d703431','hex');
  const data = Buffer.concat([header,Buffer.alloc(7*1024*1024)]);
  await writeFile(join(workspace,'전투 영상.MP4'),data);
  await writeFile(join(workspace,'fake.mp4'),png);
  await writeFile(join(workspace,'other.mp4'),data);
  await symlink(join(workspace,'other.mp4'),join(workspace,'link.mp4'));
  room.messages.push(reply('[전투](<전투 영상.MP4>) [가짜](fake.mp4) [링크](link.mp4)'));
  const files = await archive();
  assert.deepEqual(files.map(f => f.path),['전투 영상.MP4']);
  assert.deepEqual(await readFile(join(store,room.id,files[0].file)),data);
  assert.equal(attachmentFilePattern.test(files[0].file),false);
  for (const p of ['../hi.mp4','http://sample.com/1.mp4','%2Froot.mov','.private/x.webm','x.mp4?fake.mp4'])
    assert.equal(projectMediaPath(p),'');
  room.history=[run];
  assert.equal(await recoverMessageImage(store,room,run.id,await projectMediaFile(room.id,run.id,'other.mp4')),false);
});
