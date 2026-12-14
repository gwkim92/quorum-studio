import assert from 'node:assert/strict';
import test from 'node:test';
import { verifiedPass } from '../lib/verify-loop.js';
import cases from './fixtures/verification-evidence.json' with { type: 'json' };

const pass = evidence => verifiedPass(evidence + '\nVERIFY_VERDICT PASS');

test('통과 판정은 구체적인 근거와 마지막 판정 한 줄이 있어야 한다', () => {
  for (const evidence of cases.unsupported) assert.equal(pass(evidence), false, evidence);
  assert.equal(verifiedPass('검사 2개 성공'), false);
  assert.equal(verifiedPass('검사 2개 성공\nVERIFY_VERDICT PASS\nREVIEW_VERDICT FIX'), false);
});

test('실패, 생략, 실행하지 않은 검사를 PASS로 표시해도 통과하지 않는다', () => {
  for (const evidence of cases.contradicted) assert.equal(pass(evidence), false, evidence);
});

test('파일과 화면 관찰, 명령 결과, 실패나 생략이 없는 검사 집계는 그대로 인정한다', () => {
  for (const evidence of cases.supported) assert.equal(pass(evidence), true, evidence);
  assert.equal(verifiedPass('라우팅 3건 통과\n**REVIEW_VERDICT PASS**'), true);
});
