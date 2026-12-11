// 다국어(자동 · 한국어 · English) 사전 및 DOM 번역 적용 모듈입니다.
export const localeKey = 'quorum:locale';
const supportedChoices = new Set(['auto', 'ko', 'en']);

const dictionaries = {
  ko: {
    'sidebar.newSession': '새 세션',
    'sidebar.projects': '프로젝트',
    'sidebar.searchAria': '통합 검색 · 이동',
    'sidebar.collapse': '사이드바 접기',
    'sidebar.open': '사이드바 열기',
    'sidebar.enginesAria': '에이전트 연결 및 사용량 열기',
    'sidebar.mcp': 'MCP',
    'sidebar.remote': '리모트',
    'sidebar.backup': '백업',
    'sidebar.generalGroup': '일반 세션',
    'theme.system': '시스템',
    'theme.light': '라이트',
    'theme.dark': '다크',
    'header.coordinator': '진행자',
    'header.decisions': '의사결정 원장',
    'header.reputation': '모델 평판',
    'header.usage': '사용량',
    'header.notify': '알림',
    'header.search': '통합 검색',
    'header.settings': '설정',
    'header.inspectorToggle': '작업대 패널 열기/닫기',
    'tab.tasks': '작업',
    'tab.diff': 'Diff',
    'tab.code': '코드',
    'tab.preview': '프리뷰',
    'tab.team': '팀',
    'mode.auto': '자동',
    'mode.discuss': '논의',
    'mode.team': '협업',
    'mode.plan': '계획',
    'mode.work': '작업',
    'composer.placeholder': '메시지를 입력하거나 @이름으로 부르세요 · Shift+Enter 줄바꿈',
    'composer.sharedTarget': '공용 채팅',
    'composer.verifyEngines': '검증 엔진',
    'composer.consensus': '정족수 합의',
    'composer.review': '코드 리뷰',
    'composer.designVerify': '설계 검증',
    'composer.redteam': '레드팀',
    'composer.fullAccess': '전체 권한',
    'composer.setFolder': '폴더 지정',
    'hub.connection': '연결 · 사용량',
    'hub.mcp': '공용 MCP',
    'hub.remote': '리모트 접속',
    'hub.storage': '데이터 백업',
    'connection.title': '에이전트 연결 · 사용량',
    'connection.refresh': '새로고침',
    'settings.language': '화면 언어',
    'locale.auto': '자동',
    'locale.ko': '한국어',
    'locale.en': 'English',
    'account.browserLogin': '브라우저로 바로 로그인',
    'account.openingLogin': '로그인 창 여는 중…',
    'account.loginPending': '브라우저에서 로그인을 완료하면 자동으로 연결됩니다.',
    'account.loginOpenLink': '인증 페이지 직접 열기',
    'account.loginDone': '{agent} 계정이 연결되었습니다.',
    'account.defaultProfile': '기본',
    'account.installCli': 'CLI 설치',
    'account.installingCli': '공식 CLI 설치 중…',
    'account.terminalLogin': '터미널 로그인 명령',
    'account.localLogin': '브라우저 로그인은 이 Mac의 Quorum에서 진행하세요.',
    'account.claudeCode': 'Claude 페이지에 코드가 표시되면 여기에 붙여넣으세요',
    'account.loginTimeout': '로그인 시간이 지났습니다. 다시 시작하세요.',
    'account.codexStartFailed': '로그인되어 있지만 Codex 실행을 확인하지 못했습니다. Codex 설정을 확인한 뒤 새로고침하세요.',
    'account.cliStartFailed': '설치된 CLI를 실행하지 못했습니다. 설치 안내에 따라 CLI를 확인한 뒤 새로고침하세요.',
    'account.cliPathFailed': '설정된 CLI 경로에서 실행 파일을 찾지 못했습니다. 경로를 확인하세요.',
    'account.deviceLogin': '기기 코드로 로그인',
    'account.reconnect': '다시 로그인',
    'account.antigravityStart': 'Google 로그인 시작',
    'account.antigravityInstructions': 'Google에서 로그인한 뒤, 표시된 일회용 코드를 복사해 아래에 붙여넣으세요.',
    'account.antigravityOpenGoogle': 'Google 인증 페이지 열기',
    'account.antigravityCode': 'Google 인증 코드',
    'account.antigravitySubmit': '코드 확인',
    'account.antigravityCancel': '로그인 취소',
    'account.antigravityVerifying': 'Antigravity에서 코드를 확인하는 중입니다…',
    'account.antigravityExpired': '로그인 시간이 지났습니다. 다시 시작해 새 코드를 받으세요.',
    'account.antigravityError': 'Antigravity 로그인을 완료하지 못했습니다. 다시 시작해 새 코드를 받으세요.',
    'account.antigravityLocal': 'Antigravity 로그인은 이 Mac의 Quorum에서 진행하세요.',
    'billing.title': '구독 · 결제일',
    'billing.unset': '결제일 미설정',
    'billing.setBtn': '결제일 설정',
    'billing.editBtn': '수정',
    'billing.portalBtn': '결제 관리',
    'billing.modeMonthly': '매월 결제일',
    'billing.modeDate': '만료 날짜',
    'billing.dayPlaceholder': '매월 1~31일',
    'billing.notePlaceholder': '메모 (선택, 예: Team 월간)',
    'billing.save': '저장',
    'billing.clear': '지우기',
    'billing.cancel': '취소',
    'billing.ddayToday': '오늘 결제 ({date})',
    'billing.ddaySoon': 'D-{days} ({date})',
    'billing.ddayExpired': '{days}일 지남 ({date})',
    'billing.ddayBanner': '결제·만료 {days}일 전',
    'info.credits': '크레딧 잔액',
    'info.unlimited': '무제한',
    'info.resetCredits': '무료 리셋 {count}회',
    'info.loginExpires': '로그인 만료',
    'preview.urlPlaceholder': 'localhost:4001 또는 포트 번호 (예: 3000)',
    'preview.go': '열기',
    'preview.reload': '새로고침',
    'preview.external': '새 창',
    'preview.desktop': '데스크톱',
    'preview.mobile': '모바일 390px',
    'preview.empty': 'localhost 개발 서버 주소나 포트를 입력하면 채팅과 나란히 실시간 화면을 볼 수 있습니다.',
    'preview.activePorts': '실행 중:',
    'preview.onlyLocal': '보안상 localhost 또는 127.0.0.1 로컬 서버만 미리 볼 수 있습니다.',
    'preview.loaded': '표시 중: {url}',
    'preview.modeLive': '에이전트 라이브',
    'preview.modeInteractive': '직접 조작',
    'preview.autoOpen': '자동 열기',
    'preview.liveEmpty': '에이전트가 브라우저 도구로 웹 화면을 열거나 조작하면 실시간으로 이곳에 표시됩니다.',
    'preview.liveHandoff': '직접 열기',
    'preview.resizerTitle': '드래그하여 너비 조절 · 더블클릭으로 기본 크기 복원',
    'time.justNow': '방금',
    'time.minsAgo': '{n}분',
    'time.hoursAgo': '{n}시간',
    'time.yesterday': '어제',
    'time.daysAgo': '{n}일',
    'dialog.cancel': '취소',
    'dialog.save': '저장',
    'dialog.close': '닫기',
    'dialog.settings': '워크스페이스 설정',
    'dialog.deleteSession': '세션 삭제',
    'dialog.saveSettings': '설정 저장',
    'dialog.newSession': '새 세션',
    'dialog.createSession': '세션 만들기',
    'dialog.renameProject': '프로젝트 이름 변경',
  },
  en: {
    'sidebar.newSession': 'New session',
    'sidebar.projects': 'Projects',
    'sidebar.searchAria': 'Search & jump',
    'sidebar.collapse': 'Collapse sidebar',
    'sidebar.open': 'Open sidebar',
    'sidebar.enginesAria': 'Open agent connections & usage',
    'sidebar.mcp': 'MCP',
    'sidebar.remote': 'Remote',
    'sidebar.backup': 'Backup',
    'sidebar.generalGroup': 'General sessions',
    'theme.system': 'System',
    'theme.light': 'Light',
    'theme.dark': 'Dark',
    'header.coordinator': 'Coordinator',
    'header.decisions': 'Decision Ledger',
    'header.reputation': 'Reputation',
    'header.usage': 'Usage',
    'header.notify': 'Alerts',
    'header.search': 'Search',
    'header.settings': 'Settings',
    'header.inspectorToggle': 'Toggle workbench panel',
    'tab.tasks': 'Tasks',
    'tab.diff': 'Diff',
    'tab.code': 'Code',
    'tab.preview': 'Preview',
    'tab.team': 'Team',
    'mode.auto': 'Auto',
    'mode.discuss': 'Discuss',
    'mode.team': 'Team',
    'mode.plan': 'Plan',
    'mode.work': 'Work',
    'composer.placeholder': 'Message or @mention an agent · Shift+Enter for newline',
    'composer.sharedTarget': 'Shared chat',
    'composer.verifyEngines': 'Verify Engines',
    'composer.consensus': 'Consensus',
    'composer.review': 'Code Review',
    'composer.designVerify': 'Design Check',
    'composer.redteam': 'Red Team',
    'composer.fullAccess': 'Full Access',
    'composer.setFolder': 'Set folder',
    'hub.connection': 'Connections · Usage',
    'hub.mcp': 'Shared MCP',
    'hub.remote': 'Remote Access',
    'hub.storage': 'Data Backup',
    'connection.title': 'Agent Connections · Usage',
    'connection.refresh': 'Refresh',
    'settings.language': 'Language',
    'locale.auto': 'Auto',
    'locale.ko': '한국어',
    'locale.en': 'English',
    'account.browserLogin': 'Sign in via browser',
    'account.openingLogin': 'Opening browser sign-in…',
    'account.loginPending': 'Complete sign-in in your browser; Quorum will connect automatically.',
    'account.loginOpenLink': 'Open auth URL directly',
    'account.loginDone': '{agent} account connected.',
    'account.defaultProfile': 'Default',
    'account.installCli': 'Install CLI',
    'account.installingCli': 'Installing official CLI…',
    'account.terminalLogin': 'Terminal sign-in command',
    'account.localLogin': 'Sign in through Quorum on this Mac.',
    'account.claudeCode': 'If Claude shows an authorization code, paste it here',
    'account.loginTimeout': 'Sign-in timed out. Start again.',
    'account.codexStartFailed': 'Codex is signed in but could not start. Check its configuration and refresh.',
    'account.cliStartFailed': 'The installed CLI could not start. Check its installation and refresh.',
    'account.cliPathFailed': 'The configured CLI path does not point to an executable. Check the path.',
    'account.deviceLogin': 'Sign in with a device code',
    'account.reconnect': 'Sign in again',
    'account.antigravityStart': 'Start Google sign-in',
    'account.antigravityInstructions': 'Sign in with Google, then copy the one-time code shown there and paste it below.',
    'account.antigravityOpenGoogle': 'Open Google sign-in',
    'account.antigravityCode': 'Google authorization code',
    'account.antigravitySubmit': 'Verify code',
    'account.antigravityCancel': 'Cancel sign-in',
    'account.antigravityVerifying': 'Antigravity is verifying your code…',
    'account.antigravityExpired': 'Sign-in timed out. Start again to get a new code.',
    'account.antigravityError': 'Antigravity could not finish signing in. Start again to get a new code.',
    'account.antigravityLocal': 'Sign in to Antigravity from Quorum on this Mac.',
    'billing.title': 'Billing · Renewal',
    'billing.unset': 'Renewal date not set',
    'billing.setBtn': 'Set billing date',
    'billing.editBtn': 'Edit',
    'billing.portalBtn': 'Manage billing',
    'billing.modeMonthly': 'Monthly day',
    'billing.modeDate': 'Expiry date',
    'billing.dayPlaceholder': 'Day 1–31',
    'billing.notePlaceholder': 'Note (optional, e.g. Team monthly)',
    'billing.save': 'Save',
    'billing.clear': 'Clear',
    'billing.cancel': 'Cancel',
    'billing.ddayToday': 'Due today ({date})',
    'billing.ddaySoon': 'D-{days} ({date})',
    'billing.ddayExpired': '{days}d overdue ({date})',
    'billing.ddayBanner': 'Renewal in {days}d',
    'info.credits': 'Credit balance',
    'info.unlimited': 'Unlimited',
    'info.resetCredits': '{count} free reset(s)',
    'info.loginExpires': 'Auth expires',
    'preview.urlPlaceholder': 'localhost:4001 or port (e.g. 3000)',
    'preview.go': 'Open',
    'preview.reload': 'Reload',
    'preview.external': 'New tab',
    'preview.desktop': 'Desktop',
    'preview.mobile': 'Mobile 390px',
    'preview.empty': 'Enter a localhost dev server URL or port to preview your running app side-by-side with chat.',
    'preview.activePorts': 'Running:',
    'preview.onlyLocal': 'For security, only localhost or 127.0.0.1 dev servers can be previewed.',
    'preview.loaded': 'Viewing {url}',
    'preview.modeLive': 'Agent Live',
    'preview.modeInteractive': 'Interactive',
    'preview.autoOpen': 'Auto-open',
    'preview.liveEmpty': 'Agent browser activity and screenshots stream here live when an agent inspects or clicks a page.',
    'preview.liveHandoff': 'Open interactive',
    'preview.resizerTitle': 'Drag to resize · Double-click to reset',
    'time.justNow': 'now',
    'time.minsAgo': '{n}m',
    'time.hoursAgo': '{n}h',
    'time.yesterday': '1d',
    'time.daysAgo': '{n}d',
    'dialog.cancel': 'Cancel',
    'dialog.save': 'Save',
    'dialog.close': 'Close',
    'dialog.settings': 'Workspace Settings',
    'dialog.deleteSession': 'Delete session',
    'dialog.saveSettings': 'Save settings',
    'dialog.newSession': 'New session',
    'dialog.createSession': 'Create session',
    'dialog.renameProject': 'Rename project',
  },
};

