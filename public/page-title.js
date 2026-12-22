// 브라우저 탭 제목입니다. DOM 없이 쓰며 브라우저(app.js)와 테스트가 함께 씁니다.
//
// 제목은 지금 보고 있는 방의 이름과 실행 상태만으로 정합니다. 예전에는 실행 단계(stage)가 바뀔 때만 제목을 고쳐서,
// 단계가 같은(예: 실행한 적 없는) 방으로 옮기면 이전 방 이름이 남았습니다. 그래서 매번 이 함수로 제목을 다시 계산합니다.
// - 승인 대기: '승인 필요 · 방 이름 · Quorum'
// - 실행 중: 'Quorum · 단계'(단계가 비어 있으면 평소 제목)
// - 평소: '방 이름 · Quorum', 방이 없으면 'Quorum · Multi-Agent Studio'
import { stageText } from './run-state.js';

export function pageTitle({ name = '', running = false, approval = false, stage = '' } = {}) {
  if (approval) return '승인 필요 · ' + (name || '') + ' · Quorum';
  if (running && stage) return 'Quorum · ' + stageText(stage);
  return name ? name + ' · Quorum' : 'Quorum · Multi-Agent Studio';
}
