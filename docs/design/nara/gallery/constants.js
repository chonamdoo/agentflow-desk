const urlParams = new URLSearchParams(window.naraParams || location.search);
document.documentElement.dataset.surface = urlParams.get("phone") || (urlParams.has("web") ? "desktop-web" : "mac");
const flowExample = NaraFlows.resolve(urlParams);
const conversationExample = flowExample && !flowExample.sample.settings && !flowExample.sample.step;
const currentScreen = urlParams.get("screen") || "chat";
const isLightTheme = urlParams.get("theme") === "light";
document.documentElement.classList.toggle("light", isLightTheme);
document.documentElement.classList.toggle("dark", !isLightTheme);
document.documentElement.dataset.theme = isLightTheme ? "light" : "dark";
const isFullMode = urlParams.get("mode") === "full";
const providerNames = ["Codex", "Claude", "Antigravity", "Grok Build"];
const cliVersions = ["0.180.0", "2.1.358", "1.6.5", "2.0.30"];
const defaultBots = [
  ["한결", ik, "코드 작성과 테스트"],
  ["보리", lx, "코드 리뷰"],
  ["하루", cm, "회의 기록과 요약"],
];
const defaultProjects = ["agentflow-desk", "nara-mobile", "studio-web"];
const defaultConversations = [
  [conversationExample ? flowExample.flow.subject || "고객 의견 정리" : urlParams.has("teamCase") ? TeamWork.topic(urlParams.get("teamCase"))[0] : "대화 검색 속도 개선", "설정 화면 정리", "배포 전 확인 목록"],
  ["휴대폰 연결 흐름", "푸시 알림 점검"],
  ["메인 화면 문구 검토"],
];
const settingsGroups = [
  [
    "나",
    ["updates", "업데이트", m0],
    ["look", "화면과 언어", wm],
    ["noti", "알림", Sm],
    ["privacy", "개인정보와 기기 권한", ox],
    ["voice", "말하기", fx],
    ["keys", "단축키", Nm],
  ],
  [
    "일하기",
    ["accounts", "프로바이더와 계정", HI],
    ["models", "모델", Mu],
    ["safety", "권한과 안전", ox],
    ["conversation", "대화", rm],
    ["jobs", "작업 흐름", Rk],
    ["schedule", "예약", Tu],
    ["review", "코드 리뷰", am],
  ],
  ["연결", ["links", "연결", kk], ["bots", "봇 관리", No], ["devices", "휴대폰과 기기", Yc]],
  ["기타", ["server", "서버와 기기", Su], ["about", "정보", L0]],
];
const settingsItems = settingsGroups.flatMap((l) => l.slice(1));
const joinClasses = (...l) => l.filter(Boolean).join(" ");
const formatNumber = (l) => l.toLocaleString("ko-KR");
const replaceAt = (l, i, r) => l.map((c, u) => (i === u ? r : c));
const defaultThreadTitle = defaultConversations[0][0];
const providerModels = [
  ["GPT-6.3 Astra", "GPT-6.3", "GPT-6.2 Mini"],
  ["Opus 5.6", "Sonnet 5.6", "Haiku 5.6"],
  ["Gemini 4 Neon", "Gemini 4 Flash", "Gemini 4 Pro"],
  ["Grok 5", "Grok 5 Fast"],
];
const initialQuotas = [
  [
    ["개인", "Pro", currentScreen === "limitSwitch" ? 0 : 72, "5시간", "1시간 42분", 0],
    ["업무", "Pro", 48, "주간", "3일 6시간", currentScreen === "limitSwitch" ? 0 : 1],
  ],
  [
    ["개인", "Max", 86, "5시간", "3시간 8분", 0],
    [
      "업무",
      "Pro",
      urlParams.has("warning") || currentScreen === "warn" || currentScreen === "warning" ? 12 : 32,
      "주간",
      "내일 오전 9시",
      0,
    ],
  ],
  [
    ["개인", "Pro", 61, "일일", "내일 0시", 0],
    ["연구", "Pro", 93, "일일", "내일 0시", 1],
  ],
  [
    ["개인", "구독", 53, "주간", "2일 4시간", 0],
    ["개발", "구독", 78, "주간", "3일 1시간", 0],
  ],
];
const themeLabels = ["어둡게", "밝게"];
const connectionTabs = ["도구 MCP", "메신저와 이메일", "외부 봇"];
const connectionsList = [
  [
    ["파일 시스템", Nu, "프로젝트 폴더 2개", "파일 읽기와 쓰기"],
    ["GitHub", km, "저장소 3개", "이슈와 PR 관리"],
    ["Notion", sk, "페이지 5개", "페이지 읽기"],
    ["브라우저", wu, "현재 창", "화면 확인"],
  ],
  [
    ["Gmail", "gmail", "hello@example.com", "메일 읽기와 검색"],
    ["Slack", "slack", "Nara 팀", "채널 읽기"],
    ["Telegram", Ak, "작업 알림", "대화 읽기"],
    ["IMAP 메일", fk, "team@example.com", "메일 읽기"],
  ],
  [
    ["리서치 봇", No, "주간 회의", "자료 조사"],
    ["번역 봇", No, "해외 소식", "문서 번역"],
    ["기록 봇", No, "개발 회의", "대화 요약"],
  ],
];