export function savedLocale() {
  try {
    const raw = globalThis.localStorage?.getItem(localeKey);
    return supportedChoices.has(raw) ? raw : 'auto';
  } catch {
    return 'auto';
  }
}

export function resolveLocale(choice = savedLocale(), navigatorLang) {
  if (choice === 'ko' || choice === 'en') return choice;
  const detected = String(
    navigatorLang
    ?? globalThis.navigator?.languages?.[0]
    ?? globalThis.navigator?.language
    ?? 'ko',
  ).toLowerCase();
  return detected.startsWith('ko') ? 'ko' : 'en';
}

export function getActiveLocale() {
  return resolveLocale(savedLocale());
}

export function setLocaleChoice(choice) {
  const clean = supportedChoices.has(choice) ? choice : 'auto';
  try { globalThis.localStorage?.setItem(localeKey, clean); } catch {}
  return clean;
}

export function t(key, vars = {}, choice) {
  const lang = resolveLocale(choice);
  const template = dictionaries[lang]?.[key] ?? dictionaries.ko[key] ?? key;
  return String(template).replace(/\{([a-zA-Z0-9_]+)\}/gu, (_, name) => (
    Object.hasOwn(vars, name) ? String(vars[name]) : `{${name}}`
  ));
}

export function formatShortDate(iso, choice) {
  if (!iso) return '';
  const lang = resolveLocale(choice) === 'en' ? 'en-US' : 'ko-KR';
  return new Intl.DateTimeFormat(lang, {
    month: 'numeric',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  }).format(new Date(iso));
}

