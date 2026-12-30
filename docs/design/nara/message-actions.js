(() => {
  const RAIL_MIN_W = 792;
  const RAIL_MIN_H = 122;
  const LONG_PRESS_MS = 450;
  const PAD = 8;
  const SAMPLE_PHRASE = "새 메시지와 수정한 메시지는 바로 검색되고, 삭제한 메시지는 결과에서 빠져요.";
  const params = new URLSearchParams(window.naraParams || "");
  if (["pmWorkTasks", "botHeader", "onboarding", "gallery"].some(key => params.has(key))) return;
  const isPhone = () => Boolean(params.get("phone")) || Boolean(document.querySelector(".phone"));
  const isTouchOnly = () => params.get("touchOnly") === "1" || matchMedia("(hover: none) and (pointer: coarse)").matches;
  const isBotContext = () => params.get("botContext") === "1" || Boolean(document.querySelector("[data-bot-conversation='1']"));
  const icon = (name, size = 16) => NaraIcons.icon(name, size);
  const el = (tag, cls, attrs = {}) => { const n = document.createElement(tag); if (cls) n.className = cls; for (const [k, v] of Object.entries(attrs)) if (v != null) n.setAttribute(k, v); return n; };

  let toastEl, toastTimer, popoverEl, selectedText = "", selectedResp = null, markEl = null;
  let menuEl, backdropEl, menuOpener, sideEl, sideOpener, obs, obsLog, queued = false;
  let attachDone = false, demoDone = false;

  const getComposer = () => {
    const textarea = document.querySelector('textarea[aria-label="메시지"]');
    if (!textarea) return null;
    return { textarea, box: textarea.closest('[data-part="input"], .phonewrite, .compose') || textarea.parentElement };
  };

  const dismissRailPreview = () => {
    const wp = document.querySelector(".waypoints");
    if (!wp) return;
    wp.dispatchEvent(new MouseEvent("mouseout", { bubbles: true, relatedTarget: document.body }));
    if (wp.querySelector(".questionPeek") && !document.querySelector(".jumpIndex")) {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    }
  };

  const placeToast = () => {
    if (!toastEl || !toastEl.isConnected) return;
    const comp = getComposer();
    const anchor = comp?.box.closest(".compose, .phonewrite") || comp?.box;
    let top = anchor ? anchor.getBoundingClientRect().top : window.innerHeight - 64;
    for (const extra of document.querySelectorAll(".naraComposerAtts,.naraComposerQuote,.activityRow,.mirDock")) {
      const r = extra.getBoundingClientRect();
      if (r.height > 0 && r.bottom <= top + 24 && r.top < top) top = Math.min(top, r.top);
    }
    const bottom = Math.max(16, Math.min(window.innerHeight - 56, Math.round(window.innerHeight - top + 8)));
    toastEl.style.bottom = `${bottom}px`;
  };

  const showToast = (msg, tone = "ok") => {
    if (!toastEl) toastEl = el("div", "naraToast", { "data-testid": "nara-toast", "aria-live": "polite" });
    toastEl.setAttribute("role", tone === "error" ? "alert" : "status");
    toastEl.dataset.tone = tone;
    toastEl.textContent = msg;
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

  const insertQuote = (phrase) => {
    const text = String(phrase || "").trim(), comp = getComposer();
    if (!text || !comp) return;
    const anchor = !isPhone() && comp.box.matches('[data-part="input"]') ? comp.textarea : comp.box;
    anchor.parentElement.querySelector('[data-testid="nara-composer-quote"]')?.remove();
    const box = makeQuoteBox("인용", text, () => { box.remove(); comp.textarea.focus({ preventScroll: true }); });
    anchor.insertAdjacentElement("beforebegin", box);
    comp.textarea.focus({ preventScroll: true });
    showToast("선택한 구절을 인용했어요.");
  };

  const closeSide = (restore = true) => {
    sideEl?.remove(); sideEl = null;
    if (restore && sideOpener?.isConnected) sideOpener.focus({ preventScroll: true });
    sideOpener = null;
  };

  const openSide = (phrase, opener = null) => {
    const text = String(phrase || "").trim();
    if (!text) return;
    dismissRailPreview();
    closeSide(false);
    sideOpener = opener;
    const theme = document.documentElement.classList.contains("light") || params.get("theme") === "light" ? "light" : "dark";
    const panel = el("aside", "naraSideChatPanel", { "data-testid": "nara-side-chat-panel", role: isPhone() ? "dialog" : "region", "aria-label": "사이드 채팅" });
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
    const ta = el("textarea", "", { "data-testid": "nara-side-chat-input", "aria-label": "사이드 채팅 질문", placeholder: "선택한 구절에 대해 질문하기", rows: "2" });
    const line = el("div", "line");
    const send = el("button", "send", { type: "button", "aria-label": "보내기", disabled: "" });
    send.innerHTML = icon("up", 18);
    ta.addEventListener("input", () => { send.disabled = !ta.value.trim(); });
    send.addEventListener("click", () => { if (!ta.value.trim()) return; showToast("시안에서는 질문을 전송하지 않아요."); ta.value = ""; send.disabled = true; });
    line.append(send); inputWrap.append(ta, line); foot.append(inputWrap);
    panel.append(head, body, foot);
    document.body.append(panel);
    sideEl = panel;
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
    const r = node.getBoundingClientRect();
    let left = Math.max(PAD, Math.min(rect.left + rect.width / 2 - r.width / 2, innerWidth - r.width - PAD));
    let top = rect.top - r.height - 8;
    if (top < PAD) top = rect.bottom + 8;
    node.style.left = `${Math.round(left)}px`;
    node.style.top = `${Math.round(Math.max(PAD, Math.min(top, innerHeight - r.height - PAD)))}px`;
  };

  const openPopover = (text, rect, resp) => {
    const clean = String(text || "").trim();
    if (!clean || !rect) return;
    dismissRailPreview();
    closePopover();
    selectedText = clean; selectedResp = resp;
    const bar = el("div", "naraSelPopover", { "data-testid": "nara-selection-popover", role: "toolbar", "aria-label": "선택한 구절 동작" });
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
    const pairs = document.querySelectorAll(".historyLog .turnPair");
    const pushMine = n => { const t = getMineBody(n); if (t) items.push({ role: "user", speaker: "나", time: "", text: t }); };
    const pushResp = n => {
      const sp = n.querySelector(".speaker");
      const speaker = (sp ? [...sp.childNodes].filter(c => c.nodeType === 3).map(c => c.textContent.trim()).join(" ") : "") || "어시스턴트";
      const time = sp?.querySelector("time")?.textContent?.trim() || "";
      const text = answerText(n);
      if (text) items.push({ role: "assistant", speaker, time, text });
    };
    if (pairs.length) {
      for (const pair of pairs) {
        pair.querySelectorAll(":scope > .mine").forEach(pushMine);
        pair.querySelectorAll(":scope > .response").forEach(pushResp);
      }
    } else {
      document.querySelectorAll(".mine,.response,.say0").forEach(n => {
        if (n.closest(".wq,.naraSideChatPanel")) return;
        if (n.classList.contains("mine")) pushMine(n);
        else pushResp(n);
      });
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

  const openMenu = (resp, pt) => {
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
    const bg = el("div", "naraPopupBackdrop");
    bg.addEventListener("pointerdown", e => { e.preventDefault(); closeMenu(true); });
    const menu = el("div", "naraPopupMenu", { role: "menu", "aria-label": "답변 메뉴", "data-menu-kind": "message", "data-testid": "answer-context-menu" });
    if (isPhone()) menu.dataset.phone = "1";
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
      else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); closeMenu(true); }
    });
    document.body.append(bg, menu);
    backdropEl = bg; menuEl = menu;
    const rr = resp.getBoundingClientRect(), mr = menu.getBoundingClientRect(), topPad = isPhone() ? 64 : PAD, botPad = isPhone() ? 92 : PAD;
    menu.style.left = `${Math.round(Math.max(PAD, Math.min(pt ? pt.x : rr.left + 28, innerWidth - mr.width - PAD)))}px`;
    menu.style.top = `${Math.round(Math.max(topPad, Math.min(pt ? pt.y : rr.top + 28, innerHeight - mr.height - botPad)))}px`;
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
      resp.addEventListener("contextmenu", e => { if (!e.target.closest("button,a,input,textarea")) { e.preventDefault(); openMenu(resp, { x: e.clientX, y: e.clientY }); } });
      resp.addEventListener("keydown", e => { if (e.target === resp && (e.key === "ContextMenu" || (e.shiftKey && e.key === "F10"))) { e.preventDefault(); openMenu(resp, null); } });
      let t, sx = 0, sy = 0;
      const clear = () => { clearTimeout(t); t = null; };
      resp.addEventListener("pointerdown", e => {
        if ((e.pointerType === "mouse" && !isPhone()) || e.target.closest("button,a,input,textarea")) return;
        sx = e.clientX; sy = e.clientY; clear();
        t = setTimeout(() => { t = null; openMenu(resp, { x: sx, y: sy }); }, LONG_PRESS_MS);
      });
      resp.addEventListener("pointermove", e => { if (t && Math.hypot(e.clientX - sx, e.clientY - sy) > 8) clear(); });
      resp.addEventListener("pointerup", clear);
      resp.addEventListener("pointercancel", clear);
    }
  };

  const seedDemo = () => {
    if (demoDone || !document.querySelector(".historyLog,.mobilechat")) return;
    demoDone = true;
    if (params.get("attachDemo") === "1") {
      const comp = getComposer();
      if (comp) {
        Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(comp.textarea, "작성 중인 초안 유지 확인");
        comp.textarea.dispatchEvent(new Event("input", { bubbles: true }));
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

  const refresh = () => { syncRail(); bindMobileCopy(); bindAnswerMenus(); seedDemo(); placeToast(); };
  const schedule = () => { if (!queued) { queued = true; requestAnimationFrame(() => { queued = false; refresh(); }); } };

  document.addEventListener("pointerup", e => {
    if (e.target.closest(".naraSelPopover,.naraPopupMenu,.naraSideChatPanel")) return;
    setTimeout(() => { const s = readSel(); if (s) openPopover(s.text, s.rect, s.resp); else if (!markEl) closePopover(); }, 10);
  });
  document.addEventListener("selectionchange", () => { if (isPhone()) { const s = readSel(); if (s) openPopover(s.text, s.rect, s.resp); } });
  document.addEventListener("keydown", e => {
    if (e.key !== "Escape") return;
    if (menuEl) { e.preventDefault(); e.stopPropagation(); closeMenu(true); }
    else if (popoverEl) { e.preventDefault(); e.stopPropagation(); clearMark(); closePopover(true); }
    else if (sideEl) { e.preventDefault(); e.stopPropagation(); closeSide(true); }
  }, true);
  document.addEventListener("scroll", () => { if (popoverEl && !markEl) closePopover(); else if (popoverEl && markEl?.isConnected) positionPopover(popoverEl, markEl.getBoundingClientRect()); placeToast(); }, true);
  window.addEventListener("resize", () => { syncRail(); placeToast(); if (popoverEl && markEl?.isConnected) positionPopover(popoverEl, markEl.getBoundingClientRect()); });

  const boot = () => { refresh(); new MutationObserver(schedule).observe(document.body, { childList: true, subtree: true }); };
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", boot, { once: true }); else boot();
})();
