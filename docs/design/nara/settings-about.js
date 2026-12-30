(() => {
  const CSS_HREF = "settings-about.css";
  const LOGO_SRC = "../../../design/ui/agentflow/icons/web/favicon.svg";
  const REVIEW_KEYS = new Set(["aboutVersions", "aboutHelp"]);
  const SEARCH_KEYWORDS = "정보 버전 오픈소스 고지 라이선스 개인정보 진단 도움말 기타 about notices";

  const ensureStylesheet = () => {
    const existing = [...document.querySelectorAll('link[rel="stylesheet"]')].some(link => {
      const href = link.getAttribute("href") || "";
      return href === CSS_HREF || href.endsWith(`/${CSS_HREF}`);
    });
    if (existing) return;
    const link = document.createElement("link");
    link.rel = "stylesheet";
    link.href = CSS_HREF;
    const firstStyle = document.head.querySelector("style");
    if (firstStyle) document.head.insertBefore(link, firstStyle);
    else document.head.append(link);
  };

  const params = new URLSearchParams(window.naraParams || location.search);
  const rawScreen = params.get("screen") || "";
  const rawReview = params.get("settingsReview") || "";
  const entryKey = REVIEW_KEYS.has(rawReview)
    ? rawReview
    : REVIEW_KEYS.has(rawScreen)
      ? rawScreen
      : "";
  const phoneKind = params.get("phone") || "";
  const isPhone = Boolean(phoneKind);
  const isWeb = params.get("web") === "1" || phoneKind === "web";
  const platform = isWeb
    ? "web"
    : phoneKind === "ios"
      ? "ios"
      : phoneKind === "android"
        ? "android"
        : "mac";

  const esc = value =>
    String(value ?? "").replace(/[&<>"]/g, ch => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[ch]));

  const getIcon = (name, size = 18) =>
    typeof NaraIcons !== "undefined" && typeof NaraIcons.icon === "function"
      ? NaraIcons.icon(name, size)
      : "";

  const NOTICE_SAMPLE = [
    { group: "상위 고지", name: "CodeDen Upstream Notice", version: "2026", license: "MIT", note: "Copyright (c) 2026 Leon van Zyl" },
    { group: "상위 고지", name: "agentFlow Core Notice", version: "2026", license: "MIT", note: "Copyright (c) 2026 조남두" },
    { group: "추가 고지", name: "CopilotKit/openbot", version: "v1.2.0", license: "MIT", note: "THIRD_PARTY_NOTICES.md 발췌" },
    { group: "JS / Node (972 중 발췌)", name: "@babel/core", version: "7.29.13", license: "MIT", note: "app/THIRD_PARTY_NOTICES.txt:62" },
    { group: "JS / Node (972 중 발췌)", name: "@tanstack/react-router", version: "1.170.46", license: "MIT", note: "app/THIRD_PARTY_NOTICES.txt" },
    { group: "JS / Node (972 중 발췌)", name: "lucide-react", version: "1.70.0", license: "ISC", note: "app/THIRD_PARTY_NOTICES.txt" },
    { group: "JS / Node (972 중 발췌)", name: "react", version: "19.3.1", license: "MIT", note: "app/THIRD_PARTY_NOTICES.txt" },
    { group: "JS / Node (972 중 발췌)", name: "vite", version: "8.3.6", license: "MIT", note: "app/THIRD_PARTY_NOTICES.txt" },
    { group: "Rust (43 중 발췌)", name: "serde", version: "1.0.229", license: "MIT OR Apache-2.0", note: "app/THIRD_PARTY_NOTICES.txt" },
    { group: "Rust (43 중 발췌)", name: "syn", version: "2.0.119", license: "MIT OR Apache-2.0", note: "app/THIRD_PARTY_NOTICES.txt:1065" },
    { group: "Rust (43 중 발췌)", name: "thiserror", version: "2.0.21", license: "MIT OR Apache-2.0", note: "app/THIRD_PARTY_NOTICES.txt:1067" },
    { group: "Rust (43 중 발췌)", name: "unicode-ident", version: "1.0.27", license: "(MIT OR Apache-2.0) AND Unicode-3.0", note: "app/THIRD_PARTY_NOTICES.txt:1070" },
    { group: "Rust (43 중 발췌)", name: "yaml-rust2", version: "0.10.4", license: "MIT OR Apache-2.0", note: "app/THIRD_PARTY_NOTICES.txt:1073" },
    { group: "Rust (43 중 발췌)", name: "zmij", version: "1.0.23", license: "MIT", note: "app/THIRD_PARTY_NOTICES.txt:1074" },
  ];

  const INITIAL_REQUESTS = [
    { id: "req-1", device: "내 iPhone (예시)", scope: "읽기 + 승인 (mobile:standard)", expires: "10분 후 만료 (05:03)" },
    { id: "req-2", device: "태블릿 브라우저 (예시)", scope: "읽기 전용 (mobile:readonly)", expires: "4분 후 만료 (04:57)" },
  ];

  const SCENARIOS = {
    normal: {
      label: "정상 일치",
      readOnly: false,
      offline: false,
      banner: null,
      macApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:40", state: "ok", badge: "설치된 Mac 앱", detail: "Contents/Info.plist 기준 (예시)" },
      iosApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:40", state: "ok", badge: "설치된 iOS 앱", detail: "iOS Info.plist 기준 (예시)" },
      androidApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:40", state: "ok", badge: "설치된 Android 앱", detail: "Android BuildConfig 기준 (예시)" },
      webBundle: { ver: "0.0.0", checked: "2026-12-31 04:40", state: "ok", badge: "웹 번들", detail: "빌드 상수 기준 (예시)" },
      server: { ver: "0.7.14", checked: "2026-12-31 04:40", state: "ok", badge: "연결됨", detail: "현재 연결된 서버 응답 기준 (예시)" },
      clis: [
        { name: "af 작업 도구", ver: "0.7.14", checked: "2026-12-31 04:40", state: "ok", badge: "설치됨", detail: "tools.lock.json 기준 (예시)" },
        { name: "Claude CLI", ver: "2.4.0", checked: "2026-12-31 04:38", state: "ok", badge: "확인됨", detail: "실행 경로에서 버전 응답 확인 (예시)" },
        { name: "Codex CLI", ver: "0.92.1", checked: "2026-12-31 04:38", state: "ok", badge: "확인됨", detail: "실행 경로에서 버전 응답 확인 (예시)" },
      ],
      notice: {
        state: "ok",
        bundledVer: "0.7.14 (6)",
        macPath: "Contents/Resources/THIRD_PARTY_NOTICES.txt",
        iosPath: "iOS 앱 번들 내 THIRD_PARTY_NOTICES.txt (수록 경로 예시)",
        androidPath: "Android 앱 assets/THIRD_PARTY_NOTICES.txt (수록 경로 예시)",
        webPath: "app/THIRD_PARTY_NOTICES.txt (정적 공개 경로 미연결)",
      },
      setupSaved: "언어: 한국어 · 테마: 다크 · 기본 권한: 먼저 묻기",
    },
    split: {
      label: "버전 분리·미설치",
      readOnly: false,
      offline: false,
      banner: { kind: "warn", title: "앱과 서버 버전이 달라요", sub: "설치된 앱 빌드와 연결된 서버 버전을 따로 표시해요. 확인하지 못한 도구는 최신으로 표시하지 않아요." },
      macApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:42", state: "warn", badge: "업데이트 있음", detail: "서버보다 이전 빌드 (예시)" },
      iosApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:42", state: "warn", badge: "업데이트 있음", detail: "서버보다 이전 iOS 빌드 (예시)" },
      androidApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:42", state: "warn", badge: "업데이트 있음", detail: "서버보다 이전 Android 빌드 (예시)" },
      webBundle: { ver: "0.0.0", checked: "2026-12-31 04:42", state: "info", badge: "웹 번들", detail: "서버 버전 0.7.15를 우선 표시해요 (예시)" },
      server: { ver: "0.7.15", checked: "2026-12-31 04:42", state: "ok", badge: "연결됨", detail: "현재 연결된 서버 기준 (예시)" },
      clis: [
        { name: "af 작업 도구", ver: "0.7.14", checked: "2026-12-31 04:42", state: "ok", badge: "설치됨", detail: "서버와 별도로 관리되는 도구 (예시)" },
        { name: "Claude CLI", ver: "—", checked: "2026-12-31 04:41", state: "bad", badge: "확인 실패", detail: "버전 조회 시간 초과 · 최신 여부 미확인 (예시)" },
        { name: "Codex CLI", ver: "미설치", checked: "2026-12-31 04:41", state: "neutral", badge: "미설치", detail: "이 컴퓨터에 실행 파일이 없어요. 설치 도움말만 제공해요." },
      ],
      notice: {
        state: "ok",
        bundledVer: "0.7.14 (6)",
        macPath: "Contents/Resources/THIRD_PARTY_NOTICES.txt",
        iosPath: "iOS 앱 번들 내 THIRD_PARTY_NOTICES.txt (수록 경로 예시)",
        androidPath: "Android 앱 assets/THIRD_PARTY_NOTICES.txt (수록 경로 예시)",
        webPath: "app/THIRD_PARTY_NOTICES.txt (정적 공개 경로 미연결)",
      },
      setupSaved: "언어: 한국어 · 테마: 다크 · 기본 권한: 먼저 묻기",
    },
    offline: {
      label: "오프라인·서버 교체",
      readOnly: false,
      offline: true,
      banner: { kind: "bad", title: "연결이 끊겨 버전을 확인하지 못했어요", sub: "서버가 교체되어 이전 서버의 확인 결과는 재사용하지 않아요. 최신 상태로 표시하지 않아요." },
      macApp: { ver: "0.7.14 (6)", checked: "로컬 읽기 성공", state: "ok", badge: "설치된 Mac 앱", detail: "Contents/Info.plist에서 확인 (예시)" },
      iosApp: { ver: "0.7.14 (6)", checked: "로컬 읽기 성공", state: "ok", badge: "설치된 iOS 앱", detail: "iOS 앱 번들에서 확인 (예시)" },
      androidApp: { ver: "0.7.14 (6)", checked: "로컬 읽기 성공", state: "ok", badge: "설치된 Android 앱", detail: "Android 패키지에서 확인 (예시)" },
      webBundle: { ver: "0.0.0", checked: "로컬 번들", state: "neutral", badge: "웹 번들", detail: "브라우저에 로드된 번들 상수 (예시)" },
      server: { ver: "확인 불가", checked: "마지막 확인 실패 · 04:45", state: "bad", badge: "오프라인", detail: "이전 서버(0.7.14) 결과는 표시하지 않아요 (예시)" },
      clis: [
        { name: "af 작업 도구", ver: "확인 불가", checked: "서버 연결 후 확인", state: "neutral", badge: "확인 불가", detail: "오프라인에서는 실행 도구 상태를 단정하지 않아요." },
        { name: "Claude CLI", ver: "확인 불가", checked: "04:45 실패", state: "bad", badge: "확인 실패", detail: "연결 복구 후 다시 확인해 주세요." },
        { name: "Codex CLI", ver: "확인 불가", checked: "서버 연결 후 확인", state: "neutral", badge: "확인 불가", detail: "설치 상태를 모르면 도움말과 확인 불가 상태만 제공해요." },
      ],
      notice: {
        state: "ok",
        bundledVer: "0.7.14 (6)",
        macPath: "Contents/Resources/THIRD_PARTY_NOTICES.txt",
        iosPath: "iOS 앱 번들 내 THIRD_PARTY_NOTICES.txt (오프라인 읽기 가능)",
        androidPath: "Android 앱 assets/THIRD_PARTY_NOTICES.txt (오프라인 읽기 가능)",
        webPath: "app/THIRD_PARTY_NOTICES.txt (정적 공개 경로 미연결 · 오프라인 파일 필요)",
      },
      setupSaved: "언어: 한국어 · 테마: 다크 · 기본 권한: 먼저 묻기",
    },
    readonly: {
      label: "읽기 전용",
      readOnly: true,
      offline: false,
      banner: { kind: "info", title: "읽기 전용 기기로 보고 있어요", sub: "버전·고지·진단 미리보기는 열 수 있어요. 휴대폰 연결 발급·업데이트 변경·기기 승인은 잠겨 있어요." },
      macApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:40", state: "ok", badge: "설치된 Mac 앱", detail: "소유자 기기에서 설치 관리 (예시)" },
      iosApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:40", state: "ok", badge: "설치된 iOS 앱", detail: "읽기 전용 기기 (예시)" },
      androidApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:40", state: "ok", badge: "설치된 Android 앱", detail: "읽기 전용 기기 (예시)" },
      webBundle: { ver: "0.0.0", checked: "2026-12-31 04:40", state: "ok", badge: "웹 번들", detail: "읽기 전용 세션 (예시)" },
      server: { ver: "0.7.14", checked: "2026-12-31 04:40", state: "ok", badge: "연결됨", detail: "읽기 전용 권한 (예시)" },
      clis: [
        { name: "af 작업 도구", ver: "0.7.14", checked: "2026-12-31 04:40", state: "ok", badge: "설치됨", detail: "조회 전용 (예시)" },
        { name: "Claude CLI", ver: "2.4.0", checked: "2026-12-31 04:40", state: "ok", badge: "확인됨", detail: "조회 전용 (예시)" },
        { name: "Codex CLI", ver: "미설치", checked: "2026-12-31 04:40", state: "neutral", badge: "미설치", detail: "설치 권한 없음" },
      ],
      notice: {
        state: "ok",
        bundledVer: "0.7.14 (6)",
        macPath: "Contents/Resources/THIRD_PARTY_NOTICES.txt",
        iosPath: "iOS 앱 번들 내 THIRD_PARTY_NOTICES.txt (수록 경로 예시)",
        androidPath: "Android 앱 assets/THIRD_PARTY_NOTICES.txt (수록 경로 예시)",
        webPath: "app/THIRD_PARTY_NOTICES.txt (정적 공개 경로 미연결)",
      },
      setupSaved: "언어: 한국어 · 테마: 다크 · 읽기 전용",
    },
    notice_missing: {
      label: "고지 파일 없음",
      readOnly: false,
      offline: false,
      banner: { kind: "bad", title: "이 배포본의 오픈소스 고지 파일을 찾지 못했어요", sub: "파일 누락은 정상 완료나 최신 상태로 처리하지 않아요. 배포 산출물을 다시 확인해야 해요." },
      macApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:40", state: "ok", badge: "설치된 Mac 앱", detail: "Contents/Info.plist 기준 (예시)" },
      iosApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:40", state: "ok", badge: "설치된 iOS 앱", detail: "iOS Info.plist 기준 (예시)" },
      androidApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:40", state: "ok", badge: "설치된 Android 앱", detail: "Android BuildConfig 기준 (예시)" },
      webBundle: { ver: "0.0.0", checked: "2026-12-31 04:40", state: "ok", badge: "웹 번들", detail: "빌드 상수 기준 (예시)" },
      server: { ver: "0.7.14", checked: "2026-12-31 04:40", state: "ok", badge: "연결됨", detail: "연결된 서버 응답 기준 (예시)" },
      clis: [
        { name: "af 작업 도구", ver: "0.7.14", checked: "2026-12-31 04:40", state: "ok", badge: "설치됨", detail: "tools.lock.json 기준 (예시)" },
      ],
      notice: {
        state: "missing",
        bundledVer: "—",
        webVer: "—",
        macPath: "Contents/Resources/THIRD_PARTY_NOTICES.txt (없음)",
        iosPath: "iOS 앱 번들 내 THIRD_PARTY_NOTICES.txt (없음)",
        androidPath: "Android 앱 assets/THIRD_PARTY_NOTICES.txt (없음)",
        webPath: "/THIRD_PARTY_NOTICES.txt (404 · 정적 공개 경로 미연결)",
      },
      setupSaved: "언어: 한국어 · 테마: 다크 · 기본 권한: 먼저 묻기",
    },
    notice_unsupported: {
      label: "미지원",
      readOnly: false,
      offline: false,
      banner: { kind: "warn", title: "현재 환경에서는 수록 고지를 바로 열 수 없어요", sub: "파일 누락이 아니라 실행 환경이 고지 파일 열기를 아직 지원하지 않는 상태예요." },
      macApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:40", state: "ok", badge: "로컬 빌드", detail: "번들 리소스 없는 개발 빌드 (예시)" },
      iosApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:40", state: "ok", badge: "개발 빌드", detail: "iOS 개발 빌드 · 수록 고지 열기 미연결 (예시)" },
      androidApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:40", state: "ok", badge: "개발 빌드", detail: "Android 개발 빌드 · 수록 고지 열기 미연결 (예시)" },
      webBundle: { ver: "0.0.0", checked: "2026-12-31 04:40", state: "ok", badge: "웹 번들", detail: "정적 공개 경로 미연결 상태 (실제 현황)" },
      server: { ver: "0.7.14", checked: "2026-12-31 04:40", state: "ok", badge: "연결됨", detail: "연결된 서버 응답 기준 (예시)" },
      clis: [
        { name: "af 작업 도구", ver: "0.7.14", checked: "2026-12-31 04:40", state: "ok", badge: "설치됨", detail: "tools.lock.json 기준 (예시)" },
      ],
      notice: {
        state: "unsupported",
        bundledVer: "미확인",
        webVer: "미확인",
        macPath: "개발 빌드에서는 앱 번들 리소스가 없을 수 있어요",
        iosPath: "현재 iOS 앱에 수록 고지 열기 경로가 연결되지 않았어요",
        androidPath: "현재 Android 앱에 수록 고지 열기 경로가 연결되지 않았어요",
        webPath: "현재 app/apps/web/public/ 및 server static 경로에 고지 파일 없음",
      },
      setupSaved: "언어: 한국어 · 테마: 다크 · 기본 권한: 먼저 묻기",
    },
    notice_mismatch: {
      label: "고지 버전 불일치",
      readOnly: false,
      offline: false,
      banner: { kind: "bad", title: "고지 파일의 버전이 현재 배포본과 달라요", sub: "이전 버전 고지를 현재 버전 고지처럼 표시하지 않아요. 재배포 전 산출물을 대조해야 해요." },
      macApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:40", state: "ok", badge: "설치된 Mac 앱", detail: "Contents/Info.plist 기준 (예시)" },
      iosApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:40", state: "ok", badge: "설치된 iOS 앱", detail: "iOS Info.plist 기준 (예시)" },
      androidApp: { ver: "0.7.14 (6)", checked: "2026-12-31 04:40", state: "ok", badge: "설치된 Android 앱", detail: "Android BuildConfig 기준 (예시)" },
      webBundle: { ver: "0.0.0", checked: "2026-12-31 04:40", state: "ok", badge: "웹 번들", detail: "서버 0.7.14 기준 (예시)" },
      server: { ver: "0.7.14", checked: "2026-12-31 04:40", state: "ok", badge: "연결됨", detail: "연결된 서버 응답 기준 (예시)" },
      clis: [
        { name: "af 작업 도구", ver: "0.7.14", checked: "2026-12-31 04:40", state: "ok", badge: "설치됨", detail: "tools.lock.json 기준 (예시)" },
      ],
      notice: {
        state: "mismatch",
        bundledVer: "0.7.12 (4)",
        webVer: "0.7.12",
        macPath: "Contents/Resources/THIRD_PARTY_NOTICES.txt (0.7.12)",
        iosPath: "iOS 앱 번들 내 THIRD_PARTY_NOTICES.txt (0.7.12)",
        androidPath: "Android 앱 assets/THIRD_PARTY_NOTICES.txt (0.7.12)",
        webPath: "app/THIRD_PARTY_NOTICES.txt (0.7.12 이전 생성본 · 정적 공개 경로 미연결)",
      },
      setupSaved: "언어: 한국어 · 테마: 다크 · 기본 권한: 먼저 묻기",
    },
  };

  const HEADINGS = {
    about: "정보",
    notices: "오픈소스 고지",
    pairing: "휴대폰 연결",
    setup: "초기 설정",
    privacy: "개인정보와 기기 권한",
    safety: "안전·진단",
  };

  const resolveInitialScenario = () => {
    const requested = params.get("scenario") || "";
    if (Object.hasOwn(SCENARIOS, requested)) return requested;
    if (params.get("readOnly") === "1") return "readonly";
    if (params.get("state") === "edge") return entryKey === "aboutHelp" ? "notice_mismatch" : "split";
    return "normal";
  };

  const resolveInitialView = scenarioKey => {
    const requested = params.get("view") || "";
    if (Object.hasOwn(HEADINGS, requested)) return requested;
    if (scenarioKey.startsWith("notice_")) return "notices";
    return entryKey === "aboutHelp" ? "notices" : "about";
  };

  const initialScenario = resolveInitialScenario();
  const state = {
    active: Boolean(entryKey),
    platform,
    scenario: initialScenario,
    view: resolveInitialView(initialScenario),
    returnFocusId: "",
    noticeQuery: "",
    noticeMode: "list",
    diagOpen: false,
    diagConfirm: false,
    diagStatus: "",
    actionLog: "정보 화면을 열었습니다. 실제 설치·업데이트·권한 변경·외부 전송은 0건입니다.",
    pendingRequests: INITIAL_REQUESTS.map(req => ({ ...req })),
  };

  let panelEl = null;
  let savedReactHeading = "";
  let savedPhoneHeading = "";
  let dimmedReactNavBtn = null;
  let autoOpenTried = false;
  let dialogSeenOnce = false;
  let syncing = false;
  let observer = null;

  const getPlatformMeta = sc => {
    if (state.platform === "web") {
      return {
        isWeb: true,
        heroBadge: "웹 · 서버 우선",
        appLabel: "웹 번들",
        appItem: sc.webBundle,
        primaryVer: `서버 ${sc.server.ver}`,
        secondaryVer: `웹 번들 ${sc.webBundle.ver}`,
        noticePath: sc.notice.webPath,
        bundleKind: "웹 정적 공개 경로",
        permSection: "브라우저 권한 (예시)",
        osPermSub: "웹에서는 화면 기록·손쉬운 사용 등을 조회하거나 바꿀 수 없어요.",
        osPermPill: "브라우저 미지원",
        osPermTone: "",
        safetyNote: "웹은 /incidents(안전·진단)와 진단 섹션으로 이동합니다. 장애 보고나 복구 실행은 여기서 하지 않습니다.",
      };
    }
    if (state.platform === "ios") {
      return {
        isWeb: false,
        heroBadge: "iPhone 기준",
        appLabel: "iOS 앱",
        appItem: sc.iosApp,
        primaryVer: `iOS 앱 ${sc.iosApp.ver}`,
        secondaryVer: `연결 서버 ${sc.server.ver}`,
        noticePath: sc.notice.iosPath,
        bundleKind: "iOS 앱 번들",
        permSection: "iPhone 권한 (예시)",
        osPermSub: "알림·카메라·마이크 권한은 iOS 설정 앱에서 확인해요.",
        osPermPill: "iOS 설정에서 확인",
        osPermTone: "info",
        safetyNote: "연결·실행 장애 기록과 문제 해결 정보를 확인하는 기존 안전·진단 경로 미리보기입니다. 장애 보고나 복구 실행은 여기서 하지 않습니다.",
      };
    }
    if (state.platform === "android") {
      return {
        isWeb: false,
        heroBadge: "Android 기준",
        appLabel: "Android 앱",
        appItem: sc.androidApp,
        primaryVer: `Android 앱 ${sc.androidApp.ver}`,
        secondaryVer: `연결 서버 ${sc.server.ver}`,
        noticePath: sc.notice.androidPath,
        bundleKind: "Android 앱 패키지",
        permSection: "Android 권한 (예시)",
        osPermSub: "알림·카메라·마이크 권한은 Android 앱 설정에서 확인해요.",
        osPermPill: "Android 설정에서 확인",
        osPermTone: "info",
        safetyNote: "연결·실행 장애 기록과 문제 해결 정보를 확인하는 기존 안전·진단 경로 미리보기입니다. 장애 보고나 복구 실행은 여기서 하지 않습니다.",
      };
    }
    return {
      isWeb: false,
      heroBadge: "Mac 기준",
      appLabel: "Mac 앱",
      appItem: sc.macApp,
      primaryVer: `앱 ${sc.macApp.ver}`,
      secondaryVer: `연결 서버 ${sc.server.ver}`,
      noticePath: sc.notice.macPath,
      bundleKind: "Mac 번들",
      permSection: "기기 권한 (예시)",
      osPermSub: "화면 기록·손쉬운 사용 등은 Mac 시스템 설정에서 확인해요.",
      osPermPill: "Mac 설정에서 확인",
      osPermTone: "info",
      safetyNote: "연결·실행 장애 기록과 문제 해결 정보를 확인하는 기존 안전·진단 경로 미리보기입니다. 장애 보고나 복구 실행은 여기서 하지 않습니다.",
    };
  };

  const pill = (label, tone = "") =>
    `<span class="naraAboutPill"${tone ? ` data-tone="${esc(tone)}"` : ""}>${esc(label)}</span>`;

  const leadIcon = (name, cls = "") =>
    `<i class="ld${cls ? ` ${esc(cls)}` : ""}">${getIcon(name, 18)}</i>`;

  const noteBox = (kind, title, sub, action = "") => {
    if (kind !== "warn" && typeof NaraParts !== "undefined" && typeof NaraParts.note === "function") {
      return NaraParts.note({ title, sub, kind, action });
    }
    const icName = kind === "bad" || kind === "warn" ? "warn" : kind === "ok" ? "ok" : "info";
    const icCls = kind === "bad" ? "bad" : kind === "warn" ? "warn" : kind === "ok" ? "ok" : "";
    const role = kind === "bad" ? "alert" : "status";
    return `<div class="note0 ${esc(kind)}" role="${role}">${leadIcon(icName, icCls)}<div><b>${esc(title)}</b><p>${esc(sub)}</p></div>${action}</div>`;
  };

  const partButton = ({ label, kind = "", size = "sm", trailing = "", disabled = false, id = "", data = {} }) => {
    const cls = `b${kind === "primary" ? " p" : kind === "text" ? " q" : ""}${size === "sm" ? " sm" : ""}`;
    const dataAttrs = Object.entries(data)
      .filter(([, val]) => val !== undefined && val !== null && val !== false)
      .map(([k, v]) => ` ${k}="${esc(v)}"`)
      .join("");
    return `<button type="button" class="${cls}"${id ? ` id="${esc(id)}"` : ""}${disabled ? " disabled" : ""}${dataAttrs}>${esc(label)}${trailing ? getIcon(trailing, 15) : ""}</button>`;
  };

  const partList = items =>
    typeof NaraParts !== "undefined" && typeof NaraParts.list === "function"
      ? NaraParts.list(items)
      : `<ul class="nls">${items.join("")}</ul>`;

  const partItem = opts =>
    typeof NaraParts !== "undefined" && typeof NaraParts.item === "function"
      ? NaraParts.item(opts)
      : `<li class="nit"><div class="nitl">${opts.lead}<div class="nitx"><b>${esc(opts.title)}</b><small>${esc(opts.sub)}</small></div>${opts.action || ""}</div>${opts.more ? `<div class="nitm">${opts.more}</div>` : ""}</li>`;

  const partRow = actions =>
    typeof NaraParts !== "undefined" && typeof NaraParts.row === "function"
      ? NaraParts.row(actions)
      : `<div class="nac">${actions.join("")}</div>`;

  const versionRow = (item, label) => {
    const ic = item.state === "ok" ? "ok" : item.state === "bad" || item.state === "warn" ? "warn" : "info";
    const cls = item.state === "ok" ? "ok" : item.state === "bad" ? "bad" : item.state === "warn" ? "warn" : "";
    const tone = item.state === "ok" ? "ok" : item.state === "bad" ? "bad" : item.state === "warn" ? "warn" : item.state === "info" ? "info" : "";
    return partItem({
      lead: leadIcon(ic, cls),
      title: `${label} ${item.ver}`,
      sub: `${item.detail} · 확인: ${item.checked}`,
      action: pill(item.badge, tone),
    });
  };

  const renderScenarioBar = () => {
    const buttons = Object.entries(SCENARIOS)
      .map(([key, sc]) => `<button type="button" class="naraAboutChipBtn" data-about-scenario="${esc(key)}" aria-pressed="${String(state.scenario === key)}">${esc(sc.label)}</button>`)
      .join("");
    return `<div class="naraAboutBar" role="group" aria-label="상황 예시"><div class="naraAboutBarGroup"><span class="naraAboutBarLabel">상황</span>${buttons}</div></div>`;
  };

  const renderSubHead = () => {
    if (state.view === "about") return "";
    const sc = SCENARIOS[state.scenario];
    const tone = sc.offline ? "bad" : sc.readOnly ? "warn" : "";
    return `<div class="naraAboutSubHead"><button type="button" class="icon" data-about-back="1" aria-label="정보로 돌아가기">${getIcon("l", 18)}</button><h3 data-about-heading="1" tabindex="-1">${esc(HEADINGS[state.view])}</h3>${pill(sc.label, tone)}</div>`;
  };

  const renderAbout = () => {
    const sc = SCENARIOS[state.scenario];
    const pm = getPlatformMeta(sc);
    const noticeMeta = {
      ok: pm.isWeb
        ? {
            ic: "info",
            cls: "warn",
            pillText: "공개 경로 미연결",
            tone: "warn",
            desc: `현재 상태: ${pm.noticePath}`,
          }
        : {
            ic: "card",
            cls: "ok",
            pillText: `수록 고지 ${sc.notice.bundledVer}`,
            tone: "ok",
            desc: `배포본 경로: ${pm.noticePath}`,
          },
      missing: {
        ic: "warn",
        cls: "bad",
        pillText: "파일 없음",
        tone: "bad",
        desc: pm.isWeb
          ? "웹 배포 경로(/THIRD_PARTY_NOTICES.txt)에서 고지 파일을 찾지 못했어요."
          : `${pm.bundleKind}에서 고지 파일을 찾지 못했어요.`,
      },
      unsupported: {
        ic: "info",
        cls: "warn",
        pillText: "미지원 환경",
        tone: "warn",
        desc: pm.noticePath,
      },
      mismatch: pm.isWeb
        ? {
            ic: "warn",
            cls: "bad",
            pillText: "버전 불일치 · 미연결",
            tone: "bad",
            desc: `웹 정적 공개 경로가 미연결이며 저장소 생성본(${sc.notice.webVer})과 실행 버전(서버 ${sc.server.ver} · 웹 번들 ${sc.webBundle.ver})이 달라요.`,
          }
        : {
            ic: "warn",
            cls: "bad",
            pillText: "버전 불일치",
            tone: "bad",
            desc: `수록 고지(${sc.notice.bundledVer})와 ${pm.appLabel} 실행 버전(${pm.appItem.ver})이 달라요.`,
          },
    }[sc.notice.state];

    const banner = sc.banner ? noteBox(sc.banner.kind, sc.banner.title, sc.banner.sub) : "";
    const versionRows = pm.isWeb
      ? [versionRow(sc.server, "연결 서버 (우선)"), versionRow(sc.webBundle, "웹 번들"), ...sc.clis.map(cli => versionRow(cli, cli.name))]
      : [versionRow(pm.appItem, pm.appLabel), versionRow(sc.server, "연결 서버"), ...sc.clis.map(cli => versionRow(cli, cli.name))];

    const moveRows = [
      partItem({
        lead: leadIcon("refresh"),
        title: "업데이트",
        sub: "업데이트 확인 방식(끄기·알림 받기·버전 확인)은 업데이트 화면 한 곳에서만 바꿀 수 있어요.",
        action: partButton({ label: "열기", trailing: "r", id: "nara-about-go-updates", data: { "data-about-open-updates": "1" } }),
      }),
      partItem({
        lead: leadIcon("phone"),
        title: "휴대폰 연결",
        sub: sc.readOnly ? "읽기 전용이라 연결 목록만 확인할 수 있어요." : "기기 요청·범위·만료·취소를 확인해요. 열기만으로 승인되지 않아요.",
        action: partButton({ label: "열기", trailing: "r", id: "nara-about-go-pairing", data: { "data-about-go": "pairing" } }),
      }),
      partItem({
        lead: leadIcon("spark"),
        title: "초기 설정",
        sub: "닫아도 기존 저장값과 초점을 유지해요.",
        action: partButton({ label: "열기", trailing: "r", id: "nara-about-go-setup", data: { "data-about-go": "setup" } }),
      }),
    ];

    const helpRows = [
      partItem({
        lead: leadIcon(noticeMeta.ic, noticeMeta.cls),
        title: "오픈소스 고지 (THIRD_PARTY_NOTICES.txt)",
        sub: noticeMeta.desc,
        action: partRow([
          pill(noticeMeta.pillText, noticeMeta.tone),
          partButton({ label: "열기", trailing: "r", id: "nara-about-open-notices", data: { "data-about-go": "notices" } }),
        ]),
      }),
      partItem({
        lead: leadIcon("shield"),
        title: "개인정보와 기기 권한",
        sub: "사용 통계 전송 안 함 · 진단 미리보기 · 브라우저/OS 권한 상태 확인",
        action: partButton({ label: "열기", trailing: "r", id: "nara-about-go-privacy", data: { "data-about-go": "privacy" } }),
      }),
      partItem({
        lead: leadIcon("warn"),
        title: "안전·진단",
        sub: "연결·실행 장애 기록 및 문제 해결 화면으로 이동해요.",
        action: partButton({ label: "열기", trailing: "r", id: "nara-about-go-safety", data: { "data-about-go": "safety" } }),
      }),
      partItem({
        lead: leadIcon("lock"),
        title: "개인정보 처리방침 주소",
        sub: "미확인 사유: 저장소에 공개 정책 주소가 없어요. 담당 범위: 저장소 문서·배포 설정 확인 필요.",
        action: pill("미확인", "warn"),
      }),
    ];

    return `${banner}
      <section class="naraAboutHero" aria-label="Nara 버전 요약" data-testid="about-hero">
        <div class="naraAboutLogo"><img src="${LOGO_SRC}" alt="Nara"></div>
        <div class="naraAboutHeroInfo">
          <div class="naraAboutHeroTitle">
            <strong>Nara</strong>
            <span class="naraAboutVer">${esc(pm.primaryVer)}</span>
            ${pill(pm.heroBadge, "info")}
            ${sc.readOnly ? pill("읽기 전용", "warn") : ""}
          </div>
          <p class="naraAboutHeroSub">이 기기에 설치한 앱과 연결한 서버의 버전을 따로 확인할 수 있어요.</p>
          <div class="naraAboutHeroMeta">
            <span>${esc(pm.secondaryVer)}</span>
            <span>·</span>
            <span>예시 데이터 · 자동 설치/업데이트/승인 없음</span>
          </div>
        </div>
      </section>
      <section class="naraAboutSection" data-testid="about-versions-section">
        <div class="naraAboutSectionHead"><h3>앱 · 서버 · 명령줄 도구 버전</h3><span>서로 구분해 표시</span></div>
        ${partList(versionRows)}
        <p class="naraAboutStatus">확인하지 못한 항목이나 오프라인 상태는 최신으로 표시하지 않아요. 서버 교체 시 이전 결과는 버려요.</p>
      </section>
      <section class="naraAboutSection" data-testid="about-links-section">
        <div class="naraAboutSectionHead"><h3>이동</h3><span>권한에 맞는 기존 화면으로 이동</span></div>
        ${partList(moveRows)}
      </section>
      <section class="naraAboutSection" data-testid="about-help-section">
        <div class="naraAboutSectionHead"><h3>오픈소스 고지 · 개인정보 · 진단</h3><span>읽기 전용</span></div>
        ${partList(helpRows)}
      </section>
      <p class="naraAboutStatus" data-about-live="1" role="status" aria-live="polite">${esc(state.actionLog)}</p>`;
  };

  const getFilteredNotices = () => {
    const query = state.noticeQuery.trim().toLowerCase();
    return NOTICE_SAMPLE.filter(
      it => !query || `${it.name} ${it.version} ${it.license} ${it.group} ${it.note}`.toLowerCase().includes(query),
    );
  };

  const renderNoticeResultsMarkup = filtered => {
    const sc = SCENARIOS[state.scenario];
    const pm = getPlatformMeta(sc);
    const versionLine = pm.isWeb
      ? sc.notice.state === "mismatch"
        ? `${sc.notice.webVer} (이전 생성본 · 웹 정적 공개 경로 미연결 · 실행 서버 ${sc.server.ver} / 웹 번들 ${sc.webBundle.ver}과 불일치)`
        : `미연결 (웹 정적 공개 경로 없음 · 실행 서버 ${sc.server.ver} / 웹 번들 ${sc.webBundle.ver})`
      : sc.notice.state === "mismatch"
        ? `${sc.notice.bundledVer} (실행 ${pm.appLabel} ${pm.appItem.ver}과 불일치)`
        : `${sc.notice.bundledVer} (${pm.bundleKind})`;
    const rawText = filtered.length
      ? `Nara Third-Party Notices (예시 발췌 · 오프라인)\n버전 표기: ${versionLine}\n원본 기준: app/THIRD_PARTY_NOTICES.txt (JS/Node 972개 · Rust 43개)\n\n${filtered.map(it => `- ${it.name}@${it.version} (${it.license}) [${it.group}]`).join("\n")}`
      : "일치하는 패키지가 없어요.";
    if (state.noticeMode === "raw") {
      return `<pre class="naraAboutMonoBox" data-testid="about-notices-raw">${esc(rawText)}</pre>`;
    }
    if (filtered.length) {
      return partList(
        filtered.map(it =>
          partItem({
            lead: leadIcon("card"),
            title: `${it.name} @${it.version}`,
            sub: `${it.group} · ${it.note}`,
            action: pill(it.license),
          }),
        ),
      );
    }
    return typeof NaraParts !== "undefined" && typeof NaraParts.empty === "function"
      ? NaraParts.empty({ ic: "search", title: "검색 결과 없음", sub: `“${state.noticeQuery}”와 맞는 패키지가 없어요.` })
      : `<div class="nls nem">${getIcon("search", 28)}<b>검색 결과 없음</b><p>“${esc(state.noticeQuery)}”와 맞는 패키지가 없어요.</p></div>`;
  };

  const renderNotices = () => {
    const sc = SCENARIOS[state.scenario];
    const pm = getPlatformMeta(sc);
    const notice = sc.notice;
    const footerActions = partRow([
      partButton({ label: "정보로 돌아가기", size: "page", data: { "data-about-back": "1" } }),
      partButton({ label: "개인정보와 기기 권한", size: "page", data: { "data-about-go": "privacy" } }),
      partButton({ label: "안전·진단", size: "page", data: { "data-about-go": "safety" } }),
    ]);

    if (notice.state === "missing") {
      const emptyBox =
        typeof NaraParts !== "undefined" && typeof NaraParts.empty === "function"
          ? NaraParts.empty({ ic: "warn", title: "파일 없음", sub: pm.noticePath })
          : `<div class="nls nem">${getIcon("warn", 32)}<b>파일 없음</b><p>${esc(pm.noticePath)}</p></div>`;
      return `${noteBox("bad", "고지 파일을 찾을 수 없어요", "이 배포본에 THIRD_PARTY_NOTICES.txt가 빠져 있어요. 이전 버전이나 외부 문서로 대신하지 않아요.")}${emptyBox}${footerActions}`;
    }

    if (notice.state === "unsupported") {
      const items = [
        ...(state.platform === "ios" || state.platform === "android"
          ? [
              partItem({
                lead: leadIcon("phone"),
                title: `${pm.appLabel} 배포본`,
                sub: pm.noticePath,
                action: pill("열기 경로 미연결", "warn"),
              }),
            ]
          : []),
        partItem({
          lead: leadIcon("pc"),
          title: "Mac 배포본",
          sub: "add-macos-notices.sh가 Contents/Resources/THIRD_PARTY_NOTICES.txt를 생성해요. 열기 UI는 아직 없어요.",
          action: pill("생성됨 · UI 미연결", "info"),
        }),
        partItem({
          lead: leadIcon("globe"),
          title: "웹 배포본",
          sub: "app/THIRD_PARTY_NOTICES.txt만 있고 public/·dist/·서버 공개 경로는 없어요.",
          action: pill("공개 경로 없음", "warn"),
        }),
      ];
      return `${noteBox("warn", "이 환경은 수록 고지 열기를 지원하지 않아요", "파일 누락과 구분해 표시해요. 현재 저장소 기준 웹은 public/·dist/에 고지 파일이 공개되지 않아요.")}${partList(items)}${footerActions}`;
    }

    const filtered = getFilteredNotices();
    const statusNote =
      notice.state === "mismatch"
        ? pm.isWeb
          ? noteBox(
              "bad",
              "버전 불일치 · 웹 정적 고지 미연결",
              `웹 정적 공개 경로가 미연결이며 고지 생성본(${notice.webVer})과 실행 버전(서버 ${sc.server.ver} · 웹 번들 ${sc.webBundle.ver})이 달라요. 정적 공개 경로 연결과 산출물 대조가 필요해요.`,
            )
          : noteBox(
              "bad",
              "버전 불일치 감지",
              `실행 버전(${pm.appLabel} ${pm.appItem.ver})과 수록 고지 버전(${notice.bundledVer})이 달라요. 재배포 전 산출물 대조가 필요해요.`,
            )
        : pm.isWeb
          ? noteBox(
              "warn",
              "웹은 정적 고지 공개 경로가 아직 연결되지 않았어요",
              `현재 저장소에는 app/THIRD_PARTY_NOTICES.txt만 있고 public/·dist/·서버 공개 경로는 없어요. 아래 목록은 저장소 원본 발췌이며 실행 버전(서버 ${sc.server.ver} · 웹 번들 ${sc.webBundle.ver})과 일치한다고 단정하지 않아요.`,
            )
          : "";

    return `${statusNote}
      <section class="naraAboutSection" data-testid="about-notices-section">
        <div class="naraAboutSectionHead">
          <h3>수록 고지 읽기 전용 · 오프라인 찾기</h3>
          <span data-about-notice-count="1">예시 발췌 ${filtered.length} / ${NOTICE_SAMPLE.length}건 (실제 파일: JS 972 · Rust 43)</span>
        </div>
        <div class="naraAboutSearchBar">
          <label class="search">${getIcon("search", 16)}<input type="search" id="nara-about-notice-search" data-testid="about-notice-search" placeholder="패키지명·버전·라이선스 찾기 (오프라인)" aria-label="오픈소스 고지 찾기" value="${esc(state.noticeQuery)}"></label>
          <button type="button" class="b sm" data-about-clear-notice="1"${state.noticeQuery ? "" : " hidden"}>지우기</button>
          <div class="segment" role="group" aria-label="보기 방식">
            <button type="button" class="${state.noticeMode === "list" ? "on" : ""}" data-about-nmode="list" aria-pressed="${String(state.noticeMode === "list")}">목록</button>
            <button type="button" class="${state.noticeMode === "raw" ? "on" : ""}" data-about-nmode="raw" aria-pressed="${String(state.noticeMode === "raw")}">원문 발췌</button>
          </div>
        </div>
        <div data-about-notice-results="1">${renderNoticeResultsMarkup(filtered)}</div>
        <p class="naraAboutStatus">고지를 열어도 진단 복사·외부 전송·통계 설정 변경은 일어나지 않아요.</p>
      </section>
      ${footerActions}`;
  };

  const renderPairing = () => {
    const sc = SCENARIOS[state.scenario];
    const reqs = state.pendingRequests;
    const body = reqs.length
      ? partList(
          reqs.map(req =>
            partItem({
              lead: leadIcon("phone"),
              title: req.device,
              sub: `${req.scope} · ${req.expires}`,
              action: partButton({ label: "닫기", disabled: sc.readOnly, data: { "data-about-dismiss-req": req.id } }),
            }),
          ),
        )
      : typeof NaraParts !== "undefined" && typeof NaraParts.empty === "function"
        ? NaraParts.empty({ ic: "ok", title: "남은 요청 없음", sub: "모든 가상 요청을 닫았어요. 실제 승인 0건입니다." })
        : `<div class="nls nem">${getIcon("ok", 28)}<b>남은 요청 없음</b><p>모든 가상 요청을 닫았어요. 실제 승인 0건입니다.</p></div>`;

    return `${noteBox(sc.readOnly ? "warn" : "info", sc.readOnly ? "읽기 전용 사용자입니다" : "가상 연결 요청 미리보기", sc.readOnly ? "읽기 전용 사용자는 새 연결 권한을 얻거나 승인할 수 없어요." : "닫기·거절·만료는 승인 처리가 아니에요. 한 요청을 닫아도 다른 기기 요청은 남아요.")}
      <section class="naraAboutSection">
        <div class="naraAboutSectionHead"><h3>대기 중인 연결 요청 (${reqs.length})</h3><span>기기 · 범위 · 만료 · 취소</span></div>
        ${body}
        ${partRow([
          partButton({ label: "가상 요청 다시 보기", data: { "data-about-reset-reqs": "1" } }),
          partButton({ label: "정보로 돌아가기", data: { "data-about-back": "1" } }),
        ])}
      </section>
      <p class="naraAboutStatus" data-about-live="1" role="status" aria-live="polite">${esc(state.actionLog)}</p>`;
  };

  const renderSetup = () => {
    const sc = SCENARIOS[state.scenario];
    return `${noteBox("ok", "기존 초기 설정 화면 미리보기", "여기에서 닫아도 저장값과 이전 초점을 그대로 유지합니다.")}
      <section class="naraAboutSection">
        <div class="naraAboutSectionHead"><h3>현재 저장값 (예시)</h3><span>변경 없음</span></div>
        <div class="nls"><dl class="naraAboutKv"><dt>저장 상태</dt><dd>${esc(sc.setupSaved)}</dd><dt>권한 확대</dt><dd>없음 (읽기 전용 미리보기)</dd></dl></div>
      </section>
      ${partRow([partButton({ label: "닫고 정보로 돌아가기", kind: "primary", size: "page", data: { "data-about-close-setup": "1" } })])}`;
  };

  const renderPrivacy = () => {
    const sc = SCENARIOS[state.scenario];
    const previewJson = JSON.stringify(
      {
        schema: "afdesk.privacy-diagnostics-preview.v1",
        platform: state.platform,
        redacted: true,
        autoSent: false,
        excluded: ["conversation_content", "account_credentials", "api_keys", "raw_env", "local_paths"],
        usageTelemetry: "not_collected",
        serverVersion: sc.offline ? null : sc.server.ver,
        searchScope: { mode: "server_host_transcript_search", perDeviceIndexingToggleSupported: false },
      },
      null,
      2,
    );
    const diagMore = state.diagOpen
      ? `<pre class="naraAboutMonoBox" data-testid="about-diag-preview">${esc(previewJson)}</pre>${
          state.diagConfirm
            ? `<div class="naraAboutConfirm"><span>시뮬레이션 확인: 실제 클립보드나 외부로 보내지 않아요.</span>${partRow([
                partButton({ label: "취소", data: { "data-about-diag": "cancel" } }),
                partButton({ label: "확인 (시뮬레이션)", kind: "primary", data: { "data-about-diag": "confirm" } }),
              ])}</div>`
            : partRow([
                `<button type="button" class="b sm" data-about-diag="ask">${getIcon("copy", 14)}진단 내용 복사</button>`,
              ])
        }${state.diagStatus ? `<p class="naraAboutStatus" data-tone="${state.diagStatus.includes("0건") && state.diagStatus.includes("취소") ? "warn" : "ok"}">${esc(state.diagStatus)}</p>` : ""}`
      : "";

    const privacyRows = [
      partItem({
        lead: leadIcon("shield", "ok"),
        title: "익명 사용 통계 공유",
        sub: "외부 통계 수집·발송 기능이 없어요. 토큰·비용은 로컬 기록만 확인해요.",
        action: pill("전송 안 함"),
      }),
      partItem({
        lead: leadIcon("list"),
        title: "진단 자료 미리보기",
        sub: "대화 본문·계정·비밀 값은 제외돼요. 취소하면 복사 0건이에요.",
        action: partButton({ label: state.diagOpen ? "닫기" : "미리보기", data: { "data-about-diag": "toggle" } }),
        more: diagMore,
      }),
      partItem({
        lead: leadIcon("lock", "warn"),
        title: "개인정보 처리방침 주소",
        sub: "미확인 사유: 저장소에 공개 정책 주소가 없어요. 담당 범위: 문서·배포 설정 확인 필요.",
        action: pill("미확인", "warn"),
      }),
    ];

    const pm = getPlatformMeta(sc);
    const permRows = [
      partItem({
        lead: leadIcon("info"),
        title: "알림 · 마이크 · 카메라",
        sub: "실제 권한 요청을 보내지 않는 읽기 전용 시안이에요.",
        action: pill("요청 전"),
      }),
      partItem({
        lead: leadIcon(state.platform === "ios" || state.platform === "android" ? "phone" : "pc"),
        title: "운영체제 전용 권한",
        sub: pm.osPermSub,
        action: pill(pm.osPermPill, pm.osPermTone),
      }),
    ];

    return `<section class="naraAboutSection">
        <div class="naraAboutSectionHead"><h3>개인정보 · 사용 통계 · 진단</h3><span>자동 전송 안 함</span></div>
        ${partList(privacyRows)}
      </section>
      <section class="naraAboutSection">
        <div class="naraAboutSectionHead"><h3>${esc(pm.permSection)}</h3><span>권한 자동 요청 없음</span></div>
        ${partList(permRows)}
      </section>
      ${partRow([partButton({ label: "정보로 돌아가기", size: "page", data: { "data-about-back": "1" } })])}`;
  };

  const renderSafety = () => {
    const pm = getPlatformMeta(SCENARIOS[state.scenario]);
    const rows = [
      partItem({
        lead: leadIcon("ok", "ok"),
        title: "실행기·실시간 연결 진단",
        sub: "문제 해결 정보와 결과 코드 뜻을 확인하는 기존 경로예요.",
        action: pill("미리보기"),
      }),
    ];
    return `${noteBox("info", "기존 안전·진단 경로 미리보기", pm.safetyNote)}
      <section class="naraAboutSection">
        <div class="naraAboutSectionHead"><h3>진단 항목 (예시)</h3><span>읽기 전용</span></div>
        ${partList(rows)}
      </section>
      ${partRow([partButton({ label: "정보로 돌아가기", size: "page", data: { "data-about-back": "1" } })])}`;
  };

  const VIEWS = {
    about: renderAbout,
    notices: renderNotices,
    pairing: renderPairing,
    setup: renderSetup,
    privacy: renderPrivacy,
    safety: renderSafety,
  };

  const openExistingUpdates = () => {
    const openEvent = new CustomEvent("nara-settings-open-updates", {
      cancelable: true,
      detail: { source: window, platform: state.platform, scenario: state.scenario },
    });
    window.dispatchEvent(openEvent);
    if (openEvent.defaultPrevented) return;

    const desktopUpdatesBtn = [...document.querySelectorAll("dialog.config .settingsnav .settingscroll button")].find(
      btn => btn.dataset.naraAboutNav !== "1" && (btn.textContent || "").trim().startsWith("업데이트"),
    );
    if (desktopUpdatesBtn) {
      deactivateAbout(desktopUpdatesBtn);
      desktopUpdatesBtn.click();
      return;
    }

    const phoneUpdatesBtn = [...document.querySelectorAll(".phoneMain .mobilelist button")].find(
      btn => btn.dataset.naraAboutPhoneNav !== "1" && (btn.textContent || "").trim().startsWith("업데이트"),
    );
    if (phoneUpdatesBtn) {
      deactivateAbout();
      phoneUpdatesBtn.click();
      return;
    }

    state.actionLog = "기존 업데이트 화면으로 이동 요청을 보냈습니다.";
    renderPanel("keep", "#nara-about-go-updates");
  };

  const ensurePanel = () => {
    if (panelEl) return panelEl;
    panelEl = document.createElement("div");
    panelEl.className = isPhone ? "naraAboutPanel naraAboutPhone" : "setcontent naraAboutPanel";
    panelEl.dataset.testid = "settings-about-panel";

    panelEl.addEventListener("click", event => {
      const scenarioBtn = event.target.closest("[data-about-scenario]");
      if (scenarioBtn) {
        const nextScenario = scenarioBtn.dataset.aboutScenario;
        if (Object.hasOwn(SCENARIOS, nextScenario)) {
          state.scenario = nextScenario;
          state.actionLog = `상황 예시를 “${SCENARIOS[nextScenario].label}”(으)로 전환했습니다. 실제 변경 0건.`;
          if (nextScenario.startsWith("notice_")) state.view = "notices";
          else if (state.view === "notices" && entryKey !== "aboutHelp") state.view = "about";
          renderPanel("keep", `[data-about-scenario="${CSS.escape(nextScenario)}"]`);
        }
        return;
      }

      if (event.target.closest("[data-about-open-updates]")) {
        openExistingUpdates();
        return;
      }

      const goBtn = event.target.closest("[data-about-go]");
      if (goBtn) {
        const nextView = goBtn.dataset.aboutGo;
        if (Object.hasOwn(VIEWS, nextView) && nextView !== state.view) {
          state.returnFocusId = goBtn.id || "";
          state.view = nextView;
          state.diagConfirm = false;
          renderPanel("heading");
        }
        return;
      }

      if (event.target.closest("[data-about-back]")) {
        backToAbout("정보 화면으로 돌아왔습니다.");
        return;
      }

      if (event.target.closest("[data-about-close-setup]")) {
        backToAbout("초기 설정을 닫았어요. 저장값과 초점을 유지했고 실제 변경은 0건입니다.");
        return;
      }

      if (event.target.closest("[data-about-clear-notice]")) {
        state.noticeQuery = "";
        const input = panelEl.querySelector("#nara-about-notice-search");
        if (input) {
          input.value = "";
          updateNoticeResults();
          input.focus({ preventScroll: true });
        } else {
          renderPanel("keep", "#nara-about-notice-search");
        }
        return;
      }

      const modeBtn = event.target.closest("[data-about-nmode]");
      if (modeBtn) {
        state.noticeMode = modeBtn.dataset.aboutNmode === "raw" ? "raw" : "list";
        renderPanel("keep", `[data-about-nmode="${state.noticeMode}"]`);
        return;
      }

      const dismissBtn = event.target.closest("[data-about-dismiss-req]");
      if (dismissBtn && !dismissBtn.disabled) {
        const id = dismissBtn.dataset.aboutDismissReq;
        const removed = state.pendingRequests.find(req => req.id === id);
        state.pendingRequests = state.pendingRequests.filter(req => req.id !== id);
        state.actionLog = `${removed ? removed.device : "요청"}을 닫았어요. 닫기는 승인이 아니에요(실제 승인 0건 · 남은 요청 ${state.pendingRequests.length}건).`;
        renderPanel("keep", '[data-about-dismiss-req], [data-about-reset-reqs="1"]');
        return;
      }

      if (event.target.closest("[data-about-reset-reqs]")) {
        state.pendingRequests = INITIAL_REQUESTS.map(req => ({ ...req }));
        state.actionLog = "가상 요청 2건을 다시 표시했습니다.";
        renderPanel("keep", '[data-about-reset-reqs="1"]');
        return;
      }

      const diagBtn = event.target.closest("[data-about-diag]");
      if (diagBtn) {
        const action = diagBtn.dataset.aboutDiag;
        let nextFocus = '[data-about-diag="toggle"]';
        if (action === "toggle") {
          state.diagOpen = !state.diagOpen;
          state.diagConfirm = false;
          state.diagStatus = "";
          nextFocus = '[data-about-diag="toggle"]';
        } else if (action === "ask") {
          state.diagConfirm = true;
          state.diagStatus = "";
          nextFocus = '[data-about-diag="cancel"]';
        } else if (action === "cancel") {
          state.diagConfirm = false;
          state.diagStatus = "복사를 취소했어요. 복사 0건 · 외부 전송 0건.";
          nextFocus = '[data-about-diag="ask"]';
        } else if (action === "confirm") {
          state.diagConfirm = false;
          state.diagStatus = "시뮬레이션 복사를 완료했어요. 실제 클립보드 쓰기·외부 전송은 0건.";
          nextFocus = '[data-about-diag="ask"]';
        }
        renderPanel("keep", nextFocus);
      }
    });

    panelEl.addEventListener("input", event => {
      if (event.target.id === "nara-about-notice-search") {
        state.noticeQuery = event.target.value;
        updateNoticeResults();
      }
    });

    return panelEl;
  };

  const updateNoticeResults = () => {
    if (!panelEl) return;
    const filtered = getFilteredNotices();
    const resultsEl = panelEl.querySelector("[data-about-notice-results]");
    if (resultsEl) resultsEl.innerHTML = renderNoticeResultsMarkup(filtered);
    const countEl = panelEl.querySelector("[data-about-notice-count]");
    if (countEl) countEl.textContent = `예시 발췌 ${filtered.length} / ${NOTICE_SAMPLE.length}건 (실제 파일: JS 972 · Rust 43)`;
    const clearBtn = panelEl.querySelector("[data-about-clear-notice]");
    if (clearBtn) clearBtn.hidden = !state.noticeQuery;
  };

  const syncModalHeading = () => {
    const topTitle = HEADINGS.about;
    const dialog = document.querySelector("dialog.config");
    if (dialog) {
      const h2 = dialog.querySelector(".setpage > .modalhead h2");
      if (h2) {
        if (state.active) {
          if (!savedReactHeading && h2.textContent !== topTitle) {
            savedReactHeading = h2.textContent || "";
          }
          if (h2.textContent !== topTitle) h2.textContent = topTitle;
        } else if (savedReactHeading) {
          h2.textContent = savedReactHeading;
          savedReactHeading = "";
        }
      }
    }
    if (isPhone) {
      const phoneTitle = document.querySelector(".phoneMain > .phoneheader :is(h2, b, strong)");
      if (phoneTitle) {
        if (state.active) {
          if (!savedPhoneHeading && phoneTitle.textContent !== topTitle) {
            savedPhoneHeading = phoneTitle.textContent || "";
          }
          if (phoneTitle.textContent !== topTitle) phoneTitle.textContent = topTitle;
        } else if (savedPhoneHeading) {
          phoneTitle.textContent = savedPhoneHeading;
          savedPhoneHeading = "";
        }
      }
    }
  };

  const captureFocusSelector = panel => {
    const active = document.activeElement;
    if (!active || !panel.contains(active)) return "";
    if (active.id) return `#${CSS.escape(active.id)}`;
    for (const attr of [
      "data-about-scenario",
      "data-about-nmode",
      "data-about-diag",
      "data-about-dismiss-req",
      "data-about-reset-reqs",
      "data-about-back",
      "data-about-go",
      "data-about-open-updates",
    ]) {
      const val = active.getAttribute(attr);
      if (val !== null) return `[${attr}="${CSS.escape(val)}"]`;
    }
    return "";
  };

  const focusFirstVisible = (panel, selector) => {
    if (!selector) return false;
    const target = [...panel.querySelectorAll(selector)].find(node => !node.hidden && !node.disabled);
    if (!target) return false;
    target.focus({ preventScroll: true });
    return true;
  };

  const renderPanel = (focusMode, explicitSelector = "") => {
    const panel = ensurePanel();
    const scrollTop = panel.scrollTop;
    const prevSelector = captureFocusSelector(panel);
    panel.innerHTML = `<div class="naraAboutDetail" data-about-view="${esc(state.view)}" tabindex="-1">${renderScenarioBar()}${renderSubHead()}${VIEWS[state.view]()}</div>`;
    panel.scrollTop = focusMode === "heading" ? 0 : scrollTop;
    syncModalHeading();
    if (focusMode === "heading") {
      const heading = panel.querySelector("[data-about-heading]") || panel.querySelector(".naraAboutDetail");
      heading?.focus({ preventScroll: true });
    } else if (focusMode === "return") {
      const target = state.returnFocusId && panel.querySelector(`#${CSS.escape(state.returnFocusId)}`);
      if (target) target.focus({ preventScroll: true });
      else (panel.querySelector("[data-about-heading]") || panel.querySelector(".naraAboutDetail"))?.focus({ preventScroll: true });
    } else if (focusMode === "keep" || prevSelector) {
      if (!focusFirstVisible(panel, explicitSelector) && !focusFirstVisible(panel, prevSelector)) {
        (panel.querySelector("[data-about-heading]") || panel.querySelector(".naraAboutDetail"))?.focus({ preventScroll: true });
      }
    }
  };

  const backToAbout = message => {
    state.view = "about";
    if (message) state.actionLog = message;
    renderPanel("return");
  };

  const activateAbout = (viewName = "about") => {
    state.active = true;
    state.view = Object.hasOwn(VIEWS, viewName) ? viewName : "about";
    const dialog = document.querySelector("dialog.config");
    if (dialog) dialog.classList.remove("showMenu");
    syncDesktopShell();
    syncPhoneShell();
    renderPanel("heading");
  };

  const deactivateAbout = clickedReactBtn => {
    if (!state.active) return;
    state.active = false;
    if (clickedReactBtn) {
      if (clickedReactBtn === dimmedReactNavBtn) {
        clickedReactBtn.classList.add("on");
      }
      dimmedReactNavBtn = null;
    } else if (dimmedReactNavBtn && dimmedReactNavBtn.isConnected) {
      dimmedReactNavBtn.classList.add("on");
      dimmedReactNavBtn = null;
    }
    syncDesktopShell();
    syncPhoneShell();
  };

  const ensureDesktopNavItem = dialog => {
    const nav = dialog.querySelector(".settingsnav");
    const scroll = nav?.querySelector(".settingscroll");
    if (!scroll) return;

    const searchInput = nav.querySelector(".search input");
    const query = (searchInput?.value || "").trim().toLowerCase();
    const matchesSearch = !query || SEARCH_KEYWORDS.toLowerCase().includes(query);

    const realEtcGroup = [...scroll.children].find(node => {
      if (node.dataset.naraAboutGroup === "1") return false;
      const cap = node.querySelector(":scope > .caption");
      return cap && cap.textContent.trim() === "기타";
    });
    const syntheticGroup = scroll.querySelector('[data-nara-about-group="1"]');
    let aboutBtn = scroll.querySelector('[data-nara-about-nav="1"]');

    if (realEtcGroup && syntheticGroup) {
      if (aboutBtn && aboutBtn.parentElement === syntheticGroup) {
        realEtcGroup.append(aboutBtn);
      }
      syntheticGroup.remove();
    }

    if (!aboutBtn && matchesSearch) {
      let targetGroup = realEtcGroup || syntheticGroup;
      if (!targetGroup) {
        targetGroup = document.createElement("div");
        targetGroup.dataset.naraAboutGroup = "1";
        const cap = document.createElement("div");
        cap.className = "caption";
        cap.textContent = "기타";
        targetGroup.append(cap);
        scroll.append(targetGroup);
      }
      aboutBtn = document.createElement("button");
      aboutBtn.type = "button";
      aboutBtn.dataset.naraAboutNav = "1";
      aboutBtn.dataset.testid = "settings-nav-about";
      aboutBtn.innerHTML = `${getIcon("info", 16)}정보`;
      aboutBtn.addEventListener("click", () => activateAbout("about"));
      targetGroup.append(aboutBtn);
    }

    if (aboutBtn) {
      aboutBtn.hidden = !matchesSearch;
      const currentSynthetic = aboutBtn.closest('[data-nara-about-group="1"]');
      if (currentSynthetic) currentSynthetic.hidden = !matchesSearch;
      const emptyMsg = scroll.querySelector(":scope > small");
      if (emptyMsg) emptyMsg.hidden = matchesSearch && Boolean(query);
    }

    if (!scroll.dataset.naraAboutBound) {
      scroll.dataset.naraAboutBound = "1";
      scroll.addEventListener("click", event => {
        const btn = event.target.closest("button");
        if (!btn || btn.dataset.naraAboutNav === "1") return;
        deactivateAbout(btn);
      });
    }

    scroll.querySelectorAll("button").forEach(btn => {
      if (btn.dataset.naraAboutNav === "1") {
        btn.classList.toggle("on", state.active);
        if (state.active) btn.setAttribute("aria-current", "page");
        else btn.removeAttribute("aria-current");
      } else if (state.active) {
        if (btn.classList.contains("on")) {
          dimmedReactNavBtn = btn;
          btn.classList.remove("on");
        }
      }
    });
  };

  const syncDesktopShell = () => {
    const dialog = document.querySelector("dialog.config");
    if (!dialog) {
      if (dialogSeenOnce) {
        state.active = false;
        savedReactHeading = "";
        dimmedReactNavBtn = null;
        return;
      }
      if (entryKey && !isPhone && !autoOpenTried) {
        const settingsBtn = [...document.querySelectorAll(".sidebar footer button, .sidebar button")].find(
          btn => (btn.textContent || "").trim().startsWith("설정"),
        );
        if (settingsBtn) {
          autoOpenTried = true;
          settingsBtn.click();
        }
      }
      return;
    }

    dialogSeenOnce = true;
    autoOpenTried = true;
    ensureDesktopNavItem(dialog);

    const setpage = dialog.querySelector(".setpage");
    if (!setpage) return;
    const reactContent = [...setpage.children].find(
      node => node.classList.contains("setcontent") && !node.classList.contains("naraAboutPanel"),
    );
    const panel = ensurePanel();

    if (state.active) {
      if (reactContent) reactContent.hidden = true;
      if (panel.parentElement !== setpage) setpage.append(panel);
      panel.hidden = false;
      if (!panel.firstChild) renderPanel();
      else syncModalHeading();
    } else {
      if (reactContent) reactContent.hidden = false;
      panel.hidden = true;
      syncModalHeading();
    }
  };

  const syncPhoneShell = () => {
    if (!isPhone) return;
    const phoneMain = document.querySelector(".phoneMain");
    const phoneBody = phoneMain?.querySelector(":scope > .phonebody");
    if (!phoneBody) return;

    const mobileList = phoneBody.querySelector(":scope > .mobilelist");
    const phoneTitleNode = phoneMain.querySelector(":scope > .phoneheader :is(h2, b, strong)");
    const isPrefsScreen =
      (phoneTitleNode && phoneTitleNode.textContent.trim() === "설정") ||
      Boolean(mobileList && [...mobileList.querySelectorAll("b")].some(node => node.textContent.trim() === "업데이트"));
    if (mobileList && isPrefsScreen && !mobileList.querySelector('[data-nara-about-phone-nav="1"]')) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "row";
      btn.dataset.naraAboutPhoneNav = "1";
      btn.dataset.testid = "phone-settings-nav-about";
      btn.innerHTML = `${getIcon("info", 18)}<span><b>정보</b></span>`;
      btn.addEventListener("click", () => activateAbout("about"));
      mobileList.append(btn);
    }

    const panel = ensurePanel();
    const headerBack = phoneMain.querySelector(":scope > .phoneheader button");
    if (headerBack && !headerBack.dataset.naraAboutBackBound) {
      headerBack.dataset.naraAboutBackBound = "1";
      headerBack.addEventListener(
        "click",
        event => {
          if (!state.active) return;
          if (state.view !== "about") {
            event.preventDefault();
            event.stopImmediatePropagation();
            backToAbout("정보 화면으로 돌아왔습니다.");
          } else {
            event.preventDefault();
            event.stopImmediatePropagation();
            deactivateAbout();
          }
        },
        true,
      );
    }

    if (state.active) {
      [...phoneBody.children].forEach(child => {
        if (child !== panel) child.hidden = true;
      });
      if (panel.parentElement !== phoneBody) phoneBody.append(panel);
      panel.hidden = false;
      if (!panel.firstChild) renderPanel();
      else syncModalHeading();
    } else {
      panel.hidden = true;
      [...phoneBody.children].forEach(child => {
        if (child !== panel) child.hidden = false;
      });
      syncModalHeading();
    }
  };

  const syncAll = () => {
    if (syncing) return;
    syncing = true;
    try {
      ensureStylesheet();
      syncDesktopShell();
      syncPhoneShell();
    } finally {
      syncing = false;
    }
  };

  addEventListener(
    "keydown",
    event => {
      if (!state.active || event.key !== "Escape") return;
      const canStepBack = state.view !== "about" && !(entryKey === "aboutHelp" && state.view === "notices");
      if (canStepBack) {
        event.preventDefault();
        event.stopImmediatePropagation();
        backToAbout("정보 화면으로 돌아왔습니다.");
      }
    },
    true,
  );

  const boot = () => {
    ensureStylesheet();
    syncAll();
    observer = new MutationObserver(() => {
      queueMicrotask(syncAll);
    });
    observer.observe(document.body, { childList: true, subtree: true });
  };

  if (document.readyState === "loading") {
    addEventListener("DOMContentLoaded", boot, { once: true });
  } else {
    boot();
  }
})();
