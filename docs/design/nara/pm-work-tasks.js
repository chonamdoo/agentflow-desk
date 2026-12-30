(() => {
  const params = new URLSearchParams(window.naraParams || "");
  const pmMode = params.get("pmWorkTasks");
  if (!pmMode) return;

  const isPhone = Boolean(params.get("phone"));
  const isAndroid = params.get("phone") === "android";
  const demo = params.get("pmDemo") || "";
  const DIRECT_MSG = "일정을 금요일로 바꿔 주세요";

  const STATUS_META = {
    waiting: { label: "대기", tone: "neutral" },
    running: { label: "진행 중", tone: "running" },
    needs_review: { label: "확인 필요", tone: "needs" },
    paused: { label: "멈춤", tone: "neutral" },
    done: { label: "완료", tone: "done" },
  };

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
    lastOpenerTestId: null,
    attachSeq: 0,
    clockMin: 7,
    scrollToBottom: false,
  };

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
  const waitingRelays = () => state.relays.filter(r => !r.acked);
  const todoCount = t => `${t.todos.filter(x => x.state === "done").length}/${t.todos.length}`;
  const setNativeValue = (ta, value) => {
    const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set;
    setter.call(ta, value);
    ta.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const statusEl = t => {
    const m = STATUS_META[t.status] || { label: "확인 필요", tone: "needs" };
    const s = el("span", "naraPmStatus", m.label);
    s.dataset.tone = m.tone;
    s.dataset.testid = `pm-work-task-status-${t.id}`;
    return s;
  };
  const nextAt = () => {
    state.clockMin += 1;
    const h = 14 + Math.floor(state.clockMin / 60);
    const m = state.clockMin % 60;
    return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}`;
  };
  const mountIntoLog = (log, node) => {
    if (!log) return;
    let article = log.querySelector("article");
    if (!article) {
      article = el("article");
      log.replaceChildren(article);
    }
    article.replaceChildren(node);
    if (state.scrollToBottom) {
      log.scrollTop = log.scrollHeight;
      state.scrollToBottom = false;
    }
  };
  const openTask = (id, fromSheet = false) => {
    saveCurrentDraft();
    state.activeTaskId = id;
    state.menuOpen = false;
    if (fromSheet) state.sheetOpen = false;
    state.railDrawerOpen = false;
    const t = activeTask();
    state.scrollToBottom = Boolean(t && t.turns.length > 2);
    renderAll();
  };
  const goBackToPm = () => {
    saveCurrentDraft();
    state.activeTaskId = null;
    state.menuOpen = false;
    state.scrollToBottom = true;
    renderAll();
  };
  const saveCurrentDraft = () => {
    const ta = document.querySelector('[data-part="input"] textarea');
    if (ta) state.drafts[sessionKey()] = ta.value;
  };
  const ackRelays = () => {
    const pend = waitingRelays();
    if (!pend.length) return;
    for (const r of pend) r.acked = true;
    state.pmTurns.push({
      role: "assistant", at: nextAt(),
      text: `${pend.map(r => `${r.taskTitle}("${r.text}")`).join(", ")} 요청을 확인했어요. 관련 작업을 함께 점검했습니다.`,
      impacts: [
        { taskId: "slice-poster", title: "포스터 시안", note: "날짜 수정 중 (1/3)" },
        { taskId: "slice-copy", title: "광고 문구", note: "'내일' 문구 재확인 필요" },
        { taskId: "slice-mail", title: "게시 준비", note: "발송 본문('내일 10시') 재확인 필요" },
        { taskId: "slice-page", title: "앱 수정", note: "시안·문구 확정 뒤 반영" },
      ],
    });
    state.scrollToBottom = true;
    renderAll();
  };
  const sendActiveMessage = () => {
    const ta = document.querySelector('[data-part="input"] textarea');
    const key = sessionKey();
    const raw = ta ? ta.value : (state.drafts[key] || "");
    const text = raw.trim();
    const atts = (state.attachments[key] || []).slice();
    if (!text && !atts.length) return;
    const at = nextAt();
    const task = activeTask();
    if (task) {
      const rid = `rel-${state.relays.length + 1}`;
      state.relays.push({ id: rid, taskId: task.id, taskTitle: task.title, text: text || atts.join(", "), at, acked: false });
      task.turns.push({ role: "user", text: text || atts.join(", "), at, relayId: rid, atts });
      task.status = "running";
      if (task.request) {
        task.request = null;
        task.staleNotice = "이전 요청은 수정이 끝나면 다시 확인해요.";
      }
    } else {
      state.pmTurns.push({ role: "user", text: text || atts.join(", "), at, atts });
      if (waitingRelays().length) ackRelays();
    }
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
      wrap.append(el(tr.role === "user" ? "div" : "p", tr.role === "user" ? "naraPmUserBubble" : "naraPmAssistantText", tr.text));
      if (tr.atts?.length) {
        const ar = el("div", "naraPmTurnMeta", `첨부: ${tr.atts.join(", ")}`);
        wrap.append(ar);
      }
      if (tr.links && state.planApproved) {
        const links = el("div", "naraPmInlineLinks");
        for (const t of state.tasks) {
          const b = el("button", "naraPmInlineLink", t.title);
          b.type = "button";
          b.dataset.testid = `pm-msg-link-${t.id}`;
          b.addEventListener("click", () => openTask(t.id));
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
          lb.addEventListener("click", () => openTask(im.taskId));
          li.append(lb, el("small", null, im.note));
          ul.append(li);
        }
        wrap.append(ul);
      }
      const meta = el("div", "naraPmTurnMeta");
      meta.append(el("span", null, tr.role === "assistant" && !tr.relayId ? `${speaker} · ${tr.at}` : tr.at));
      if (tr.relayId) {
        const rel = state.relays.find(r => r.id === tr.relayId);
        if (rel) {
          const st = el("span", rel.acked ? "naraPmRelayAcked" : "naraPmRelayText", rel.acked ? "PM 응답에 포함" : "PM에게 전달 대기");
          st.dataset.testid = `pm-relay-status-${activeTask()?.id || rel.taskId}`;
          meta.append(st);
        }
      }
      wrap.append(meta);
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
      reopen.addEventListener("click", () => { state.planRejected = false; renderAll(); });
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
    ok.addEventListener("click", () => { state.planApproved = true; state.planRejected = false; renderAll(); });
    const no = el("button", "b", "거절");
    no.type = "button";
    no.dataset.testid = "pm-plan-reject-btn";
    no.addEventListener("click", () => {
      state.planApproved = false;
      state.planRejected = true;
      state.pmTurns.push({ role: "assistant", text: "계획을 거절했어요. 새 작업은 시작하지 않습니다.", at: nextAt() });
      state.scrollToBottom = true;
      renderAll();
    });
    acts.append(ok, no);
    card.append(head, ul, acts);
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
      const kv = el("dl", "naraPmKv");
      kv.append(el("dt", null, "보내는 계정"), el("dd", null, req.account));
      kv.append(el("dt", null, "받는 곳"), el("dd", null, req.recipients));
      kv.append(el("dt", null, "제목"), el("dd", null, req.subject));
      card.append(kv, el("div", "naraPmPreviewBox", req.body));
      const acts = el("div", "naraPmCardActions");
      const ok = el("button", "b p", "발송 승인");
      ok.type = "button";
      ok.dataset.testid = `pm-send-approve-${task.id}`;
      ok.addEventListener("click", () => { task.request = null; task.status = "waiting"; task.staleNotice = "승인한 예시입니다. 실제로 발송하지 않았어요."; renderAll(); });
      const no = el("button", "b", "거절");
      no.type = "button";
      no.dataset.testid = `pm-send-deny-${task.id}`;
      no.addEventListener("click", () => { task.request = null; task.status = "waiting"; task.staleNotice = "발송을 거절했어요. 외부로 보내지 않았습니다."; renderAll(); });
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
        inp.checked = req.selected === opt;
        inp.addEventListener("change", () => { req.selected = opt; renderAll(); });
        lbl.append(inp, el("span", null, opt));
        ch.append(lbl);
      }
      card.append(ch);
      const acts = el("div", "naraPmCardActions");
      const ok = el("button", "b p", "선택 승인");
      ok.type = "button";
      ok.dataset.testid = `pm-choice-approve-${task.id}`;
      ok.addEventListener("click", () => { task.request = null; task.status = "running"; renderAll(); });
      const rv = el("button", "b", "수정 요청");
      rv.type = "button";
      rv.addEventListener("click", () => {
        task.turns.push({ role: "user", text: "수정을 요청합니다.", at: nextAt() });
        task.request = null;
        task.status = "running";
        task.staleNotice = "수정 요청을 남겼어요. 새 결과가 나오면 다시 확인해요.";
        state.scrollToBottom = true;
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
      ok.addEventListener("click", () => { task.request = null; task.status = "running"; renderAll(); });
      const rv = el("button", "b", "수정 요청");
      rv.type = "button";
      rv.addEventListener("click", () => {
        task.turns.push({ role: "user", text: "수정을 요청합니다.", at: nextAt() });
        task.request = null;
        task.status = "running";
        task.staleNotice = "수정 요청을 남겼어요. 새 결과가 나오면 다시 확인해요.";
        state.scrollToBottom = true;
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
    btn.setAttribute("aria-expanded", String(state.menuOpen));
    btn.innerHTML = iconMarkup("dots", 16);
    btn.addEventListener("click", e => { e.stopPropagation(); state.menuOpen = !state.menuOpen; renderAll(); });
    wrap.append(btn);
    if (state.menuOpen) {
      const pop = el("div", "naraPmMenuPop");
      pop.setAttribute("role", "menu");
      const toggle = el("button", null, task.status === "paused" ? "이어 가기" : "멈추기");
      toggle.type = "button";
      toggle.addEventListener("click", () => {
        task.status = task.status === "paused" ? "running" : "paused";
        state.menuOpen = false;
        renderAll();
      });
      pop.append(toggle);
      wrap.append(pop);
    }
    return wrap;
  };

  const buildTaskList = (inSheet = false) => {
    const root = el("div", "naraPmRail");
    if (!state.planApproved) return root;
    root.dataset.testid = "pm-work-tasks-panel";
    if (!inSheet) {
      const head = el("div", "naraPmRailHead");
      head.append(el("b", null, "작업 목록"), el("span", null, `${state.tasks.length}`));
      root.append(head);
    }
    const needsN = state.tasks.filter(t => t.status === "needs_review").length;
    const runN = state.tasks.filter(t => t.status === "running").length;
    const filters = el("div", "naraPmFilterBar");
    filters.setAttribute("role", "group");
    for (const [k, label] of [["all", `전체 ${state.tasks.length}`], ["needs_review", `확인 필요 ${needsN}`], ["running", `진행 중 ${runN}`]]) {
      const b = el("button", "naraPmFilterBtn", label);
      b.type = "button";
      b.setAttribute("aria-pressed", String(state.filter === k));
      b.addEventListener("click", () => { state.filter = k; renderAll(); });
      filters.append(b);
    }
    root.append(filters);

    const list = el("div", "naraPmTaskList");
    const rows = state.filter === "all" ? state.tasks : state.tasks.filter(t => t.status === state.filter);
    for (const t of rows) {
      const row = el("button", "naraPmTaskRow");
      row.type = "button";
      row.dataset.testid = `pm-work-task-row-${t.id}`;
      row.dataset.active = String(state.activeTaskId === t.id);
      const top = el("div", "naraPmTaskHead");
      top.append(el("span", "naraPmTaskTitle", t.title), statusEl(t));
      const meta = [t.provider];
      if (t.todos?.length) meta.push(`할 일 ${todoCount(t)}`);
      if (t.elapsed) meta.push(t.elapsed);
      row.append(top, el("span", "naraPmTaskMeta", meta.join(" · ")));
      row.addEventListener("click", () => openTask(t.id, inSheet));
      list.append(row);
    }
    root.append(list);
    return root;
  };

  const buildPmBody = () => {
    const scroll = el("div", "naraPmCenterScroll");
    scroll.append(makeTurns(state.pmTurns, "대표 PM"));
    const pend = waitingRelays();
    if (pend.length > 0) {
      const line = el("div", "naraPmRelayLine");
      line.dataset.testid = "pm-relay-pending-line";
      line.append(el("span", null, `전달 대기 변경 ${pend.length}건`));
      const act = el("button", "naraPmLinkAction", "다음 PM 응답 보기");
      act.type = "button";
      act.dataset.testid = "pm-relay-ack-btn";
      act.addEventListener("click", ackRelays);
      line.append(act);
      scroll.append(line);
    }
    const plan = makePlanCard();
    if (plan) scroll.append(plan);
    return scroll;
  };

  const buildTaskBody = task => {
    const scroll = el("div", "naraPmCenterScroll");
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
    const input = document.querySelector('[data-part="input"]');
    if (!input) return;
    const ta = input.querySelector("textarea");
    const modelBtn = input.querySelector("button.model");
    const key = sessionKey();
    const task = activeTask();
    const placeholder = task ? `${task.title} 담당에게 메시지` : "대표 PM에게 메시지";
    if (ta) {
      ta.placeholder = placeholder;
      ta.setAttribute("aria-label", placeholder);
      const want = state.drafts[key] || "";
      if (ta.value !== want) setNativeValue(ta, want);
    }
    if (modelBtn) {
      modelBtn.textContent = task ? `${task.title} · ${task.provider}` : "대표 PM · claude";
    }
    input.querySelector(".naraPmAttachRow")?.remove();
    const atts = state.attachments[key] || [];
    if (atts.length > 0 && ta) {
      const row = el("div", "naraPmAttachRow");
      row.dataset.testid = "pm-draft-attachments";
      for (const name of atts) {
        const chip = el("span", "naraPmAttachChip", name);
        const rm = el("button", null, "×");
        rm.type = "button";
        rm.setAttribute("aria-label", `${name} 제거`);
        rm.addEventListener("click", () => {
          state.attachments[key] = (state.attachments[key] || []).filter(x => x !== name);
          renderAll();
        });
        chip.append(rm);
        row.append(chip);
      }
      ta.before(row);
    }
    const sendBtn = input.querySelector('button.send, button[aria-label="보내기"]');
    if (sendBtn && ta) {
      sendBtn.disabled = !(ta.value.trim() || atts.length > 0);
    }
  };

  const bindNativeComposerOnce = () => {
    if (document.body.dataset.naraPmInputBound === "1") return;
    document.body.dataset.naraPmInputBound = "1";
    document.addEventListener("input", e => {
      const ta = e.target.closest?.('[data-part="input"] textarea');
      if (!ta) return;
      const key = sessionKey();
      state.drafts[key] = ta.value;
      const sendBtn = ta.closest('[data-part="input"]')?.querySelector('button.send, button[aria-label="보내기"]');
      if (sendBtn) sendBtn.disabled = !(ta.value.trim() || (state.attachments[key] || []).length > 0);
    }, true);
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
      const sendBtn = e.target.closest?.('[data-part="input"] button.send, [data-part="input"] button[aria-label="보내기"]');
      if (sendBtn) {
        e.preventDefault();
        e.stopImmediatePropagation();
        sendActiveMessage();
        return;
      }
      const attachBtn = e.target.closest?.('[data-part="input"] button[title="첨부"], [data-part="input"] button[aria-label="첨부"]');
      if (attachBtn) {
        e.preventDefault();
        e.stopImmediatePropagation();
        addDraftAttachment();
      }
    }, true);
  };

  const cleanupOverlays = () => { document.querySelectorAll(".naraPmSheetBackdrop, .naraPmRailDrawer").forEach(n => n.remove()); };
  const renderSheet = () => {
    if (!state.sheetOpen) return;
    const bg = el("div", "naraPmSheetBackdrop");
    bg.addEventListener("click", e => { if (e.target === bg) { state.sheetOpen = false; renderAll(); restoreOpenerFocus(); } });
    const sh = el("div", "naraPmSheet");
    sh.setAttribute("role", "dialog");
    sh.setAttribute("aria-modal", "true");
    sh.setAttribute("aria-label", "작업 목록");
    sh.append(el("div", "naraPmSheetGrab"));
    const hd = el("div", "naraPmSheetHead");
    const cl = el("button", "naraPmBackBtn", "닫기");
    cl.type = "button";
    cl.addEventListener("click", () => { state.sheetOpen = false; renderAll(); restoreOpenerFocus(); });
    hd.append(el("h2", null, "작업 목록"), cl);
    const body = el("div", "naraPmSheetScroll");
    body.append(buildTaskList(true));
    sh.append(hd, body);
    bg.append(sh);
    document.body.append(bg);
    cl.focus({ preventScroll: true });
  };
  const renderDrawer = () => {
    if (!state.railDrawerOpen) return;
    const bg = el("div", "naraPmRailDrawer");
    bg.addEventListener("click", e => { if (e.target === bg) { state.railDrawerOpen = false; renderAll(); restoreOpenerFocus(); } });
    const pan = el("aside", "naraPmRailDrawerPanel");
    const hd = el("div", "naraPmSheetHead");
    const cl = el("button", "naraPmBackBtn", "닫기");
    cl.type = "button";
    cl.addEventListener("click", () => { state.railDrawerOpen = false; renderAll(); restoreOpenerFocus(); });
    hd.append(el("h2", null, "작업 목록"), cl);
    pan.append(hd, buildTaskList(false));
    bg.append(pan);
    document.body.append(bg);
    cl.focus({ preventScroll: true });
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

  const renderAll = () => {
    cleanupOverlays();
    document.body.classList.add("naraPmActive");
    if (isAndroid) document.body.classList.add("pandroid");
    bindNativeComposerOnce();
    patchSidebar();

    const task = activeTask();
    if (!task) state.lastSeenPmTurn = state.pmTurns.length;
    const titleNode = document.querySelector(".titlebar b.cut, .phoneheader b.cut");
    if (titleNode) titleNode.textContent = task ? task.title : "신청 페이지 준비 · PM";
    document.querySelectorAll(".naraPmBackBar, .naraPmMobileLine").forEach(n => n.remove());

    const phoneMain = document.querySelector(".phoneMain");
    if (isPhone || phoneMain) {
      const ph = phoneMain?.querySelector(".phoneheader");
      if (task && ph) ph.after(buildBackBar(task));
      const log = phoneMain?.querySelector(".historyLog, .scroll");
      mountIntoLog(log, task ? buildTaskBody(task) : buildPmBody());
      if (!state.planApproved) { syncNativeComposer(); return; }
      const line = el("div", "naraPmMobileLine");
      const pill = el("button", "naraPmMobilePill", `작업 ${state.tasks.length}`);
      pill.type = "button";
      pill.dataset.testid = "pm-work-tasks-mobile-trigger";
      pill.setAttribute("aria-haspopup", "dialog");
      pill.setAttribute("aria-expanded", String(state.sheetOpen));
      pill.addEventListener("click", () => { state.lastOpenerTestId = pill.dataset.testid; state.sheetOpen = true; renderAll(); });
      line.append(pill);
      const pw = phoneMain?.querySelector(".phonewrite");
      if (pw) pw.before(line);
      else if (phoneMain) phoneMain.append(line);
      syncNativeComposer();
      renderSheet();
      return;
    }

    const tb = document.querySelector(".titlebar");
    tb?.querySelector(".naraPmDeskToggleBtn")?.remove();
    const rail = document.querySelector(".rail, aside.rail");
    const railVisible = Boolean(rail && rail.getBoundingClientRect().width > 120);
    if (state.planApproved && !railVisible && tb) {
      const tg = el("button", "naraPmDeskToggleBtn", `작업 ${state.tasks.length}`);
      tg.type = "button";
      tg.dataset.testid = "pm-work-tasks-toggle";
      tg.addEventListener("click", () => { state.lastOpenerTestId = tg.dataset.testid; state.railDrawerOpen = !state.railDrawerOpen; renderAll(); });
      tb.append(tg);
    }

    const chat = document.querySelector(".chat");
    const log = chat?.querySelector(".historyLog, .scroll");
    if (task && chat && log) log.before(buildBackBar(task));
    mountIntoLog(log, task ? buildTaskBody(task) : buildPmBody());
    syncNativeComposer();

    if (railVisible && rail) {
      const h = el("div", "naraPmDeskRailHost");
      h.append(buildTaskList(false));
      rail.replaceChildren(h);
    } else {
      renderDrawer();
    }
  };

  document.addEventListener("click", () => { if (state.menuOpen) { state.menuOpen = false; renderAll(); } });
  document.addEventListener("keydown", e => {
    if (e.key === "Escape" && (state.sheetOpen || state.railDrawerOpen || state.menuOpen)) {
      state.sheetOpen = false;
      state.railDrawerOpen = false;
      state.menuOpen = false;
      renderAll();
      restoreOpenerFocus();
    }
  });
  const boot = () => {
    if (!document.querySelector(".titlebar, .phoneheader")) { setTimeout(boot, 50); return; }
    renderAll();
  };
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", boot);
  else boot();
})();
