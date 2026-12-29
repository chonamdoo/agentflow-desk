(() => {
  const THREAD_ACTIONS_FRACTION = 0.45;
  let params = new URLSearchParams();
  let initialCount = 4;
  const sampleItems = [
    {
      id: "apr-thread-1",
      title: "외부 파일 수정 및 명령 실행 승인 #1",
      meta: "권한 요청 · 작업 폴더 밖 쓰기",
      reason: [
        "작업 폴더 밖 파일을 변경하고 명령을 실행하기 전에 사람 확인이 필요합니다.",
        "대상 경로: /tmp/af-export/summary-01.csv (기존 요약 파일을 덮어씁니다)",
        "함께 실행할 검사: 원격 작업 폴더의 테스트 결과와 파일 정합성을 확인합니다.",
        "되돌리기 여부: 외부 경로에 쓴 파일은 자동 복구되지 않으므로 내용을 먼저 확인해 주세요."
      ].join("\n")
    },
    {
      id: "apr-thread-2",
      title: "외부 파일 수정 및 명령 실행 승인 #2",
      meta: "권한 요청 · 원격 테스트 실행",
      reason: [
        "공유 시험 환경에서 통합 검사를 실행하고 로그 파일을 저장하기 전에 확인이 필요합니다.",
        "대상 경로: /tmp/af-export/check-02.log",
        "예상 영향: 실행 중에는 다른 대기 작업이 같은 임시 폴더를 잠깐 사용할 수 없습니다.",
        "확인하지 못한 것: 현재 원격 디스크 여유 공간은 실행 직전에 다시 검사합니다."
      ].join("\n")
    },
    {
      id: "apr-thread-3",
      title: "외부 파일 수정 및 명령 실행 승인 #3",
      meta: "권한 요청 · 산출물 내보내기",
      reason: [
        "검토 결과를 바깥 폴더로 내보내고 요약 문서를 함께 생성하기 전에 사람 확인이 필요합니다.",
        "대상 경로: /tmp/af-export/review-03.md",
        "포함 범위: 변경 파일 목록, 실패 없는 검사 요약, 후속 점검 항목만 담습니다.",
        "개인 정보나 인증 토큰은 포함하지 않습니다."
      ].join("\n")
    },
    {
      id: "apr-thread-4",
      title: "외부 파일 수정 및 명령 실행 승인 #4",
      meta: "권한 요청 · 마지막 일괄 반영",
      reason: [
        "앞선 요청과 같은 규칙으로 마지막 산출물을 외부 경로에 반영하기 전에 확인이 필요합니다.",
        "대상 경로: /tmp/af-export/final-04.json (자동 반영 대상이 아님)",
        "함께 바뀌는 것: 이전 시점의 임시 결과 목록이 새 요약 기준으로 교체됩니다.",
        "되돌리기 여부: 승인한 뒤에는 수동으로 이전 파일을 복원해야 합니다.",
        "스크롤 맨 아래에서 이 마지막 승인 버튼이 가려지지 않고 눌리는지 확인합니다."
      ].join("\n")
    }
  ];

  let items = [];
  let statusText = "";
  let collapsed = false;
  let dockEl = null;
  let countEl = null;
  let toggleEl = null;
  let statusEl = null;
  let scrollEl = null;
  let headingEl = null;
  let observedPane = null;
  let observedChrome = new Set();
  let resizeObserver = null;
  let initialConversationKey = null;
  let pendingFocus = null;
  const heldKeys = new Set();
  let repeatBlocked = false;

  const outerVerticalHeight = el => {
    if (!el) return 0;
    const cs = getComputedStyle(el);
    if (cs.display === "none") return 0;
    return el.getBoundingClientRect().height + (parseFloat(cs.marginTop) || 0) + (parseFloat(cs.marginBottom) || 0);
  };

  const getConversationKey = pane => {
    if (pane.classList.contains("phoneMain")) {
      if (pane.querySelector(".phonebody > .historyWrap")) return "phone:active-history";
      const heading = pane.querySelector(".phonebody > .mobilechat h3");
      const text = heading ? heading.textContent.trim() : "";
      return text ? `phone:${text}` : null;
    }
    const titlebar = document.querySelector(".titlebar");
    if (!titlebar) return null;
    const nodes = [...titlebar.querySelectorAll("b, strong, .cut")];
    const titleNode = nodes.length ? nodes[nodes.length - 1] : null;
    const text = titleNode ? titleNode.textContent.trim() : titlebar.textContent.trim();
    return text ? `desk:${text}` : null;
  };

  const syncObservedChrome = pane => {
    if (!resizeObserver) return;
    const next = new Set([pane]);
    for (const selector of [
      ":scope > .phoneheader",
      ":scope > .phonetabs",
      ":scope > .netline",
      ":scope > .compose > [data-part=\"input\"]",
      ":scope > [data-part=\"input\"].phonewrite"
    ]) {
      const node = pane.querySelector(selector);
      if (node) next.add(node);
    }
    for (const prev of observedChrome) {
      if (!next.has(prev)) {
        resizeObserver.unobserve(prev);
        observedChrome.delete(prev);
      }
    }
    for (const node of next) {
      if (!observedChrome.has(node)) {
        resizeObserver.observe(node);
        observedChrome.add(node);
      }
    }
  };

  const updatePhonePaneHeight = () => {
    if (!dockEl || !dockEl.parentElement) return;
    const pane = dockEl.parentElement;
    const composer = pane.querySelector(":scope > .compose > [data-part=\"input\"], :scope > [data-part=\"input\"].phonewrite");
    if (composer) {
      dockEl.style.setProperty("--nara-composer-w", `${composer.getBoundingClientRect().width}px`);
    } else {
      dockEl.style.removeProperty("--nara-composer-w");
    }
    const phoneMain = pane.classList.contains("phoneMain") ? pane : null;
    if (!phoneMain) {
      dockEl.style.removeProperty("--nara-thread-pane-h");
      return;
    }
    const header = phoneMain.querySelector(":scope > .phoneheader");
    const tabs = phoneMain.querySelector(":scope > .phonetabs");
    const netline = phoneMain.querySelector(":scope > .netline");
    const paneH = Math.max(
      0,
      phoneMain.clientHeight - outerVerticalHeight(header) - outerVerticalHeight(tabs) - outerVerticalHeight(netline)
    );
    dockEl.style.setProperty("--nara-thread-pane-h", `${paneH}px`);
  };

  const unmountDock = () => {
    if (dockEl && dockEl.parentElement) dockEl.remove();
    if (resizeObserver) {
      resizeObserver.disconnect();
      observedChrome.clear();
    }
    observedPane = null;
  };

  const restoreFocus = () => {
    if (!pendingFocus || !dockEl || !scrollEl) return;
    const { index, action } = pendingFocus;
    pendingFocus = null;
    const cards = scrollEl.querySelectorAll(".naraApprovalCard");
    if (cards.length) {
      const targetCard = cards[Math.min(index, cards.length - 1)];
      const targetBtn = targetCard.querySelector(`button[data-action="${action}"]`) || targetCard.querySelector("button");
      if (targetBtn) {
        targetBtn.focus({ preventScroll: true });
        return;
      }
    }
    if (headingEl) headingEl.focus({ preventScroll: true });
  };

  const ensureDockScaffold = () => {
    if (dockEl) return;
    dockEl = document.createElement("section");
    dockEl.className = "naraApprovalsDock";
    dockEl.setAttribute("aria-label", "대화칸 승인 요청 목록");
    dockEl.dataset.testid = "thread-approvals-dock";
    dockEl.style.setProperty("--thread-actions-fraction", String(THREAD_ACTIONS_FRACTION));

    const top = document.createElement("div");
    top.className = "naraApprovalsTop";
    const head = document.createElement("div");
    head.className = "naraApprovalsHead";

    headingEl = document.createElement("h3");
    headingEl.tabIndex = -1;
    headingEl.textContent = "확인할 요청";

    const controls = document.createElement("div");
    controls.className = "naraApprovalsHeadControls";
    countEl = document.createElement("small");
    toggleEl = document.createElement("button");
    toggleEl.type = "button";
    toggleEl.className = "naraApprovalsToggle";
    toggleEl.dataset.action = "toggle";
    toggleEl.addEventListener("click", () => {
      collapsed = !collapsed;
      renderDock();
      updatePhonePaneHeight();
    });
    controls.append(countEl, toggleEl);
    head.append(headingEl, controls);

    statusEl = document.createElement("small");
    statusEl.className = "naraApprovalsStatus";
    statusEl.setAttribute("role", "status");
    statusEl.setAttribute("aria-live", "polite");
    statusEl.hidden = true;

    top.append(head, statusEl);

    scrollEl = document.createElement("div");
    scrollEl.className = "naraApprovalsScroll";
    scrollEl.dataset.testid = "thread-approvals-scroll";

    dockEl.append(top, scrollEl);

    dockEl.addEventListener("keydown", event => {
      if (event.key !== "Enter" && event.key !== " ") return;
      if (event.repeat || heldKeys.has(event.key)) {
        repeatBlocked = true;
        event.preventDefault();
        event.stopPropagation();
        return;
      }
      heldKeys.add(event.key);
    }, true);

    dockEl.addEventListener("keyup", event => {
      heldKeys.delete(event.key);
      if (!heldKeys.size) repeatBlocked = false;
    }, true);
  };

  const renderDock = () => {
    ensureDockScaffold();
    const savedScroll = scrollEl.scrollTop;
    dockEl.dataset.count = String(items.length);
    dockEl.dataset.initialCount = String(initialCount);
    dockEl.dataset.collapsed = String(collapsed);
    countEl.textContent = `${items.length}건`;
    toggleEl.textContent = collapsed ? "펼치기" : "접기";
    toggleEl.setAttribute("aria-expanded", String(!collapsed));
    toggleEl.hidden = items.length === 0;

    if (statusText) {
      statusEl.hidden = false;
      statusEl.textContent = statusText;
    } else {
      statusEl.hidden = true;
      statusEl.textContent = "";
    }

    const frag = document.createDocumentFragment();
    if (items.length) {
      const list = document.createElement("div");
      list.className = "naraApprovalsList";
      items.forEach((item, index) => {
        const card = document.createElement("section");
        card.className = "inputProof naraApprovalCard";
        card.dataset.part = "ask";
        card.dataset.approvalId = item.id;
        card.setAttribute("aria-label", item.title);

        const top = document.createElement("div");
        top.className = "between";
        const title = document.createElement("b");
        title.className = "naraApprovalTitle";
        title.textContent = item.title;
        const meta = document.createElement("span");
        meta.className = "naraApprovalMeta";
        meta.textContent = item.meta;
        top.append(title, meta);

        const reason = document.createElement("p");
        reason.className = "naraApprovalReason";
        reason.textContent = item.reason;

        const actions = document.createElement("div");
        actions.className = "proofActions";
        const deny = document.createElement("button");
        deny.type = "button";
        deny.textContent = "거절";
        deny.dataset.action = "deny";
        deny.addEventListener("click", event => decide(item, index, "deny", "거절함", event));
        const approve = document.createElement("button");
        approve.type = "button";
        approve.className = "primary";
        approve.textContent = "승인";
        approve.dataset.action = "approve";
        approve.addEventListener("click", event => decide(item, index, "approve", "승인함", event));
        actions.append(deny, approve);

        card.append(top, reason, actions);
        list.append(card);
      });
      frag.append(list);
    } else {
      const empty = document.createElement("div");
      empty.className = "naraApprovalsEmpty";
      const bold = document.createElement("b");
      bold.textContent = "모두 확인했어요";
      const small = document.createElement("small");
      small.textContent = "새 요청이 오면 여기에 표시돼요.";
      empty.append(bold, small);
      frag.append(empty);
    }

    scrollEl.replaceChildren(frag);
    scrollEl.scrollTop = savedScroll;
    restoreFocus();
  };

  const decide = (item, index, action, outcome, event) => {
    if (event && event.detail === 0 && repeatBlocked) return;
    pendingFocus = { index, action };
    items = items.filter(entry => entry.id !== item.id);
    if (items.length === 0) collapsed = false;
    statusText = `${item.title} · ${outcome}`;
    renderDock();
    updatePhonePaneHeight();
  };

  const ensureMounted = () => {
    const desktopComposer = document.querySelector(".chat > .compose");
    const phoneComposer = document.querySelector(".phoneMain > .phonewrite");
    const anchor = desktopComposer || phoneComposer;
    if (!anchor || !anchor.parentElement) {
      unmountDock();
      return;
    }
    const pane = anchor.parentElement;
    const conversationKey = getConversationKey(pane);
    if (conversationKey) {
      if (initialConversationKey === null) {
        initialConversationKey = conversationKey;
      } else if (conversationKey !== initialConversationKey) {
        const sameShell = conversationKey.split(":")[0] === initialConversationKey.split(":")[0];
        if (sameShell) {
          unmountDock();
          return;
        }
        initialConversationKey = conversationKey;
      }
    }

    let beforeNode = anchor;
    if (phoneComposer && anchor.previousElementSibling && anchor.previousElementSibling.classList.contains("inputChip")) {
      beforeNode = anchor.previousElementSibling;
    }

    if (!dockEl) renderDock();

    if (dockEl.parentElement !== pane || dockEl.nextElementSibling !== beforeNode) {
      pane.insertBefore(dockEl, beforeNode);
    }

    if (observedPane !== pane) {
      if (resizeObserver) {
        resizeObserver.disconnect();
        observedChrome.clear();
      }
      observedPane = pane;
      if (typeof ResizeObserver !== "undefined") {
        resizeObserver = new ResizeObserver(() => updatePhonePaneHeight());
      }
    }
    syncObservedChrome(pane);
    updatePhonePaneHeight();
  };

  const boot = () => {
    params = new URLSearchParams(window.naraParams || location.search);
    if (params.get("approvalsView") !== "1") return;
    initialCount = params.get("approvals") === "1" ? 1 : 4;
    items = sampleItems.slice(0, initialCount);
    window.addEventListener("keyup", event => {
      heldKeys.delete(event.key);
      if (!heldKeys.size) repeatBlocked = false;
    }, true);
    window.addEventListener("blur", () => {
      heldKeys.clear();
      repeatBlocked = false;
    });
    ensureMounted();
    const observer = new MutationObserver(() => ensureMounted());
    observer.observe(document.body, { childList: true, subtree: true });
    window.addEventListener("resize", () => updatePhonePaneHeight());
  };

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", boot, { once: true });
  } else {
    boot();
  }
})();
