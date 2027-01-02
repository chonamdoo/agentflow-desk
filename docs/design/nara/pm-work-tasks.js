(() => {
  const params = new URLSearchParams(window.naraParams || "");
  const pmMode = params.get("pmWorkTasks");
  if (!pmMode) return;
  if (window.__naraPmWorkTasksInit) return;
  window.__naraPmWorkTasksInit = true;

  const shortWindow = matchMedia("(max-height:479px)");
  const isPhone = Boolean(params.get("phone"));
  const isAndroid = params.get("phone") === "android";
  const demo = params.get("pmDemo") || "";
  const isResultsDemo = demo === "results";
  const RESULTS_STORAGE_KEY = "nara-pm-results-v1";
  const DIRECT_MSG = "일정을 금요일로 바꿔 주세요";
  const SEND_SEL = 'button.send, button[aria-label="보내기"], button[aria-label="메시지 보내기"], button[title="보내기"], button[title="메시지 보내기"]';
  const ATTACH_SEL = 'button[data-more="composer"], button[title="첨부"], button[aria-label="첨부"]';

  const STATUS_META = TeamWork.status;

  const RESULT_BUCKET_META = {
    succeeded: { label: "성공", tone: "done" },
    failed: { label: "실패", tone: "failed" },
    deferred: { label: "보류", tone: "needs" },
    missing: { label: "누락", tone: "needs" },
  };

  const makeResultsEvidenceMap = () => ({
    "slice-page": {
      workKind: "code",
      workKindLabel: "코드 작업",
      resultBucket: "failed",
      attempt: 1,
      completionRule: "run.done 필요",
      completionState: "미충족",
      deliveryState: "실패",
      deliveryTone: "failed",
      deliveryDetail: "참고 파일 응답 오류",
      readLevel: "관측 불가",
      submitSupport: "지원함",
      submitSupported: true,
      source: {
        origin: "내장",
        name: "code-check",
        version: "v2.1",
        bytes: "미수신",
        reasonCode: "ref_error",
        channel: "MCP 요청",
      },
      reuseNote: "이전 시도의 성공을 재사용하지 않습니다.",
      nextAction: "참고 파일을 받지 못했어요. 이 작업만 다시 시도하세요.",
      updatedAt: "14:06",
    },
    "slice-poster": {
      workKind: "non_dev",
      workKindLabel: "비개발 작업",
      resultBucket: "deferred",
      attempt: 1,
      completionRule: "사람 선택 필요",
      completionState: "선택 대기",
      deliveryState: "미전달",
      deliveryTone: "needs",
      deliveryDetail: "목록만 제공됨",
      readLevel: "미전달",
      skillSupport: "선택형 미지원",
      submitSupport: "지원함",
      submitSupported: true,
      source: {
        origin: "목록",
        name: "visual-brief",
        version: "미수신",
        bytes: "미수신",
        reasonCode: "listed_only",
        channel: "목록 제공",
      },
      reuseNote: "선택형 스킬 없이도 결과를 제출할 수 있어요. 사용할 시안은 직접 골라 주세요.",
      nextAction: "두 시안 중 사용할 시안을 골라 주세요.",
      updatedAt: "14:04",
    },
    "slice-copy": {
      workKind: "non_dev",
      workKindLabel: "비개발 작업",
      resultBucket: "succeeded",
      attempt: 1,
      completionRule: "사람 승인 필요",
      completionState: "승인 완료",
      deliveryState: "전달 성공",
      deliveryTone: "done",
      deliveryDetail: "본문 응답 확인",
      readLevel: "읽기 미확인",
      submitSupport: "지원함",
      submitSupported: true,
      source: {
        origin: "내장",
        name: "copy-guide",
        version: "v1.4",
        bytes: "2,480 B",
        reasonCode: "task_match",
        channel: "본문 응답",
      },
      reuseNote: "본문 응답 확인과 실제 읽기 확인을 구분합니다.",
      nextAction: "사용할 문구를 승인했어요.",
      updatedAt: "14:05",
    },
    "slice-mail": {
      workKind: "non_dev",
      workKindLabel: "비개발 작업",
      resultBucket: "missing",
      attempt: 1,
      completionRule: "발송 별도 승인 필요",
      completionState: "승인 대기",
      deliveryState: "관측 불가",
      deliveryTone: "neutral",
      deliveryDetail: "응답 기록 없음",
      readLevel: "관측 불가",
      skillSupport: "확인할 수 없음",
      submitSupport: "결과 제출 불가",
      submitSupported: false,
      source: {
        origin: "미확인",
        name: "미수신",
        version: "미수신",
        bytes: "미수신",
        reasonCode: "unobserved",
        channel: "관측 불가",
      },
      reuseNote: "인라인 전달·자기 보고를 확인된 사용으로 올리지 않습니다.",
      nextAction: "결과를 제출할 수 있는 담당자를 고르세요. 발송은 시작하지 않았어요.",
      updatedAt: "14:05",
    },
  });

  const makeFixture = () => ([
    {
      id: "slice-page", title: "앱 수정", provider: "claude", elapsed: null,
      status: "waiting", waitingFor: ["포스터 시안", "광고 문구"],
      todos: [
        { title: "신청 폼 상태 정의", state: "done" },
        { title: "날짜 안내 문구 자리 배치", state: "active" },
        { title: "검사 명령 실행", state: "pending" },
      ],
      turns: [
        { role: "user", text: "신청 화면 기본 틀을 만들고 시안·문구 확정 뒤 반영해 줘.", at: "14:02" },
        { role: "assistant", text: "화면 골격은 준비했어요. 포스터 시안과 광고 문구가 확정되면 날짜를 반영할게요.", at: "14:04" },
      ],
      request: null, staleNotice: null,
    },
    {
      id: "slice-poster", title: "포스터 시안", provider: "claude", elapsed: "1분",
      status: "needs_review", waitingFor: [],
      todos: [
        { title: "배경 색 2안 구성", state: "done" },
        { title: "신청 일정 문구 배치", state: "active" },
        { title: "최종 시안 선택 확인", state: "pending" },
      ],
      turns: [
        { role: "user", text: "따뜻한 색·차가운 색 두 가지 포스터 시안을 만들어 줘.", at: "14:02" },
        { role: "assistant", text: "두 가지 시안을 올렸어요. 현재 일정 문구는 내일(목) 기준으로 적혀 있어요.", at: "14:04" },
      ],
      request: { type: "choice", title: "시안을 골라 주세요", options: ["따뜻한 색", "차가운 색"], selected: "따뜻한 색" },
      staleNotice: null,
    },
    {
      id: "slice-copy", title: "광고 문구", provider: "claude", elapsed: "1분",
      status: "needs_review", waitingFor: [],
      todos: [
        { title: "핵심 문구 3안 작성", state: "done" },
        { title: "짧은 제목 다듬기", state: "done" },
        { title: "최종 문구 승인", state: "pending" },
      ],
      turns: [
        { role: "user", text: "짧고 명확한 신청 안내 문구를 써 줘.", at: "14:02" },
        { role: "assistant", text: "초안을 올렸어요. 일정이 바뀌면 문구도 맞출게요.", at: "14:04" },
      ],
      request: { type: "approval", title: "문구를 확인해 주세요", body: "**내일** 신청하세요" },
      staleNotice: null,
    },
    {
      id: "slice-mail", title: "게시 준비", provider: "claude", elapsed: "1분",
      status: "needs_review", waitingFor: [],
      todos: [
        { title: "수신처 2곳 확인", state: "done" },
        { title: "제목·본문 작성", state: "done" },
        { title: "발송 승인 대기", state: "pending" },
      ],
      turns: [
        { role: "user", text: "홍보 메일 초안을 작성하되 보내기 전에 꼭 승인받아 줘.", at: "14:03" },
        { role: "assistant", text: "승인 전에는 보내지 않습니다. 아래 받는 곳과 본문을 확인해 주세요.", at: "14:05" },
      ],
      request: {
        type: "send", title: "홍보 메일 발송 승인",
        account: "홍보 메일 (gmail)",
        recipients: "press@example.com, partner@example.com",
        subject: "신청 안내",
        body: "내일 10시에 신청을 엽니다.",
      },
      staleNotice: null,
    },
  ]);

  const loadPersistedResults = () => {
    try {
      if (params.get("pmReset") === "1") {
        window.sessionStorage.removeItem(RESULTS_STORAGE_KEY);
        return null;
      }
      const raw = window.sessionStorage.getItem(RESULTS_STORAGE_KEY);
      if (!raw) return null;
      const parsed = JSON.parse(raw);
      return parsed && typeof parsed === "object" ? parsed : null;
    } catch {
      return null;
    }
  };

  const savePersistedResults = () => {
    if (!isResultsDemo) return;
    try {
      const entries = {};
      for (const t of state.tasks) {
        if (!t.resultEvidence) continue;
        entries[t.id] = {
          status: t.status,
          resultEvidence: t.resultEvidence,
          turns: t.turns,
        };
      }
      window.sessionStorage.setItem(RESULTS_STORAGE_KEY, JSON.stringify({
        clockMin: state.clockMin,
        retriedIds: state.retriedIds,
        entries,
      }));
    } catch {
      return;
    }
  };

  const applyResultsDemoFixture = (tasks, persisted = null) => {
    const evMap = makeResultsEvidenceMap();
    for (const t of tasks) {
      const saved = persisted?.entries?.[t.id];
      t.resultEvidence = saved?.resultEvidence?.attempt>1 ? saved.resultEvidence : evMap[t.id] || null;
      const savedTurns = Array.isArray(saved?.turns) ? saved.turns : null;
      if (savedTurns) t.turns = savedTurns;
      if (t.id === "slice-page") {
        t.status = "failed";
        if (!savedTurns) t.turns.push({ role: "assistant", text: "참고 파일 응답 오류로 실패했습니다. 이전 시도의 성공은 재사용하지 않습니다.", at: "14:06" });
      } else if (t.id === "slice-poster") {
        t.status = "needs_review";
        t.request = null;
        t.staleNotice = "선택형 스킬을 조회할 수 없어요. 도착한 시안 중 하나를 골라 주세요.";
      } else if (t.id === "slice-copy") {
        t.status = "done";
        t.request = null;
        t.staleNotice = "사람 승인을 마친 예시입니다. 본문 응답 확인과 실제 읽기 확인은 따로 표시합니다.";
      } else if (t.id === "slice-mail") {
        t.status = "missing";
        t.request = null;
        t.staleNotice = "결과를 제출할 수 없어 발송 승인 요청을 열지 않았습니다.";
      }
      if (saved?.status) t.status = saved.status;
    }
  };

  const state = {
    tasks: makeFixture(),
    activeTaskId: demo !== "plan" && pmMode === "detail" ? (params.get("pmTask") || "slice-poster") : null,
    planApproved: demo !== "plan",
    planRejected: false,
    filter: "all",
    lastSeenPmTurn: 0,
    sheetOpen: params.get("pmSheet") === "1",
    railDrawerOpen: false,
    menuOpen: false,
    drafts: {},
    attachments: {},
    pmTurns: [
      { role: "user", text: "신청 페이지 준비를 대표 PM이 나눠서 진행해 줘.", at: "14:01" },
      { role: "assistant", text: "앱 수정·포스터 시안·광고 문구·게시 준비를 한 계획으로 묶었습니다. 항목을 누르면 진행과 대화를 바로 보고 직접 요청할 수 있어요.", at: "14:02", links: true },
    ],
    relays: [],
    retriedIds: [],
    lastOpenerTestId: null,
    attachSeq: 0,
    clockMin: 7,
    scrollToBottom: !demo,
  };

  const permission = TeamWork.permissionDemo(demo,state);

  if (isResultsDemo) {
    const persisted = loadPersistedResults();
    applyResultsDemoFixture(state.tasks, persisted);
    if (persisted && typeof persisted.clockMin === "number") state.clockMin = persisted.clockMin;
    if (persisted && Array.isArray(persisted.retriedIds)) state.retriedIds = persisted.retriedIds;
    state.pmTurns = [
      { role: "user", text: "신청 페이지 준비를 대표 PM이 나눠서 진행해 줘.", at: "14:01" },
      { role: "assistant", text: "승인된 계획의 필수 작업별 결과와 전달 근거를 모았어요. 결과 없는 작업이나 미검증 요약은 완료로 세지 않습니다.", at: "14:06", links: true },
    ];
  }

  let isRendering = false;
  let isSyncingComposer = false;
  let syncQueued = false;
  let domObserver = null;
  let resizeObserver = null;
  let observedContainer = null;
  let pendingFocus = null;
  let sheetWasOpen = false;
  let drawerWasOpen = false;

  state.lastSeenPmTurn = state.pmTurns.length;
  if (demo === "relay" || demo === "acked") {
    const poster = state.tasks.find(t => t.id === "slice-poster");
    const acked = demo === "acked";
    state.relays.push({ id: "rel-1", taskId: "slice-poster", taskTitle: "포스터 시안", text: DIRECT_MSG, at: "14:08", acked });
    poster.turns.push({ role: "user", text: DIRECT_MSG, at: "14:08", relayId: "rel-1" });
    poster.status = "running";
    poster.request = null;
    poster.staleNotice = "이전 시안 요청은 날짜 수정이 끝나면 다시 확인해요.";
    state.clockMin = 8;
    if (acked) {
      state.clockMin = 9;
      state.pmTurns.push({
        role: "assistant", at: "14:09",
        text: `포스터 시안의 변경 요청("${DIRECT_MSG}")을 확인했어요. 관련 작업을 함께 점검했습니다.`,
        impacts: [
          { taskId: "slice-poster", title: "포스터 시안", note: "날짜 수정 중 (1/3)" },
          { taskId: "slice-copy", title: "광고 문구", note: "'내일' 문구 재확인 필요" },
          { taskId: "slice-mail", title: "게시 준비", note: "발송 본문('내일 10시') 재확인 필요" },
          { taskId: "slice-page", title: "앱 수정", note: "시안·문구 확정 뒤 반영" },
        ],
      });
    }
  }

  const el = (tag, cls, text) => {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text !== undefined && text !== null) n.textContent = String(text);
    return n;
  };
  const iconMarkup = (name, size = 16) =>
    typeof NaraIcons !== "undefined" && typeof NaraIcons.icon === "function" ? NaraIcons.icon(name, size) : "";
  const markHtml = s =>
    typeof NaraParts !== "undefined" && typeof NaraParts.mark === "function"
      ? NaraParts.mark(s === "done" ? "checked" : s === "active" ? "busy" : "empty")
      : "";
  const activeTask = () => state.tasks.find(t => t.id === state.activeTaskId) || null;
  const sessionKey = () => state.activeTaskId || "pm";
  const inPhoneView = () => isPhone || Boolean(document.querySelector(".phoneMain"));
  const isAndroidView = () => isAndroid || Boolean(document.querySelector(".phone.android"));
  const waitingRelays = () => state.relays.filter(r => !r.acked);
  const todoCount = t => `${t.todos.filter(x => x.state === "done").length}/${t.todos.length}`;
  const getComposerInput = () => document.querySelector('[data-part="input"]');
  const getSendBtn = input => input?.querySelector(SEND_SEL) || null;
  const getAttachBtn = input => input?.querySelector(ATTACH_SEL) || null;
  const setPendingFocus = spec => { pendingFocus = spec; };

  const setNativeValue = (ta, value) => {
    const prev = ta.value;
    const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set;
    isSyncingComposer = true;
    try {
      setter.call(ta, value);
      if (ta._valueTracker) ta._valueTracker.setValue(prev);
      ta.dispatchEvent(new Event("input", { bubbles: true }));
    } finally {
      isSyncingComposer = false;
    }
  };

  const syncSendButtonState = () => {
    const input = getComposerInput();
    if (!input) return;
    const ta = input.querySelector("textarea");
    const sendBtn = getSendBtn(input);
    if (!sendBtn || !ta) return;
    const key = sessionKey();
    const atts = state.attachments[key] || [];
    const wantDisabled = !(ta.value.trim() || atts.length > 0);
    if (sendBtn.disabled !== wantDisabled) {
      if (isRendering) {
        sendBtn.disabled = wantDisabled;
      } else {
        withRenderGuard(() => { sendBtn.disabled = wantDisabled; });
      }
    }
  };

  const scheduleSendButtonSync = () => {
    syncSendButtonState();
    queueMicrotask(syncSendButtonState);
    requestAnimationFrame(syncSendButtonState);
  };

  const withRenderGuard = fn => {
    if (isRendering) return;
    isRendering = true;
    try {
      fn();
    } finally {
      if (domObserver) domObserver.takeRecords();
      isRendering = false;
    }
  };

  const statusEl = t => {
    const ev = isResultsDemo ? t.resultEvidence : null;
    const m = ev ? (RESULT_BUCKET_META[ev.resultBucket] || STATUS_META.needs_review) : (STATUS_META[t.status] || { label: "확인 필요", tone: "needs" });
    const s = el("span", "naraPmStatus", m.label);
    s.dataset.tone = m.tone;
    s.dataset.testid = `pm-work-task-status-${t.id}`;
    return s;
  };

  const summarizeResults = () => {
    const counts = { required: 0, succeeded: 0, failed: 0, deferred: 0, missing: 0 };
    for (const t of state.tasks) {
      if (!t.resultEvidence) continue;
      counts.required += 1;
      const b = t.resultEvidence.resultBucket;
      if (Object.hasOwn(counts, b)) counts[b] += 1;
    }
    counts.sum = counts.succeeded + counts.failed + counts.deferred + counts.missing;
    counts.allComplete = counts.required > 0 && counts.succeeded === counts.required && counts.missing === 0 && counts.failed === 0 && counts.deferred === 0;
    return counts;
  };

  const retryResultTask = taskId => {
    const task = state.tasks.find(t => t.id === taskId);
    const ev = task?.resultEvidence;
    if (!task || !ev || ev.resultBucket !== "failed") return;
    const at = nextAt();
    const nextAttempt = ev.attempt + 1;
    task.resultEvidence = {
      ...ev,
      resultBucket: "deferred",
      attempt: nextAttempt,
      completionState: "재시도 확인 대기",
      deliveryState: "미전달",
      deliveryTone: "needs",
      deliveryDetail: "새 시도 대기 중",
      readLevel: "미전달",
      source: {
        ...ev.source,
        version: "미수신",
        bytes: "미수신",
        reasonCode: "retry_pending",
        channel: "재시도 요청",
      },
      reuseNote: `시도 ${nextAttempt} 기록됨 · 이전 시도의 성공을 재사용하지 않습니다.`,
      nextAction: ev.workKind === "code" ? "다시 시도했어요. 새 검사 결과를 기다려요." : "다시 시도했어요. 담당자의 확인을 기다려요.",
      updatedAt: at,
    };
    task.status = "running";
    task.turns.push({
      role: "assistant",
      text: `시도 ${nextAttempt}를 다시 요청했습니다. 이전 시도의 성공과 응답은 재사용하지 않으며 새로고침 뒤에도 유지됩니다.`,
      at,
    });
    if (!state.retriedIds.includes(taskId)) state.retriedIds.push(taskId);
    savePersistedResults();
    setPendingFocus(
      state.activeTaskId
        ? { type: "testid", testid: "work-task-back-to-pm" }
        : { type: "testid", testid: `pm-result-open-${taskId}` },
    );
    renderAll();
  };

  const resetResultsDemo = () => {
    try {
      window.sessionStorage.removeItem(RESULTS_STORAGE_KEY);
    } catch {
      state.retriedIds = [];
    }
    state.tasks = makeFixture();
    state.retriedIds = [];
    state.clockMin = 7;
    state.filter = "all";
    applyResultsDemoFixture(state.tasks, null);
    setPendingFocus({ type: "testid", testid: "pm-result-retry-slice-page" });
    renderAll();
  };

  const nextAt = () => {
    state.clockMin += 1;
    const h = 14 + Math.floor(state.clockMin / 60);
    const m = state.clockMin % 60;
    return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}`;
  };

  const isPhoneChatVisible = () => {
    const phoneMain = document.querySelector(".phoneMain");
    if (!phoneMain) return false;
    const chatTab = phoneMain.querySelector('.phonetabs button[aria-label="대화"]');
    if (chatTab && !chatTab.hasAttribute("aria-current")) return false;
    return Boolean(phoneMain.querySelector(".phonewrite") && phoneMain.querySelector(".historyLog, .scroll"));
  };

  const getDesktopRailState = () => {
    const rail = document.querySelector(".rail, aside.rail");
    const visible = Boolean(rail && !rail.closest("[hidden]") && rail.getBoundingClientRect().width > 120);
    return { rail, visible };
  };

  const mountIntoLog = (log, node) => {
    const host = log?.querySelector("[data-pm-body]");
    if (!host?.updateSlots) return;
    const session = sessionKey();
    const switched = host.dataset.session !== session;
    const summary = node.querySelector('[data-testid="pm-results-summary-card"]');
    const firstResults = summary && !host.dataset.session;
    if (switched) {
      if (host.dataset.session === "pm") state.previousTop = log.scrollTop;
      host.dataset.session = session;
      document.dispatchEvent(new CustomEvent("nara-pm-context", { detail:{key:session, role:activeTask()?.title || "대표 PM"} }));
    }
    host.follow = state.scrollToBottom && !(summary && switched);
    host.restoreTop = switched ? (session === "pm" ? state.previousTop || 0 : 0) : log.scrollTop;
    state.scrollToBottom = false;
    host.replaceChildren(node);
    fitEvidence(node);
    if (firstResults) host.summary = summary;
    host.updateSlots([...node.querySelectorAll(".sentSlot")].map(target => ({target,turn:target.turn})));
  };

  const saveCurrentDraft = () => {
    const ta = document.querySelector('[data-part="input"] textarea');
    if (!ta) return;
    const key = ta.dataset.naraPmSession || sessionKey();
    state.drafts[key] = ta.value;
  };

  const openTask = (id, fromSheet = false, focusSpec = null) => {
    saveCurrentDraft();
    const closingOverlay = fromSheet || state.railDrawerOpen;
    state.activeTaskId = id;
    state.menuOpen = false;
    if (fromSheet) state.sheetOpen = false;
    state.railDrawerOpen = false;
    const t = activeTask();
    state.scrollToBottom = Boolean(t && t.turns.length > 2);
    if (focusSpec) setPendingFocus(focusSpec);
    else if (closingOverlay) setPendingFocus({ type: "testid", testid: "work-task-back-to-pm" });
    renderAll();
  };

  const goBackToPm = () => {
    saveCurrentDraft();
    const prevTaskId = state.activeTaskId;
    state.activeTaskId = null;
    state.menuOpen = false;
    state.scrollToBottom = true;
    setPendingFocus({ type: "back-to-pm", prevTaskId });
    renderAll();
  };

  const recordDirectInstruction = (task, text, staleNotice, atts = []) => {
    const at = nextAt();
    const rid = `rel-${state.relays.length + 1}`;
    state.relays.push({ id: rid, taskId: task.id, taskTitle: task.title, text: text || atts.join(", "), at, acked: false });
    task.turns.push({ role: "user", text, at, relayId: rid, atts });
    task.status = "running";
    if (task.request) {
      task.request = null;
      task.staleNotice = staleNotice;
    }
  };

  const ackRelays = () => {
    const pend = waitingRelays();
    if (!pend.length) return;
    for (const r of pend) r.acked = true;
    const relayedIds = new Set(pend.map(r => r.taskId));
    const posterTask = state.tasks.find(t => t.id === "slice-poster");
    const copyTask = state.tasks.find(t => t.id === "slice-copy");
    const mailTask = state.tasks.find(t => t.id === "slice-mail");
    const mailNote = mailTask?.request?.type === "send"
      ? "발송 본문('내일 10시') 재확인 · 실제 발송은 건마다 별도 승인 필요"
      : "발송 상태 확인 · 실제 발송은 건마다 별도 승인 필요";
    state.pmTurns.push({
      role: "assistant", at: nextAt(),
      text: `${pend.map(r => `${r.taskTitle}("${r.text}")`).join(", ")} 요청을 확인했어요. 관련 작업을 함께 점검했습니다. 실제 게시·메일 발송은 건마다 별도 승인 시에만 진행합니다.`,
      impacts: [
        { taskId: "slice-poster", title: "포스터 시안", note: relayedIds.has("slice-poster") && posterTask ? `수정 반영 중 (${todoCount(posterTask)})` : "날짜·시안 재확인 필요" },
        { taskId: "slice-copy", title: "광고 문구", note: relayedIds.has("slice-copy") && copyTask ? `문구 수정 반영 중 (${todoCount(copyTask)})` : "'내일' 문구 재확인 필요" },
        { taskId: "slice-mail", title: "게시 준비", note: mailNote },
        { taskId: "slice-page", title: "앱 수정", note: "시안·문구 확정 뒤 반영" },
      ],
    });
    state.scrollToBottom = true;
    renderAll();
  };

  const sendActiveMessage = () => {
    const ta = document.querySelector('[data-part="input"] textarea');
    const key = sessionKey();
    const raw = ta && (!ta.dataset.naraPmSession || ta.dataset.naraPmSession === key) ? ta.value : (state.drafts[key] || "");
    const text = raw.trim();
    const atts = (state.attachments[key] || []).slice();
    if (!text && !atts.length) return;
    const task = activeTask();
    if (task) {
      recordDirectInstruction(task, text, "이전 요청은 수정이 끝나면 다시 확인해요.", atts);
    } else {
      state.pmTurns.push({ role: "user", text, at: nextAt(), atts });
      if (waitingRelays().length) ackRelays();
    }
    document.querySelector("[data-pm-body]")?.beforeSend?.((task?.turns || state.pmTurns).findLast(turn => turn.role === "user"));
    state.drafts[key] = "";
    state.attachments[key] = [];
    if (ta) setNativeValue(ta, "");
    state.scrollToBottom = true;
    renderAll();
  };

  const addDraftAttachment = () => {
    const key = sessionKey();
    state.attachSeq += 1;
    const list = state.attachments[key] || (state.attachments[key] = []);
    list.push(`${key === "pm" ? "pm" : key}-첨부-${state.attachSeq}.png`);
    renderAll();
  };

  const restoreOpenerFocus = () => {
    if (!state.lastOpenerTestId) return;
    const node = document.querySelector(`[data-testid="${state.lastOpenerTestId}"]`);
    state.lastOpenerTestId = null;
    if (node) node.focus({ preventScroll: true });
  };

  const applyPendingFocus = () => {
    if (!pendingFocus) return;
    const spec = pendingFocus;
    pendingFocus = null;
    let target = null;
    if (spec.type === "filter") {
      const root = spec.container ? document.querySelector(spec.container) : document;
      target = (root || document).querySelector(`.naraPmFilterBtn[data-pm-filter="${spec.filter}"]`);
    } else if (spec.type === "testid") {
      const root = spec.container ? document.querySelector(spec.container) : document;
      target = (root || document).querySelector(`[data-testid="${spec.testid}"]`) || document.querySelector(`[data-testid="${spec.testid}"]`);
    } else if (spec.type === "menuitem") {
      target = document.querySelector(`.naraPmMenuPop [role="menuitem"]`);
    } else if (spec.type === "radio") {
      target = [...document.querySelectorAll('input[type="radio"]')].find(r => r.name === spec.name && r.value === spec.value) || null;
    } else if (spec.type === "attach-rm") {
      target = [...document.querySelectorAll(".naraPmAttachChip button")].find(b => b.getAttribute("aria-label") === `${spec.name} 제거`) || null;
    } else if (spec.type === "attach-btn") {
      target = getAttachBtn(getComposerInput());
    } else if (spec.type === "back-to-pm") {
      const { visible } = getDesktopRailState();
      if (visible && spec.prevTaskId) {
        target = document.querySelector(`.rail [data-testid="pm-work-task-row-${spec.prevTaskId}"]`);
      }
      if (!target) {
        target = document.querySelector('[data-testid="pm-work-tasks-toggle"], [data-testid="pm-work-tasks-mobile-trigger"], [data-part="input"] textarea');
      }
    } else if (spec.type === "decision-after") {
      target = document.querySelector('[data-testid="work-task-back-to-pm"], [data-part="input"] textarea');
    } else if (spec.type === "textarea") {
      const ta = document.querySelector('[data-part="input"] textarea');
      if (ta) {
        ta.focus({ preventScroll: true });
        if (typeof spec.start === "number" && typeof spec.end === "number") {
          try { ta.setSelectionRange(spec.start, spec.end, spec.dir || "none"); } catch {}
        }
      }
      return;
    }
    if (target) target.focus({ preventScroll: true });
  };

  const makeTodoSection = task => {
    const wrap = el("div", "naraPmTodo");
    wrap.dataset.testid = `pm-work-task-todos-${task.id}`;
    const head = el("div", "naraPmTodoHead");
    head.append(el("span", null, "할 일"), el("span", null, todoCount(task)));
    const bar = el("div", "progressParts");
    for (const td of task.todos) {
      const seg = el("i");
      if (td.state === "done") seg.className = "past";
      else if (td.state === "active") seg.className = "now";
      bar.append(seg);
    }
    const ul = el("ul", "naraPmTodoList");
    for (const td of task.todos) {
      const li = el("li", "naraPmTodoItem");
      li.dataset.state = td.state;
      const ic = el("span");
      ic.innerHTML = markHtml(td.state);
      li.append(ic, el("span", null, td.title), el("small", null, td.state === "done" ? "완료" : td.state === "active" ? "진행" : "대기"));
      ul.append(li);
    }
    wrap.append(head, bar, ul);
    return wrap;
  };

  const makeTurns = (turns, speaker = "담당") => {
    const frag = document.createDocumentFragment();
    for (const tr of turns) {
      const wrap = el("div", "naraPmTurn");
      wrap.dataset.role = tr.role;
      if (tr.role === "user") {
        const target = el("div", "sentSlot");
        target.turn = tr;
        wrap.append(target);
      } else wrap.append(el("p","naraPmAssistantText",tr.text));
      if (tr.atts?.length && (tr.role !== "user" || tr.text)) {
        const ar = el("div", "naraPmTurnMeta", `첨부: ${tr.atts.join(", ")}`);
        wrap.append(ar);
      }
      if (tr.links && state.planApproved) {
        const links = el("div", "naraPmInlineLinks");
        for (const t of state.tasks) {
          const b = el("button", "naraPmInlineLink", t.title);
          b.type = "button";
          b.dataset.testid = `pm-msg-link-${t.id}`;
          b.addEventListener("click", () => openTask(t.id, false, { type: "testid", testid: "work-task-back-to-pm" }));
          links.append(b);
        }
        wrap.append(links);
      }
      if (tr.impacts?.length) {
        const ul = el("ul", "naraPmImpactList");
        for (const im of tr.impacts) {
          const li = el("li");
          const lb = el("button", null, im.title);
          lb.type = "button";
          lb.addEventListener("click", () => openTask(im.taskId, false, { type: "testid", testid: "work-task-back-to-pm" }));
          li.append(lb, el("small", null, im.note));
          ul.append(li);
        }
        wrap.append(ul);
      }
      const meta = el("div", "naraPmTurnMeta");
      if (tr.role !== "user") meta.append(el("span", null, `${speaker} · ${tr.at}`));
      if (tr.relayId) {
        const rel = state.relays.find(r => r.id === tr.relayId);
        if (rel) {
          const st = el("span", rel.acked ? "naraPmRelayAcked" : "naraPmRelayText", rel.acked ? "PM 응답에 포함" : "PM에게 전달 대기");
          st.dataset.testid = `pm-relay-status-${activeTask()?.id || rel.taskId}`;
          meta.append(st);
        }
      }
      if (meta.childNodes.length) wrap.append(meta);
      frag.append(wrap);
    }
    return frag;
  };

  const makePlanCard = () => {
    if (state.planApproved) return null;
    if (state.planRejected) {
      const card = el("section", "naraPmCard");
      card.dataset.testid = "pm-plan-rejected-card";
      card.append(el("p", "naraPmCardDesc", "계획을 거절했어요. 새 작업은 시작하지 않습니다."));
      const acts = el("div", "naraPmCardActions");
      const reopen = el("button", "b", "계획 다시 보기");
      reopen.type = "button";
      reopen.dataset.testid = "pm-plan-reopen-btn";
      reopen.addEventListener("click", () => {
        state.planRejected = false;
        setPendingFocus({ type: "testid", testid: "pm-plan-approve-btn" });
        renderAll();
      });
      acts.append(reopen);
      card.append(acts);
      return card;
    }
    const card = el("section", "naraPmCard");
    card.dataset.testid = "pm-plan-approval-card";
    const head = el("div", "naraPmCardHead");
    head.append(el("h2", "naraPmCardTitle", "한 계획으로 나눠서 진행할까요?"), el("span", "naraPmStatus", "계획 승인"));
    const ul = el("ul", "naraPmPlanList");
    for (const t of state.tasks) {
      const li = el("li", "naraPmPlanItem");
      li.append(el("span", null, t.title), el("small", null, t.waitingFor.length ? `${t.waitingFor.join(", ")} 뒤` : t.provider));
      ul.append(li);
    }
    const acts = el("div", "naraPmCardActions");
    const ok = el("button", "b p", "계획 승인하고 실행");
    ok.type = "button";
    ok.dataset.testid = "pm-plan-approve-btn";
    ok.addEventListener("click", () => {
      state.planApproved = true;
      state.planRejected = false;
      setPendingFocus({ type: "back-to-pm", prevTaskId: state.tasks[0]?.id || null });
      renderAll();
    });
    const no = el("button", "b", "거절");
    no.type = "button";
    no.dataset.testid = "pm-plan-reject-btn";
    no.addEventListener("click", () => {
      state.planApproved = false;
      state.planRejected = true;
      state.pmTurns.push({ role: "assistant", text: "계획을 거절했어요. 새 작업은 시작하지 않습니다.", at: nextAt() });
      state.scrollToBottom = true;
      setPendingFocus({ type: "testid", testid: "pm-plan-reopen-btn" });
      renderAll();
    });
    acts.append(ok, no);
    card.append(head, ul);
    const warning = permission?.view(renderAll);
    if (warning) card.append(warning);
    card.append(acts);
    return card;
  };

  const makeDecision = task => {
    if (!task.request) return task.staleNotice ? el("p", "naraPmStaleNote", task.staleNotice) : null;
    const req = task.request;
    const card = el("section", "naraPmCard");
    card.dataset.testid = `pm-task-decision-${task.id}`;
    const head = el("div", "naraPmCardHead");
    const badge = el("span", "naraPmStatus", req.type === "send" ? "발송 별도 승인" : "결과 확인");
    if (req.type === "send") badge.dataset.tone = "needs";
    head.append(el("h2", "naraPmCardTitle", req.title), badge);
    card.append(head);

    if (req.type === "send") {
      card.append(...TeamWork.deliveryDetails(TeamWork.node,req));
      const acts = el("div", "naraPmCardActions");
      const ok = el("button", "b p", "발송 승인");
      ok.type = "button";
      ok.dataset.testid = `pm-send-approve-${task.id}`;
      ok.addEventListener("click", () => {
        task.request = null;
        task.status = "waiting";
        task.staleNotice = "승인한 예시입니다. 실제로 발송하지 않았어요.";
        setPendingFocus({ type: "decision-after" });
        renderAll();
      });
      const no = el("button", "b", "거절");
      no.type = "button";
      no.dataset.testid = `pm-send-deny-${task.id}`;
      no.addEventListener("click", () => {
        task.request = null;
        task.status = "waiting";
        task.staleNotice = "발송을 거절했어요. 외부로 보내지 않았습니다.";
        setPendingFocus({ type: "decision-after" });
        renderAll();
      });
      acts.append(ok, no);
      card.append(acts);
    } else if (req.type === "choice") {
      const ch = el("div", "naraPmChoices");
      ch.setAttribute("role", "radiogroup");
      for (const opt of req.options) {
        const lbl = el("label", "naraPmChoiceRow");
        lbl.dataset.selected = String(req.selected === opt);
        const inp = el("input");
        inp.type = "radio";
        inp.name = `choice-${task.id}`;
        inp.value = opt;
        inp.checked = req.selected === opt;
        inp.addEventListener("change", () => {
          req.selected = opt;
          setPendingFocus({ type: "radio", name: `choice-${task.id}`, value: opt });
          renderAll();
        });
        lbl.append(inp, el("span", null, opt));
        ch.append(lbl);
      }
      card.append(ch);
      const acts = el("div", "naraPmCardActions");
      const ok = el("button", "b p", "선택 승인");
      ok.type = "button";
      ok.dataset.testid = `pm-choice-approve-${task.id}`;
      ok.addEventListener("click", () => {
        task.request = null;
        task.status = "running";
        setPendingFocus({ type: "decision-after" });
        renderAll();
      });
      const rv = el("button", "b", "수정 요청");
      rv.type = "button";
      rv.dataset.testid = `pm-choice-revise-${task.id}`;
      rv.addEventListener("click", () => {
        recordDirectInstruction(task, "수정을 요청합니다.", "수정 요청을 남겼어요. 새 결과가 나오면 다시 확인해요.");
        state.scrollToBottom = true;
        setPendingFocus({ type: "decision-after" });
        renderAll();
      });
      acts.append(ok, rv);
      card.append(acts);
    } else {
      card.append(el("div", "naraPmPreviewBox", req.body));
      const acts = el("div", "naraPmCardActions");
      const ok = el("button", "b p", "승인");
      ok.type = "button";
      ok.dataset.testid = `pm-result-approve-${task.id}`;
      ok.addEventListener("click", () => {
        task.request = null;
        task.status = "running";
        setPendingFocus({ type: "decision-after" });
        renderAll();
      });
      const rv = el("button", "b", "수정 요청");
      rv.type = "button";
      rv.dataset.testid = `pm-result-revise-${task.id}`;
      rv.addEventListener("click", () => {
        recordDirectInstruction(task, "수정을 요청합니다.", "수정 요청을 남겼어요. 새 결과가 나오면 다시 확인해요.");
        state.scrollToBottom = true;
        setPendingFocus({ type: "decision-after" });
        renderAll();
      });
      acts.append(ok, rv);
      card.append(acts);
    }
    return card;
  };

  const makeMoreMenu = task => {
    const wrap = el("div", "naraPmMoreMenu");
    const btn = el("button", "naraPmIconBtn");
    btn.type = "button";
    btn.dataset.testid = `pm-task-more-${task.id}`;
    btn.setAttribute("aria-label", "작업 관리");
    btn.setAttribute("aria-haspopup", "menu");
    btn.setAttribute("aria-expanded", String(state.menuOpen));
    btn.innerHTML = iconMarkup("dots", 16);
    btn.addEventListener("click", e => {
      e.stopPropagation();
      state.menuOpen = !state.menuOpen;
      if (state.menuOpen) {
        state.lastOpenerTestId = btn.dataset.testid;
        setPendingFocus({ type: "menuitem", taskId: task.id });
      } else {
        setPendingFocus({ type: "testid", testid: btn.dataset.testid });
      }
      renderAll();
    });
    wrap.append(btn);
    if (state.menuOpen) {
      const pop = el("div", "naraPmMenuPop");
      pop.setAttribute("role", "menu");
      const toggle = el("button", null, task.status === "paused" ? "이어 가기" : "멈추기");
      toggle.type = "button";
      toggle.setAttribute("role", "menuitem");
      toggle.addEventListener("click", e => {
        e.stopPropagation();
        task.status = task.status === "paused" ? "running" : "paused";
        state.menuOpen = false;
        setPendingFocus({ type: "testid", testid: btn.dataset.testid });
        renderAll();
      });
      pop.append(toggle);
      wrap.append(pop);
    }
    return wrap;
  };

  const evidenceChoices = new Map();
  const fitEvidence = (scope = document) => {
    scope.querySelectorAll("[data-evidence]").forEach(card => {
      const content = card.querySelector(".naraPmEvidence");
      const trigger = card.querySelector("[aria-controls]");
      const width = parseFloat(getComputedStyle(card).getPropertyValue("--sz-evidence-open"));
      const compact = card.clientWidth < width;
      const expanded = evidenceChoices.get(card.dataset.evidence) ?? !compact;
      card.dataset.compact = String(compact);
      content.hidden = !expanded;
      trigger.textContent = expanded ? "근거 접기" : "근거 보기";
      trigger.setAttribute("aria-expanded",String(expanded));
    });
  };
  const makeResultEvidenceCard = (task, { showOpen = true } = {}) => {
    const ev = task.resultEvidence;
    if (!ev) return null;
    const bm = RESULT_BUCKET_META[ev.resultBucket] || { label: "확인 필요", tone: "needs" };
    const card = el("section", "naraPmCard naraPmResultCard");
    card.dataset.evidence = [task.id,ev.attempt,showOpen].join("-");
    card.dataset.testid = showOpen ? `pm-result-row-${task.id}` : `pm-result-detail-${task.id}`;
    const head = el("div", "naraPmCardHead");
    const titleWrap = el("div", "naraPmResultTitleGroup");
    titleWrap.append(el("h3", "naraPmCardTitle", task.title), el("span", "naraPmResultKind", `${ev.workKindLabel} · 시도 ${ev.attempt}`));
    const badges = el("div", "naraPmResultBadges");
    const st = el("span", "naraPmStatus", bm.label);
    st.dataset.tone = bm.tone;
    st.dataset.testid = `pm-result-outcome-${task.id}`;
    badges.append(st);
    head.append(titleWrap, badges);
    card.append(head);

    card.append(el("p","naraPmNext",ev.nextAction));
    const kv = el("dl", "naraPmKv naraPmResultKv");
    kv.append(el("dt", null, "완료 기준"), el("dd", null, `${ev.completionRule} · ${ev.completionState}`));
    const delVal = el("dd", "naraPmResultToneText", `${ev.deliveryState} · ${ev.deliveryDetail}`);
    delVal.dataset.tone = ev.deliveryTone;
    delVal.dataset.testid = `pm-result-delivery-${task.id}`;
    kv.append(el("dt", null, "전달 상태"), delVal);
    kv.append(el("dt", null, "확인 수준"), el("dd", null, ev.readLevel));
    kv.append(el("dt", null, "스킬 조회"), el("dd", null, ev.skillSupport || "지원함"));
    kv.append(el("dt", null, "결과 제출"), el("dd", null, ev.submitSupport));
    const details = el("div","naraPmEvidence");
    details.id = "pm-evidence-" + task.id;
    details.append(kv);
    const source = ev.source;
    const names = [source.origin,source.name,source.version,source.bytes,source.channel]
      .filter(value => value && !["미확인","미수신","관측 불가"].includes(value));
    const evidence = kv;
    evidence.append(el("dt",null,"실행 결과"),el("dd",null,`${bm.label} · ${ev.updatedAt}`));
    evidence.append(el("dt",null,"출처"),el("dd",null,names.length ? names.join(" · ") : "출처를 확인할 수 없어요."));
    if (source.reasonCode) evidence.append(el("dt",null,"사유 코드"),el("dd",null,source.reasonCode));
    if (ev.reuseNote) details.append(el("p","naraPmCardDesc",ev.reuseNote));
    const acts = el("div", "textActions");
    const toggle = el("button","textAction","근거 보기");
    toggle.type = "button";
    toggle.setAttribute("aria-controls",details.id);
    toggle.addEventListener("click", () => {
      evidenceChoices.set(card.dataset.evidence,details.hidden);
      fitEvidence(card.parentElement);
    });
    acts.append(toggle);
    if (showOpen) {
      const openBtn = el("button", "textAction", "작업 열기");
      openBtn.type = "button";
      openBtn.dataset.testid = `pm-result-open-${task.id}`;
      openBtn.addEventListener("click", () => openTask(task.id, false, { type: "testid", testid: "work-task-back-to-pm" }));
      acts.append(openBtn);
    }
    if (ev.resultBucket === "failed") {
      const retry = el("button", "textAction", "다시 시도");
      retry.dataset.priority = "primary";
      retry.type = "button";
      retry.dataset.testid = `pm-result-retry-${task.id}`;
      retry.addEventListener("click", () => retryResultTask(task.id));
      acts.append(retry);
    }
    card.append(acts,details);
    return card;
  };

  const makeResultsSummarySection = () => {
    const s = summarizeResults();
    const wrap = el("div", "naraPmResultsWrap");
    wrap.dataset.testid = "pm-results-overview";

    const card = el("section", "naraPmCard naraPmResultCard");
    card.dataset.testid = "pm-results-summary-card";
    const head = el("div", "naraPmCardHead");
    head.append(el("h2", "naraPmCardTitle", "작업 결과와 근거"));
    const badges = el("div", "naraPmResultBadges");
    const approved = el("span", "naraPmStatus", "승인된 계획");
    approved.dataset.tone = "neutral";
    const gate = el("span", "naraPmStatus", s.allComplete ? "완료 조건 충족" : "전체 완료 아님");
    gate.dataset.tone = s.allComplete ? "done" : "needs";
    gate.dataset.testid = "pm-results-overall-gate";
    badges.append(approved, gate);
    head.append(badges);
    card.append(head);

    const grid = el("div", "naraPmTotalsGrid");
    grid.dataset.testid = "pm-results-totals";
    for (const [key, label, val, tone] of [
      ["required", "필수", s.required, "neutral"],
      ["succeeded", "성공", s.succeeded, "done"],
      ["failed", "실패", s.failed, s.failed > 0 ? "failed" : "neutral"],
      ["deferred", "보류", s.deferred, s.deferred > 0 ? "needs" : "neutral"],
      ["missing", "누락", s.missing, s.missing > 0 ? "needs" : "neutral"],
    ]) {
      const cell = el("div", "naraPmTotalCell");
      cell.dataset.testid = `pm-results-total-${key}`;
      cell.dataset.tone = tone;
      cell.append(el("small", null, label), el("strong", null, String(val)));
      grid.append(cell);
    }
    card.append(grid);

    const sumText = s.sum === s.required
      ? `필수 ${s.required}건 중 ${s.succeeded}건이 끝났어요.`
      : `합계 불일치 (${s.sum} / 필수 ${s.required})`;
    card.append(el("p", "naraPmCardDesc", `${sumText} 확인할 결과가 없으면 완료로 세지 않아요.`));
    if (state.retriedIds.length > 0) {
      const acts = el("div", "naraPmCardActions");
      const meta = el("span", "naraPmResultPersistNote", `재시도 기록 ${state.retriedIds.length}건 · 새로고침 후 유지`);
      const reset = el("button", "b q", "예시 초기화");
      reset.type = "button";
      reset.dataset.testid = "pm-result-reset-btn";
      reset.addEventListener("click", resetResultsDemo);
      acts.append(meta, reset);
      card.append(acts);
    }
    wrap.append(card);

    const list = el("div", "naraPmResultsList");
    list.dataset.testid = "pm-results-task-list";
    for (const t of state.tasks) {
      const item = makeResultEvidenceCard(t, { showOpen: true });
      if (item) list.append(item);
    }
    wrap.append(list);
    return wrap;
  };

  const buildTaskList = (inSheet = false, containerSel = ".rail") => {
    const root = el("div", "naraPmRail");
    if (!state.planApproved) return root;
    root.dataset.testid = "pm-work-tasks-panel";
    if (!inSheet) {
      const head = el("div", "naraPmRailHead");
      head.append(el("b", null, "작업 목록"), el("span", null, `${state.tasks.length}`));
      root.append(head);
    }
    const filters = el("div", "naraPmFilterBar");
    filters.setAttribute("role", "group");
    const filterDefs = isResultsDemo
      ? (() => {
        const s = summarizeResults();
        return [
          ["all", `전체 ${s.required}`],
          ["succeeded", `성공 ${s.succeeded}`],
          ["failed", `실패 ${s.failed}`],
          ["deferred", `보류 ${s.deferred}`],
          ["missing", `누락 ${s.missing}`],
        ];
      })()
      : [
        ["all", `전체 ${state.tasks.length}`],
        ["needs_review", `확인 필요 ${state.tasks.filter(t => t.status === "needs_review").length}`],
        ["running", `진행 중 ${state.tasks.filter(t => t.status === "running").length}`],
      ];
    for (const [k, label] of filterDefs) {
      const b = el("button", "naraPmFilterBtn", label);
      b.type = "button";
      b.dataset.pmFilter = k;
      b.setAttribute("aria-pressed", String(state.filter === k));
      b.addEventListener("click", () => {
        state.filter = k;
        setPendingFocus({ type: "filter", filter: k, container: containerSel });
        renderAll();
      });
      filters.append(b);
    }
    root.append(filters);

    const list = el("div", "naraPmTaskList");
    const rows = state.filter === "all"
      ? state.tasks
      : isResultsDemo
        ? state.tasks.filter(t => t.resultEvidence?.resultBucket === state.filter)
        : state.tasks.filter(t => t.status === state.filter);
    for (const t of rows) {
      const row = el("button", "naraPmTaskRow");
      row.type = "button";
      row.dataset.testid = `pm-work-task-row-${t.id}`;
      row.dataset.active = String(state.activeTaskId === t.id);
      const top = el("div", "naraPmTaskHead");
      top.append(el("span", "naraPmTaskTitle", t.title), statusEl(t));
      const meta = [t.provider];
      if (isResultsDemo && t.resultEvidence) {
        meta.push(t.resultEvidence.workKindLabel, `시도 ${t.resultEvidence.attempt}`, t.resultEvidence.deliveryState);
      } else {
        if (t.todos?.length) meta.push(`할 일 ${todoCount(t)}`);
        if (t.elapsed) meta.push(t.elapsed);
      }
      row.append(top, el("span", "naraPmTaskMeta", meta.join(" · ")));
      row.addEventListener("click", () => {
        const focusSpec = !inSheet && containerSel === ".rail"
          ? { type: "testid", testid: `pm-work-task-row-${t.id}`, container: ".rail" }
          : { type: "testid", testid: "work-task-back-to-pm" };
        openTask(t.id, inSheet, focusSpec);
      });
      list.append(row);
      if (t === permission?.task) {
        const warning = permission.view(renderAll);
        if (warning) list.append(warning);
      }
    }
    root.append(list);
    return root;
  };

  const buildPmBody = () => {
    const scroll = el("div", "naraPmCenterScroll");
    if (isResultsDemo) {
      scroll.append(makeTurns(state.pmTurns.slice(0,2), "대표 PM"));
      scroll.append(makeResultsSummarySection());
      scroll.append(makeTurns(state.pmTurns.slice(2), "대표 PM"));
    } else scroll.append(makeTurns(state.pmTurns, "대표 PM"));
    const pend = waitingRelays();
    if (pend.length > 0) {
      const line = el("div", "naraPmRelayLine");
      line.dataset.testid = "pm-relay-pending-line";
      line.append(el("span", null, `전달 대기 변경 ${pend.length}건`));
      const act = el("button", "naraPmLinkAction", "다음 PM 응답 보기");
      act.type = "button";
      act.dataset.testid = "pm-relay-ack-btn";
      act.addEventListener("click", () => {
        setPendingFocus({ type: "textarea" });
        ackRelays();
      });
      line.append(act);
      scroll.append(line);
    }
    const plan = makePlanCard();
    if (plan) scroll.append(plan);
    return scroll;
  };

  const buildTaskBody = task => {
    const scroll = el("div", "naraPmCenterScroll");
    if (isResultsDemo) {
      const evCard = makeResultEvidenceCard(task, { showOpen: false });
      if (evCard) scroll.append(evCard);
    }
    if (task.todos?.length) scroll.append(makeTodoSection(task));
    scroll.append(makeTurns(task.turns));
    const dec = makeDecision(task);
    if (dec) scroll.append(dec);
    return scroll;
  };

  const buildBackBar = task => {
    const bar = el("div", "naraPmBackBar");
    const grp = el("div", "naraPmBackGroup");
    const back = el("button", "naraPmBackBtn");
    back.type = "button";
    back.dataset.testid = "work-task-back-to-pm";
    back.innerHTML = iconMarkup("l", 14);
    back.append(el("span", null, "PM 대화"));
    const unread = state.pmTurns.slice(state.lastSeenPmTurn).filter(t => t.role === "assistant").length;
    if (unread > 0) {
      const b = el("span", "naraPmUnreadBadge", `+${unread}`);
      b.dataset.testid = "work-task-back-to-pm-count";
      back.append(b);
    }
    back.addEventListener("click", goBackToPm);
    grp.append(back, statusEl(task));
    bar.append(grp, makeMoreMenu(task));
    return bar;
  };

  const syncNativeComposer = () => {
    const input = getComposerInput();
    if (!input) return;
    const ta = input.querySelector("textarea");
    const key = sessionKey();
    const task = activeTask();
    const placeholder = task ? `${task.title} 담당에게 메시지` : "대표 PM에게 메시지";
    if (ta) {
      ta.placeholder = inPhoneView() || input.clientWidth < 480 ? "메시지 입력" : placeholder;
      ta.setAttribute("aria-label", placeholder);
      if (state.drafts[key] === undefined && !ta.dataset.naraPmSession && ta.value) {
        state.drafts[key] = ta.value;
      }
      const want = state.drafts[key] || "";
      ta.dataset.naraPmSession = key;
      if (ta.value !== want) setNativeValue(ta, want);
    }
    document.querySelectorAll(".naraPmAttachRow").forEach(n => n.remove());
    const atts = state.attachments[key] || [];
    if (atts.length > 0 && ta) {
      const row = el("div", "naraPmAttachRow");
      row.dataset.testid = "pm-draft-attachments";
      for (const name of atts) {
        const chip = el("span", "naraPmAttachChip");
        chip.append(el("span", null, name));
        const rm = el("button", null, "×");
        rm.type = "button";
        rm.setAttribute("aria-label", `${name} 제거`);
        rm.addEventListener("click", () => {
          const cur = state.attachments[key] || [];
          const idx = cur.indexOf(name);
          state.attachments[key] = cur.filter(x => x !== name);
          const rem = state.attachments[key];
          if (rem.length > 0) setPendingFocus({ type: "attach-rm", name: rem[Math.min(idx, rem.length - 1)] });
          else setPendingFocus({ type: "attach-btn" });
          renderAll();
        });
        chip.append(rm);
        row.append(chip);
      }
      if (input.classList.contains("phonewrite")) input.before(row);
      else ta.before(row);
    }
    scheduleSendButtonSync();
  };

  const bindNativeComposerOnce = () => {
    if (document.body.dataset.naraPmInputBound === "1") return;
    document.body.dataset.naraPmInputBound = "1";
    const onComposerInput = e => {
      if (isSyncingComposer) return;
      const ta = e.target.closest?.('[data-part="input"] textarea');
      if (!ta) return;
      const key = ta.dataset.naraPmSession || sessionKey();
      state.drafts[key] = ta.value;
      if (key === sessionKey()) scheduleSendButtonSync();
    };
    document.addEventListener("input", onComposerInput, true);
    document.addEventListener("input", e => {
      if (isSyncingComposer) return;
      const ta = e.target.closest?.('[data-part="input"] textarea');
      if (ta && (!ta.dataset.naraPmSession || ta.dataset.naraPmSession === sessionKey())) scheduleSendButtonSync();
    }, false);
    document.addEventListener("compositionend", onComposerInput, true);
    document.addEventListener("keydown", e => {
      const ta = e.target.closest?.('[data-part="input"] textarea');
      if (!ta || e.key !== "Enter") return;
      if (e.isComposing || e.keyCode === 229) return;
      if (inPhoneView()) return;
      if (e.shiftKey) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      sendActiveMessage();
    }, true);
    document.addEventListener("click", e => {
      const sendBtn = e.target.closest?.(`[data-part="input"] button.send, [data-part="input"] button[aria-label="보내기"], [data-part="input"] button[aria-label="메시지 보내기"], [data-part="input"] button[title="보내기"], [data-part="input"] button[title="메시지 보내기"]`);
      if (sendBtn) {
        e.preventDefault();
        e.stopImmediatePropagation();
        sendActiveMessage();
        return;
      }
    }, true);
    document.addEventListener("nara-attach", event => {
      if (event.target !== getComposerInput()) return;
      event.preventDefault();
      addDraftAttachment();
    });
  };

  const cleanupOverlays = () => {
    document.querySelectorAll(".naraPmSheetBackdrop, .naraPmRailDrawer").forEach(n => n.remove());
  };

  const cleanupPhonePmChrome = () => {
    document.querySelectorAll(".naraPmBackBar, .naraPmMobileLine, .naraPmAttachRow, .naraPmSheetBackdrop").forEach(n => n.remove());
    state.sheetOpen = false;
    sheetWasOpen = false;
  };

  const renderSheet = () => {
    if (!state.sheetOpen) {
      sheetWasOpen = false;
      return;
    }
    const newlyOpened = !sheetWasOpen;
    sheetWasOpen = true;
    const bg = el("div", "naraPmSheetBackdrop");
    bg.addEventListener("click", e => {
      if (e.target === bg) {
        state.sheetOpen = false;
        sheetWasOpen = false;
        renderAll();
        restoreOpenerFocus();
      }
    });
    const sh = TeamWork.sheet(TeamWork.node, "작업 목록", buildTaskList(true, ".naraPmSheet"), () => {
      state.sheetOpen = false;
      sheetWasOpen = false;
      renderAll();
      restoreOpenerFocus();
    });
    const cl = sh.querySelector(".naraPmBackBtn");
    sh.setAttribute("role", "dialog");
    sh.setAttribute("aria-modal", "true");
    sh.setAttribute("aria-label", "작업 목록");
    bg.append(sh);
    document.body.append(bg);
    if (newlyOpened && !pendingFocus) cl.focus({ preventScroll: true });
  };

  const renderDrawer = () => {
    if (!state.railDrawerOpen) {
      drawerWasOpen = false;
      return;
    }
    const newlyOpened = !drawerWasOpen;
    drawerWasOpen = true;
    const bg = el("div", "naraPmRailDrawer");
    bg.addEventListener("click", e => {
      if (e.target === bg) {
        state.railDrawerOpen = false;
        drawerWasOpen = false;
        renderAll();
        restoreOpenerFocus();
      }
    });
    const pan = el("aside", "naraPmRailDrawerPanel");
    const hd = el("div", "naraPmSheetHead");
    const cl = el("button", "naraPmBackBtn", "닫기");
    cl.type = "button";
    cl.addEventListener("click", () => {
      state.railDrawerOpen = false;
      drawerWasOpen = false;
      renderAll();
      restoreOpenerFocus();
    });
    hd.append(el("h2", null, "작업 목록"), cl);
    pan.append(hd, buildTaskList(false, ".naraPmRailDrawer"));
    bg.append(pan);
    document.body.append(bg);
    if (newlyOpened && !pendingFocus) cl.focus({ preventScroll: true });
  };

  const patchSidebar = () => {
    const side = document.querySelector(".sidebar, .mobilemenu");
    if (!side) return;
    for (const btn of side.querySelectorAll(".conversation")) {
      const txt = btn.textContent || "";
      if (txt.includes("대화 검색 속도 개선")) btn.textContent = "신청 페이지 준비 · PM";
      if (/앱 수정|포스터 시안|광고 문구|게시 준비/.test(txt)) btn.remove();
    }
  };

  const syncDesktopRailChrome = () => {
    const tb = document.querySelector(".titlebar");
    const { rail, visible: railVisible } = getDesktopRailState();
    const existingToggle = tb?.querySelector(".naraPmDeskToggleBtn") || null;
    if (state.planApproved && !railVisible && tb) {
      if (!existingToggle) {
        const tg = el("button", "naraPmDeskToggleBtn", `작업 ${state.tasks.length}`);
        tg.type = "button";
        tg.dataset.testid = "pm-work-tasks-toggle";
        tg.setAttribute("aria-haspopup", "dialog");
        tg.setAttribute("aria-expanded", String(state.railDrawerOpen));
        tg.addEventListener("click", () => {
          state.lastOpenerTestId = tg.dataset.testid;
          state.railDrawerOpen = !state.railDrawerOpen;
          renderAll();
        });
        tb.append(tg);
      } else {
        existingToggle.textContent = `작업 ${state.tasks.length}`;
        existingToggle.setAttribute("aria-expanded", String(state.railDrawerOpen));
      }
    } else if (existingToggle) {
      existingToggle.remove();
    }
    if (railVisible && rail) {
      if (state.railDrawerOpen) {
        state.railDrawerOpen = false;
        drawerWasOpen = false;
        document.querySelectorAll(".naraPmRailDrawer").forEach(n => n.remove());
      }
      if (state.planApproved) {
        if (!rail.querySelector(".naraPmDeskRailHost")) {
          const h = el("div", "naraPmDeskRailHost");
          h.append(buildTaskList(false, ".rail"));
          rail.replaceChildren(h);
        }
      } else if (rail.querySelector(".naraPmDeskRailHost")) {
        rail.replaceChildren();
      }
    }
  };

  const renderAll = () => {
    withRenderGuard(() => {
      const prevActive = document.activeElement;
      const preserveTa = !pendingFocus && prevActive?.matches?.('[data-part="input"] textarea')
        ? { start: prevActive.selectionStart, end: prevActive.selectionEnd, dir: prevActive.selectionDirection || "none" }
        : null;

      cleanupOverlays();
      document.body.classList.add("naraPmActive");
      document.body.classList.toggle("pandroid", isAndroidView());
      bindNativeComposerOnce();
      patchSidebar();

      const phoneMain = document.querySelector(".phoneMain");
      if (isPhone || phoneMain) {
        if (phoneMain && !isPhoneChatVisible()) {
          cleanupPhonePmChrome();
          return;
        }
        const task = activeTask();
        if (!task) state.lastSeenPmTurn = state.pmTurns.length;
        const titleNode = phoneMain?.querySelector(".phoneheader b.cut") || document.querySelector(".phoneheader b.cut");
        if (titleNode) titleNode.textContent = task ? task.title : "신청 페이지 준비 · PM";
        document.querySelectorAll(".naraPmBackBar, .naraPmMobileLine").forEach(n => n.remove());
        const ph = phoneMain?.querySelector(".phoneheader");
        const log = phoneMain?.querySelector(".historyLog, .scroll");
        if (task && ph) {
          const bar = buildBackBar(task);
          if (shortWindow.matches && log) log.prepend(bar);
          else ph.after(bar);
        }
        mountIntoLog(log, task ? buildTaskBody(task) : buildPmBody());
        if (state.planApproved) {
          const line = TeamWork.line(TeamWork.node, `작업 ${state.tasks.length}`, state.sheetOpen, () => {
            state.lastOpenerTestId = "pm-work-tasks-mobile-trigger";
            state.sheetOpen = true;
            renderAll();
          });
          line.querySelector("button").dataset.testid = "pm-work-tasks-mobile-trigger";
          const pw = phoneMain?.querySelector(".phonewrite");
          if (pw) pw.before(line);
          else if (phoneMain) phoneMain.append(line);
        }
        syncNativeComposer();
        renderSheet();
        if (pendingFocus) applyPendingFocus();
        else if (preserveTa && document.activeElement !== document.querySelector('[data-part="input"] textarea')) {
          setPendingFocus({ type: "textarea", ...preserveTa });
          applyPendingFocus();
        }
        return;
      }

      const task = activeTask();
      if (!task) state.lastSeenPmTurn = state.pmTurns.length;
      const titleNode = document.querySelector(".titlebar b.cut");
      if (titleNode) titleNode.textContent = task ? task.title : "신청 페이지 준비 · PM";
      document.querySelectorAll(".naraPmBackBar, .naraPmMobileLine").forEach(n => n.remove());

      const tb = document.querySelector(".titlebar");
      tb?.querySelector(".naraPmDeskToggleBtn")?.remove();
      const { rail, visible: railVisible } = getDesktopRailState();
      if (state.planApproved && !railVisible && tb) {
        const tg = el("button", "naraPmDeskToggleBtn", `작업 ${state.tasks.length}`);
        tg.type = "button";
        tg.dataset.testid = "pm-work-tasks-toggle";
        tg.setAttribute("aria-haspopup", "dialog");
        tg.setAttribute("aria-expanded", String(state.railDrawerOpen));
        tg.addEventListener("click", () => {
          state.lastOpenerTestId = tg.dataset.testid;
          state.railDrawerOpen = !state.railDrawerOpen;
          renderAll();
        });
        tb.append(tg);
      }

      const chat = document.querySelector(".chat");
      const log = chat?.querySelector(".historyLog, .scroll");
      if (task && chat && log) log.before(buildBackBar(task));
      mountIntoLog(log, task ? buildTaskBody(task) : buildPmBody());
      syncNativeComposer();

      if (railVisible && rail) {
        state.railDrawerOpen = false;
        drawerWasOpen = false;
        if (state.planApproved) {
          const h = el("div", "naraPmDeskRailHost");
          h.append(buildTaskList(false, ".rail"));
          rail.replaceChildren(h);
        } else {
          rail.replaceChildren();
        }
      } else {
        renderDrawer();
      }

      if (pendingFocus) applyPendingFocus();
      else if (preserveTa && document.activeElement !== document.querySelector('[data-part="input"] textarea')) {
        setPendingFocus({ type: "textarea", ...preserveTa });
        applyPendingFocus();
      }
    });
  };

  const reconcileDom = () => {
    if (isRendering) return;
    const phoneMain = document.querySelector(".phoneMain");
    if (phoneMain) {
      document.body.classList.toggle("pandroid", isAndroidView());
      const side = document.querySelector(".mobilemenu");
      if (side && [...side.querySelectorAll(".conversation")].some(b => /대화 검색 속도 개선|앱 수정|포스터 시안|광고 문구|게시 준비/.test(b.textContent || ""))) {
        withRenderGuard(patchSidebar);
      }
      if (!isPhoneChatVisible()) {
        if (document.querySelector(".naraPmBackBar, .naraPmMobileLine, .naraPmAttachRow, .naraPmSheetBackdrop")) {
          withRenderGuard(cleanupPhonePmChrome);
        }
        return;
      }
      const log = phoneMain.querySelector(".historyLog, .scroll");
      const task = activeTask();
      const key = sessionKey();
      const atts = state.attachments[key] || [];
      const ta = phoneMain.querySelector('[data-part="input"] textarea');
      const needsFull =
        !log?.querySelector(".naraPmCenterScroll") ||
        (Boolean(task) && !phoneMain.querySelector(".naraPmBackBar")) ||
        (!task && Boolean(phoneMain.querySelector(".naraPmBackBar"))) ||
        (state.planApproved && !phoneMain.querySelector(".naraPmMobileLine")) ||
        (!state.planApproved && Boolean(phoneMain.querySelector(".naraPmMobileLine"))) ||
        (ta && ta.dataset.naraPmSession !== key);
      if (needsFull) {
        renderAll();
        return;
      }
      const hasAttachRow = Boolean(document.querySelector(".naraPmAttachRow"));
      if ((atts.length > 0) !== hasAttachRow || Boolean(phoneMain.querySelector(".phonewrite .naraPmAttachRow"))) {
        withRenderGuard(syncNativeComposer);
        return;
      }
      syncSendButtonState();
      return;
    }

    const chat = document.querySelector(".chat");
    if (!chat) return;
    const log = chat.querySelector(".historyLog, .scroll");
    const task = activeTask();
    const key = sessionKey();
    const atts = state.attachments[key] || [];
    const ta = chat.querySelector('[data-part="input"] textarea');
    const needsFull =
      !log?.querySelector(".naraPmCenterScroll") ||
      (Boolean(task) && !chat.querySelector(".naraPmBackBar")) ||
      (!task && Boolean(chat.querySelector(".naraPmBackBar"))) ||
      (ta && ta.dataset.naraPmSession !== key);
    if (needsFull) {
      renderAll();
      return;
    }
    const tb = document.querySelector(".titlebar");
    const { rail, visible: railVisible } = getDesktopRailState();
    const hasToggle = Boolean(tb?.querySelector(".naraPmDeskToggleBtn"));
    const wantToggle = state.planApproved && !railVisible && Boolean(tb);
    const railMissingHost = state.planApproved && railVisible && Boolean(rail) && !rail.querySelector(".naraPmDeskRailHost");
    if (hasToggle !== wantToggle || railMissingHost || (railVisible && state.railDrawerOpen)) {
      withRenderGuard(syncDesktopRailChrome);
    }
    const hasAttachRow = Boolean(document.querySelector(".naraPmAttachRow"));
    if ((atts.length > 0) !== hasAttachRow) {
      withRenderGuard(syncNativeComposer);
      return;
    }
    syncSendButtonState();
  };

  const scheduleReconcile = () => {
    if (isRendering || syncQueued) return;
    syncQueued = true;
    queueMicrotask(() => {
      syncQueued = false;
      reconcileDom();
    });
  };

  const bindObserversOnce = () => {
    if (domObserver) return;
    const target = document.getElementById("root") || document.body;
    domObserver = new MutationObserver(() => {
      if (!isRendering) scheduleReconcile();
    });
    domObserver.observe(target, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["hidden", "disabled", "aria-current"],
    });
    shortWindow.addEventListener("change", renderAll);
    window.addEventListener("resize", () => {
      scheduleReconcile();
      requestAnimationFrame(scheduleReconcile);
    });
    if (typeof ResizeObserver === "function") {
      resizeObserver = new ResizeObserver(() => { fitEvidence();scheduleReconcile(); });
      const observeRoot = document.documentElement;
      if (observeRoot && observedContainer !== observeRoot) {
        observedContainer = observeRoot;
        resizeObserver.observe(observeRoot);
      }
    }
  };

  document.addEventListener("click", e => {
    if (state.menuOpen && !e.target?.closest?.(".naraPmMoreMenu")) {
      state.menuOpen = false;
      withRenderGuard(() => {
        document.querySelectorAll(".naraPmMenuPop").forEach(n => n.remove());
        document.querySelectorAll(".naraPmMoreMenu > button[aria-expanded]").forEach(b => b.setAttribute("aria-expanded", "false"));
      });
    }
  });

  document.addEventListener("keydown", e => {
    if (e.key === "Escape" && (state.sheetOpen || state.railDrawerOpen || state.menuOpen)) {
      if (e.defaultPrevented || e.isComposing || NaraParts.overlayAbove(".naraPmSheet")) return;
      const wasMenu = state.menuOpen;
      const t = activeTask();
      state.sheetOpen = false;
      state.railDrawerOpen = false;
      state.menuOpen = false;
      sheetWasOpen = false;
      drawerWasOpen = false;
      if (wasMenu && t) setPendingFocus({ type: "testid", testid: `pm-task-more-${t.id}` });
      renderAll();
      if (!wasMenu) restoreOpenerFocus();
    }
  });

  const boot = () => {
    if (!document.querySelector(".titlebar, .phoneheader")) {
      setTimeout(boot, 50);
      return;
    }
    bindObserversOnce();
    renderAll();
  };

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", boot, { once: true });
  else boot();
})();
