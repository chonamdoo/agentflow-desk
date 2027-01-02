(() => {
  const SCREENS = new Set(["menuBot", "menuThread", "menuProject", "menuMessage", "firstProject"]);
  const VIEWPORT_PAD = 8;

  let isPhone = false;
  let isAndroid = false;
  let screen = "";

  const parseApproval = value => (value === "risky" || value === "direct" ? value : "always");

  let botApproval = "always";
  let botPaused = true;
  let botReadOnly = false;
  let botRowBadgeEl = null;
  let activeMenuOpts = null;
  let openMenuEl = null;
  let backdropEl = null;
  let lastTriggerEl = null;
  let statusEl = null;
  let longPressTimer = null;

  let statusTimer;
  const setStatus = text => {
    if (!statusEl) return;
    clearTimeout(statusTimer);
    statusEl.textContent = text;
    statusTimer=setTimeout(()=>{ statusEl.textContent=""; },3000);
  };

  const closeMenu = restoreFocus => {
    if (openMenuEl) {
      openMenuEl.remove();
      openMenuEl = null;
    }
    if (backdropEl) {
      backdropEl.remove();
      backdropEl = null;
    }
    if (lastTriggerEl) {
      lastTriggerEl.setAttribute("aria-expanded", "false");
      if (restoreFocus && lastTriggerEl.isConnected) lastTriggerEl.focus({ preventScroll: true });
      lastTriggerEl = null;
    }
  };

  const routeStandaloneBot = (botName, extra, opts) => {
    const targetWin = window.parent && window.parent !== window ? window.parent : window;
    const q = new URLSearchParams(targetWin.location.search || window.naraParams || "");
    const effectiveReadOnly = Boolean(opts?.readOnly ?? botReadOnly);
    const effectivePaused = Boolean(opts?.paused ?? botPaused);
    const effectiveApproval = parseApproval(opts?.approval ?? botApproval);
    q.delete("originRow");
    q.set("screen", "action579");
    if (!botName || !opts?.id) return setStatus("봇을 다시 선택해 주세요.");
    q.set("botName", botName);
    q.set("botId",opts.id);
    if(Number.isInteger(opts.preset))q.set("botPreset",opts.preset);
    q.set("botPaused", effectivePaused ? "1" : "0");
    q.set("botApproval", effectiveApproval);
    if (effectiveReadOnly) q.set("readOnly", "1");
    else q.delete("readOnly");
    q.delete("botConfirm");
    q.delete("botOpen");
    for (const [k, v] of Object.entries(extra || {})) q.set(k, v);
    targetWin.location.search = q.toString();
  };

  const menuEntries = kind => {
    if (kind === "bot") {
      const paused = activeMenuOpts?.paused ?? botPaused;
      const readOnly = activeMenuOpts?.readOnly ?? botReadOnly;
      const approval = parseApproval(activeMenuOpts?.approval ?? botApproval);
      const archived = Boolean(activeMenuOpts?.archived);
      const extras = Array.isArray(activeMenuOpts?.extraItems) ? activeMenuOpts.extraItems : [];
      if (activeMenuOpts?.headerMode) {
        const boardCount = Number.isFinite(activeMenuOpts.boardCount) ? activeMenuOpts.boardCount : 0;
        return [
          { type: "item", id: "bot-settings", label: "봇 설정" },
          { type: "item", id: "bot-board", onClick:activeMenuOpts.onBoard, label: "작업 보드", meta: `${boardCount}건` },
          { type: "sep" },
          { type: "group", label: "확인 기준" },
          { type: "radio", id: "mode-always", label: "매번 확인", checked: approval === "always", value: "always", disabled: readOnly || archived },
          { type: "radio", id: "mode-risky", label: "위험할 때만 확인", checked: approval === "risky", value: "risky", disabled: readOnly || archived },
          { type: "radio", id: "mode-direct", label: "바로 실행", checked: approval === "direct", value: "direct", disabled: readOnly || archived },
          { type: "sep" },
          { type: "item", id: "bot-toggle-pause", label: paused ? "봇 재개" : "봇 일시 정지", disabled: readOnly || archived },
          { type: "item", id: "bot-copy-id", label: "봇 ID 복사", onClick:activeMenuOpts.onCopy },
          ...extras.map(item => ({ type: "item", id: item.id, label: item.label, disabled: Boolean(item.disabled), onClick: item.onClick })),
          { type: "sep" },
          { type: "item", id: "bot-delete", label: "봇 삭제", destructive: true, disabled: readOnly || archived },
        ];
      }
      return [
        { type: "item", id: "bot-open", label: "대화 열기" },
        { type: "item", id: "bot-copy-id", label: "봇 ID 복사" },
        { type: "sep" },
        { type: "group", label: "확인 기준" },
        { type: "radio", id: "mode-always", label: "매번 확인", checked: approval === "always", value: "always", disabled: readOnly || archived },
        { type: "radio", id: "mode-risky", label: "위험할 때만 확인", checked: approval === "risky", value: "risky", disabled: readOnly || archived },
        { type: "radio", id: "mode-direct", label: "바로 실행", checked: approval === "direct", value: "direct", disabled: readOnly || archived },
        { type: "sep" },
        { type: "item", id: "bot-settings", label: "봇 설정" },
        { type: "item", id: "bot-toggle-pause", label: paused ? "봇 재개" : "봇 일시 정지", disabled: readOnly || archived },
        ...extras.map(item => ({ type: "item", id: item.id, label: item.label, disabled: Boolean(item.disabled), onClick: item.onClick })),
        { type: "sep" },
        { type: "item", id: "bot-delete", label: "봇 삭제", destructive: true, disabled: readOnly || archived },
      ];
    }
    if (kind === "thread") {
      return [
        { type: "item", id: "thr-open", label: "열기" },
        { type:"item", id:"thr-pin", label:activeMenuOpts.pinned?"고정 해제":"고정", meta:isPhone?"":"⇧⌘P", disabled:activeMenuOpts.blocked },
        { type: "item", id: "thr-rename", label: "이름 바꾸기…" },
        { type: "sep" },
        { type: "item", id: "thr-link", label: "링크 복사" },
        { type: "item", id: "thr-md-copy", label: "Markdown으로 복사" },
        { type: "item", id: "thr-md-dl", label: "Markdown으로 내려받기" },
        { type: "item", id: "thr-json-copy", label: "JSON으로 복사" },
        { type: "item", id: "thr-json-dl", label: "JSON으로 내려받기" },
        { type: "sep" },
        { type:"item", id:"thr-archive", label:"보관", disabled:activeMenuOpts.locked },
        ...activeMenuOpts.canDelete?[{type:"item",id:"thr-delete",label:"영구 삭제…",destructive:true,
          disabled:activeMenuOpts.locked,meta:activeMenuOpts.locked?(activeMenuOpts.blocked?"연결 끊김":"남은 작업 있음"):""}]:[],
      ];
    }
    if (kind === "project") {
      return [
        { type:"item", id:"prj-pin", label:activeMenuOpts.pinned?"고정 해제":"고정" },
        { type: "sep" },
        { type: "item", id: "prj-up", label: "위로 이동", disabled: activeMenuOpts.first },
        { type: "item", id: "prj-down", label: "아래로 이동", disabled: activeMenuOpts.last },
        { type: "sep" },
        { type: "item", id: "prj-delete", label: "프로젝트 삭제…", destructive: true },
      ];
    }
    return [];
  };

  const clampPosition = (menu, anchorX, anchorY, keepBelowY = null) => {
    menu.style.maxHeight = "";
    const rect = menu.getBoundingClientRect();
    const maxW = Math.max(120, window.innerWidth - VIEWPORT_PAD * 2);
    const w = Math.min(rect.width, maxW);
    const left = Math.max(VIEWPORT_PAD, Math.min(anchorX, window.innerWidth - w - VIEWPORT_PAD));
    let top;
    let maxH;
    if (Number.isFinite(keepBelowY)) {
      top = Math.max(VIEWPORT_PAD, keepBelowY);
      const avail = window.innerHeight - top - VIEWPORT_PAD;
      if (avail >= 120) {
        maxH = avail;
      } else {
        maxH = Math.max(80, window.innerHeight - VIEWPORT_PAD * 2);
        top = Math.max(VIEWPORT_PAD, Math.min(anchorY, window.innerHeight - Math.min(rect.height, maxH) - VIEWPORT_PAD));
      }
    } else {
      maxH = Math.max(80, window.innerHeight - VIEWPORT_PAD * 2);
      const h = Math.min(rect.height, maxH);
      top = Math.max(VIEWPORT_PAD, Math.min(anchorY, window.innerHeight - h - VIEWPORT_PAD));
    }
    menu.style.left = `${Math.round(left)}px`;
    menu.style.top = `${Math.round(top)}px`;
    menu.style.maxHeight = `${Math.round(maxH)}px`;
  };

  const enabledItems = () => {
    if (!openMenuEl) return [];
    return [...openMenuEl.querySelectorAll("button.naraPopupItem:not(:disabled)")];
  };

  const openMenu = (kind, trigger, point, opts = null) => {
    closeMenu(false);
    opts = opts || NaraNavigation.targets.get(trigger);
    if(!opts?.name || !opts.id){
      setStatus("대상을 찾을 수 없어요. 목록에서 다시 선택해 주세요.");
      return;
    }
    activeMenuOpts = opts;
    lastTriggerEl = trigger || null;
    if (lastTriggerEl) lastTriggerEl.setAttribute("aria-expanded", "true");

    backdropEl = document.createElement("div");
    backdropEl.className = "naraPopupBackdrop";
    backdropEl.addEventListener("pointerdown", event => {
      event.preventDefault();
      closeMenu(true);
    });

    const menu = document.createElement("div");
    menu.className = "naraPopupMenu";
    menu.setAttribute("role", "menu");
    menu.dataset.menuKind = kind;
    menu.dataset.testid = `popup-menu-${kind}`;
    if (isPhone) menu.dataset.phone = "1";
    if (isAndroid) menu.dataset.android = "1";

    for (const entry of menuEntries(kind)) {
      if (entry.type === "sep") {
        const hr = document.createElement("hr");
        hr.className = "naraPopupSep";
        menu.append(hr);
      } else if (entry.type === "group") {
        const grp = document.createElement("div");
        grp.className = "naraPopupGroup";
        grp.textContent = entry.label;
        menu.append(grp);
      } else {
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "naraPopupItem";
        btn.setAttribute("role", entry.type === "radio" ? "menuitemradio" : "menuitem");
        if (entry.type === "radio") btn.setAttribute("aria-checked", String(Boolean(entry.checked)));
        if (entry.disabled || opts.blocked && kind==="project") btn.disabled = true;
        if (entry.destructive) btn.dataset.destructive = "true";
        btn.dataset.itemId = entry.id;
        if (entry.id === "bot-board") btn.dataset.testid = "bot-header-board-item";
        if (entry.id === "bot-settings") btn.dataset.testid = "toggle-inspector-btn";

        const labelSpan = document.createElement("span");
        labelSpan.className = "naraPopupLabel";
        labelSpan.textContent = entry.label;
        btn.append(labelSpan);

        if (entry.type === "radio" && entry.checked) {
          const checkSpan = document.createElement("span");
          checkSpan.className = "naraPopupMeta";
          checkSpan.textContent = "✓";
          btn.append(checkSpan);
        } else if (entry.meta) {
          const metaSpan = document.createElement("span");
          metaSpan.className = "naraPopupMeta";
          metaSpan.textContent = entry.meta;
          btn.append(metaSpan);
        }

        btn.addEventListener("click", () => {
          const opts = activeMenuOpts;
          const isReadOnly = Boolean(opts?.readOnly ?? botReadOnly);
          if (btn.disabled) return;
          if (opts.choose) {
            closeMenu(true);
            if (!trigger.isConnected || NaraNavigation.targets.get(trigger)?.id!==opts.id) {
              setStatus("대상이 바뀌었어요. 목록에서 다시 선택해 주세요.");
              return;
            }
            NaraNavigation.targets.get(trigger).choose(entry.id,setStatus);
            return;
          }
          if (entry.type === "radio" && entry.value) {
            if (isReadOnly) return;
            if (opts?.onApproval) {
              opts.onApproval(entry.value);
              if (opts?.headerMode) {
                closeMenu(true);
                return;
              }
            } else {
              botApproval = entry.value;
            }
          }
          if (typeof entry.onClick === "function") {
            closeMenu(true);
            entry.onClick();
            return;
          }
          if (entry.id === "bot-copy-id") {
            closeMenu(true);
            SentMessage.copy(opts.id).then(result=>setStatus(result.message));
            return;
          }
          if (entry.id === "bot-open") {
            closeMenu(false);
            routeStandaloneBot(opts.name, {screen:"botHeader",botView:"normal",botState:"online"},opts);
            return;
          }
          if (entry.id === "bot-settings") {
            if (opts?.onSettings) {
              closeMenu(true);
              opts.onSettings();
              return;
            }
            closeMenu(false);
            routeStandaloneBot(opts.name, { botOpen: "settings" }, opts);
            return;
          }
          if (entry.id === "bot-toggle-pause") {
            if (isReadOnly) return;
            if (opts?.onTogglePause) {
              closeMenu(true);
              opts.onTogglePause();
              return;
            }
            if (!botPaused) {
              closeMenu(false);
              routeStandaloneBot(opts.name, { botConfirm: "pause" }, opts);
              return;
            }
            botPaused = false;
            if (botRowBadgeEl) botRowBadgeEl.textContent = "활성";
            setStatus("봇을 재개했어요.");
            closeMenu(true);
            return;
          }
          if (entry.id === "bot-delete") {
            if (isReadOnly) return;
            if (opts?.onDelete) {
              closeMenu(true);
              opts.onDelete();
              return;
            }
            closeMenu(false);
            routeStandaloneBot(opts.name, { botConfirm: "delete" }, opts);
            return;
          }
          if (entry.type==="radio") setStatus("확인 기준을 ‘"+entry.label+"’로 바꿨어요.");
          closeMenu(true);
        });
        menu.append(btn);
      }
    }

    menu.addEventListener("keydown", event => {
      const items = enabledItems();
      if (!items.length) return;
      const idx = items.indexOf(document.activeElement);
      if (event.key === "ArrowDown") {
        event.preventDefault();
        items[(idx + 1 + items.length) % items.length].focus();
      } else if (event.key === "ArrowUp") {
        event.preventDefault();
        items[(idx - 1 + items.length) % items.length].focus();
      } else if (event.key === "Home") {
        event.preventDefault();
        items[0].focus();
      } else if (event.key === "End") {
        event.preventDefault();
        items[items.length - 1].focus();
      } else if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        closeMenu(true);
      } else if (event.key === "Enter" || event.key === " ") {
        if (document.activeElement && menu.contains(document.activeElement)) {
          event.preventDefault();
          document.activeElement.click();
        }
      }
    });

    openMenuEl = menu;
    const host = trigger?.closest?.("dialog[open]") || document.body;
    host.append(backdropEl, menu);

    const anchorRect = trigger ? trigger.getBoundingClientRect() : null;
    const x = point ? point.x : anchorRect ? anchorRect.right + 4 : 24;
    const y = point ? point.y : anchorRect ? anchorRect.top : 24;
    clampPosition(menu, x, y, opts?.keepBelowY ?? null);

    const first = enabledItems()[0];
    if (first) first.focus({ preventScroll: true });
  };

  const attachOpenHandlers = (row, trigger, kind, options = {}) => {
    let suppressClickUntil = 0;
    if (options.clickOpens) {
      trigger.addEventListener("click", event => {
        event.stopPropagation();
        openMenu(kind, trigger, null);
      });
    } else {
      trigger.addEventListener("click", event => {
        if (performance.now() < suppressClickUntil) {
          event.preventDefault();
          event.stopPropagation();
        }
      }, true);
    }
    row.addEventListener("contextmenu", event => {
      event.preventDefault();
      openMenu(kind, trigger, { x: event.clientX, y: event.clientY });
    });
    row.addEventListener("keydown", event => {
      if ((event.shiftKey && event.key === "F10") || event.key === "ContextMenu") {
        event.preventDefault();
        openMenu(kind, trigger, null);
      } else if (kind === "thread" && event.shiftKey && event.metaKey && event.key.toLowerCase() === "p") {
        const opts = NaraNavigation.targets.get(trigger);
        if (opts && !opts.blocked && opts.choose) {
          event.preventDefault();
          opts.choose("thr-pin", setStatus);
        }
      }
    });
    row.addEventListener("touchstart", event => {
      if (longPressTimer) clearTimeout(longPressTimer);
      const t = event.touches?.[0];
      longPressTimer = setTimeout(() => {
        longPressTimer = null;
        suppressClickUntil = performance.now() + 500;
        openMenu(kind, trigger, t ? { x: t.clientX, y: t.clientY } : null);
      }, 500);
    }, { passive: true });
    const clearLP = () => {
      if (longPressTimer) {
        clearTimeout(longPressTimer);
        longPressTimer = null;
      }
    };
    row.addEventListener("touchend", clearLP, { passive: true });
    row.addEventListener("touchmove", clearLP, { passive: true });
    row.addEventListener("touchcancel", clearLP, { passive: true });
  };

  const boot = () => {
    const params = new URLSearchParams(window.naraParams || location.search);
    screen = params.get("menuExample") || params.get("screen") || "";
    const phoneKind = params.get("phone") || "";
    isPhone = Boolean(phoneKind);
    isAndroid = phoneKind === "android";
    botReadOnly = params.get("readOnly") === "1";
    botPaused = params.get("botPaused") === "0" ? false : true;
    botApproval = parseApproval(params.get("botApproval"));
    window.naraOpenBotMenu = (trigger, opts) => {
      const r = trigger?.getBoundingClientRect?.();
      const pt = r ? { x: r.left, y: r.bottom + 4 } : null;
      openMenu("bot", trigger, pt, opts || null);
    };

    const ensureStatus = () => {
      if (statusEl && statusEl.isConnected) return statusEl;
      statusEl = document.createElement("div");
      statusEl.className = "naraPopupStatus";
      statusEl.setAttribute("role", "status");
      document.body.append(statusEl);
      return statusEl;
    };

    const boundAnchors = new WeakSet();
    const showcaseKind = { menuBot: "bot", menuThread: "thread", menuProject: "project", menuMessage: "message" }[screen];
    const bindAnchors = () => {
      for (const anchor of document.querySelectorAll("[data-menu-anchor]")) {
        const anchorKind = anchor.dataset.menuAnchor;
        if (!anchorKind || boundAnchors.has(anchor)) continue;
        if (showcaseKind && anchor.dataset.testid === "trigger-" + showcaseKind) continue;
        boundAnchors.add(anchor);
        ensureStatus();
        attachOpenHandlers(anchor, anchor, anchorKind, { clickOpens: false });
      }
    };
    const rootEl = document.getElementById("root") || document.body;
    new MutationObserver(bindAnchors).observe(rootEl, { childList: true, subtree: true });
    bindAnchors();
    window.addEventListener("resize", () => {
      if (!openMenuEl || !lastTriggerEl || params.get("botHeader") === "1") return;
      const r = lastTriggerEl.getBoundingClientRect();
      clampPosition(openMenuEl, r.right + 4, r.top);
    });
    if (!SCREENS.has(screen) && params.get("botHeader") !== "1") return;

    const mountBotHeader = () => {
      const icon = (name, size = 18) => NaraIcons.icon(name, size);
      const botName = params.get("botName") || "딥 드릴";
      const initialView = params.get("botOpen") === "1" ? "menu" : params.get("botView") || "normal";
      const scrollDemo = params.get("botDemo") === "scroll";
      const initialQuery = params.get("botQuery") ?? (initialView === "searching" ? (scrollDemo ? "위치" : "점검") : "");
      const initialDraft = params.get("botDraft") ?? "이번 주 변경 사항도 포함해 줘.";
      const parsedBoard = Number.parseInt(params.get("botBoard") || "0", 10);
      const state = {
        searching: initialView === "searching",
        offline: params.get("botState") !== "online",
        warning: params.get("botWarning") !== "0",
        running: params.get("botRunning") === "1",
        pending: params.get("botPending") === "1",
        boardCount: Math.max(Number.isFinite(parsedBoard) && parsedBoard >= 0 ? Math.min(40,parsedBoard) : 0,
          Number(params.get("botRunning")==="1")+Number(params.get("botPending")==="1")),
        folders:["검색 개선"],
        copies:[],
        paused: params.get("botPaused") === "1",
        archived: false,
        readOnly: botReadOnly,
        approval: parseApproval(params.get("botApproval")),
        confirm: null,
        activeHit: 0,
        savedScrollTop: 0,
        draftSeeded: false,
        sampleMounted: false,
        initialOpened: false,
        boundHead: null,
        boundLog: null,
        statusTimer: null,
      };
      const josa = () => {
        const ch = botName.charCodeAt(botName.length - 1) - 44032;
        return ch >= 0 && ch < 11172 ? (ch % 28 ? "을" : "를") : "을";
      };

      const slot = document.createElement("div");
      slot.className = "naraBotHeaderSlot";
      slot.dataset.testid = "screen-botHeader";
      if (isPhone) slot.dataset.phone = "1";
      if (isAndroid) slot.dataset.android = "1";

      const normalRow = document.createElement("div");
      normalRow.className = "naraBotRow";
      const backBtn = document.createElement("button");
      backBtn.type = "button";
      backBtn.className = "icon naraBotBack";
      backBtn.setAttribute("aria-label", "뒤로");
      backBtn.title = "뒤로";
      backBtn.innerHTML = icon("back", 18);

      const avatarHost = document.createElement("span");
      avatarHost.className = "naraBotAvatarHost";
      avatarHost.setAttribute("aria-hidden", "true");

      const titleBox = document.createElement("div");
      titleBox.className = "naraBotTitle";
      const titleEl = document.createElement("h1");
      titleEl.className = "cut";
      titleEl.textContent = botName;
      titleEl.title = botName;
      const headOfflineBtn = document.createElement("button");
      headOfflineBtn.type = "button";
      headOfflineBtn.className = "naraBotOffline";
      headOfflineBtn.dataset.testid = "bot-header-offline-btn";
      headOfflineBtn.setAttribute("aria-label", "오프라인, 다시 연결");
      headOfflineBtn.title = "오프라인 · 눌러서 다시 연결";
      headOfflineBtn.textContent = "오프라인";
      const stateBadge = document.createElement("span");
      stateBadge.className = "naraBotStateTag";
      stateBadge.dataset.testid = "bot-header-state";
      titleBox.append(titleEl, headOfflineBtn, stateBadge);

      const findBtn = document.createElement("button");
      findBtn.type = "button";
      findBtn.className = "icon naraBotAction";
      findBtn.dataset.testid = "bot-header-search-btn";
      findBtn.setAttribute("aria-label", "대화에서 찾기");
      findBtn.title = "대화에서 찾기";
      findBtn.innerHTML = icon("search", 18);

      const menuBtn = document.createElement("button");
      menuBtn.type = "button";
      menuBtn.className = "icon naraBotAction";
      menuBtn.dataset.testid = "bot-header-menu-btn";
      menuBtn.setAttribute("aria-label", "봇 메뉴");
      menuBtn.title = "봇 메뉴";
      menuBtn.setAttribute("aria-haspopup", "menu");
      menuBtn.setAttribute("aria-expanded", "false");
      menuBtn.innerHTML = icon("dots", 18);

      normalRow.append(backBtn, avatarHost, titleBox, findBtn, menuBtn);

      const searchRow = document.createElement("div");
      searchRow.className = "naraBotRow naraBotSearchRow";
      searchRow.dataset.testid = "bot-header-search-bar";
      searchRow.setAttribute("aria-label", "대화 내 검색");

      const searchWell = document.createElement("div");
      searchWell.className = "naraBotSk0";
      searchWell.innerHTML = icon("search", 16);
      const searchInput = document.createElement("input");
      searchInput.type = "text";
      searchInput.inputMode = "search";
      searchInput.enterKeyHint = "search";
      searchInput.dataset.testid = "bot-header-search-input";
      searchInput.setAttribute("aria-label", "대화에서 찾기");
      searchInput.placeholder = "대화에서 찾기";
      searchInput.value = initialQuery;
      const searchCount = document.createElement("output");
      searchCount.className = "num";
      searchCount.dataset.testid = "bot-header-search-count";
      searchCount.setAttribute("aria-live", "polite");
      searchWell.append(searchInput, searchCount);

      const prevBtn = document.createElement("button");
      prevBtn.type = "button";
      prevBtn.className = "icon naraBotAction naraBotPrev";
      prevBtn.dataset.testid = "bot-header-search-prev";
      prevBtn.setAttribute("aria-label", "이전 결과");
      prevBtn.title = "이전 결과";
      prevBtn.innerHTML = icon("d", 18);

      const nextBtn = document.createElement("button");
      nextBtn.type = "button";
      nextBtn.className = "icon naraBotAction";
      nextBtn.dataset.testid = "bot-header-search-next";
      nextBtn.setAttribute("aria-label", "다음 결과");
      nextBtn.title = "다음 결과";
      nextBtn.innerHTML = icon("d", 18);

      const exitBtn = document.createElement("button");
      exitBtn.type = "button";
      exitBtn.className = "icon naraBotAction";
      exitBtn.dataset.testid = "bot-header-search-close";
      exitBtn.setAttribute("aria-label", "검색 닫기");
      exitBtn.title = "검색 닫기";
      exitBtn.innerHTML = icon("x", 18);

      searchRow.append(searchWell, prevBtn, nextBtn, exitBtn);
      slot.append(normalRow, searchRow);

      const events = document.createElement("div");
      events.className = "naraBotEvents";
      events.dataset.testid = "bot-header-events";

      const eventsOfflineBtn = headOfflineBtn.cloneNode(true);
      eventsOfflineBtn.dataset.testid = "bot-header-events-offline";
      searchRow.prepend(eventsOfflineBtn);

      const noticeBtn = document.createElement("button");
      noticeBtn.type = "button";
      noticeBtn.className = "naraBotNotice";
      noticeBtn.dataset.testid = "bot-header-device-warning";
      noticeBtn.innerHTML = `${icon("warn", 14)}<span class="cut">MacBook Pro가 바빠요 <em>CPU 96%</em></span>${icon("r", 14)}`;

      const runningBtn = document.createElement("button");
      runningBtn.type = "button";
      runningBtn.dataset.testid = "bot-header-running";
      runningBtn.textContent = "진행 중 1";

      const pendingBtn = document.createElement("button");
      pendingBtn.type = "button";
      pendingBtn.className = "naraBotPending";
      pendingBtn.dataset.testid = "bot-header-pending";
      pendingBtn.innerHTML = `확인 필요 1 ${icon("r", 14)}`;

      events.append(noticeBtn, runningBtn, pendingBtn);

      const confirmHost = document.createElement("div");
      confirmHost.className = "naraBotConfirmHost";
      confirmHost.hidden = true;

      statusEl = document.createElement("div");
      statusEl.className = "naraBotStatus";
      statusEl.dataset.testid = "bot-header-connection-status";
      statusEl.setAttribute("role", "status");
      statusEl.setAttribute("aria-live", "polite");
      statusEl.hidden = true;

      const showToast = msg => {
        const input = getComposer();
        const bottom = input?.getBoundingClientRect().top;
        if (bottom > 45) statusEl.style.bottom = Math.ceil(innerHeight - bottom + 8) + "px";
        statusEl.textContent = msg;
        statusEl.hidden = false;
        if (!statusEl.isConnected) document.body.append(statusEl);
        if (state.statusTimer) clearTimeout(state.statusTimer);
        state.statusTimer = setTimeout(() => { statusEl.hidden = true; }, 1800);
      };

      const getComposer = () => document.querySelector("[data-part=input]");
      const getDraftEl = () => document.querySelector("[data-part=input] textarea");
      const getSendBtn = () => document.querySelector("[data-part=input] .send, [data-part=input] button[aria-label='보내기']");
      const getLogEl = () => document.querySelector(".historyLog, .scroll");

      const syncSendLock = () => {
        const ta = getDraftEl();
        const sendBtn = getSendBtn();
        if (ta) ta.disabled = state.archived;
        if (!sendBtn) return;
        const canSend = !state.offline && !state.readOnly && !state.archived && Boolean(ta && ta.value.trim().length > 0);
        sendBtn.disabled = !canSend;
      };

      const syncChrome = () => {
        normalRow.hidden = state.searching;
        searchRow.hidden = !state.searching;
        const compactPhone = Boolean(state.boundHead && state.boundHead.classList.contains("phoneheader"));
        backBtn.hidden = !compactPhone;
        headOfflineBtn.hidden = !state.offline || state.searching;
        eventsOfflineBtn.hidden = !state.offline || !state.searching;
        noticeBtn.hidden = !state.warning;
        events.dataset.busy = String(state.running && state.pending);
        runningBtn.hidden = !state.running;
        pendingBtn.hidden = !state.pending;
        events.hidden = noticeBtn.hidden && runningBtn.hidden && pendingBtn.hidden;
        statusEl.dataset.connection = state.offline ? "offline" : "online";
        if (state.archived) {
          stateBadge.textContent = "보관됨";
          stateBadge.hidden = false;
        } else if (state.paused) {
          stateBadge.textContent = "일시 정지";
          stateBadge.hidden = false;
        } else if (state.readOnly) {
          stateBadge.textContent = "보기 전용";
          stateBadge.hidden = false;
        } else {
          stateBadge.textContent = "";
          stateBadge.hidden = true;
        }
        syncSendLock();
      };

      const clearMarks = log => {
        if (!log) return;
        const marks = [...log.querySelectorAll("mark[data-bot-hit]")];
        for (const m of marks) {
          const p = m.parentNode;
          if (!p) continue;
          p.replaceChild(document.createTextNode(m.textContent || ""), m);
          p.normalize();
        }
      };

      const renderMatches = (delta = 0, scrollActive = false) => {
        const log = getLogEl();
        clearMarks(log);
        const q = state.searching ? searchInput.value.trim().toLocaleLowerCase() : "";
        const hits = [];
        if (log && q) {
          const scope = log.querySelector("article") || log;
          const walker = document.createTreeWalker(scope, NodeFilter.SHOW_TEXT, {
            acceptNode: node => {
              const val = node.nodeValue || "";
              if (!val.trim()) return NodeFilter.FILTER_REJECT;
              const p = node.parentElement;
              if (!p || p.closest("script, style, button, svg, mark, .sr-only, .historyHead")) return NodeFilter.FILTER_REJECT;
              if (!scrollDemo && !p.closest("[data-bot-sample]")) return NodeFilter.FILTER_REJECT;
              return val.toLocaleLowerCase().includes(q) ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT;
            },
          });
          const targets = [];
          while (walker.nextNode()) targets.push(walker.currentNode);
          for (const node of targets) {
            const text = node.nodeValue || "";
            const lower = text.toLocaleLowerCase();
            const frag = document.createDocumentFragment();
            let pos = 0;
            let idx;
            while ((idx = lower.indexOf(q, pos)) >= 0) {
              if (idx > pos) frag.append(text.slice(pos, idx));
              const mk = document.createElement("mark");
              mk.dataset.botHit = "1";
              mk.textContent = text.slice(idx, idx + q.length);
              frag.append(mk);
              hits.push(mk);
              pos = idx + q.length;
            }
            if (pos < text.length) frag.append(text.slice(pos));
            node.parentNode.replaceChild(frag, node);
          }
        }
        const count = hits.length;
        state.activeHit = count ? (state.activeHit + count + delta) % count : 0;
        if (count) {
          hits[state.activeHit].className = "on";
          if (scrollActive) hits[state.activeHit].scrollIntoView({ block: "nearest" });
        }
        searchCount.textContent = count ? `${state.activeHit + 1} / ${count}` : (q ? "0건" : "");
        prevBtn.disabled = count < 2;
        nextBtn.disabled = count < 2;
      };

      const closeConfirm = restoreFocus => {
        state.confirm = null;
        confirmHost.replaceChildren();
        confirmHost.hidden = true;
        if (restoreFocus) menuBtn.focus({ preventScroll: true });
      };

      const openConfirm = kind => {
        if (state.readOnly || state.archived) return;
        state.confirm = kind;
        confirmHost.replaceChildren();
        const box = document.createElement("div");
        box.className = "naraBotConfirm";
        box.setAttribute("role", "dialog");
        box.setAttribute("aria-label", kind === "archive" ? "봇 삭제 확인" : "봇 일시 정지 확인");
        box.dataset.testid = kind === "archive" ? "bot-header-archive-confirm" : "bot-header-pause-confirm";

        const title = document.createElement("p");
        title.textContent = kind === "archive" ? `${botName}${josa()} 삭제할까요?` : `${botName}${josa()} 일시 정지할까요?`;
        box.append(title);
        if (kind === "archive") {
          const body = document.createElement("small");
          body.textContent = "목록에서 사라지지만 대화와 기억은 남아요. 이 봇이 답하고 있는 그룹 대화가 멈추고, 대기 중인 요청은 거절돼요.";
          box.append(body);
        }

        const actions = document.createElement("div");
        actions.className = "bar naraBotConfirmActions";
        const cancelBtn = document.createElement("button");
        cancelBtn.type = "button";
        cancelBtn.dataset.testid = kind === "archive" ? "bot-header-archive-cancel" : "bot-header-pause-cancel";
        cancelBtn.textContent = "취소";
        cancelBtn.addEventListener("click", () => closeConfirm(true));

        const submitBtn = document.createElement("button");
        submitBtn.type = "button";
        submitBtn.className = "primary";
        if (kind === "archive") submitBtn.style.background = "var(--red)";
        submitBtn.dataset.testid = kind === "archive" ? "bot-header-archive-submit" : "bot-header-pause-submit";
        submitBtn.textContent = kind === "archive" ? "봇 삭제" : "봇 일시 정지";
        submitBtn.addEventListener("click", () => {
          if (state.readOnly || state.archived) return;
          if (kind === "archive") {
            state.archived = true;
            showToast(`${botName}${josa()} 보관하고 목록에서 제외했습니다.`);
          } else {
            state.paused = true;
            showToast(`${botName}${josa()} 일시 정지했어요.`);
          }
          closeConfirm(true);
          syncChrome();
        });

        actions.append(cancelBtn, submitBtn);
        box.append(actions);
        confirmHost.append(box);
        confirmHost.hidden = false;
        requestAnimationFrame(() => cancelBtn.focus({ preventScroll: true }));
      };

      const setSearch = active => {
        if (active === state.searching) return;
        closeMenu(false);
        const log = getLogEl();
        if (active) {
          state.savedScrollTop = log ? log.scrollTop : 0;
          state.searching = true;
          state.activeHit = 0;
          searchInput.value = "";
          syncChrome();
          renderMatches(0, true);
          searchInput.focus({ preventScroll: true });
        } else {
          state.searching = false;
          searchInput.value = "";
          state.activeHit = 0;
          syncChrome();
          renderMatches(0, false);
          if (log) log.scrollTop = state.savedScrollTop;
          findBtn.focus({ preventScroll: true });
        }
      };

      const navigate = name => {
        const page = window.parent;
        const target = new URL(page.location.href);
        for (const key of Array.from(target.searchParams.keys())) {
          if (key.startsWith("bot") || key==="originRow") target.searchParams.delete(key);
        }
        target.searchParams.set("screen","botHeader");
        target.searchParams.set("botName",name);
        target.searchParams.set("botState","online");
        target.searchParams.set("botWarning","0");
        target.searchParams.set("botDraft","");
        page.location.assign(target.href);
      };
      const openPanel = (page, trigger=menuBtn) => {
        closeMenu(true);
        closeConfirm(false);
        BotWorkspace.open(page,{name:botName,trigger,state,announce:showToast,sync:syncChrome,navigate});
      };
      const openHeaderMenu = point => {
        if (state.confirm) closeConfirm(false);
        const r = menuBtn.getBoundingClientRect();
        const headBottom = state.boundHead ? state.boundHead.getBoundingClientRect().bottom : r.bottom;
        const anchorY = Math.max(r.bottom + 4, headBottom + 2);
        const pt = point || { x: r.right - 224, y: anchorY };
        const keepBelowY = point ? null : anchorY;
        openMenu("bot", menuBtn, pt, {
          headerMode: true,
          keepBelowY,
          name: botName,
          id: params.get("botId") || "bot-drill",
          paused: state.paused,
          approval: state.approval,
          readOnly: state.readOnly,
          archived: state.archived,
          boardCount: state.boardCount,
          onSettings: () => openPanel("settings"),
          onBoard: () => openPanel("board"),
          onCopy: async () => showToast((await SentMessage.copy(params.get("botId") || "bot-drill")).message),
          onApproval: next => {
            if (state.readOnly || state.archived) return;
            state.approval = next;
            const map = { always: "매번 확인", risky: "위험할 때만 확인", direct: "바로 실행" };
            showToast(`확인 기준: ${map[next]}`);
          },
          onTogglePause: () => {
            if (state.readOnly || state.archived) return;
            if (state.paused) {
              state.paused = false;
              syncChrome();
              showToast(`${botName}${josa()} 재개했어요.`);
              return;
            }
            openConfirm("pause");
          },
          onDelete: () => {
            if (state.readOnly || state.archived) return;
            openConfirm("archive");
          },
          extraItems: [
            { id: "bot-clone", label: "복제", disabled: state.readOnly || state.archived, onClick: () => openPanel("clone") },
            { id: "bot-workdirs", label: "작업 폴더 관리", disabled: state.readOnly || state.archived, onClick: () => openPanel("folders") },
          ],
        });

      };

      const recoverOffline = () => {
        state.offline = false;
        syncChrome();
        showToast("다시 연결했어요. 초안은 직접 보내 주세요.");
      };

      headOfflineBtn.addEventListener("click", recoverOffline);
      eventsOfflineBtn.addEventListener("click", recoverOffline);
      noticeBtn.addEventListener("click", () => openPanel("device",noticeBtn));
      runningBtn.addEventListener("click", () => openPanel("running",runningBtn));
      pendingBtn.addEventListener("click", () => openPanel("pending",pendingBtn));
      backBtn.addEventListener("click", () => openPanel("bots",backBtn));
      findBtn.addEventListener("click", () => setSearch(true));
      exitBtn.addEventListener("click", () => setSearch(false));
      prevBtn.addEventListener("click", () => renderMatches(-1, true));
      nextBtn.addEventListener("click", () => renderMatches(1, true));
      searchInput.addEventListener("input", () => {
        state.activeHit = 0;
        renderMatches(0, true);
      });
      searchInput.addEventListener("keydown", event => {
        if (event.key === "Enter" && !event.isComposing) {
          event.preventDefault();
          renderMatches(event.shiftKey ? -1 : 1, true);
        }
      });
      menuBtn.addEventListener("click", event => {
        event.stopPropagation();
        if (openMenuEl) closeMenu(true);
        else openHeaderMenu(null);
      });
      normalRow.addEventListener("contextmenu", event => {
        event.preventDefault();
        openHeaderMenu({ x: event.clientX, y: event.clientY });
      });
      normalRow.addEventListener("keydown", event => {
        if ((event.shiftKey && event.key === "F10") || event.key === "ContextMenu") {
          event.preventDefault();
          openHeaderMenu(null);
        }
      });
      normalRow.addEventListener("touchstart", event => {
        if (longPressTimer) clearTimeout(longPressTimer);
        const t = event.touches[0];
        longPressTimer = setTimeout(() => {
          longPressTimer = null;
          openHeaderMenu(t ? { x: t.clientX, y: t.clientY } : null);
        }, 450);
      }, { passive: true });
      const clearHeadLP = () => {
        if (longPressTimer) {
          clearTimeout(longPressTimer);
          longPressTimer = null;
        }
      };
      normalRow.addEventListener("touchend", clearHeadLP, { passive: true });
      normalRow.addEventListener("touchmove", clearHeadLP, { passive: true });
      normalRow.addEventListener("touchcancel", clearHeadLP, { passive: true });

      document.addEventListener("keydown", event => {
        if (event.target.closest?.("dialog[open]")) return;
        if (event.key === "Escape" && !event.isComposing) {
          if (state.confirm) {
            event.preventDefault();
            event.stopPropagation();
            closeConfirm(true);
          } else if (openMenuEl) {
            event.preventDefault();
            event.stopPropagation();
            closeMenu(true);
          } else if (state.searching) {
            event.preventDefault();
            event.stopPropagation();
            setSearch(false);
          }
          return;
        }
        if (
          !isPhone &&
          event.key === "Enter" &&
          !event.shiftKey &&
          !event.isComposing &&
          event.keyCode !== 229 &&
          event.target?.matches?.("[data-part=input] textarea") &&
          (state.offline || state.readOnly || state.archived)
        ) {
          event.preventDefault();
          event.stopImmediatePropagation();
          showToast(
            state.archived
              ? "보관된 봇에는 보낼 수 없어요."
              : state.readOnly
                ? "보기 전용 연결에서는 보낼 수 없어요."
                : "오프라인 상태라 보내지 않고 초안을 유지해요."
          );
        }
      }, true);

      document.addEventListener("click", event => {
        const sendTarget = event.target?.closest?.("[data-part=input] .send, [data-part=input] button[aria-label='보내기']");
        if (sendTarget && (state.offline || state.readOnly || state.archived)) {
          event.preventDefault();
          event.stopImmediatePropagation();
        }
      }, true);

      window.addEventListener("nara-drop", () => {
        state.offline = true;
        syncChrome();
        showToast("연결이 끊겼어요. 초안은 그대로 유지돼요.");
      });

      const attach = () => {
        const head = document.querySelector(".stage > .titlebar, .phoneMain > .phoneheader");
        const log = getLogEl();
        const comp = getComposer();
        if (!head || !log || !comp) return false;

        if (state.boundHead !== head) {
          if (state.boundHead) {
            state.boundHead.classList.remove("naraBotHeaderHost");
            state.boundHead.parentElement?.classList.remove("naraBotPhoneMain");
          }
          state.boundHead = head;
          head.classList.add("naraBotHeaderHost");
          document.body.classList.add("naraBotActive");
          if (scrollDemo) document.body.classList.add("naraBotShowDemo");
          if (head.classList.contains("phoneheader")) head.parentElement?.classList.add("naraBotPhoneMain");
          head.append(slot);
          head.after(events);
        }
        if (!avatarHost.childElementCount) {
          const av = log.querySelector(".avatar.preset");
          if (av) avatarHost.append(av.cloneNode(true));
        }
        if (!scrollDemo) {
          const article = log.querySelector("article");
          if (article && !article.querySelector("[data-bot-sample]")) {
            article.classList.add("naraBotSampleMode");
            const sample = document.createElement("div");
            sample.className = "turnPair";
            sample.tabIndex = -1;
            sample.dataset.botSample = "1";
            SentMessage.mount(sample, "이번 주 점검할 항목을 정리해 줘.", "10:32");
            const resp = document.createElement("div");
            resp.className = "response";
            const spk = document.createElement("div");
            spk.className = "speaker";
            const av = log.querySelector(".avatar.preset");
            if (av) spk.append(av.cloneNode(true));
            const nm = document.createElement("span");
            nm.textContent = botName;
            nm.className = "cut";
            nm.title = botName;
            const at = document.createElement("time");
            at.dateTime = "10:33";
            at.textContent = SentMessage.time(at.dateTime).label;
            spk.append(nm, at);
            const prose = document.createElement("div");
            prose.className = "prose";
            const body = document.createElement("p");
            body.textContent = "먼저 변경 파일을 확인하고 점검하겠습니다.";
            prose.append(body);
            resp.append(spk, prose);
            sample.append(resp);
            article.append(sample);
            state.sampleMounted = true;
          }
        }
        const compSlot = comp.classList.contains("phonewrite") ? comp : (comp.closest(".compose") || comp);
        if (confirmHost.nextElementSibling !== compSlot) {
          compSlot.before(confirmHost);
        }
        if (!state.draftSeeded) {
          const ta = getDraftEl();
          if (ta) {
            state.draftSeeded = true;
            if (!ta.value && initialDraft) {
              const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set;
              setter.call(ta, initialDraft);
              ta.dispatchEvent(new Event("input", { bubbles: true }));
            }
            ta.addEventListener("input", () => requestAnimationFrame(syncSendLock));
          }
        }
        syncChrome();
        if (!state.initialOpened && !state.searching && !scrollDemo) requestAnimationFrame(() => { log.scrollTop=0; });
        if (state.boundLog !== log || !state.initialOpened) {
          state.boundLog = log;
          state.savedScrollTop = log.scrollTop;
          if (state.searching) renderMatches(0, !state.initialOpened);
        }
        if (!state.initialOpened) {
          state.initialOpened = true;
          const panel=params.get("botOpen");
          if (["board","settings","bots","device"].includes(panel)) requestAnimationFrame(()=>openPanel(panel));
          else if (initialView === "searching") requestAnimationFrame(() => searchInput.focus({ preventScroll: true }));
          else if (initialView === "menu") requestAnimationFrame(() => openHeaderMenu(null));
        }
        return true;
      };

      const mo = new MutationObserver(() => {
        if (!state.boundHead || !state.boundHead.isConnected || !slot.isConnected) attach();
        else syncSendLock();
      });
      attach();
      mo.observe(document.body, { childList: true, subtree: true });
      window.addEventListener("resize", () => {
        attach();
        if (openMenuEl && lastTriggerEl === menuBtn) {
          const r = menuBtn.getBoundingClientRect();
          const headBottom = state.boundHead ? state.boundHead.getBoundingClientRect().bottom : r.bottom;
          const anchorY = Math.max(r.bottom + 4, headBottom + 2);
          clampPosition(openMenuEl, r.right - 224, anchorY, anchorY);
        }
      });
    };

    if (params.get("botHeader") === "1") {
      mountBotHeader();
      return;
    }

    const kind = showcaseKind;
    if (!kind) return;
    ensureStatus();
    const bound = new WeakSet();
    let launched = false;
    const launch = () => {
      const answer = kind === "message";
      const trigger = answer
        ? [...document.querySelectorAll(".historyLog .response,.mobilechat .say0,.historyLog .say0")].at(-1)
        : document.querySelector('[data-testid="trigger-' + kind + '"]');
      if (!trigger || !trigger.isConnected || !trigger.getBoundingClientRect().width || (answer && !window.naraAnswerMenu)) return false;
      if (bound.has(trigger)) return true;
      bound.add(trigger);
      if (answer) {
        trigger.dataset.testid = "trigger-message";
        trigger.setAttribute("aria-haspopup","menu");
        trigger.tabIndex = 0;
        trigger.addEventListener("click", event => {
          if (!event.target.closest("button,a,input,textarea")) window.naraAnswerMenu(trigger);
        });
      } else {
        botRowBadgeEl = document.querySelector("[data-part=bot-status]");
        attachOpenHandlers(trigger, trigger, kind, { clickOpens: true });
      }
      if (launched) return true;
      launched=true;
      trigger.scrollIntoView({ block:"nearest", inline:"nearest" });
      requestAnimationFrame(() => {
        if (answer) window.naraAnswerMenu(trigger);
        else openMenu(kind, trigger, null);
      });
      return true;
    };
    new MutationObserver(launch).observe(document.getElementById("root"), {childList:true,subtree:true});
    launch();
  };

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", boot, { once: true });
  } else {
    boot();
  }
})();
