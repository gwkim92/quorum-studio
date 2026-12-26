// 다국어(자동 · 한국어 · English) 사전 및 DOM 번역 적용 모듈입니다.
export const localeKey = 'quorum:locale';
const supportedChoices = new Set(['auto', 'ko', 'en']);

const dictionaries = {
  ko: {
    'sidebar.newSession': '새 세션',
    'sidebar.projects': '프로젝트',
    'sidebar.search': '검색',
    'sidebar.engines': '에이전트',
    'sidebar.generalGroup': '일반 세션',
    'theme.system': '시스템',
    'theme.light': '라이트',
    'theme.dark': '다크',
    'header.coordinator': '진행자',
    'header.decisions': '결정 기록',
    'header.reputation': '모델별 결과',
    'header.usage': '에이전트와 사용량',
    'header.search': '검색',
    'header.settings': '세션 설정',
    'header.terminal': '터미널',
    'header.inspectorToggle': '작업 패널 열기/닫기',
    'tab.tasks': '작업',
    'tab.history': '실행 기록',
    'tab.code': '코드',
    'tab.preview': '미리보기',
    'tab.team': '팀',
    'composer.startTitle': '무엇을 도와드릴까요?',
    'composer.startHint': '질문이나 원하는 결과를 알려주세요. 여러 단계가 필요하면 계획을 세우고 작업한 뒤 결과를 확인합니다.',
    'composer.shortcuts': '@로 에이전트 지정 · /로 명령 검색',
    'composer.commands': '명령 목록',
    'composer.readOnly': '읽기 전용',
    'hub.connection': '에이전트와 사용량',
    'hub.mcp': '연결(MCP)',
    'hub.remote': '원격 접속',
    'hub.projects': '프로젝트',
    'hub.storage': '백업',
    'connection.refresh': '새로고침',
    'settings.title': '설정',
    'settings.display': '화면',
    'settings.notify': '알림',
    'settings.metrics': '실행 통계',
    'settings.theme': '테마',
    'settings.language': '언어',
    'settings.notifyDesktop': '데스크톱 알림',
    'settings.notifySound': '알림음',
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
    'account.updateReady': '{product} 새 버전({version})이 나왔습니다. 지금 버전은 {current}입니다. 업데이트하면 새 모델이 목록에 나타날 수 있습니다.',
    'account.updateTerminal': '터미널에서 쓰는 {command}도 같은 버전으로 업데이트됩니다.',
    'account.updateLocal': '업데이트는 Quorum이 실행 중인 Mac에서 할 수 있습니다.',
    'account.update': '업데이트',
    'account.updating': '업데이트 중…',
    'account.updatingWait': '{product} 새 버전을 설치하고 있습니다. 최대 3분 걸릴 수 있습니다.',
    'account.updated': '{product}를 {version} 버전으로 업데이트했습니다. 팀 탭의 모델 목록에서 새 모델을 확인하세요.',
    'account.updateModels': '{product}가 이전 버전이라 이 목록에 새 모델이 없을 수 있습니다.',
    'account.updateShow': '설정에서 업데이트',
    'account.terminalLogin': '터미널 로그인 명령',
    'account.localLogin': '브라우저 로그인은 이 Mac의 Quorum에서 진행하세요.',
    'account.claudeCode': 'Claude 페이지에 코드가 표시되면 여기에 붙여넣으세요',
    'account.loginTimeout': '로그인 시간이 지났습니다. 다시 시작하세요.',
    'account.codexStartFailed': '로그인되어 있지만 Codex 실행을 확인하지 못했습니다. Codex 설정을 확인한 뒤 새로고침하세요.',
    'account.cliStartFailed': '설치된 CLI를 실행하지 못했습니다. 설치 안내에 따라 CLI를 확인한 뒤 새로고침하세요.',
    'account.cliPathFailed': '설정된 CLI 경로에서 실행 파일을 찾지 못했습니다. 경로를 확인하세요.',
    'account.deviceLogin': '기기 코드로 로그인',
    'account.reconnect': '다시 로그인',
    'account.late': '확인 늦어짐',
    'account.lateKnown': '확인이 늦어지고 있습니다. 자동으로 다시 확인하는 동안 마지막으로 확인한 상태를 보여 줍니다.',
    'account.lateUnknown': '확인이 늦어지고 있습니다. 잠시 뒤 자동으로 다시 확인합니다.',
    'account.lateStoppedKnown': '응답이 늦어 지금 상태를 확인하지 못했습니다. 마지막으로 확인한 상태를 보여 줍니다.',
    'account.lateStopped': '응답이 늦어 상태를 확인하지 못했습니다.',
    'account.lateUnchecked': '확인하지 못함',
    'account.lateAgain': '다시 확인',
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
    'billing.unset': '설정 안 함',
    'billing.setBtn': '결제일 설정',
    'billing.editBtn': '수정',
    'billing.portalBtn': '결제 관리',
    'billing.mode': '결제일 종류',
    'billing.modeMonthly': '매월 결제일',
    'billing.modeDate': '만료 날짜',
    'billing.dayPlaceholder': '매월 1~31일',
    'billing.note': '메모',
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
    'preview.urlPlaceholder': '예: localhost:3000',
    'preview.go': '열기',
    'preview.reload': '새로고침',
    'preview.external': '새 창',
    'preview.desktop': '데스크톱',
    'preview.mobile': '모바일 390px',
    'preview.empty': '개발 서버의 주소나 포트 번호를 입력하면 대화 옆에서 화면을 볼 수 있습니다.',
    'preview.activePorts': '실행 중:',
    'preview.onlyLocal': 'http://localhost 또는 http://127.0.0.1로 시작하는 주소만 여기에 표시할 수 있습니다.',
    'preview.loading': '여는 중: {url}',
    'preview.loaded': '{url} · 화면이 나오지 않으면 서버가 켜져 있는지 확인하거나 새 창으로 여세요.',
    'preview.modeLive': '에이전트 화면',
    'preview.modeInteractive': '직접 조작',
    'preview.autoOpen': '자동 열기',
    'preview.autoOpenTitle': '에이전트가 브라우저를 쓰거나 개발 서버를 켜면 이 탭을 엽니다',
    'preview.liveEmpty': '에이전트가 브라우저로 화면을 열면 여기에 바로 보입니다.',
    'preview.liveHandoff': '직접 열기',
    'preview.resizerTitle': '드래그하여 너비 조절 · 더블클릭으로 기본 크기 복원',
    'time.justNow': '방금',
    'time.minsAgo': '{n}분',
    'time.hoursAgo': '{n}시간',
    'time.yesterday': '어제',
    'time.daysAgo': '{n}일',
    'dialog.cancel': '취소',
    'dialog.save': '저장',
    'dialog.settings': '세션 설정',
    'dialog.deleteSession': '세션 삭제',
  },
  en: {
    'sidebar.newSession': 'New session',
    'sidebar.projects': 'Projects',
    'sidebar.search': 'Search',
    'sidebar.engines': 'Agents',
    'sidebar.generalGroup': 'General sessions',
    'theme.system': 'System',
    'theme.light': 'Light',
    'theme.dark': 'Dark',
    'header.coordinator': 'Coordinator',
    'header.decisions': 'Decision log',
    'header.reputation': 'Results by model',
    'header.usage': 'Agents and usage',
    'header.search': 'Search',
    'header.settings': 'Session settings',
    'header.terminal': 'Terminal',
    'header.inspectorToggle': 'Toggle work panel',
    'tab.tasks': 'Tasks',
    'tab.history': 'Runs',
    'tab.code': 'Code',
    'tab.preview': 'Preview',
    'tab.team': 'Team',
    'composer.startTitle': 'What would you like to do?',
    'composer.startHint': 'Ask a question or describe the result you want. For larger tasks, Quorum plans the steps, carries them out and checks the result.',
    'composer.shortcuts': '@ to mention an agent · / for commands',
    'composer.commands': 'Commands',
    'composer.readOnly': 'Read only',
    'hub.connection': 'Agents and usage',
    'hub.mcp': 'Connections (MCP)',
    'hub.remote': 'Remote access',
    'hub.projects': 'Projects',
    'hub.storage': 'Backup',
    'connection.refresh': 'Refresh',
    'settings.title': 'Settings',
    'settings.display': 'Display',
    'settings.notify': 'Notifications',
    'settings.metrics': 'Run statistics',
    'settings.theme': 'Theme',
    'settings.language': 'Language',
    'settings.notifyDesktop': 'Desktop notifications',
    'settings.notifySound': 'Sound',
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
    'account.updateReady': 'A new version of {product} ({version}) is available. You have {current}. New models may appear in the list after you update.',
    'account.updateTerminal': '{command} in your terminal is updated to the same version.',
    'account.updateLocal': 'You can update on the Mac that runs Quorum.',
    'account.update': 'Update',
    'account.updating': 'Updating…',
    'account.updatingWait': 'Installing the new version of {product}. This can take up to 3 minutes.',
    'account.updated': '{product} was updated to version {version}. Look for new models in the list on the Team tab.',
    'account.updateModels': '{product} is an older version, so new models may be missing from this list.',
    'account.updateShow': 'Update in settings',
    'account.terminalLogin': 'Terminal sign-in command',
    'account.localLogin': 'Sign in through Quorum on this Mac.',
    'account.claudeCode': 'If Claude shows an authorization code, paste it here',
    'account.loginTimeout': 'Sign-in timed out. Start again.',
    'account.codexStartFailed': 'Codex is signed in but could not start. Check its configuration and refresh.',
    'account.cliStartFailed': 'The installed CLI could not start. Check its installation and refresh.',
    'account.cliPathFailed': 'The configured CLI path does not point to an executable. Check the path.',
    'account.deviceLogin': 'Sign in with a device code',
    'account.reconnect': 'Sign in again',
    'account.late': 'Check delayed',
    'account.lateKnown': 'The check is taking longer than usual. This is the last known status while Quorum checks again.',
    'account.lateUnknown': 'The check is taking longer than usual. Quorum will check again shortly.',
    'account.lateStoppedKnown': 'The status could not be checked in time. This is the last known status.',
    'account.lateStopped': 'The status could not be checked in time.',
    'account.lateUnchecked': 'Not checked',
    'account.lateAgain': 'Check again',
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
    'billing.unset': 'Not set',
    'billing.setBtn': 'Set billing date',
    'billing.editBtn': 'Edit',
    'billing.portalBtn': 'Manage billing',
    'billing.mode': 'Kind of date',
    'billing.modeMonthly': 'Monthly day',
    'billing.modeDate': 'Expiry date',
    'billing.dayPlaceholder': 'Day 1–31',
    'billing.note': 'Note',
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
    'preview.urlPlaceholder': 'e.g. localhost:3000',
    'preview.go': 'Open',
    'preview.reload': 'Reload',
    'preview.external': 'New tab',
    'preview.desktop': 'Desktop',
    'preview.mobile': 'Mobile 390px',
    'preview.empty': 'Enter a localhost dev server URL or port to preview your running app side-by-side with chat.',
    'preview.activePorts': 'Running:',
    'preview.onlyLocal': 'Only addresses that start with http://localhost or http://127.0.0.1 can be shown here.',
    'preview.loading': 'Opening {url}',
    'preview.loaded': '{url} · If nothing shows, check that the server is running or open it in a new tab.',
    'preview.modeLive': 'Agent screen',
    'preview.modeInteractive': 'Interactive',
    'preview.autoOpen': 'Auto-open',
    'preview.autoOpenTitle': 'Opens this tab when an agent uses the browser or starts a dev server',
    'preview.liveEmpty': 'When an agent opens a page in the browser, it appears here.',
    'preview.liveHandoff': 'Open interactive',
    'preview.resizerTitle': 'Drag to resize · Double-click to reset',
    'time.justNow': 'now',
    'time.minsAgo': '{n}m',
    'time.hoursAgo': '{n}h',
    'time.yesterday': '1d',
    'time.daysAgo': '{n}d',
    'dialog.cancel': 'Cancel',
    'dialog.save': 'Save',
    'dialog.settings': 'Session settings',
    'dialog.deleteSession': 'Delete session',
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

export function applyI18n(root = globalThis.document) {
  if (!root) return getActiveLocale();
  const choice = savedLocale();
  const lang = resolveLocale(choice);
  if (root.documentElement) root.documentElement.lang = lang;
  for (const el of root.querySelectorAll('[data-i18n]')) {
    el.textContent = t(el.dataset.i18n, {}, choice);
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
