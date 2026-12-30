(() => {
  const RAIL_MIN_W = 792;
  const RAIL_MIN_H = 122;
  const LONG_PRESS_MS = 450;
  const PAD = 8;
  const COMPACT_H = 460;
  const SAMPLE_PHRASE = "새 메시지와 수정한 메시지는 바로 검색되고, 삭제한 메시지는 결과에서 빠져요.";
  const params = new URLSearchParams(window.naraParams || "");
  if (["pmWorkTasks", "botHeader", "onboarding", "gallery"].some(key => params.has(key))) return;
  const isPhone = () => Boolean(params.get("phone")) || Boolean(document.querySelector(".phone"));
  const isAndroid = () => params.get("phone") === "android" || Boolean(document.querySelector(".phone.android, .phone.and"));
  const isTouchOnly = () => params.get("touchOnly") === "1" || matchMedia("(hover: none) and (pointer: coarse)").matches;
  const isBotContext = () => params.get("botContext") === "1" || Boolean(document.querySelector("[data-bot-conversation='1']"));
  const icon = (name, size = 16) => NaraIcons.icon(name, size);
  const el = (tag, cls, attrs = {}) => { const n = document.createElement(tag); if (cls) n.className = cls; for (const [k, v] of Object.entries(attrs)) if (v != null) n.setAttribute(k, v); return n; };

  let toastEl, toastTimer, popoverEl, selectedText = "", selectedResp = null, markEl = null;
  let menuEl, backdropEl, menuOpener, sideEl, sideBackdropEl, sideOpener, sideConvKey = "";
  let obs, obsLog, queued = false, attachDone = false, demoDone = false;
  let lastConvKey = "", lastChatConvKey = "", isSendingQuote = false;
  let longPressCancel = null;
  const quotesByConv = new Map();
  const sideDraftsByConv = new Map();

  const tagPlatform = (node) => {
    if (!node) return;
    if (isPhone()) node.dataset.phone = "1";
    else delete node.dataset.phone;
    if (isAndroid()) node.dataset.android = "1";
    else delete node.dataset.android;
  };

  const getViewportBox = () => {
    const vv = window.visualViewport;
    if (vv && vv.width > 0 && vv.height > 0) {
      const bottomInset = Math.max(0, Math.round(window.innerHeight - (vv.height + vv.offsetTop)));
      return {
        width: Math.round(vv.width),
        height: Math.round(vv.height),
        top: Math.round(vv.offsetTop),
        left: Math.round(vv.offsetLeft),
        bottomInset
      };
    }
    return { width: window.innerWidth, height: window.innerHeight, top: 0, left: 0, bottomInset: 0 };
  };

  const getConversationKey = () => {
    if (isPhone()) {
      if (document.querySelector(".phonebody .historyWrap")) return "phone:history";
      const h3 = document.querySelector(".phonebody .mobilechat .speaker h3");
      if (h3) return `phone:chat:${(h3.textContent || "").trim()}`;
      if (document.querySelector(".phonebody .mobilechat")) return "phone:mobilechat";
      const title = document.querySelector(".phoneheader b.cut")?.textContent?.trim() || "";
      return `phone:other:${title}`;
    }
    const title = document.querySelector(".titlebar > b.cut")?.textContent?.trim() || "";
    const kind = document.querySelector(".historyWrap") ? "history" : document.querySelector(".chat .scroll") ? "scroll" : "other";
    return `desk:${title}:${kind}`;
  };

  const isChatConvKey = (key) => Boolean(key) && !key.startsWith("phone:other:") && !key.endsWith(":other");

  const getComposer = () => {
    const textarea = document.querySelector('textarea[aria-label="메시지"]');
    if (!textarea) return null;
    return { textarea, box: textarea.closest('[data-part="input"], .phonewrite, .compose') || textarea.parentElement };
  };

  const getSendButton = (comp) => {
    if (!comp) return null;
    return comp.box.querySelector('button.send, button[aria-label="보내기"], button[aria-label="메시지 보내기"]');
  };

  const setNativeTextareaValue = (ta, value) => {
    const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
    setter?.call(ta, value);
    ta.dispatchEvent(new Event("input", { bubbles: true }));
  };

  const getTranscriptContainer = () =>
    document.querySelector(".historyLog article")
    || document.querySelector(".chat .scroll article")
    || document.querySelector(".mobilechat")
    || document;

  const getConversationMines = () => {
    const container = getTranscriptContainer();
    return [...container.querySelectorAll(".mine")].filter(n => !n.closest(".wq,.naraSideChatPanel,.jumpIndex,.questionPeek,.waypoints"));
  };

  const cancelActiveLongPress = () => {
    if (longPressCancel) {
      longPressCancel();
      longPressCancel = null;
    }
  };

  const dismissRailPreview = () => {
    const wp = document.querySelector(".waypoints");
    if (!wp) return;
    wp.dispatchEvent(new MouseEvent("mouseout", { bubbles: true, relatedTarget: document.body }));
  };

  const placeToast = () => {
    if (!toastEl || !toastEl.isConnected) return;
    tagPlatform(toastEl);
    const vp = getViewportBox();
    const comp = getComposer();
    const sideAnchor = sideEl?.isConnected && isPhone() ? sideEl.querySelector(".naraSideChatFoot") || sideEl : null;
    const anchor = sideAnchor || comp?.box.closest(".compose, .phonewrite") || comp?.box;
    let top = anchor ? anchor.getBoundingClientRect().top : vp.top + vp.height - 64;
    if (!sideAnchor) {
      for (const extra of document.querySelectorAll(".naraComposerAtts,.naraComposerQuote,.activityRow,.mirDock")) {
        const r = extra.getBoundingClientRect();
        if (r.height > 0 && r.bottom <= top + 24 && r.top < top) top = Math.min(top, r.top);
      }
    }
    const minBottom = vp.bottomInset + 16;
    const maxBottom = Math.max(minBottom, window.innerHeight - vp.top - 56);
    const bottom = Math.max(minBottom, Math.min(maxBottom, Math.round(window.innerHeight - top + 8)));
    toastEl.style.bottom = `${bottom}px`;
  };

  const showToast = (msg, tone = "ok") => {
    if (!toastEl) toastEl = el("div", "naraToast", { "data-testid": "nara-toast", "aria-live": "polite" });
    toastEl.setAttribute("role", tone === "error" ? "alert" : "status");
    toastEl.dataset.tone = tone;
    toastEl.textContent = msg;
    tagPlatform(toastEl);
    if (!toastEl.isConnected) document.body.append(toastEl);
    placeToast();
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => toastEl.remove(), 2200);
  };

  const copyReal = async (text) => {
    if (!navigator.clipboard || typeof navigator.clipboard.writeText !== "function") {
      return { ok: false, message: "이 화면에서는 복사할 수 없어요." };
    }
    try {
      await navigator.clipboard.writeText(text);
      return { ok: true, message: "복사했어요." };
    } catch {
      return { ok: false, message: "복사하지 못했어요. 권한을 확인해 주세요." };
    }
  };

  const syncRail = () => {
    const wrap = document.querySelector(".historyWrap"), log = document.querySelector(".historyLog");
    if (!wrap || !log) return;
    const show = !isPhone() && !isTouchOnly() && log.querySelectorAll(".turnPair").length >= 2 && log.clientWidth >= RAIL_MIN_W && log.clientHeight >= RAIL_MIN_H;
    wrap.dataset.naraRailHidden = show ? "false" : "true";
    wrap.querySelectorAll(".jumpShade,.jumpIndex,.questionPeek").forEach(n => {
      if (show) n.removeAttribute("aria-hidden");
      else n.setAttribute("aria-hidden", "true");
    });
    if (obsLog !== log && typeof ResizeObserver === "function") {
      obs?.disconnect(); obsLog = log; obs = new ResizeObserver(syncRail); obs.observe(log); obs.observe(wrap);
    }
  };

  const getMineBody = (mine) => {
    const b = mine.querySelector("[data-nara-msg-body]");
    if (b) return (b.textContent || "").trim();
    const c = mine.cloneNode(true);
    c.querySelectorAll(".naraMsgAtts,.naraMineCopyRow").forEach(n => n.remove());
    return (c.textContent || "").trim();
  };

  const setCopyBtn = (btn, copied) => {
    btn.dataset.copied = copied ? "true" : "false";
    btn.setAttribute("aria-label", copied ? "복사됨" : "보낸 메시지 복사");
    btn.innerHTML = icon(copied ? "ok" : "copy", 14);
  };

  const makeChip = (name) => {
    const chip = el("span", "naraMsgAttChip");
    chip.innerHTML = `${icon("card", 12)}<span>${name}</span>`;
    return chip;
  };

  const bindMobileCopy = () => {
    if (!isPhone()) return;
    document.querySelectorAll(".naraMineCopyRow").forEach(row => {
      if (!row.previousElementSibling?.classList.contains("mine")) row.remove();
    });
    const mines = [...document.querySelectorAll(".mine")].filter(n => !n.closest(".wq,.naraSideChatPanel"));
    if (params.get("attachDemo") === "1" && mines.length && !attachDone) {
      const target = mines.at(-1);
      const atts = el("div", "naraMsgAtts", { "data-testid": "nara-msg-attachments", "aria-label": "첨부 파일" });
      ["검색_지연_로그.csv", "재현_화면.png"].forEach(f => atts.append(makeChip(f)));
      target.insertAdjacentElement("beforebegin", atts);
      attachDone = true;
    }
    for (const mine of mines) {
      if (mine.dataset.naraCopyBound === "1" && mine.nextElementSibling?.classList.contains("naraMineCopyRow")) continue;
      mine.dataset.naraCopyBound = "1";
      const row = el("div", "naraMineCopyRow");
      const btn = el("button", "naraMineCopyBtn", { type: "button", "data-testid": "sent-msg-copy-btn" });
      setCopyBtn(btn, false);
      let timer;
      btn.addEventListener("click", async (e) => {
        e.stopPropagation();
        const body = getMineBody(mine);
        if (!body) return;
        const result = await copyReal(body);
        showToast(result.message, result.ok ? "ok" : "error");
        if (!result.ok) return;
        setCopyBtn(btn, true);
        clearTimeout(timer);
        timer = setTimeout(() => setCopyBtn(btn, false), 2000);
      });
      row.append(btn);
      mine.insertAdjacentElement("afterend", row);
    }
    if (params.get("attachDemo") === "1" && !demoDone && mines.length) {
      requestAnimationFrame(() => mines.at(-1).scrollIntoView({ block: "center" }));
    }
  };

  const makeQuoteBox = (labelText, phrase, onRemove) => {
    const box = el("div", onRemove ? "naraComposerQuote" : "naraSideChatQuote", { "data-testid": onRemove ? "nara-composer-quote" : "nara-side-chat-quote" });
    box.dataset.quoteText = phrase;
    const body = el("div", "naraQuoteBody");
    const small = el("small"); small.textContent = labelText;
    const p = el("p"); p.textContent = phrase;
    body.append(small, p);
    box.append(body);
    if (onRemove) {
      const x = el("button", "naraIconBtn", { type: "button", "aria-label": "인용 빼기" });
      x.innerHTML = icon("x", 14);
      x.addEventListener("click", onRemove);
      box.append(x);
    }
    return box;
  };

  const mountComposerQuote = (text, comp, convKey) => {
    const anchor = !isPhone() && comp.box.matches('[data-part="input"]') ? comp.textarea : comp.box;
    if (!anchor?.parentElement) return;
    document.querySelectorAll('[data-testid="nara-composer-quote"]').forEach(n => n.remove());
    const box = makeQuoteBox("인용", text, () => {
      quotesByConv.delete(convKey);
      box.remove();
      comp.textarea.focus({ preventScroll: true });
    });
    anchor.insertAdjacentElement("beforebegin", box);
  };

  const syncQuoteChip = () => {
    const convKey = getConversationKey();
    const comp = getComposer();
    if (!comp || !isChatConvKey(convKey)) {
      document.querySelectorAll('[data-testid="nara-composer-quote"]').forEach(n => n.remove());
      return;
    }
    const expected = quotesByConv.get(convKey) || "";
    const existing = document.querySelector('[data-testid="nara-composer-quote"]');
    if (!expected) {
      if (existing) existing.remove();
      return;
    }
    const anchor = !isPhone() && comp.box.matches('[data-part="input"]') ? comp.textarea : comp.box;
    if (!existing || existing.dataset.quoteText !== expected || existing.parentElement !== anchor.parentElement) {
      mountComposerQuote(expected, comp, convKey);
    }
  };

  const insertQuote = (phrase) => {
    const text = String(phrase || "").trim(), comp = getComposer();
    if (!text || !comp) return;
    const convKey = getConversationKey();
    quotesByConv.set(convKey, text);
    mountComposerQuote(text, comp, convKey);
    comp.textarea.focus({ preventScroll: true });
    showToast("선택한 구절을 인용했어요.");
  };

  const sendWithQuote = (comp, sendBtn) => {
    if (isSendingQuote) return;
    const convKey = getConversationKey();
    const quote = quotesByConv.get(convKey);
    if (!quote || !comp || !sendBtn || sendBtn.disabled) return;
    const origDraft = comp.textarea.value;
    const hasFile = Boolean(document.querySelector(".inputChip"));
    if (!origDraft.trim() && !hasFile) return;
    const origMineCount = getConversationMines().length;
    const quotedLines = quote.split(/\r?\n/).map(line => `> ${line}`).join("\n");
    const combined = origDraft.trim() ? `${quotedLines}\n\n${origDraft.trim()}` : quotedLines;
    isSendingQuote = true;
    setNativeTextareaValue(comp.textarea, combined);
    setTimeout(() => {
      const liveComp = getComposer();
      const liveBtn = getSendButton(liveComp);
      if (!liveComp || !liveBtn || liveBtn.disabled || getConversationKey() !== convKey) {
        if (liveComp && getConversationKey() === convKey) setNativeTextareaValue(liveComp.textarea, origDraft);
        isSendingQuote = false;
        return;
      }
      liveBtn.click();
      setTimeout(() => {
        const checkComp = getComposer();
        const newMineCount = getConversationMines().length;
        const cleared = !checkComp || checkComp.textarea.value === "";
        if (newMineCount > origMineCount && cleared) {
          quotesByConv.delete(convKey);
          document.querySelectorAll('[data-testid="nara-composer-quote"]').forEach(n => n.remove());
        } else if (checkComp && getConversationKey() === convKey) {
          setNativeTextareaValue(checkComp.textarea, origDraft);
          syncQuoteChip();
        }
        isSendingQuote = false;
      }, 0);
    }, 0);
  };

  const snapshotSideDraft = () => {
    const ta = sideEl?.querySelector('[data-testid="nara-side-chat-input"]');
    if (ta && sideConvKey) sideDraftsByConv.set(sideConvKey, ta.value);
  };

  const syncSideCompact = () => {
    if (!sideEl) return;
    const vp = getViewportBox();
    tagPlatform(sideEl);
    tagPlatform(sideBackdropEl);
    if (isPhone() && vp.height <= COMPACT_H) sideEl.dataset.compact = "1";
    else delete sideEl.dataset.compact;
  };

  const closeSide = (restore = true) => {
    snapshotSideDraft();
    sideEl?.remove(); sideEl = null;
    sideBackdropEl?.remove(); sideBackdropEl = null;
    sideConvKey = "";
    if (restore && sideOpener?.isConnected) sideOpener.focus({ preventScroll: true });
    sideOpener = null;
    placeToast();
  };

  const trapDialogTab = (container, e) => {
    if (e.key !== "Tab") return;
    const focusables = [...container.querySelectorAll('button:not(:disabled), textarea:not(:disabled), input:not(:disabled), [tabindex]:not([tabindex="-1"])')]
      .filter(n => n.getClientRects().length > 0);
    if (!focusables.length) return;
    const first = focusables[0], last = focusables[focusables.length - 1];
    if (e.shiftKey && (document.activeElement === first || !container.contains(document.activeElement))) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first.focus();
    }
  };

  const openSide = (phrase, opener = null) => {
    const text = String(phrase || "").trim();
    if (!text) return;
    const convKey = getConversationKey();
    dismissRailPreview();
    if (sideEl && sideEl.isConnected && sideConvKey === convKey) {
      const q = sideEl.querySelector('[data-testid="nara-side-chat-quote"] p');
      if (q) q.textContent = text;
      const box = sideEl.querySelector('[data-testid="nara-side-chat-quote"]');
      if (box) box.dataset.quoteText = text;
      if (opener) sideOpener = opener;
      syncSideCompact();
      const existingTa = sideEl.querySelector('[data-testid="nara-side-chat-input"]');
      existingTa?.focus({ preventScroll: true });
      showToast("사이드 채팅에 선택한 구절을 넣었어요.");
      return;
    }
    closeSide(false);
    sideOpener = opener;
    sideConvKey = convKey;
    const phoneMode = isPhone();
    const theme = document.documentElement.classList.contains("light") || params.get("theme") === "light" ? "light" : "dark";
    const panel = el("aside", "naraSideChatPanel", {
      "data-testid": "nara-side-chat-panel",
      role: phoneMode ? "dialog" : "region",
      "aria-modal": phoneMode ? "true" : null,
      "aria-label": "사이드 채팅"
    });
    tagPlatform(panel);
    if (phoneMode) {
      const bg = el("div", "naraSideChatBackdrop");
      tagPlatform(bg);
      bg.addEventListener("pointerdown", e => { e.preventDefault(); closeSide(true); });
      document.body.append(bg);
      sideBackdropEl = bg;
      panel.append(el("div", "naraSheetHandle", { "aria-hidden": "true" }));
    }
    const head = el("div", "naraSideChatHead");
    const h2 = el("h2"); h2.textContent = "사이드 채팅";
    const closeBtn = el("button", "naraIconBtn", { type: "button", "data-testid": "nara-side-chat-close", "aria-label": "사이드 채팅 닫기" });
    closeBtn.innerHTML = icon("x", 16);
    closeBtn.addEventListener("click", () => closeSide(true));
    head.append(h2, closeBtn);
    const body = el("div", "naraSideChatBody");
    body.append(makeQuoteBox("선택한 구절", text, null));
    const foot = el("div", "naraSideChatFoot");
    const inputWrap = el("div", "comp", { "data-part": "input", "data-theme": theme });
    const ta = el("textarea", "", { "data-testid": "nara-side-chat-input", "aria-label": "사이드 채팅 질문", placeholder: "선택한 구절에 대해 질문하기", rows: phoneMode ? "1" : "2" });
    const line = el("div", "line");
    const send = el("button", "send", { type: "button", "aria-label": "보내기" });
    send.innerHTML = icon("up", 18);
    const savedDraft = sideDraftsByConv.get(convKey) || "";
    ta.value = savedDraft;
    send.disabled = !savedDraft.trim();
    ta.addEventListener("input", () => {
      sideDraftsByConv.set(convKey, ta.value);
      send.disabled = !ta.value.trim();
    });
    send.addEventListener("click", () => {
      if (!ta.value.trim()) return;
      sideDraftsByConv.set(convKey, ta.value);
      showToast("시안에서는 질문을 전송하지 않아요.");
    });
    panel.addEventListener("keydown", e => {
      if (phoneMode) trapDialogTab(panel, e);
    });
    line.append(send); inputWrap.append(ta, line); foot.append(inputWrap);
    panel.append(head, body, foot);
    document.body.append(panel);
    sideEl = panel;
    syncSideCompact();
    ta.focus({ preventScroll: true });
    showToast("사이드 채팅에 선택한 구절을 넣었어요.");
  };

  const clearMark = () => {
    if (!markEl?.isConnected) { markEl = null; return; }
    const p = markEl.parentNode;
    while (markEl.firstChild) p.insertBefore(markEl.firstChild, markEl);
    markEl.remove(); p.normalize(); markEl = null;
  };

  const closePopover = (restore = false) => {
    const opener = selectedResp;
    popoverEl?.remove(); popoverEl = null; selectedText = ""; selectedResp = null;
    if (restore && opener?.isConnected) opener.focus({ preventScroll: true });
  };

  const positionPopover = (node, rect) => {
    const vp = getViewportBox();
    const r = node.getBoundingClientRect();
    const minLeft = vp.left + PAD;
    const maxLeft = Math.max(minLeft, vp.left + vp.width - r.width - PAD);
    const left = Math.max(minLeft, Math.min(rect.left + rect.width / 2 - r.width / 2, maxLeft));
    const minTop = vp.top + PAD;
    const maxTop = Math.max(minTop, vp.top + vp.height - r.height - PAD);
    let top = rect.top - r.height - 8;
    if (top < minTop) top = rect.bottom + 8;
    node.style.left = `${Math.round(left)}px`;
    node.style.top = `${Math.round(Math.max(minTop, Math.min(top, maxTop)))}px`;
  };

  const openPopover = (text, rect, resp) => {
    const clean = String(text || "").trim();
    if (!clean || !rect || menuEl) return;
    dismissRailPreview();
    closePopover();
    selectedText = clean; selectedResp = resp;
    const bar = el("div", "naraSelPopover", { "data-testid": "nara-selection-popover", role: "toolbar", "aria-label": "선택한 구절 동작" });
    tagPlatform(bar);
    const add = (id, ic, label, fn) => {
      const b = el("button", "naraSelPopoverBtn", { type: "button", "data-testid": id });
      b.innerHTML = `${icon(ic, 14)}<span>${label}</span>`;
      b.addEventListener("pointerdown", e => e.preventDefault());
      b.addEventListener("click", e => { e.stopPropagation(); fn(); });
      return b;
    };
    bar.append(
      add("nara-sel-quote", "say", "인용", () => { const p = selectedText; closePopover(); clearMark(); getSelection()?.removeAllRanges(); insertQuote(p); }),
      el("span", "naraSelPopoverSep", { "aria-hidden": "true" }),
      add("nara-sel-side-chat", "side", "사이드 채팅에서 질문", () => { const p = selectedText, o = selectedResp; closePopover(); clearMark(); getSelection()?.removeAllRanges(); openSide(p, o); })
    );
    bar.addEventListener("keydown", e => {
      const btns = [...bar.querySelectorAll("button")];
      const idx = btns.indexOf(document.activeElement);
      if (e.key === "ArrowRight" && btns.length) { e.preventDefault(); btns[(idx + 1) % btns.length].focus(); }
      else if (e.key === "ArrowLeft" && btns.length) { e.preventDefault(); btns[(idx - 1 + btns.length) % btns.length].focus(); }
    });
    document.body.append(bar);
    popoverEl = bar;
    positionPopover(bar, rect);
  };

  const readSel = () => {
    const s = getSelection();
    if (!s || s.isCollapsed || !s.rangeCount) return null;
    const text = s.toString().trim();
    const r = s.getRangeAt(0);
    const n = r.commonAncestorContainer.nodeType === 1 ? r.commonAncestorContainer : r.commonAncestorContainer.parentElement;
    const scope = n?.closest(".response .prose, .say0");
    if (!text || !scope) return null;
    const rect = r.getBoundingClientRect();
    return rect.width || rect.height ? { text, rect, resp: scope.closest(".response, .say0") || scope } : null;
  };

  const answerText = (resp) => {
    const c = (resp.querySelector(".prose") || resp).cloneNode(true);
    c.querySelectorAll(".speaker,.nm,.diffLink,.verified,button").forEach(n => n.remove());
    return (c.textContent || "").trim();
  };

  const collectTranscript = () => {
    const items = [];
    const container = getTranscriptContainer();
    const pushMine = n => { const t = getMineBody(n); if (t) items.push({ role: "user", speaker: "나", time: "", text: t }); };
    const pushResp = n => {
      const sp = n.querySelector(".speaker");
      const speaker = (sp ? [...sp.childNodes].filter(c => c.nodeType === 3).map(c => c.textContent.trim()).join(" ") : "") || "어시스턴트";
      const time = sp?.querySelector("time")?.textContent?.trim() || "";
      const text = answerText(n);
      if (text) items.push({ role: "assistant", speaker, time, text });
    };
    for (const n of container.querySelectorAll(".mine, .response, .say0")) {
      if (n.closest(".wq,.naraSideChatPanel,.jumpIndex,.questionPeek,.waypoints")) continue;
      if (n.parentElement?.closest(".mine, .response, .say0")) continue;
      if (n.classList.contains("mine")) pushMine(n);
      else pushResp(n);
    }
    return items;
  };

  const closeMenu = (restore = true) => {
    menuEl?.remove(); backdropEl?.remove(); menuEl = null; backdropEl = null;
    if (menuOpener) {
      menuOpener.removeAttribute("data-nara-menu-open");
      if (restore && menuOpener.isConnected) menuOpener.focus({ preventScroll: true });
    }
    menuOpener = null;
  };

  const positionDesktopMenu = (menu, resp, pt) => {
    const vp = getViewportBox();
    const rr = resp.getBoundingClientRect(), mr = menu.getBoundingClientRect();
    const minLeft = vp.left + PAD, maxLeft = Math.max(minLeft, vp.left + vp.width - mr.width - PAD);
    const minTop = vp.top + PAD, maxTop = Math.max(minTop, vp.top + vp.height - mr.height - PAD);
    menu.style.left = `${Math.round(Math.max(minLeft, Math.min(pt ? pt.x : rr.left + 28, maxLeft)))}px`;
    menu.style.top = `${Math.round(Math.max(minTop, Math.min(pt ? pt.y : rr.top + 28, maxTop)))}px`;
  };

  const openMenu = (resp, pt) => {
    cancelActiveLongPress();
    dismissRailPreview();
    closePopover();
    closeMenu(false);
    menuOpener = resp;
    resp.setAttribute("data-nara-menu-open", "true");
    const full = answerText(resp), sel = readSel(), active = sel?.resp === resp ? sel.text : "";
    const copyResult = async (v) => { const r = await copyReal(v); showToast(r.message, r.ok ? "ok" : "error"); };
    const formatMarkdown = () => collectTranscript().map(m => `## ${m.speaker}${m.time ? ` (${m.time})` : ""}\n${m.text}`).join("\n\n");
    const formatJson = () => JSON.stringify({ messages: collectTranscript() }, null, 2);
    const entries = [
      { type: "group", label: "이어서 하기" },
      { id: "msg-quote", label: "이 답변으로 이어 묻기", run: () => insertQuote(active || full) },
      { id: "msg-aside", label: "사이드 채팅에서 질문", run: () => openSide(active || full, resp) },
      { id: "msg-task", label: "새 작업으로 맡기기", run: () => showToast("새 작업 화면에 고른 내용을 넘겼어요.") },
      { type: "sep" },
      { type: "group", label: "복사하기" },
      { id: "msg-sel", label: "선택 영역 복사", disabled: !active, run: () => copyResult(active) },
      { id: "msg-copy", label: "답변 복사", run: () => copyResult(full) },
      { id: "msg-md", label: "대화 전체 · Markdown", run: () => copyResult(formatMarkdown()) },
      { id: "msg-json", label: "대화 전체 · JSON", run: () => copyResult(formatJson()) }
    ];
    if (isBotContext()) {
      entries.push(
        { type: "sep" },
        { type: "group", label: "봇" },
        { id: "msg-bot-settings", label: "봇 설정 열기", run: () => showToast("봇 설정을 열었어요.") },
        { id: "msg-bot-id", label: "봇 ID 복사", run: () => copyResult("bot-hangyeol") }
      );
    }
    const phoneMode = isPhone();
    const bg = el("div", "naraPopupBackdrop", { "data-menu-kind": "answer" });
    tagPlatform(bg);
    bg.addEventListener("pointerdown", e => { e.preventDefault(); closeMenu(true); });
    const menu = el("div", "naraPopupMenu", { role: "menu", "aria-label": "답변 메뉴", "data-menu-kind": "answer", "data-testid": "answer-context-menu" });
    tagPlatform(menu);
    if (phoneMode) menu.append(el("div", "naraSheetHandle", { "aria-hidden": "true" }));
    for (const item of entries) {
      if (item.type === "sep") { menu.append(el("hr", "naraPopupSep")); continue; }
      if (item.type === "group") { const g = el("div", "naraPopupGroup"); g.textContent = item.label; menu.append(g); continue; }
      const b = el("button", "naraPopupItem", { type: "button", role: "menuitem", "data-item-id": item.id });
      if (item.disabled) b.disabled = true;
      const lbl = el("span", "naraPopupLabel"); lbl.textContent = item.label; b.append(lbl);
      b.addEventListener("click", () => { if (!b.disabled) { closeMenu(true); item.run(); } });
      menu.append(b);
    }
    const btns = () => [...menu.querySelectorAll("button.naraPopupItem:not(:disabled)")];
    menu.addEventListener("keydown", e => {
      const list = btns(), i = list.indexOf(document.activeElement);
      if (!list.length) return;
      if (e.key === "ArrowDown") { e.preventDefault(); list[(i + 1) % list.length].focus(); }
      else if (e.key === "ArrowUp") { e.preventDefault(); list[(i - 1 + list.length) % list.length].focus(); }
      else if (e.key === "Home") { e.preventDefault(); list[0].focus(); }
      else if (e.key === "End") { e.preventDefault(); list[list.length - 1].focus(); }
      else if (e.key === "Tab") { e.preventDefault(); closeMenu(true); }
      else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); closeMenu(true); }
    });
    document.body.append(bg, menu);
    backdropEl = bg; menuEl = menu;
    if (!phoneMode) positionDesktopMenu(menu, resp, pt);
    btns()[0]?.focus({ preventScroll: true });
  };

  const bindAnswerMenus = () => {
    for (const resp of document.querySelectorAll(".response,.say0")) {
      if (resp.dataset.naraAnswerMenu === "ready") continue;
      resp.dataset.naraAnswerMenu = "ready";
      if (!resp.hasAttribute("tabindex")) resp.tabIndex = 0;
      resp.setAttribute("aria-keyshortcuts", "Shift+F10");
      if (!resp.hasAttribute("aria-haspopup")) resp.setAttribute("aria-haspopup", "menu");
      if (!resp.hasAttribute("aria-label")) {
        const who = (resp.querySelector(".speaker")?.childNodes?.[1]?.textContent || "답변").trim();
        resp.setAttribute("aria-label", `${who} 답변. 길게 누르거나 메뉴 키로 복사와 메뉴 열기`);
      }
      resp.addEventListener("contextmenu", e => {
        if (e.target.closest("button,a,input,textarea")) return;
        e.preventDefault();
        cancelActiveLongPress();
        openMenu(resp, { x: e.clientX, y: e.clientY });
      });
      resp.addEventListener("keydown", e => {
        if (e.target === resp && (e.key === "ContextMenu" || (e.shiftKey && e.key === "F10"))) {
          e.preventDefault();
          openMenu(resp, null);
        }
      });
      let t = null, sx = 0, sy = 0, pid = null;
      const clear = () => {
        if (t) { clearTimeout(t); t = null; }
        pid = null;
        if (longPressCancel === clear) longPressCancel = null;
      };
      resp.addEventListener("pointerdown", e => {
        if (e.target.closest("button,a,input,textarea")) return;
        if (e.pointerType === "mouse" && (!isPhone() || e.button !== 0)) return;
        if (!e.isPrimary) { clear(); return; }
        if (menuEl) return;
        sx = e.clientX; sy = e.clientY; pid = e.pointerId;
        cancelActiveLongPress();
        longPressCancel = clear;
        t = setTimeout(() => {
          t = null;
          if (longPressCancel === clear) longPressCancel = null;
          const sel = getSelection();
          const hasSelection = Boolean(sel && !sel.isCollapsed && sel.toString().trim());
          if (hasSelection || readSel()) return;
          NaraParts.consumeLongPress();
          openMenu(resp, { x: sx, y: sy });
        }, LONG_PRESS_MS);
      });
      resp.addEventListener("pointermove", e => {
        if (!t || (pid != null && e.pointerId !== pid)) return;
        if (Math.hypot(e.clientX - sx, e.clientY - sy) > 6) clear();
      });
      resp.addEventListener("pointerup", clear);
      resp.addEventListener("pointercancel", clear);
      resp.addEventListener("pointerleave", clear);
    }
  };

  const syncConversation = () => {
    const convKey = getConversationKey();
    if (!lastConvKey) {
      lastConvKey = convKey;
      if (isChatConvKey(convKey)) lastChatConvKey = convKey;
      syncQuoteChip();
      return;
    }
    if (convKey !== lastConvKey) {
      const switchedChat = isChatConvKey(convKey) && lastChatConvKey && convKey !== lastChatConvKey;
      lastConvKey = convKey;
      if (isChatConvKey(convKey)) lastChatConvKey = convKey;
      cancelActiveLongPress();
      closePopover(false);
      clearMark();
      if (readSel()) getSelection()?.removeAllRanges();
      closeMenu(false);
      if (switchedChat || !isChatConvKey(convKey)) closeSide(false);
    }
    syncQuoteChip();
  };

  const syncViewportVars = () => {
    const vp = getViewportBox();
    const root = document.documentElement;
    root.style.setProperty("--nara-vv-h", `${vp.height}px`);
    root.style.setProperty("--nara-vv-bottom", `${vp.bottomInset}px`);
    root.style.setProperty("--nara-vv-top", `${vp.top}px`);
    syncSideCompact();
    if (popoverEl) {
      tagPlatform(popoverEl);
      if (markEl?.isConnected) positionPopover(popoverEl, markEl.getBoundingClientRect());
      else {
        const s = readSel();
        if (s) positionPopover(popoverEl, s.rect);
      }
    }
    if (menuEl) {
      tagPlatform(menuEl);
      tagPlatform(backdropEl);
      if (!isPhone() && menuOpener?.isConnected) positionDesktopMenu(menuEl, menuOpener, null);
    }
    placeToast();
  };

  const seedDemo = () => {
    if (demoDone || !document.querySelector(".historyLog,.mobilechat")) return;
    demoDone = true;
    if (params.get("attachDemo") === "1") {
      const comp = getComposer();
      if (comp) {
        setNativeTextareaValue(comp.textarea, "작성 중인 초안 유지 확인");
        const anchor = !isPhone() && comp.box.matches('[data-part="input"]') ? comp.textarea : comp.box;
        if (!anchor.parentElement.querySelector('[data-testid="nara-composer-demo-atts"]')) {
          const strip = el("div", "naraComposerAtts", { "data-testid": "nara-composer-demo-atts", "aria-label": "기존 첨부 파일" });
          strip.append(makeChip("기존_첨부.md"));
          anchor.insertAdjacentElement("beforebegin", strip);
        }
      }
    }
    const lastResp = [...document.querySelectorAll(".response")].at(-1);
    if (params.get("quotePopover") === "1" && lastResp) {
      setTimeout(() => {
        lastResp.scrollIntoView({ block: "center" });
        const p = lastResp.querySelector(".prose p");
        if (!p || p.firstChild?.nodeType !== 3) return;
        const txt = p.textContent || "", start = txt.indexOf(SAMPLE_PHRASE);
        if (start >= 0) {
          clearMark();
          const range = document.createRange();
          range.setStart(p.firstChild, start);
          range.setEnd(p.firstChild, start + SAMPLE_PHRASE.length);
          const m = el("mark", "naraSelHighlight");
          range.surroundContents(m); markEl = m;
          requestAnimationFrame(() => openPopover(SAMPLE_PHRASE, m.getBoundingClientRect(), lastResp));
        }
      }, 100);
    } else if (params.get("sideChatOpen") === "1") {
      setTimeout(() => openSide(SAMPLE_PHRASE, lastResp), 100);
    } else if (params.get("menu") === "answer" && lastResp) {
      setTimeout(() => { lastResp.scrollIntoView({ block: "center" }); openMenu(lastResp, null); }, 100);
    }
  };

  const refresh = () => { syncRail(); syncConversation(); bindMobileCopy(); bindAnswerMenus(); seedDemo(); syncViewportVars(); };
  const schedule = () => { if (!queued) { queued = true; requestAnimationFrame(() => { queued = false; refresh(); }); } };

  document.addEventListener("click", e => {
    if (isSendingQuote) return;
    const comp = getComposer();
    const sendBtn = getSendButton(comp);
    if (!comp || !sendBtn || sendBtn.disabled) return;
    if (e.target.closest("button") !== sendBtn) return;
    const convKey = getConversationKey();
    if (!quotesByConv.has(convKey)) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    sendWithQuote(comp, sendBtn);
  }, true);

  window.addEventListener("keydown", e => {
    if (e.key !== "Escape" || e.isComposing || e.defaultPrevented || !(menuEl || popoverEl || sideEl)) return;
    if (NaraParts.overlayAbove(".naraSideChatPanel")) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    if (menuEl) closeMenu(true);
    else if (popoverEl) { clearMark(); closePopover(true); }
    else closeSide(true);
  }, true);

  document.addEventListener("keydown", e => {
    if (!isPhone() && e.key === "Enter" && !e.shiftKey && !e.isComposing && e.target?.matches?.('textarea[aria-label="메시지"]')) {
      const comp = getComposer();
      const sendBtn = getSendButton(comp);
      if (comp && sendBtn && !sendBtn.disabled && quotesByConv.has(getConversationKey()) && !isSendingQuote) {
        e.preventDefault();
        e.stopImmediatePropagation();
        sendWithQuote(comp, sendBtn);
      }
    }
  }, true);

  document.addEventListener("pointerup", e => {
    if (menuEl) return;
    if (e.target.closest(".naraSelPopover,.naraPopupMenu,.naraSideChatPanel,.naraSideChatBackdrop,.naraPopupBackdrop")) return;
    setTimeout(() => {
      if (menuEl) return;
      const s = readSel();
      if (s) openPopover(s.text, s.rect, s.resp);
      else if (!markEl) closePopover();
    }, 10);
  });

  document.addEventListener("selectionchange", () => {
    const sel = getSelection();
    if (sel && !sel.isCollapsed && sel.toString().trim()) cancelActiveLongPress();
    if (menuEl) return;
    if (isPhone()) {
      const s = readSel();
      if (s) openPopover(s.text, s.rect, s.resp);
    }
  });

  document.addEventListener("scroll", () => {
    cancelActiveLongPress();
    if (popoverEl && !markEl) closePopover();
    else if (popoverEl && markEl?.isConnected) positionPopover(popoverEl, markEl.getBoundingClientRect());
    placeToast();
  }, true);

  window.addEventListener("resize", () => { syncRail(); syncViewportVars(); });
  window.visualViewport?.addEventListener("resize", syncViewportVars);
  window.visualViewport?.addEventListener("scroll", syncViewportVars);

  const boot = () => { refresh(); new MutationObserver(schedule).observe(document.body, { childList: true, subtree: true }); };
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", boot, { once: true }); else boot();
})();
