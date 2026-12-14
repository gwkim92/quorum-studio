import assert from 'node:assert/strict';
import test from 'node:test';
import { verifiedPass } from '../lib/verify-loop.js';

const pass = evidence => verifiedPass(evidence + '\nVERIFY_VERDICT PASS');

test('통과 판정은 구체적인 근거와 마지막 판정 한 줄이 있어야 한다', () => {
  for (const evidence of [
    '', '완료했습니다.', '검증 통과!', '**PASS**', 'All tests passed.', '✅✅✅✅', '모두 확인했습니다.',
    '테스트를 통과했습니다.', '작업 완료', '검증 완료되었습니다.',
    '검사 2개 성공\nVERIFY_VERDICT FIX', '검사 2개 성공\nREVIEW_VERDICT PASS',
  ]) assert.equal(pass(evidence), false, evidence);
  assert.equal(verifiedPass('검사 2개 성공'), false);
  assert.equal(verifiedPass('검사 2개 성공\nVERIFY_VERDICT PASS\nREVIEW_VERDICT FIX'), false);
});

test('실패, 생략, 실행하지 않은 검사를 PASS로 표시해도 통과하지 않는다', () => {
  for (const evidence of [
    '테스트 실패', '빌드는 실패했습니다.', '검사 8개 중 1개 실패, 7개 통과',
    '빌드 오류 2건', '검증 생략', '통합 테스트를 건너뛰었습니다.',
    '테스트를 실행하지 못했습니다.', '실행 불가', '테스트 미실행', '실기 검증은 하지 않았습니다.',
    '검증이 수행되지 않았습니다.', '빌드 테스트 미수행',
    '빌드 성공, 테스트 종료 코드 1', 'tests failed', 'npm test skipped', '10 passed, 1 failed',
    'tests not run', 'could not run tests', 'Unable to verify', 'Not tested',
    'exit status: 2', 'errors: 1', '0 failed, 2 skipped', 'failed: 10, skipped: 0',
    'npm test did not pass', 'npm test exited with code 1', 'Tests: FAIL', '1 failed\n0 skipped',
    'npm run build failed because the SDK is missing', 'Skipped tests due to missing SDK',
  ]) assert.equal(pass(evidence), false, evidence);
});

test('파일과 화면 관찰, 명령 결과, 실패나 생략이 없는 검사 집계는 그대로 인정한다', () => {
  for (const evidence of [
    'proof.txt 내용과 수치 검토 완료', '통합 파일 2개 확인', '빌드 실행 후 첫 화면 확인',
    '로그인 실패 시 오류 알림 표시 확인', 'npm test 14개 통과, 실패 0건, 오류 0건',
    '검사 3개 통과, 0개 실패', '수정 후 ready=true 확인했습니다.',
    'node --test 9 passed, failed: 0, skipped: 0', '12 passed, 0 failed, 0 skipped',
    'npm test exit code 0, no failures', 'git diff --check exited with code 0',
    'failed-login.test.js 3 passed', 'Verified failed login handling in auth tests', '빌드 실행 결과, 오류 없음',
  ]) assert.equal(pass(evidence), true, evidence);
  assert.equal(verifiedPass('라우팅 3건 통과\n**REVIEW_VERDICT PASS**'), true);
});
