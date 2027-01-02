(() => {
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
      caption: "조건이 바뀌어 다시 확인이 필요해요. 취소하면 폴더를 만들지 않아요.",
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

  const { button: partButton, note: partNote } = NaraParts;

  const FOCUSABLE = 'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

  const trapTab = (container, event) => {
    if (event.key !== "Tab") return;
    const list = [...container.querySelectorAll(FOCUSABLE)].filter(el => el.offsetParent !== null);
    if (!list.length) return;
    const first = list[0];
    const last = list[list.length - 1];
    if (event.shiftKey && (document.activeElement === first || !list.includes(document.activeElement))) {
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
      ? `<button type="button" class="naraForkIconBtn" data-fork-cancel="1" data-testid="fork-back-btn" aria-label="대화로 돌아가기">${icon(isIos ? "l" : "back", 20)}</button>`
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
    const isPhone = Boolean(phoneKind) && NaraLayout.measure().columns === 1;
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
      const shell = overlayHost?.closest("dialog")?.querySelector(":scope > .inside") || document.getElementById("root");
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
    const shell = overlayHost?.closest("dialog")?.querySelector(":scope > .inside") || document.getElementById("root");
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
      closeOverlay("분기를 취소했어요. 기존 대화는 그대로예요.");
      return;
    }
    if (target.dataset.forkPrimary) {
      const c = CASES[overlayState.caseId];
      if (!c.canConfirm) {
        overlayState.caseId = c.recheckTo || "remote_diff";
        renderOverlaySheet();
        showOverlayToast("최신 분기 조건을 다시 불러왔어요.");
        return;
      }
      if (c.canMutate && overlayState.changed) {
        overlayState.caseId = "state_changed";
        overlayState.changed = false;
        renderOverlaySheet();
        return;
      }
      closeOverlay("새 대화로 갈라냈어요.");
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
      closeOverlay("분기를 취소했어요. 기존 대화는 그대로예요.");
      return;
    }
    if (overlayHost.contains(document.activeElement)) {
      trapTab(sheet, event);
    }
  };

  const mountOverlay = (caseId, openerEl) => {
    const validId = Object.hasOwn(CASES, caseId) ? caseId : "remote_diff";
    overlayState.caseId = validId;
    if (openerEl && openerEl.isConnected) {
      overlayState.opener = openerEl;
    } else if (!overlayState.open && document.activeElement && (!overlayHost || !overlayHost.contains(document.activeElement))) {
      overlayState.opener = document.activeElement;
    }
    overlayState.open = true;
    overlayState.changed = resolveEnv().params.get("forkChange") === "after";
    if (!overlayKeybound) {
      overlayKeybound = true;
      window.addEventListener("keydown", onOverlayKeydown, true);
    }
    if (!overlayHost) {
      overlayHost = document.createElement("div");
      overlayHost.className = "naraForkRoot naraForkOverlayHost";
      overlayHost.dataset.testid = "fork-overlay-host";
      overlaySheetLayer = document.createElement("div");
      overlaySheetLayer.className = "naraForkSheetLayer";
      overlayHost.append(overlaySheetLayer);
      overlayHost.addEventListener("click", onOverlayClick);
    }
    const host = overlayState.opener?.closest("dialog[open]") || document.body;
    host.append(overlayHost);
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

  const onOpenForkEvent = event => {
    const detail = event?.detail || {};
    mountOverlay(detail.caseId || "remote_diff", detail.opener || null);
  };

  const onPageHide = () => {
    teardownOverlay(true);
    window.removeEventListener("nara-open-fork-confirm", onOpenForkEvent);
    window.removeEventListener("pagehide", onPageHide);
  };

  window.naraOpenForkConfirm = (caseId = "remote_diff", openerEl = null) => {
    mountOverlay(caseId, openerEl);
  };

  window.addEventListener("nara-open-fork-confirm", onOpenForkEvent);
  window.addEventListener("pagehide", onPageHide);

  let initialOpen = false;
  window.naraMountForkExample = button => {
    if (initialOpen || !button) return;
    initialOpen = true;
    mountOverlay(resolveEnv().params.get("forkCase"), button);
  };
})();
