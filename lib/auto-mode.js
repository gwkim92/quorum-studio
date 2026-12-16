// 자동 방식의 규칙 판단입니다. 보통은 진행자가 판단 턴에서 할 일을 정하고(collaboration의 decide),
// 이 규칙은 사용자가 대상을 직접 정한 경우(usesCoordinator가 false)와 판단 턴이 실패했을 때의 대체 경로에 씁니다.
// 순수 함수입니다(파일·네트워크 없음). 판단이 애매하면 읽기 전용인 논의(discuss)로 보냅니다.
// reason 코드: read-only, question, permission, quoted, default, plan-cue, team-reply, directive,
//   task-directive, task-read, computer-use. 이어가기로 바뀐 메시지는 서버가 continuation으로 남깁니다.

import { directInput } from './authored-input.js';

// Filter before normalizing whitespace so Markdown indentation and line
// boundaries still identify source material. The transcript stays intact.
const normalize = value => directInput(String(value ?? '')).normalize('NFC').toLowerCase().replace(/[ \t]+/gu, ' ').trim();
const pattern = (parts, flags = 'u') => new RegExp(parts.join('|'), flags);
const has = (regex, text) => {
  regex.lastIndex = 0;
  const found = regex.test(text);
  regex.lastIndex = 0;
  return found;
};

// 인용한 말과 남의 말을 옮긴 표현은 지시로 보지 않습니다("진행해"라고 했어, 아까 진행해라고 했잖아).
const quoted = /"[^"\n]*"|“[^”\n]*”|'[^'\n]*'|‘[^’\n]*’|「[^」\n]*」|『[^』\n]*』|`[^`\n]*`/gu;
const reported = /(?:[\p{L}\p{N}]+\s*)?(?:달라|주라|하라)고(?=$|[^\p{L}\p{N}])|[\p{L}\p{N}]*(?:라고|다고|자고|냐고|라는|다는|라며|라던)(?=$|[^\p{L}\p{N}])/gu;
// 허락을 묻는 말("진행해도 돼?", "고쳐도 될까")은 지시가 아닙니다. 채팅에서는 물음표를 자주 빼므로 물음표가 없어도 같습니다.
const permission = /[\p{L}]*(?:해|고쳐|바꿔|만들어|지워|넣어|빼|돌려|올려|옮겨|써|시작해|진행해|진행시켜)\s*도\s*(?:돼|되|될|괜찮|좋|상관)[\p{L}]*|\b(?:can|may|should|could|shall)\s+(?:i|we)\b[^.!?\n]*/gu;

// 읽기만 하라는 말과 의견을 묻는 말은 다른 지시가 있어도 논의로 보냅니다.
const readOnlyOnly = pattern([
  '(?:설명|검토|읽기|분석|의견|확인|조사|리뷰|보기|말로|답|조언|피드백|진단|원인\\s*파악)\\s*만',
  '(?:수정|변경|편집|코드\\s*수정|파일\\s*수정)\\s*(?:없이|금지|하면\\s*안)',
  '어떻게\\s*(?:생각|봐|보여|보세요|보시)',
  '(?:^|\\s)(?:네|너|당신|각자)?\\s*의견(?:을|이|은)?\\s*(?:줘|주|말해|알려|듣|있|어때|물어)',
  '\\b(?:read[- ]only|no (?:code )?changes|without (?:changing|editing|modifying)|what do you think)\\b',
]);
// 하지 말라는 말입니다. 남는 문장에 실행 지시가 있으면("API는 건드리지 말고 홈 화면만 고쳐 줘") 범위를 정한 지시로 봅니다.
const koProhibitEnd = '(?:마(?:요|라|세요|시오|십시오|쇼)?|말(?:고|아(?:요|라|줘|주세요|주라|도|야)?|자|지|게|았[\\p{L}]*|으[\\p{L}]*|면|라[\\p{L}]*))(?=$|[^\\p{L}])';
const negation = new RegExp(
  `(?:(?:수정|변경|편집|커밋|푸시|배포|실행|작업|진행|적용|반영|구현|개발|작성|삭제|시작)(?:을|를)?\\s*하|(?:고치|건드리|손대|바꾸|만들|지우|쓰|넣|빼|돌리|올리|옮기))지\\s*${koProhibitEnd}`
  + `|\\b(?:do not|don't|dont|never)\\s+(?:edit|change|modify|touch|write|commit|push|deploy|implement|fix|apply|start|proceed)\\b[^.!?\\n,]*`,
  'gu',
);

