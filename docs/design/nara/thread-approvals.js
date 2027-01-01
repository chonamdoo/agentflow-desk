(() => {
  const THREAD_ACTIONS_FRACTION = 0.45;
  let params = new URLSearchParams();
  let initialCount = 4;
  const sampleItems = [
    {
      id:"apr-thread-1",title:"요약 파일 덮어쓰기",meta:"폴더 밖에 저장",
      reason:"작업 폴더 밖의 /tmp/af-export/summary-01.csv를 새 요약으로 덮어써요. 이전 파일은 자동으로 복구할 수 없어요.",
    },
    {
      id:"apr-thread-2",title:"공유 환경에서 검사",meta:"원격 명령 실행",
      reason:"통합 검사를 실행하고 /tmp/af-export/check-02.log에 결과를 저장해요. 검사 중에는 같은 임시 폴더를 다른 작업에서 쓸 수 없어요.",
    },
    {
      id:"apr-thread-3",title:"검토 문서 내보내기",meta:"폴더 밖에 저장",
      reason:"변경한 파일 목록, 통과한 검사와 남은 확인 항목을 /tmp/af-export/review-03.md에 저장해요. 개인 정보와 로그인 정보는 제외해요.",
    },
    {
      id:"apr-thread-4",title:"결과 목록 교체",meta:"폴더 밖에 저장",
      reason:"/tmp/af-export/final-04.json의 임시 결과 목록을 새 요약으로 바꿔요. 이전 파일을 되찾으려면 직접 복원해야 해요.",
    },
  ];

  let items = [];
  let statusText = "";
  let collapsed = false;
  let dockEl = null;
  let countEl = null;
  let toggleEl = null;
  let statusEl = null;
  let liveEl = null;
  let scrollEl = null;
  let headingEl = null;
  let observedPane = null;
  let observedChrome = new Set();
  let resizeObserver = null;
  let initialConversationKey = null;
  let pendingFocus = null;
  let pendingSendCheck = null;
  let lastMineCount = 0;
  const heldKeys = new Set();
  let repeatBlocked = false;

  const isLastMineFullyVisible = () => {
    const hl = document.querySelector(".historyLog, .scroll");
    if (!hl) return true;
    const mines = hl.querySelectorAll(".mine");
    if (!mines.length) return true;
    const lastMine = mines[mines.length - 1];
    const hlRect = hl.getBoundingClientRect();
    if (hlRect.height <= 0) return false;
    const mineRect = lastMine.getBoundingClientRect();
    const range = document.createRange();
    range.selectNodeContents(lastMine);
    const textRect = range.getBoundingClientRect();
    const targetTop = textRect.height > 0 ? Math.min(mineRect.top, textRect.top) : mineRect.top;
    const targetBottom = textRect.height > 0 ? Math.max(mineRect.bottom, textRect.bottom) : mineRect.bottom;
    const needHeight = targetBottom - targetTop;
    return hlRect.height >= needHeight - 1 && targetTop >= hlRect.top - 1 && targetBottom <= hlRect.bottom + 1;
  };

  const outerVerticalHeight = el => {
    if (!el) return 0;
    const cs = getComputedStyle(el);
    if (cs.display === "none") return 0;
    return el.getBoundingClientRect().height + (parseFloat(cs.marginTop) || 0) + (parseFloat(cs.marginBottom) || 0);
  };

  const countMineMessages = () => document.querySelectorAll(".historyLog .mine, .scroll .mine").length;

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

  const ensureLiveRegion = pane => {
    if (!liveEl) {
      liveEl = document.createElement("span");
      liveEl.className = "naraApprovalsLive";
      liveEl.setAttribute("role", "status");
      liveEl.setAttribute("aria-live", "polite");
      liveEl.dataset.testid = "thread-approvals-live";
    }
    if (pane && liveEl.parentElement !== pane) {
      pane.append(liveEl);
    }
  };

  const announce = text => {
    if (!liveEl) return;
    liveEl.textContent = text;
  };

  const unmountDock = clearMode => {
    if (dockEl && dockEl.parentElement) dockEl.remove();
    if (clearMode && observedPane) {
      delete observedPane.dataset.approvalsMode;
    }
    if (resizeObserver) {
      resizeObserver.disconnect();
      observedChrome.clear();
    }
    observedPane = null;
  };

  const restoreFocus = () => {
    if (!pendingFocus) return;
    const { index, action } = pendingFocus;
    pendingFocus = null;
    if (items.length && scrollEl) {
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
      return;
    }
    const composerInput = document.querySelector("[data-part=\"input\"] textarea");
    if (composerInput) composerInput.focus({ preventScroll: true });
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
    headingEl.textContent = params.get("readOnly")==="1" ? "승인 요청 · 보기 전용" : "확인할 요청";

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
    if (!items.length) {
      unmountDock(false);
      restoreFocus();
      return;
    }
    const savedScroll = scrollEl.scrollTop;
    dockEl.dataset.count = String(items.length);
    dockEl.dataset.initialCount = String(initialCount);
    dockEl.dataset.collapsed = String(collapsed);
    countEl.textContent = `${items.length}건`;
    toggleEl.textContent = collapsed ? "펼치기" : "접기";
    toggleEl.setAttribute("aria-expanded", String(!collapsed));

    if (statusText) {
      statusEl.hidden = false;
      statusEl.textContent = statusText;
    } else {
      statusEl.hidden = true;
      statusEl.textContent = "";
    }

    const frag = document.createDocumentFragment();
    const list = document.createElement("div");
    list.className = "naraApprovalsList";
    items.forEach((item, index) => {
      const request = { ...item, time: "오후 1:25까지 · 이 요청에만 적용" };
      const card = NaraApproval.card(TeamWork.node, request, null, (action, event) =>
        decide(item, index, action, action === "approve" ? "승인함" : "거절함", event));
      list.append(card);
    });
    frag.append(list);

    scrollEl.replaceChildren(frag);
    scrollEl.scrollTop = savedScroll;
    restoreFocus();
  };

  const decide = (item, index, action, outcome, event) => {
    if (!item.canDecide || !items.includes(item) || (event && event.detail === 0 && repeatBlocked)) return;
    pendingFocus = { index, action };
    items = items.filter(entry => entry.id !== item.id);
    statusText = items.length
      ? `${item.title} · ${outcome}`
      : `${item.title} · ${outcome} · 모든 요청을 처리했어요.`;
    announce(statusText);
    renderDock();
    updatePhonePaneHeight();
  };

  const scheduleCollapseOnSend = () => {
    if (!items.length || collapsed) return;
    const before = countMineMessages();
    if (pendingSendCheck) cancelAnimationFrame(pendingSendCheck);
    pendingSendCheck = requestAnimationFrame(() => {
      pendingSendCheck = requestAnimationFrame(() => {
        pendingSendCheck = null;
        const after = countMineMessages();
        if (after > before && items.length && !collapsed && !isLastMineFullyVisible()) {
          collapsed = true;
          renderDock();
          updatePhonePaneHeight();
        }
      });
    });
  };

  const ensureMounted = () => {
    const desktopComposer = document.querySelector(".chat > .compose");
    const phoneComposer = document.querySelector(".phoneMain > .phonewrite");
    const anchor = desktopComposer || phoneComposer;
    if (!anchor || !anchor.parentElement) {
      unmountDock(true);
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
          unmountDock(true);
          return;
        }
        initialConversationKey = conversationKey;
      }
    }

    pane.dataset.approvalsMode = "1";
    ensureLiveRegion(pane);

    lastMineCount = countMineMessages();

    if (!items.length) {
      if (dockEl && dockEl.parentElement) dockEl.remove();
      return;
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
    const canDecide = params.get("readOnly") !== "1";
    items = sampleItems.slice(0, initialCount).map(({id,title,meta,reason}) => ({
      id,title,meta,canDecide,input:canDecide ? reason : null,
      summary:"상세 내용은 승인 권한이 있는 기기에서 확인하세요.",
    }));
    lastMineCount = countMineMessages();
    window.addEventListener("keyup", event => {
      heldKeys.delete(event.key);
      if (!heldKeys.size) repeatBlocked = false;
    }, true);
    window.addEventListener("blur", () => {
      heldKeys.clear();
      repeatBlocked = false;
    });
    document.addEventListener("click", event => {
      const target = event.target instanceof Element ? event.target.closest("[data-part=\"input\"] button") : null;
      if (!target || target.disabled) return;
      const composer = target.closest("[data-part=\"input\"]");
      const label = target.getAttribute("aria-label") || "";
      if (label === "보내기" || label === "메시지 보내기" || target.classList.contains("send")) {
        const ta = composer ? composer.querySelector("textarea") : null;
        const hasChip = Boolean(document.querySelector(".inputChip"));
        if ((ta && ta.value.trim()) || hasChip) scheduleCollapseOnSend();
      }
    }, true);
    document.addEventListener("keydown", event => {
      if (event.key !== "Enter" || event.shiftKey || event.isComposing) return;
      const ta = event.target instanceof HTMLTextAreaElement ? event.target : null;
      if (!ta || !ta.closest("[data-part=\"input\"]") || !ta.value.trim()) return;
      scheduleCollapseOnSend();
    }, true);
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
