// 브라우저 탭 제목: 방을 바꾸면 실행 단계와 상관없이 지금 방 이름 기준으로 바뀌어야 한다.
import assert from 'node:assert/strict';
import test from 'node:test';
import { pageTitle } from '../public/page-title.js';

test('실행 단계가 같은(실행한 적 없는) 두 방은 방 이름으로 제목이 갈린다', () => {
  // 예전에는 단계(undefined)가 같으면 제목을 고치지 않아 이전 방 이름이 남았다.
  const first = pageTitle({ name: '결제 화면 점검', running: false, stage: undefined });
  const second = pageTitle({ name: '문서 정리', running: false, stage: undefined });
  assert.equal(first, '결제 화면 점검 · Quorum');
  assert.equal(second, '문서 정리 · Quorum');
  assert.equal(pageTitle({ name: '문서 정리', stage: '완료' }), '문서 정리 · Quorum', '끝난 실행의 단계는 제목에 넣지 않는다');
  assert.equal(pageTitle({}), 'Quorum · Multi-Agent Studio');
});

test('승인 대기와 실행 중 제목 규칙은 그대로다', () => {
  assert.equal(pageTitle({ name: '문서 정리', running: true, approval: true, stage: '논의 중' }), '승인 필요 · 문서 정리 · Quorum');
  assert.equal(pageTitle({ name: '문서 정리', running: true, stage: '참여자 의견 듣는 중' }), 'Quorum · 참여자 의견 듣는 중');
  assert.equal(pageTitle({ name: '문서 정리', running: true, stage: '' }), '문서 정리 · Quorum', '단계가 비어 있으면 평소 제목');
});