// 읽기만 하는 동사입니다("설명해 줘", "검토 부탁해"). 이 동사에 붙은 부탁형은 실행 지시로 세지 않습니다.
const readVerb = /(?:설명|요약|검토|리뷰|분석|조사|확인|점검|진단|비교|평가|정리)\s*(?:을|를|좀)?\s*(?:해|하|부탁)[\p{L}]*(?:\s*(?:줘|주세요|주십시오|줄래|봐))?|(?:알려|보여|찾아|읽어|살펴)\s*(?:줘|주|봐|볼)[\p{L}]*|\b(?:explain|review|summari[sz]e|analy[sz]e|check|investigate|look into|tell me|show me)\b/gu;

// 계획 신호: 실행 전에 분담과 작업 목록을 만들어 검토하려는 요청입니다. "계획대로 진행해"는 계획 신호가 아닙니다.
const planCue = pattern([
  '계획\\s*(?:을|부터|만|좀)?\\s*(?:세워|세우자|세웁|짜\\s*(?:줘|주|봐|자)|짜줘|짜봐|짜자|만들어|잡아|수립|작성해)',
  '계획\\s*(?:만|부터)(?!\\s*(?:대로|처럼))',
  '어떻게\\s*(?:나눌|분담할|배정할|나눠서\\s*할)\\s*(?:지|건지|것인지)',
  '(?:분담|역할|담당|배정)\\s*(?:을|를|부터|만)?\\s*(?:정해|나눠|짜|세워)(?!서)',
  '작업\\s*목록\\s*(?:을|부터|만)?\\s*(?:만들|짜|뽑)',
  '\\b(?:make|draft|write|create|come up with|propose)\\s+(?:a|an|the)?\\s*(?:work\\s+)?plan\\b',
  '\\bplan\\s+(?:first|only|it out|out|this|the work)\\b',
  '^plan\\b',
]);

// 사용자가 검토할 계획만 요청한 경우 실행 요청과 구별한다.
const planOnly = /(?:계획|플랜|작업\s*목록)\s*만(?:\s|$|세워|짜|작성|보여|줘)|\b(?:plan only|only (?:make |draft )?(?:a )?plan)\b/u;
const planAndExecute = /(?:계획|플랜).{0,40}(?:세워서|세우고|후에?|한 뒤|짜서|짜고|다음|그대로|대로).{0,50}(?:진행|실행|구현|작업|고쳐|수정|만들)|\bplan\b.{0,60}\b(?:then|and) (?:implement|execute|build|apply|proceed)\b/u;