const headerButtonKeys = [
  ['open-decisions', 'header.decisions'],
  ['open-reputation', 'header.reputation'],
  ['open-usage', 'header.usage'],
  ['toggle-notify', 'header.notify'],
  ['open-settings', 'header.settings'],
];

export function applyI18n(root = globalThis.document) {
  if (!root) return getActiveLocale();
  const choice = savedLocale();
  const lang = resolveLocale(choice);
  if (root.documentElement) root.documentElement.lang = lang;
  for (const el of root.querySelectorAll('[data-i18n]')) {
    el.textContent = t(el.dataset.i18n, {}, choice);
  }
  for (const [id, key] of headerButtonKeys) {
    const btn = root.getElementById?.(id);
    if (!btn) continue;
    const text = t(key, {}, choice);
    const label = btn.querySelector('.quiet-label');
    if (label && id !== 'toggle-notify') label.textContent = text;
    if (id !== 'toggle-notify') {
      btn.setAttribute('aria-label', text);
      btn.title = text;
    }
  }
  for (const btn of root.querySelectorAll('#mode-segment .mode-seg-btn')) {
    if (btn.dataset.mode) btn.textContent = t('mode.' + btn.dataset.mode, {}, choice);
  }
  for (const btn of root.querySelectorAll('#mode-menu .mode-menu-item')) {
    const nameEl = btn.querySelector('.mode-menu-name');
    if (nameEl && btn.dataset.mode) nameEl.textContent = t('mode.' + btn.dataset.mode, {}, choice);
  }
  for (const el of root.querySelectorAll('[data-i18n-placeholder]')) {
    el.placeholder = t(el.dataset.i18nPlaceholder, {}, choice);
  }
  for (const el of root.querySelectorAll('[data-i18n-title]')) {
    el.title = t(el.dataset.i18nTitle, {}, choice);
  }
  for (const el of root.querySelectorAll('[data-i18n-aria]')) {
    el.setAttribute('aria-label', t(el.dataset.i18nAria, {}, choice));
  }
  for (const btn of root.querySelectorAll('#locale-switcher .locale-opt')) {
    const active = btn.dataset.localeChoice === choice;
    btn.classList.toggle('is-active', active);
    btn.setAttribute('aria-pressed', String(active));
  }
  return lang;
}
