import { directInput } from './authored-input.js';

const aliases = {
  anti: '안티그래비티|안티|antigravity|anti',
  claude: '클로드|클로|claude',
  codex: '코덱스|코덱|codex',
};
const names = Object.entries(aliases).map(([id, variants]) =>
  [id, new RegExp(`(?:^|[^\\p{L}\\p{N}])(?:${variants})(?:가|이|의|에게|한테|은|는|도|으로|로)?(?=$|[^\\p{L}\\p{N}])`, 'u')]);
const continuation = /이어서|이어\s*(?:가|해|하|진행|작업)|(?:^|\s)마저|계속\s*(?:진행|작업|하|해|수정|처리)|\b(?:continue|pick\s+up|resume\s+(?:the|that|this|my|our|work))\b/u;
const previous = /아까|방금|조금\s*전|지난번|이전|직전|기존|하던|그\s*작업|이\s*작업|저번|\b(?:previous|last|earlier|where we left off)\b/u;
const stop = /(?:새로|처음부터)\s*(?:시작|진행|만들)(?!하지|지)|새\s*작업\s*으로|이어[^\n.!?]{0,12}(?:말고|하지\s*마|하지\s*않|그만)|계속\s*(?:하지\s*마|말고|하면)|\b(?:do not|don’t|don't)\s+(?:resume|continue)|[”’"']\s*(?:라는|이라고)/u;
const readOnly = /(?:설명|요약|확인)\s*(?:만|해\s*줘|해\s*주|해\s*주세요|[.!?\s]*$)|(?:알려|보여)\s*(?:줘|주|$)|읽기만|검토만|수정\s*(?:없이|하지\s*마)|할\s*수\s*있[어나]|\b(?:explain|summari[sz]e|status|review only)\b/u;
const workDirective = /(?:^|\s)(?:해|하자|해요)(?:[.!?]|$)|해\s*주|해\s*줘|부탁해|부탁드|(?:진행|작업|수정|구현|마무리|계속|처리)\s*해|이어\s*가(?:요|자|\s*줘|[.!?\s]*$)|끝내|\b(?:continue|pick\s+up|resume)\b/u;
const implicitContinuation = /(?:아까|방금|지난번|이전에?)\s+(?:하던\s*(?:거|것|일|작업)|그\s*(?:거|작업))(?:를|을)?\s*(?:해|진행해|마무리해|끝내)/u;
const continueDiscussion = /(?:논의|토론|대화)(?:를|을|는|은)?\s*(?:이어서|이어\s*가|계속|마저)|(?:이어서|계속|마저)\s*(?:논의|토론|대화)(?:해|하)/u;
const generic = new Set(['작업', '수정', '세션', '확인', '계속', '결과', '진행', '검토', '개선', '완료', '작업을', '이어가기']);

const normalize = value => value.normalize('NFC').toLowerCase().trim().replace(/\s+/gu, ' ');
const wordList = text => text.match(/[\p{L}\p{N}_-]+/gu) || [];
const time = at => Date.parse(at) || 0;

function latestTasks(room) {
  const ids = new Set(room.tasks.map(task => task.id));
  let latest = { at: 0, taskIds: [] };
  for (const run of [room.run, ...(room.history || [])]) {
    const taskIds = (run?.taskIds || []).filter(id => ids.has(id));
    const at = time(run?.startedAt);
    if (taskIds.length && at > latest.at) latest = { at, taskIds };
  }
  for (const task of room.tasks) {
    const last = task.messages?.findLast(item => item.author === 'user');
    const at = time(last?.at);
    if (at > latest.at) latest = { at, taskIds: [task.id] };
  }
  return latest.taskIds;
}

function titleStrength(task, text, words) {
  const title = normalize(task.title || '');
  if (!title) return 0;
  if (title.length >= 3 && !generic.has(title) && text.includes(title)) return 100;
  const matches = [...new Set(wordList(title).filter(word => word.length >= 2 && !generic.has(word) && words.has(word)))];
  return matches.length >= 2 || matches.some(word => word.length >= 3) ? matches.length : 0;
}

export function resolveContinuation(room, request, sessionPolicy) {
  if (typeof request !== 'string' || request.length > 9000) return null;
  const text = normalize(directInput(request));
  if ((!continuation.test(text) && !implicitContinuation.test(text)) || stop.test(text) || continueDiscussion.test(text)) return null;
  const mode = readOnly.test(text) ? 'discuss' : 'work';
  const trailingCue = previous.test(text) && /(?:이어서|마저|계속)[.!?\s]*$/u.test(text);
  if (mode === 'work' && !workDirective.test(text) && !trailingCue) return null;

  const words = new Set(wordList(text).flatMap(word => [word, word.replace(/(?<=..)(?:에게|에서|은|는|을|를)$/u, '')]));
  // 앱이 덧붙인 검증은 구현 단계와 함께 재개하므로 별도 선택지로 노출하지 않는다.
  const tasks = (room.tasks || []).filter(task => !task.automaticCheck && !task.commandGate);
  if (!tasks.length && room.run?.mode === 'discuss' && !/작업|세션|\b(?:task|session|work)\b/u.test(text)) return null;
  const mentioned = names.filter(([, pattern]) => pattern.test(text)).map(([id]) => id);
  const scored = tasks.map(task => ({ task, strength: titleStrength(task, text, words) })).filter(item => item.strength > 0);
  if (mode === 'discuss' && !previous.test(text) && !scored.length && !mentioned.length) return null;

  const recent = new Set(tasks.length ? latestTasks(room) : []);
  if (sessionPolicy?.resume) {
    const strengths = new Map(scored.map(({ task, strength }) => [task, strength]));
    const { indices, ambiguous } = sessionPolicy.resume({
      candidates: tasks.map(task => ({ strength: strengths.get(task) || 0,
        mentioned: mentioned.includes(task.agent), recent: recent.has(task.id) })),
      named: mentioned.length > 0, quoted: /[“‘"`][^”’"`]+[”’"`]/u.test(text),
    });
    return { mode, taskIds: indices.map(i => tasks[i].id), ambiguous };
  }
  const matchingAgent = tasks.filter(task => mentioned.includes(task.agent));
  const strongest = Math.max(0, ...scored.map(item => item.strength));
  const matchingTitle = scored.filter(item => item.strength === strongest).map(item => item.task);
  let choices = tasks;
  if (mentioned.length && matchingTitle.length) {
    const both = matchingTitle.filter(task => matchingAgent.includes(task));
    if (!both.length) return { mode, taskIds: [...new Set([...matchingTitle, ...matchingAgent].map(task => task.id))], ambiguous: true };
    choices = both;
  } else if (matchingTitle.length) {
    choices = matchingTitle;
  } else if (mentioned.length) {
    choices = matchingAgent;
  }

  const recentChoices = choices.filter(task => recent.has(task.id));
  const unknownTitle = /[“‘"`][^”’"`]+[”’"`]/u.test(text) && !matchingTitle.length;
  if (!matchingTitle.length && !unknownTitle && recentChoices.length) choices = recentChoices;
  return { mode, taskIds: choices.map(task => task.id), ambiguous: unknownTitle || choices.length !== 1 };
}