// 실행 지시입니다. 한국어 명령형·부탁형과 짧은 영어 지시를 봅니다.
const after = '(?=$|[\\s.,!~ㅎㅋ]|\\s*(?:줘|주|봐|라|요|놔|둬|버려|볼래|줄래))';
const editStem = '(?:고쳐|수정해|구현해|개발해|만들어|적용해|반영해|마무리해|처리해|바꿔|추가해|삭제해|지워|넣어|빼|작성해|개선해|업데이트해|리팩(?:터|토)링해|해결해|작업해|실행해|돌려|빌드해|붙여|연결해|옮겨|올려|배포해|커밋해|푸시해|정리해|채워|맞춰|없애|살려|되돌려|구성해|설치해|교체해|변경해|생성해|등록해|연동해|완성해)';
const directive = pattern([
  '진행\\s*(?:해|하자|합시다|시켜|하세요|하십시오|해요|부탁)' + after,
  '시작\\s*(?:해|하자|합시다|하세요|해요)' + after,
  '(?:^|[\\s,])(?:해|하자|해요|하세요|하십시오|해라)(?=$|[\\s.,!~ㅎㅋ])',
  '해\\s*(?:줘|주세요|주십시오|주라|줄래|주실래요|주시겠어요|주면\\s*돼|봐)',
  editStem + after,
  '(?:고치|수정하|구현하|개발하|만들|적용하|반영하|추가하|삭제하|바꾸|개선하|작업하)(?:자|세요|십시오)(?=$|[\\s.,!~])',
  '끝내\\s*(?:줘|주|자|버려)|끝내(?=$|[\\s.,!~])',
  '부탁\\s*(?:해|합니다|드려|드립니다)',
  '(?:대로|그대로|그렇게)\\s*(?:해|가|하자|가자|갑시다|진행)' + after,
  '(?:^|\\s)(?:ㄱㄱ+|ㄱ|고고|고고싱|가자|가즈아|레츠고)(?=$|[\\s.,!~])',
  '\\b(?:go ahead|do it|proceed|ship it|let\'?s go|make it so|go for it)\\b',
  '(?:^|[.!;]\\s*|\\b(?:please|pls|now|then|so|and|just)\\s+)(?:implement|fix|apply|build|create|add|update|refactor|start|change|remove|write|finish|continue|run)\\b',
]);
// 수정 동사를 이은 뒤 부탁으로 끝나는 문장입니다("고치고 확인해 줘", "수정해서 결과 알려 줘").
const chained = /(?:고치|수정하|구현하|개발하|만들|적용하|반영하|추가하|삭제하|바꾸|개선하)고\s+[^\n]*?(?:줘|주세요|주십시오|주라)|(?:고쳐|수정해|구현해|만들어|적용해|반영해|추가해|바꿔|개선해)서\s+[^\n]*?(?:줘|주세요|주십시오|주라)/u;
// 물음표 없이도 묻는 말로 끝나는 꼴입니다(할까, 될까요, 인가, 나요, 뭐야, 왜, 어때).
const questionEnding = /(?:할까|될까|볼까|을까|를까|일까|까요|나요|니|냐|인가|인가요|는지|은지|뭐야|뭐지|뭔데|뭐임|왜|어때|어떤가|어떤가요)$/u;
// 물음표로 끝나도 부탁인 꼴입니다(고쳐 줄래?, 해 줄 수 있어?).
const requestQuestion = /(?:줄래|주실래요|주시겠어요|주겠어|줄\s*수\s*(?:있|없)[\p{L}]*|주면\s*안\s*(?:돼|될까)[\p{L}]*)\s*[?？]+$/u;
const questionWord = /(?:^|[^\p{L}])(?:왜|뭐야|뭐지|뭔데|무엇|무슨|어떻게|어디|언제|누가)|\b(?:why|what|how|which|when|where|who)\b/u;
// 맨 '해'·'하자'처럼 뜻이 약한 지시입니다. 같은 문장에 의문사가 있으면("이거 어떻게 해") 지시로 보지 않습니다.
const bare = /(?:^|[\s,])(?:해|하자|해요|하세요|하십시오|해라)(?=$|[\s.,!~])/gu;

