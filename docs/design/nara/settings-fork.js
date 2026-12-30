(() => {
  const CSS_HREF = "settings-fork.css";

  const ensureStylesheet = () => {
    const existing = [...document.querySelectorAll('link[rel="stylesheet"]')].some(link => {
      const href = link.getAttribute("href") || "";
      return href === CSS_HREF || href.endsWith(`/${CSS_HREF}`);
    });
    if (existing) return;
    const link = document.createElement("link");
    link.rel = "stylesheet";
    link.href = CSS_HREF;
    document.head.append(link);
  };

  const CASES = {
    remote_diff: {
      tab: "원본·원격 차이",
      entry: "menu",
      title: "새 대화로 갈라낼까요?",
      noteKind: "",
      noteTitle: "로컬 커밋으로 갈라내요",
      noteSub: "로컬에 기록된 origin/main과 달라요. 원격을 자동으로 받지 않고 지금 원본 폴더의 로컬 커밋을 써요.",
      rows: [
        ["실행 서버", "로컬 · 이 Mac"],
        ["원본 폴더", "~/Developer/workout", "기존 폴더는 그대로 유지"],
        ["새 작업 폴더", "~/.agentflow-desk-workspaces/derived/자동 ID"],
        ["새 브랜치", "codeden/fork/7a4e19b2-자동 ID", "같은 제목으로 다시 만들어도 겹치지 않음"],
        ["출발 커밋", "a91c2f0 · fix/save"],
        ["원격 비교", "origin/main 기준 앞섬 2 · 뒤처짐 1", "로컬에 저장된 원격 기준(자동 fetch 없음)"],
        ["미커밋 변경", "없음"],
      ],
      caption: "기존 폴더를 옮기거나 원격을 자동으로 갱신하지 않아요.",
      primary: "새 대화로 갈라내기",
      secondary: "취소",
      canConfirm: true,
      canMutate: true,
    },
    uncommitted: {
      tab: "미커밋 포함",
      entry: "menu",
      title: "새 대화로 갈라낼까요?",
      noteKind: "",
      noteTitle: "미커밋 변경 3개가 새 폴더에 복사돼요",
      noteSub: "원본 폴더의 파일은 그대로 두고, .gitignore와 서브모듈을 뺀 변경만 새 작업 폴더에 복사해요.",
      rows: [
        ["실행 서버", "로컬 · 이 Mac"],
        ["원본 폴더", "~/Developer/workout"],
        ["새 작업 폴더", "~/.agentflow-desk-workspaces/derived/자동 ID"],
        ["새 브랜치", "codeden/fork/7a4e19b2-자동 ID"],
        ["출발 커밋", "a91c2f0 · fix/save"],
        ["미커밋 변경", "포함 · 파일 3개 (수정 2 · 새 파일 1)", "WorkoutStore.kt 외 2개"],
      ],
      caption: "원본 파일과 격리·보호 규칙은 그대로 보존돼요.",
      primary: "새 대화로 갈라내기",
      secondary: "취소",
      canConfirm: true,
      canMutate: true,
    },
    running_blocked: {
      tab: "원본 작업 중",
      entry: "menu",
      running: true,
      title: "지금은 갈라낼 수 없어요",
      noteKind: "bad",
      noteTitle: "원본 대화에서 작업이 진행 중이에요",
      noteSub: "진행 중인 턴이 끝난 뒤에 다시 확인해 주세요. 실행 중에는 새 대화와 작업 폴더를 만들지 않아요.",
      rows: [
        ["실행 서버", "로컬 · 이 Mac"],
        ["원본 상태", "작업 진행 중", "응답 완료 후 분기 가능", true],
        ["원본 폴더", "~/Developer/workout"],
        ["출발 커밋", "a91c2f0 · fix/save", "작업이 끝나면 바뀔 수 있음"],
        ["미커밋 변경", "작업 중이라 확정 전", "", true],
      ],
      caption: "닫거나 취소해도 새 대화·브랜치·폴더는 만들어지지 않아요.",
      primary: "다시 확인",
      secondary: "닫기",
      canConfirm: false,
      recheckTo: "uncommitted",
    },
    turn_restore: {
      tab: "특정 턴 복원",
      entry: "turn",
      title: "2번째 답 시점으로 갈라낼까요?",
      noteKind: "",
      noteTitle: "2번째 답의 체크포인트로 복원해요",
      noteSub: "지금 원본 폴더의 미커밋 변경 3개는 넣지 않고, 2번째 답 직후의 파일 상태를 새 폴더에 복원해요.",
      rows: [
        ["실행 서버", "로컬 · 이 Mac"],
        ["원본 폴더", "~/Developer/workout"],
        ["새 작업 폴더", "~/.agentflow-desk-workspaces/derived/자동 ID"],
        ["새 브랜치", "codeden/fork/7a4e19b2-자동 ID"],
        ["브랜치 출발 커밋", "a91c2f0 · fix/save"],
        ["복원 체크포인트", "8d2f4a1 · 2번째 답 (오늘 14:12)"],
        ["미커밋 변경", "포함 안 함", "현재 폴더 변경 3개 제외, 체크포인트 파일로 복원"],
      ],
      caption: "원본 대화와 원본 폴더의 파일은 그대로 남아요.",
      primary: "새 대화로 갈라내기",
      secondary: "취소",
      canConfirm: true,
      canMutate: true,
    },
    busy_turn_head: {
      tab: "바쁜 폴더 · 턴 분기",
      entry: "turn",
      title: "2번째 답 시점으로 갈라낼까요?",
      noteKind: "",
      noteTitle: "폴더를 다른 작업이 쓰는 중이라 브랜치 끝 커밋을 써요",
      noteSub: "원본 폴더가 바빠도 HEAD가 브랜치 위에 있어 대기하지 않고 브랜치 끝 커밋에서 갈라내요. 파일은 2번째 답 체크포인트로 복원해요.",
      rows: [
        ["실행 서버", "로컬 · 이 Mac"],
        ["폴더 상태", "다른 작업 사용 중 · 브랜치 HEAD 확보됨"],
        ["원본 폴더", "~/Developer/workout"],
        ["새 작업 폴더", "~/.agentflow-desk-workspaces/derived/자동 ID"],
        ["새 브랜치", "codeden/fork/7a4e19b2-자동 ID"],
        ["확보한 출발 커밋", "c90e712 · fix/save", "일반 분기 HEAD와 다를 수 있음"],
        ["복원 체크포인트", "8d2f4a1 · 2번째 답"],
        ["미커밋 변경", "포함 안 함", "체크포인트 스냅샷만 복원"],
      ],
      caption: "HEAD가 분리되었거나 커밋이 없으면 대기 후 시간 초과로 거절돼요.",
      primary: "새 대화로 갈라내기",
      secondary: "취소",
      canConfirm: true,
      canMutate: true,
    },
    lookup_failed: {
      tab: "조회 실패",
      entry: "menu",
      title: "분기 조건을 확인하지 못했어요",
      noteKind: "bad",
      noteTitle: "저장소 상태를 읽지 못했어요",
      noteSub: "확인하지 못한 값은 추측하지 않고 미확인으로 표시해요. 다시 확인한 뒤에만 갈라낼 수 있어요.",
      rows: [
        ["실행 서버", "로컬 · 이 Mac"],
        ["원본 폴더", "~/Developer/workout"],
        ["새 작업 폴더", "미확인", "", true],
        ["출발 커밋", "미확인", "git 상태 조회 실패", true],
        ["원격 비교", "미확인", "", true],
        ["미커밋 변경", "미확인", "", true],
      ],
      caption: "조회 실패 상태에서는 새 대화·브랜치·폴더를 만들지 않아요.",
      primary: "다시 확인",
      secondary: "취소",
      canConfirm: false,
      recheckTo: "remote_diff",
    },
    state_changed: {
      tab: "바뀐 상태 재확인",
      entry: "menu",
      title: "바뀐 조건으로 다시 확인할까요?",
      noteKind: "bad",
      noteTitle: "확인한 뒤 출발 커밋과 경로가 바뀌었어요",
      noteSub: "이전 승인을 재사용하지 않고 분기를 멈췄어요. 바뀐 내용을 확인한 뒤 다시 진행해 주세요.",
      rows: [
        ["실행 서버", "로컬 · 이 Mac"],
        ["바뀐 원본 폴더", "~/Developer/workout-v2", "이전 확인: ~/Developer/workout", true],
        ["새 작업 폴더", "~/.agentflow-desk-workspaces/derived/자동 ID"],
        ["새 브랜치", "codeden/fork/7a4e19b2-자동 ID"],
        ["바뀐 출발 커밋", "b07de11 · fix/save", "이전 확인: a91c2f0", true],
        ["미커밋 변경", "포함 · 파일 4개 (수정 3 · 새 파일 1)", "이전 확인: 파일 3개", true],
      ],
      caption: "이전 승인은 폐기됐어요. 취소하면 새 대화·브랜치·폴더는 0건이에요.",
      primary: "바뀐 조건으로 갈라내기",
      secondary: "취소",
      canConfirm: true,
      canMutate: false,
    },
  };

  const esc = value =>
    String(value ?? "").replace(/[&<>"]/g, mark => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[mark]));

  const icon = (name, size = 18) =>
    typeof NaraIcons !== "undefined" && typeof NaraIcons.icon === "function" ? NaraIcons.icon(name, size) : "";

  const partButton = options =>
    typeof NaraParts !== "undefined" && typeof NaraParts.button === "function"
      ? NaraParts.button(options)
      : `<button type="button" class="b${options.kind === "primary" ? " p" : ""}">${esc(options.label)}</button>`;

  const partNote = options =>
    typeof NaraParts !== "undefined" && typeof NaraParts.note === "function"
      ? NaraParts.note(options)
      : `<div class="note0 ${esc(options.kind || "")}" role="${options.kind === "bad" ? "alert" : "status"}"><i class="ld${options.kind === "bad" ? " bad" : ""}">${icon(options.kind === "bad" ? "warn" : "info", 20)}</i><div><b>${esc(options.title)}</b><p>${esc(options.sub)}</p></div></div>`;

  const FOCUSABLE = 'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

  const trapTab = (container, event) => {
    if (event.key !== "Tab") return;
    const list = [...container.querySelectorAll(FOCUSABLE)].filter(el => el.offsetParent !== null);
    if (!list.length) return;
    const first = list[0];
    const last = list[list.length - 1];
    if (event.shiftKey && (document.activeElement === first || !container.contains(document.activeElement))) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  };

  const renderSheetHtml = (caseId, { isPhone, isIos, isAndroid }) => {
    const c = CASES[caseId] || CASES.remote_diff;
    const backBtn = c.entry === "menu"
      ? `<button type="button" class="naraForkIconBtn" data-fork-cancel="1" data-testid="fork-back-btn" aria-label="이 대화 메뉴로 돌아가기">${icon(isIos ? "l" : "back", 20)}</button>`
      : "";
    const kvRows = c.rows
      .map(([k, v, sub, warn]) =>
        `<dt>${esc(k)}</dt><dd class="${warn ? "wn" : ""}">${esc(v)}${sub ? `<small>${esc(sub)}</small>` : ""}</dd>`,
      )
      .join("");
    const actsHtml = `
      <div class="naraForkActs" data-part="ask">
        ${partButton({ label: c.secondary, data: { "data-fork-cancel": "1", "data-testid": "fork-cancel-btn" } })}
        ${partButton({ label: c.primary, kind: "primary", data: { "data-fork-primary": "1", "data-testid": "fork-primary-btn" } })}
      </div>
    `;
    const surface = isPhone ? "phone" : "desktop";
    const androidAttr = isPhone && isAndroid ? ' data-android="1"' : "";
    return `
      <div class="naraForkScrim" data-fork-cancel="1" data-testid="fork-scrim"></div>
      <div class="naraForkSheet" data-part="sheet" data-surface="${surface}"${androidAttr} data-case-id="${esc(caseId)}" data-testid="fork-confirm-sheet" role="dialog" aria-modal="true" aria-labelledby="nara-fork-title">
        <div class="naraForkGrab" aria-hidden="true"></div>
        <div class="naraForkSheetHead">
          ${backBtn}
          <h2 id="nara-fork-title" tabindex="-1">${esc(c.title)}</h2>
          <button type="button" class="naraForkIconBtn" data-fork-cancel="1" data-testid="fork-close-btn" aria-label="닫기">${icon("x", 20)}</button>
        </div>
        <div class="naraForkSheetBody" data-testid="fork-sheet-body">
          ${partNote({ title: c.noteTitle, sub: c.noteSub, kind: c.noteKind })}
          <div class="naraForkFacts" data-part="num">
            <dl class="naraForkKv">${kvRows}</dl>
          </div>
          <p class="naraForkCaption" data-part="msg">${esc(c.caption)}</p>
        </div>
        ${actsHtml}
      </div>
    `;
  };

  const resolveEnv = () => {
    const params = new URLSearchParams(window.naraParams || location.search);
    const phoneKind = params.get("phone") || "";
    const isPhone = Boolean(phoneKind);
    const isAndroid = phoneKind === "android";
    const isIos = phoneKind === "ios";
    const isWeb = params.get("web") === "1";
    return { params, phoneKind, isPhone, isAndroid, isIos, isWeb };
  };

  let overlayHost = null;
  let overlaySheetLayer = null;
  let overlayToastEl = null;
  let overlayState = { caseId: "remote_diff", open: false, toastTimer: 0, opener: null };
  let overlayKeybound = false;

  const detachOverlayKeydown = () => {
    if (!overlayKeybound) return;
    overlayKeybound = false;
    window.removeEventListener("keydown", onOverlayKeydown, true);
  };

  const clearOverlayToast = () => {
    if (overlayState.toastTimer) {
      clearTimeout(overlayState.toastTimer);
      overlayState.toastTimer = 0;
    }
    if (overlayToastEl) {
      overlayToastEl.remove();
      overlayToastEl = null;
    }
  };

  const teardownOverlay = force => {
    if (force) {
      overlayState.open = false;
      overlayState.opener = null;
      const shell = document.getElementById("root");
      if (shell) shell.inert = false;
    }
    clearOverlayToast();
    detachOverlayKeydown();
    if (overlayHost) {
      overlayHost.removeEventListener("click", onOverlayClick);
      overlayHost.remove();
      overlayHost = null;
      overlaySheetLayer = null;
    }
  };

  const showOverlayToast = msg => {
    clearOverlayToast();
    if (!msg || !overlayHost || !overlayHost.isConnected) return;
    overlayToastEl = document.createElement("div");
    overlayToastEl.className = "naraForkToast";
    overlayToastEl.setAttribute("role", "status");
    overlayToastEl.setAttribute("aria-live", "polite");
    overlayToastEl.dataset.testid = "fork-toast";
    overlayToastEl.textContent = msg;
    overlayHost.append(overlayToastEl);
    overlayState.toastTimer = setTimeout(() => {
      overlayState.toastTimer = 0;
      if (overlayToastEl) {
        overlayToastEl.remove();
        overlayToastEl = null;
      }
      if (!overlayState.open) {
        teardownOverlay(false);
      }
    }, 3200);
  };

  const renderOverlaySheet = () => {
    if (!overlaySheetLayer) return;
    const env = resolveEnv();
    const shell = document.getElementById("root");
    if (shell) shell.inert = overlayState.open;
    overlaySheetLayer.innerHTML = overlayState.open ? renderSheetHtml(overlayState.caseId, env) : "";
    if (overlayState.open) {
      overlaySheetLayer.querySelector("#nara-fork-title")?.focus({ preventScroll: true });
    }
  };

  const onOverlayClick = event => {
    const target = event.target.closest("[data-fork-cancel], [data-fork-primary]");
    if (!target) return;
    if (target.dataset.forkCancel) {
      closeOverlay("취소했어요 · 새 대화·브랜치·폴더 0건");
      return;
    }
    if (target.dataset.forkPrimary) {
      const c = CASES[overlayState.caseId];
      if (!c.canConfirm) {
        overlayState.caseId = c.recheckTo || "remote_diff";
        renderOverlaySheet();
        showOverlayToast("최신 분기 조건을 다시 불러왔어요 (예시)");
        return;
      }
      closeOverlay("예시 확인 완료 · 시안이라 실제 분기는 실행하지 않아요");
    }
  };

  const onOverlayKeydown = event => {
    if (!overlayState.open || !overlayHost || !overlayHost.isConnected) {
      detachOverlayKeydown();
      return;
    }
    const sheet = overlaySheetLayer?.querySelector(".naraForkSheet");
    if (!sheet) return;
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopImmediatePropagation();
      closeOverlay("취소했어요 · 새 대화·브랜치·폴더 0건");
      return;
    }
    if (overlayHost.contains(document.activeElement)) {
      trapTab(sheet, event);
    }
  };

  const mountOverlay = (caseId, openerEl) => {
    ensureStylesheet();
    const validId = Object.hasOwn(CASES, caseId) ? caseId : "remote_diff";
    overlayState.caseId = validId;
    if (openerEl && openerEl.isConnected) {
      overlayState.opener = openerEl;
    } else if (!overlayState.open && document.activeElement && (!overlayHost || !overlayHost.contains(document.activeElement))) {
      overlayState.opener = document.activeElement;
    }
    overlayState.open = true;
    if (!overlayKeybound) {
      overlayKeybound = true;
      window.addEventListener("keydown", onOverlayKeydown, true);
    }
    if (!overlayHost) {
      overlayHost = document.createElement("div");
      overlayHost.className = "naraForkOverlayHost";
      overlayHost.dataset.testid = "fork-overlay-host";
      overlaySheetLayer = document.createElement("div");
      overlaySheetLayer.className = "naraForkSheetLayer";
      overlayHost.append(overlaySheetLayer);
      overlayHost.addEventListener("click", onOverlayClick);
      document.body.append(overlayHost);
    }
    clearOverlayToast();
    renderOverlaySheet();
  };

  const closeOverlay = reason => {
    if (!overlayState.open) return;
    overlayState.open = false;
    const opener = overlayState.opener;
    overlayState.opener = null;
    detachOverlayKeydown();
    renderOverlaySheet();
    if (opener && opener.isConnected) {
      opener.focus({ preventScroll: true });
    }
    if (reason) {
      showOverlayToast(reason);
    } else {
      teardownOverlay(false);
    }
  };

  let sceneCleanup = null;

  const onOpenForkEvent = event => {
    const detail = event?.detail || {};
    mountOverlay(detail.caseId || "remote_diff", detail.opener || null);
  };

  const onPageHide = () => {
    document.removeEventListener("DOMContentLoaded", bootScene);
    if (sceneCleanup) {
      sceneCleanup();
      sceneCleanup = null;
    }
    teardownOverlay(true);
    window.removeEventListener("nara-open-fork-confirm", onOpenForkEvent);
    window.removeEventListener("pagehide", onPageHide);
  };

  window.naraOpenForkConfirm = (caseId = "remote_diff", openerEl = null) => {
    mountOverlay(caseId, openerEl);
  };

  window.addEventListener("nara-open-fork-confirm", onOpenForkEvent);
  window.addEventListener("pagehide", onPageHide);

  const bootScene = () => {
    const env = resolveEnv();
    const { params, isPhone, isAndroid, isIos, isWeb } = env;
    const active = params.get("settingsReview") === "forkConfirm" || params.get("screen") === "forkConfirm";
    if (!active) return;
    ensureStylesheet();

    const initialCase = params.get("forkCase") || params.get("case") || "remote_diff";
    const state = {
      caseId: Object.hasOwn(CASES, initialCase) ? initialCase : "remote_diff",
      open: true,
      toastTimer: 0,
      openerEl: null,
      renderedCaseId: "",
      renderedOpen: false,
      renderedRunning: null,
    };

    const root = document.createElement("div");
    root.className = "naraForkRoot";
    root.dataset.testid = "settings-fork-root";
    if (isPhone) root.dataset.phone = "1";
    if (isAndroid) root.dataset.android = "1";
    if (isIos) root.dataset.ios = "1";

    const toolsEl = document.createElement("div");
    toolsEl.className = "naraForkTools";
    toolsEl.setAttribute("role", "toolbar");
    toolsEl.setAttribute("aria-label", "분기 확인 시안 상황 선택");
    toolsEl.dataset.testid = "fork-tools";

    const shellEl = document.createElement("div");
    shellEl.className = "naraForkShell";
    shellEl.dataset.part = "shell";

    const sheetLayerEl = document.createElement("div");
    sheetLayerEl.className = "naraForkSheetLayer";

    let toastEl = null;

    const caseButtons = new Map();
    const caseGroup = document.createElement("span");
    caseGroup.className = "naraForkToolsGroup";
    const caseLabel = document.createElement("em");
    caseLabel.className = "naraForkToolsLabel";
    caseLabel.textContent = "상황";
    caseGroup.append(caseLabel);
    for (const [id, item] of Object.entries(CASES)) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "naraForkToolBtn";
      btn.dataset.forkCase = id;
      btn.dataset.testid = `fork-case-${id}`;
      btn.textContent = item.tab;
      caseGroup.append(btn);
      caseButtons.set(id, btn);
    }

    const actionGroup = document.createElement("span");
    actionGroup.className = "naraForkToolsGroup";
    const toggleBtn = document.createElement("button");
    toggleBtn.type = "button";
    toggleBtn.className = "naraForkToolBtn";
    toggleBtn.dataset.kind = "action";
    toggleBtn.dataset.forkToggle = "1";
    toggleBtn.dataset.testid = "fork-toggle-btn";
    const mutateBtn = document.createElement("button");
    mutateBtn.type = "button";
    mutateBtn.className = "naraForkToolBtn";
    mutateBtn.dataset.kind = "action";
    mutateBtn.dataset.forkMutate = "1";
    mutateBtn.dataset.testid = "fork-mutate-btn";
    mutateBtn.textContent = "확인 중 원본 변경";
    actionGroup.append(toggleBtn, mutateBtn);

    const metaEl = document.createElement("span");
    metaEl.className = "naraForkToolsMeta";
    metaEl.textContent = "예시 데이터 · 실제 분기 없음";
    toolsEl.append(caseGroup, actionGroup, metaEl);

    const renderTailHtml = running =>
      running
        ? `
          <div class="naraForkRunLine" data-part="run">
            <i class="naraForkSpin" role="img" aria-label="진행 중"></i>
            <span>테스트 실행 중 · WorkoutStoreTest</span>
          </div>
        `
        : `
          <div class="naraForkSay" data-part="msg">
            <span class="naraForkLogoSq" aria-hidden="true">C</span>
            <div>
              <div class="naraForkSayName">Claude</div>
              <p>회귀 테스트 2건을 추가했고 로컬 검증을 마쳤어요.</p>
            </div>
          </div>
        `;

    const chatBodyHtml = `
      <div class="naraForkLog">
        <p class="naraForkMe" data-part="msg">저장할 때 앱이 죽는 원인을 찾고 고쳐 줘.</p>
        <div class="naraForkSay" data-part="msg">
          <span class="naraForkLogoSq" aria-hidden="true">C</span>
          <div>
            <div class="naraForkSayName">Claude</div>
            <p>WorkoutStore.kt에서 동기 쓰기 충돌을 찾았어요. 임시 파일로 바꾼 뒤 원자적으로 교체하도록 고쳤어요.</p>
            <div class="naraForkTurnFoot">
              <button type="button" class="naraForkChipBtn" data-open-fork="turn_restore" data-testid="fork-turn-opener">${icon("branch", 14)}여기서 갈라내기</button>
            </div>
          </div>
        </div>
        <p class="naraForkMe" data-part="msg">회귀 테스트도 추가하고 로컬에서 확인해 줘.</p>
        <div data-testid="fork-tail-slot"></div>
      </div>
      <div class="naraForkFoot">
        <div>
          <div class="naraForkComp" data-part="input">
            <textarea rows="1" placeholder="이어서 시키기" aria-label="메시지" data-testid="fork-composer-input"></textarea>
            <div class="naraForkCompBar">
              <button type="button" class="naraForkIconBtn" data-fork-preview="붙이기" aria-label="붙이기">${icon("plus", 18)}</button>
              <span class="grow"></span>
              <button type="button" class="naraForkModelBtn" data-fork-preview="받는 이와 모델" aria-label="받는 이와 모델"><span>Claude · 보통</span></button>
              <button type="button" class="naraForkIconBtn" data-fork-preview="말하기" aria-label="말하기">${icon("mic", 18)}</button>
              <button type="button" class="naraForkSendBtn" data-fork-send="1" data-testid="fork-composer-send" aria-label="보내기">${icon("up", 18)}</button>
            </div>
          </div>
        </div>
      </div>
    `;

    const frameEl = document.createElement("div");
    frameEl.className = "naraForkFrame";
    frameEl.dataset.testid = "fork-bg-frame";
    frameEl.innerHTML = isPhone
      ? `
        <main class="naraForkMid">
          <header class="naraForkHead" data-part="head">
            <button type="button" class="naraForkIconBtn" data-fork-preview="대화 목록" aria-label="대화 목록">${icon("menu", 20)}</button>
            <div class="naraForkHeadTitle"><h1>운동 저장할 때 앱이 죽음</h1></div>
            <button type="button" class="naraForkIconBtn" data-open-fork="${esc(state.caseId)}" data-testid="fork-header-opener" aria-label="이 대화 더 보기">${icon("dots", 20)}</button>
          </header>
          <div class="naraForkBody">${chatBodyHtml}</div>
        </main>
        <nav class="naraForkTabs" aria-label="하단 탭">
          <button type="button" class="naraForkTabBtn" data-fork-preview="대화 탭" aria-label="대화" aria-current="true">${icon("say", 20)}</button>
          <button type="button" class="naraForkTabBtn" data-fork-preview="확인 탭" aria-label="확인">${icon("shield", 20)}</button>
          <button type="button" class="naraForkTabBtn" data-fork-preview="프로젝트 탭" aria-label="프로젝트">${icon("folder", 20)}</button>
        </nav>
      `
      : `
        <nav class="naraForkSide" aria-label="대화 목록">
          <div class="naraForkBrand">
            ${!isWeb ? '<div class="lights"><i></i><i></i><i></i></div>' : ""}
            <span class="naraForkMark"><span class="naraForkMarkIc" aria-hidden="true">N</span>Nara</span>
          </div>
          <div class="naraForkSideBody">
            <button type="button" class="naraForkRow" data-fork-preview="새 대화"><i class="ld">${icon("edit", 16)}</i><span class="naraForkRowTx"><b>새 대화</b></span></button>
            <button type="button" class="naraForkRow" data-fork-preview="검색"><i class="ld">${icon("search", 16)}</i><span class="naraForkRowTx"><b>검색</b></span></button>
            <button type="button" class="naraForkRow" data-fork-preview="확인"><i class="ld">${icon("shield", 16)}</i><span class="naraForkRowTx"><b>확인</b></span><em class="naraForkRowCount">2</em></button>
            <div class="naraForkSideLab">프로젝트</div>
            <div class="naraForkProject">${icon("folder", 16)}운동 기록 앱</div>
            <button type="button" class="naraForkRow" data-fork-preview="현재 대화" aria-current="true"><span class="naraForkRowTx"><b>운동 저장할 때 앱이 죽음</b></span></button>
            <button type="button" class="naraForkRow" data-fork-preview="글자 크기 맞추기"><span class="naraForkRowTx"><b>글자 크기 맞추기</b></span></button>
          </div>
          <div class="naraForkSideFoot">
            <button type="button" class="naraForkRow" data-fork-preview="설정"><i class="ld">${icon("gear", 16)}</i><span class="naraForkRowTx"><b>설정</b></span></button>
          </div>
        </nav>
        <main class="naraForkMid">
          <header class="naraForkHead" data-part="head">
            <div class="naraForkHeadTitle"><h1>운동 저장할 때 앱이 죽음</h1></div>
            <button type="button" class="naraForkOverviewBtn" data-fork-preview="스레드" aria-label="스레드">${icon("panel", 18)}<span>스레드</span></button>
            <button type="button" class="naraForkIconBtn" data-open-fork="${esc(state.caseId)}" data-testid="fork-header-opener" aria-label="이 대화 더 보기">${icon("dots", 20)}</button>
          </header>
          <div class="naraForkBody">${chatBodyHtml}</div>
        </main>
      `;

    const headerOpenerEl = frameEl.querySelector('[data-testid="fork-header-opener"]');
    const tailSlotEl = frameEl.querySelector('[data-testid="fork-tail-slot"]');
    const composerInputEl = frameEl.querySelector('[data-testid="fork-composer-input"]');
    state.openerEl = headerOpenerEl;

    shellEl.append(frameEl, sheetLayerEl);
    root.append(toolsEl, shellEl);

    const appRoot = document.getElementById("root");
    if (appRoot) {
      appRoot.inert = true;
      appRoot.style.visibility = "hidden";
    }
    document.body.append(root);

    const hideToast = () => {
      if (state.toastTimer) {
        clearTimeout(state.toastTimer);
        state.toastTimer = 0;
      }
      if (toastEl) {
        toastEl.remove();
        toastEl = null;
      }
    };

    const showToast = msg => {
      hideToast();
      if (!msg || !root.isConnected) return;
      toastEl = document.createElement("div");
      toastEl.className = "naraForkToast";
      toastEl.setAttribute("role", "status");
      toastEl.setAttribute("aria-live", "polite");
      toastEl.dataset.testid = "fork-toast";
      toastEl.textContent = msg;
      shellEl.append(toastEl);
      state.toastTimer = setTimeout(() => {
        state.toastTimer = 0;
        if (!root.isConnected) {
          cleanupScene();
          return;
        }
        if (toastEl) {
          toastEl.remove();
          toastEl = null;
        }
      }, 3200);
    };

    const syncTools = () => {
      const c = CASES[state.caseId];
      for (const [id, btn] of caseButtons.entries()) {
        btn.setAttribute("aria-pressed", String(state.caseId === id));
      }
      toggleBtn.setAttribute("aria-pressed", String(state.open));
      toggleBtn.textContent = state.open ? "취소" : "확인 열기";
      mutateBtn.hidden = !(c.canMutate && state.open);
    };

    const syncFrame = () => {
      const c = CASES[state.caseId];
      frameEl.inert = state.open;
      if (headerOpenerEl) headerOpenerEl.dataset.openFork = state.caseId;
      const isRunning = Boolean(c.running);
      if (isRunning !== state.renderedRunning) {
        state.renderedRunning = isRunning;
        if (tailSlotEl) tailSlotEl.innerHTML = renderTailHtml(isRunning);
      }
    };

    const syncSheet = () => {
      if (state.renderedOpen === state.open && (!state.open || state.renderedCaseId === state.caseId)) return;
      state.renderedOpen = state.open;
      state.renderedCaseId = state.open ? state.caseId : "";
      sheetLayerEl.innerHTML = state.open ? renderSheetHtml(state.caseId, env) : "";
    };

    const syncUI = focusTarget => {
      syncTools();
      syncFrame();
      syncSheet();
      if (focusTarget === "sheet") {
        sheetLayerEl.querySelector("#nara-fork-title")?.focus({ preventScroll: true });
      } else if (focusTarget === "opener") {
        const target = (state.openerEl && state.openerEl.isConnected && state.openerEl) || headerOpenerEl || frameEl.querySelector("[data-open-fork]");
        if (target) target.focus({ preventScroll: true });
      } else if (focusTarget === "toggle") {
        toggleBtn.focus({ preventScroll: true });
      }
    };

    const closeSheet = (reason, focusTarget = "opener") => {
      if (!state.open) return;
      state.open = false;
      syncUI(focusTarget);
      showToast(reason || "취소했어요 · 새 대화·브랜치·폴더 0건");
    };

    const openSheet = (caseId, openerEl) => {
      if (caseId && Object.hasOwn(CASES, caseId)) state.caseId = caseId;
      if (openerEl && openerEl.isConnected) state.openerEl = openerEl;
      state.open = true;
      syncUI("sheet");
    };

    const onRootClick = event => {
      const btn = event.target.closest("button, [data-fork-cancel]");
      if (!btn) return;
      if (btn.dataset.forkCase) {
        const wasOpen = state.open;
        state.caseId = btn.dataset.forkCase;
        state.open = true;
        if (!wasOpen) state.openerEl = btn;
        hideToast();
        syncUI("sheet");
        return;
      }
      if (btn.dataset.forkToggle) {
        if (state.open) closeSheet(undefined, "toggle");
        else openSheet(state.caseId, toggleBtn);
        return;
      }
      if (btn.dataset.forkMutate) {
        state.caseId = "state_changed";
        state.open = true;
        syncUI("sheet");
        showToast("상태가 바뀌어 이전 승인을 재사용하지 않았어요");
        return;
      }
      if (btn.dataset.openFork) {
        openSheet(btn.dataset.openFork, btn);
        return;
      }
      if (btn.dataset.forkSend) {
        const hasDraft = Boolean(composerInputEl && composerInputEl.value.trim());
        showToast(
          hasDraft
            ? "예시 시안이라 메시지를 보내지 않아요 · 초안은 그대로 남아요"
            : "분기 확인 시안이에요 · 실제 전송은 하지 않아요",
        );
        return;
      }
      if (btn.dataset.forkPreview) {
        showToast(`${btn.dataset.forkPreview} · 분기 확인 시안의 예시 배경 버튼이에요`);
        return;
      }
      if (btn.dataset.forkCancel) {
        closeSheet();
        return;
      }
      if (btn.dataset.forkPrimary) {
        const c = CASES[state.caseId];
        if (!c.canConfirm) {
          state.caseId = c.recheckTo || "remote_diff";
          state.open = true;
          syncUI("sheet");
          showToast("최신 분기 조건을 다시 불러왔어요 (예시)");
          return;
        }
        state.open = false;
        syncUI("opener");
        showToast("예시 확인 완료 · 시안이라 실제 분기는 실행하지 않아요");
      }
    };

    const onSceneKeydown = event => {
      if (!root.isConnected) {
        cleanupScene();
        return;
      }
      if (!state.open) return;
      const sheet = sheetLayerEl.querySelector(".naraForkSheet");
      if (!sheet) return;
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopImmediatePropagation();
        closeSheet();
        return;
      }
      if (shellEl.contains(document.activeElement)) {
        trapTab(sheet, event);
      }
    };

    const cleanupScene = () => {
      hideToast();
      root.removeEventListener("click", onRootClick);
      window.removeEventListener("keydown", onSceneKeydown, true);
      if (appRoot) {
        appRoot.inert = false;
        appRoot.style.visibility = "";
      }
    };

    sceneCleanup = cleanupScene;
    root.addEventListener("click", onRootClick);
    window.addEventListener("keydown", onSceneKeydown, true);

    syncUI("sheet");
  };

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", bootScene, { once: true });
  } else {
    bootScene();
  }
})();