// 짧은 지시(구체적인 작업 내용이 없는 지시)를 가려냅니다. 지시 말과 채움 말을 지우고 남는 글자가 없으면 짧은 지시입니다.
const filler = pattern([
  '(?:위|앞|아까|방금|지금까지|여태|이전)\\s*(?:에서|에|처럼)?',
  '(?:정한|말한|논의한|얘기한|이야기한|합의한|나온|정리한|제안한|결론\\s*낸|결정한|말씀하신|정리된|나눈)',
  '(?:결론|논의|계획|제안|분담|합의|말씀)(?:대로|처럼|에\\s*따라|을\\s*따라|를\\s*따라)?',
  '그대로|이대로|그렇게|그걸로|그것대로|대로|방향으로',
  '좋아요?|좋습니다|좋네|좋다|네|넵|예|응|웅|ㅇㅇ|ㅇㅋ|오케이|오키|ok|okay|sure|yes|yep|알겠어|알겠습니다',
  '그럼|그러면|자|이제|바로|지금|모두|다|전부|일단|우선|계속|이어서|이어가|마저|쭉|얼른|빨리|한\\s*번|좀|그냥|그거|그것|이거|이것|작업|일',
  '진행\\s*(?:해|하자|합시다|시켜|하세요|해요|부탁)?(?:\\s*(?:줘|주세요|주십시오|줄래|봐))?',
  '시작\\s*(?:해|하자|합시다|하세요|해요)?(?:\\s*(?:줘|주세요))?',
  '해\\s*(?:줘|주세요|주십시오|주라|줄래|봐|요|라)?|하자|하세요|합시다|해라',
  '부탁\\s*(?:해|합니다|드려요?|드립니다)?(?:요)?',
  '마무리\\s*(?:해|하자)?(?:\\s*줘)?|끝내\\s*(?:줘|자)?|실행\\s*(?:해)?(?:\\s*줘)?|적용\\s*(?:해)?(?:\\s*줘)?|반영\\s*(?:해)?(?:\\s*줘)?',
  'ㄱㄱ+|ㄱ|고고|고고싱|가자|가즈아|레츠고',
  'go ahead|do it|proceed|ship it|let\'?s go|go for it|please|pls|now|then|just|as discussed|as planned|as agreed',
  '(?:을|를|은|는|이|가|에|의|로|으로|도|요)(?=$|\\s)',
], 'gu');
const priorReference = /(?:위|앞)\s*(?:에서|에)|아까|방금|(?:정한|말한|논의한|얘기한|이야기한|합의한|나온|정리한|제안한|결정한)\s*(?:대로|것|거|방향|안|방식)|그대로|이대로|그렇게|(?:결론|논의|계획|제안|분담)\s*(?:대로|처럼|에\s*따라)|[a-z0-9가-힣]\s*안\s*(?:으로|대로)|\b(?:as (?:discussed|planned|agreed)|that plan|the plan)\b/u;

function strip(text) {
  return text.replace(quoted, ' ').replace(reported, ' ').replace(permission, ' ').replace(/[ \t]+/gu, ' ').trim();
}

function lastSentence(text) {
  return text.split(/(?<=[.!?？。\n])/u).map(item => item.trim()).filter(item => /[\p{L}\p{N}]/u.test(item)).at(-1) || '';
}

function hasDirective(text) {
  if (chained.test(text)) return true;
  return directive.test(text.replace(readVerb, ' '));
}

export function isBareDirective(text) {
  const body = normalize(text);
  if (!body || body.length > 60) return false;
  const rest = body.replace(/[^\p{L}\p{N}\s]+/gu, ' ').replace(filler, ' ').replace(filler, ' ');
  return !/[\p{L}\p{N}]/u.test(rest);
}

export function refersToPrior(text) {
  return priorReference.test(normalize(text));
}

const consensusCuePatterns = [
  ['redteam', /(?:레드팀|red[\s-]?team|실패\s*시나리오\s*공격)/iu],
  ['review', /(?:코드\s*리뷰|diff\s*리뷰|pr\s*#?\d*\s*리뷰|변경\s*(?:사항|코드)\s*리뷰|\bcode\s+review\b)/iu],
  ['architecture', /(?:아키텍처\s*(?:검증|리뷰|토론)|설계\s*검증|\badr\s*(?:검증|결정)\b)/iu],
  ['general', /(?:정족수\s*(?:합의|투표)|찬반\s*토론|블라인드\s*(?:검증|토론|합의)|3[-\s]?ai\s*(?:합의|검증|리뷰))/iu],
];

export function detectConsensusCue(text) {
  const source = normalize(text);
  if (!source) return '';
  for (const [preset, re] of consensusCuePatterns) {
    if (re.test(source)) return preset;
  }
  return '';
}

// 질문 카드 UI가 생성한 "질문 원문? → 선택한 답변" 접두어를 걷어 내어, 인용된 질문의 의문문/허락 패턴이 답변 판정을 가리지 않게 합니다.
export function stripQuestionReply(text) {
  return String(text || '').replace(/^[^\n→]*[?？]\s*→\s*/gmu, '').trim();
}

// 직접 지목한 경우에도 명시적인 다단계 실행은 배정 턴을 거칩니다.
export function needsStepPlan(text) {
  const body = strip(normalize(text));
  if (planAndExecute.test(body)) return true;
  if (/(?:복잡한|다단계|여러\s*(?:단계|모듈)|장시간|오래\s*(?:걸|작업)|(?:몇\s*시간|\d+\s*시간|며칠)\s*걸|multi[- ]step|long[- ]running)/u.test(body)) return true;
  const stages = [
    /조사|분석|설계|원인\s*파악|\b(?:investigate|design)\b/u,
    /구현|수정|리팩터링|추가|\b(?:implement|fix|refactor)\b/u,
    /빌드|컴파일|패키징|\b(?:build|compile|package)\b/u,
    /검증|테스트|실행\s*확인|\b(?:test|verify|validate)\b/u,
    /배포|푸시|\b(?:deploy|publish|push)\b/u,
  ].filter(stage => stage.test(body)).length;
  return stages >= 3 || (stages >= 2 && /하고|한\s*뒤|이후|다음|까지|그리고|및|→|,|\bthen\b/u.test(body));
}

// 판단에 실패하면 요청 문구는 읽기 전용 경로만 선택할 수 있습니다.
export function readOnlyAutoFallback(proposal) {
  return ['discuss', 'consensus', 'plan'].includes(proposal?.mode)
    ? proposal : { mode: 'discuss', reason: 'decision-required', held: true };
}

export function resolveAutoMode(room, text, { mentioned = [], taskId, computerUse = false, enabled = [] } = {}) {
  const normalized = normalize(text);
  const original = stripQuestionReply(normalized) || normalized;
  if (!original) return { mode: 'discuss', reason: String(text ?? '').trim() ? 'quoted' : 'default' };
  const body = strip(original);
  const scoped = body.replace(negation, ' ');
  const end = lastSentence(strip(original) || original);
  const endBody = end.replace(/[.!~\s]+$/u, '');
  const onlyRead = has(readOnlyOnly, body);
  const forbids = has(negation, body);
  const reads = has(readVerb, scoped);
  // 마지막 문장이 묻는 말이면(물음표, 할까·뭐야 꼴, 맨 '해'와 의문사) 앞 문장의 지시보다 질문을 따릅니다.
  const englishRequest = /^(?:can|could|would) you (?:please )?(?:implement|fix|add|create|build|update|change|remove|refactor)\b/u.test(endBody);
  const asks = /[?？]$/u.test(endBody) ? !requestQuestion.test(endBody) && !englishRequest
    : questionEnding.test(endBody) || (questionWord.test(endBody) && !hasDirective(endBody.replace(bare, ' ')));
  const order = !onlyRead && !asks && (hasDirective(scoped) || (englishRequest && !forbids));
  const quietReason = () => onlyRead || reads || forbids ? 'read-only'
    : has(permission, original) ? 'permission'
      : has(quoted, original) || has(reported, original) ? 'quoted'
        : asks || questionWord.test(body) ? 'question' : 'default';

  const active = Array.isArray(enabled) ? enabled : [];
  const picked = Array.isArray(mentioned) ? [...new Set(mentioned)] : [];
  if (planOnly.test(body)) return !taskId && room?.plan?.status !== 'pending' && !asks
    ? { mode: 'plan', reason: 'plan-cue' } : { mode: 'discuss', reason: 'read-only' };
  if (taskId) return order ? { mode: 'work', reason: 'task-directive' } : { mode: 'discuss', reason: onlyRead || reads || forbids ? 'task-read' : quietReason() };
  if (computerUse && !picked.length) return { mode: order ? 'team' : 'discuss', reason: 'computer-use' };
  if (onlyRead) return { mode: 'discuss', reason: 'read-only' };
  // 협업 진행자가 사용자 답을 기다리는 중이면 답을 원래 협업으로 돌려보냅니다(논의로 보내면 협업 질문이 끊깁니다).
  if (room?.run?.mode === 'team' && room.run.awaitingReply && !forbids && !asks) return { mode: 'team', reason: 'team-reply' };
  const consensusNegation = /하\s*지\s*(?:마|말)[\p{L}]*|\b(?:do not|don't|dont|never)\b/iu;
  const consensusPreset = !forbids && !asks && !consensusNegation.test(body) && (picked.length >= 2 || (!picked.length && active.length >= 2))
    ? detectConsensusCue(scoped)
    : '';
  if (consensusPreset) return { mode: 'consensus', preset: consensusPreset, reason: 'consensus-cue' };
  if (has(planCue, scoped) && !planAndExecute.test(scoped) && room?.plan?.status !== 'pending' && !asks) return { mode: 'plan', reason: 'plan-cue' };
  if (!order) return { mode: 'discuss', reason: quietReason() };

  // 한 명만 부르면 그 사람의 작업, 일부만 부르면 부른 사람끼리 나누는 작업, 아무도 안 부르거나 모두 부르면 협업입니다.
  const mode = picked.length === 1 || active.length <= 1 || (picked.length > 1 && picked.length < active.length) ? 'work' : 'team';
  const result = { mode, reason: 'directive' };
  const short = isBareDirective(original) || (original.length <= 80 && refersToPrior(original));
  if (short && room?.run?.mode === 'discuss' && ['done', 'partial'].includes(room.run.status)) result.carry = true;
  return result;
}

// 진행자 판단과 무관하게 쓰기를 막는 사용자 메시지입니다(코드 안전장치). 막는 이유 코드를 돌려주고, 막지 않으면 ''입니다.
// - 읽기만·수정 없이·의견만 같은 말, 또는 하지 말라는 말만 있고 남는 실행 지시가 없는 말("수정하지 마")
// - 질문, 허락을 묻는 말, 남의 말을 옮긴 말(인용)
// "정리해 줘", "확인해 줘", "수정하고 싶어"처럼 규칙이 논의로 보내던 말은 막지 않습니다(진행자가 판단합니다).
export function writeBlocked(text) {
  const normalized = normalize(text);
  const original = stripQuestionReply(normalized) || normalized;
  if (!original) return String(text ?? '').trim() ? 'quoted' : '';
  const body = strip(original);
  if (planOnly.test(body)) return 'plan-only';
  if (has(readOnlyOnly, body)) return 'read-only';
  if (has(negation, body) && !hasDirective(body.replace(negation, ' '))) return 'forbidden';
  const { reason } = resolveAutoMode({ run: null, plan: null }, original, { enabled: ['anti', 'claude', 'codex'] });
  if (reason === 'plan-cue') return 'plan-only';
  if (reason === 'read-only' && /(?:설명|요약|분석|검토|의견|조사|리뷰|진단|원인\s*파악)|\b(?:explain|review|summari[sz]e|analy[sz]e|investigate)\b/u.test(body)) return 'read-only';
  return ['question', 'permission', 'quoted'].includes(reason) ? reason : '';
}

// 자동 메시지를 진행자 판단 턴으로 보낼지 정합니다. 사용자가 대상을 직접 정한 경우는 규칙을 그대로 씁니다:
// 작업 세션 대상, @이름 한 명, 예시 방, 협업 진행자가 답을 기다리는 상태.
// discuss/consult/ask의 질문 대기 답변은 진행자 판단 턴으로 보내 원래 요청과 합쳐 실행 모드를 정하게 합니다.
export function usesCoordinator(room, { taskId, mentioned = [] } = {}) {
  if (taskId || room?.demo || (Array.isArray(mentioned) && mentioned.length === 1)) return false;
  const run = room?.run;
  if (!run?.awaitingReply) return true;
  return run.mode !== 'team';
}
