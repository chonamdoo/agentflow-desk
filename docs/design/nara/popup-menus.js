(() => {
  const SCREENS = new Set(["menuBot", "menuThread", "menuProject", "menuMessage", "firstProject", "botHeader"]);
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

  const setStatus = text => {
    if (statusEl) statusEl.textContent = text;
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
    q.set("screen", "action579");
    q.set("botName", botName || "beta-sheet-bot");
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
          { type: "item", id: "bot-board", label: "작업 보드", meta: `${boardCount}건` },
          { type: "sep" },
          { type: "group", label: "확인 기준" },
          { type: "radio", id: "mode-always", label: "매번 확인", checked: approval === "always", value: "always", disabled: readOnly || archived },
          { type: "radio", id: "mode-risky", label: "위험할 때만 확인", checked: approval === "risky", value: "risky", disabled: readOnly || archived },
          { type: "radio", id: "mode-direct", label: "바로 실행", checked: approval === "direct", value: "direct", disabled: readOnly || archived },
          { type: "sep" },
          { type: "item", id: "bot-toggle-pause", label: paused ? "봇 재개" : "봇 일시 정지", disabled: readOnly || archived },
          { type: "item", id: "bot-copy-id", label: "봇 ID 복사" },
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
        { type: "item", id: "thr-pin", label: "고정하기" },
        { type: "item", id: "thr-rename", label: "이름 바꾸기…" },
        { type: "sep" },
        { type: "item", id: "thr-link", label: "링크 복사" },
        { type: "item", id: "thr-md-copy", label: "Markdown으로 복사" },
        { type: "item", id: "thr-md-dl", label: "Markdown으로 내려받기" },
        { type: "item", id: "thr-json-copy", label: "JSON으로 복사" },
        { type: "item", id: "thr-json-dl", label: "JSON으로 내려받기" },
        { type: "item", id: "thr-stop", label: "멈추기" },
        { type: "sep" },
        { type: "item", id: "thr-archive", label: "보관" },
        { type: "item", id: "thr-delete", label: "영구 삭제…", destructive: true },
      ];
    }
    if (kind === "project") {
      return [
        { type: "item", id: "prj-pin", label: "고정" },
        { type: "sep" },
        { type: "item", id: "prj-up", label: "위로 이동", disabled: true },
        { type: "item", id: "prj-down", label: "아래로 이동" },
        { type: "sep" },
        { type: "item", id: "prj-delete", label: "프로젝트 삭제…", destructive: true },
      ];
    }
    return [
      { type: "group", label: "이어서 하기" },
      { type: "item", id: "msg-quote", label: "이 답변으로 이어 묻기" },
      { type: "item", id: "msg-aside", label: "하던 일은 두고 잠깐 물어보기" },
      { type: "item", id: "msg-task", label: "새 작업으로 맡기기" },
      { type: "sep" },
      { type: "group", label: "복사하기" },
      { type: "item", id: "msg-sel", label: "선택 영역 복사" },
      { type: "item", id: "msg-this", label: "이 답변" },
      { type: "item", id: "msg-copy", label: "메시지 복사" },
      { type: "item", id: "msg-find", label: "대화에서 찾기…" },
      { type: "item", id: "msg-md", label: "대화 전체 · Markdown" },
      { type: "item", id: "msg-json", label: "대화 전체 · JSON" },
      { type: "item", id: "msg-id", label: "대화 번호" },
      { type: "sep" },
      { type: "group", label: "봇" },
      { type: "item", id: "msg-bot-settings", label: "봇 설정 열기" },
      { type: "item", id: "msg-bot-id", label: "봇 ID 복사" },
    ];
  };

  const clampPosition = (menu, anchorX, anchorY) => {
    const rect = menu.getBoundingClientRect();
    const maxW = Math.max(120, window.innerWidth - VIEWPORT_PAD * 2);
    const maxH = Math.max(80, window.innerHeight - VIEWPORT_PAD * 2);
    const w = Math.min(rect.width, maxW);
    const h = Math.min(rect.height, maxH);
    const left = Math.max(VIEWPORT_PAD, Math.min(anchorX, window.innerWidth - w - VIEWPORT_PAD));
    const top = Math.max(VIEWPORT_PAD, Math.min(anchorY, window.innerHeight - h - VIEWPORT_PAD));
    menu.style.left = `${Math.round(left)}px`;
    menu.style.top = `${Math.round(top)}px`;
  };

  const enabledItems = () => {
    if (!openMenuEl) return [];
    return [...openMenuEl.querySelectorAll("button.naraPopupItem:not(:disabled)")];
  };

  const openMenu = (kind, trigger, point, opts = null) => {
    closeMenu(false);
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
        if (entry.disabled) btn.disabled = true;
        if (entry.destructive) btn.dataset.destructive = "true";
        btn.dataset.itemId = entry.id;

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
          if (entry.disabled) return;
          if (entry.type === "radio" && entry.value) {
            if (isReadOnly) return;
            if (opts?.onApproval) opts.onApproval(entry.value);
            else botApproval = entry.value;
          }
          if (typeof entry.onClick === "function") {
            closeMenu(true);
            entry.onClick();
            return;
          }
          if (entry.id === "bot-settings") {
            if (opts?.onSettings) {
              closeMenu(true);
              opts.onSettings();
              return;
            }
            closeMenu(false);
            routeStandaloneBot(opts?.name || "beta-sheet-bot", { botOpen: "settings" }, opts);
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
              routeStandaloneBot(opts?.name || "beta-sheet-bot", { botConfirm: "pause" }, opts);
              return;
            }
            botPaused = false;
            if (botRowBadgeEl) botRowBadgeEl.textContent = "활성";
            setStatus(`선택함: ${entry.label}`);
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
            routeStandaloneBot(opts?.name || "beta-sheet-bot", { botConfirm: "delete" }, opts);
            return;
          }
          setStatus(`선택함: ${entry.label}`);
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
    clampPosition(menu, x, y);

    const first = enabledItems()[0];
    if (first) first.focus({ preventScroll: true });
  };

  const attachOpenHandlers = (row, trigger, kind) => {
    trigger.addEventListener("click", event => {
      event.stopPropagation();
      openMenu(kind, trigger, null);
    });
    row.addEventListener("contextmenu", event => {
      event.preventDefault();
      openMenu(kind, trigger, { x: event.clientX, y: event.clientY });
    });
    row.addEventListener("keydown", event => {
      if ((event.shiftKey && event.key === "F10") || event.key === "ContextMenu") {
        event.preventDefault();
        openMenu(kind, trigger, null);
      }
    });
    row.addEventListener("touchstart", event => {
      if (longPressTimer) clearTimeout(longPressTimer);
      const t = event.touches[0];
      longPressTimer = setTimeout(() => {
        longPressTimer = null;
        openMenu(kind, trigger, t ? { x: t.clientX, y: t.clientY } : null);
      }, 450);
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

  const makeRow = (kind, name, badge, active, testId) => {
    const row = document.createElement("div");
    row.className = "naraMenuDemoRow";
    row.dataset.active = String(Boolean(active));

    const main = document.createElement("div");
    main.className = "naraMenuDemoRowMain";
    const span = document.createElement("span");
    span.className = "naraMenuDemoRowName";
    span.textContent = name;
    main.append(span);
    if (badge) {
      const b = document.createElement("span");
      b.className = "naraMenuDemoBadge";
      b.textContent = badge;
      main.append(b);
    }

    const trigger = document.createElement("button");
    trigger.type = "button";
    trigger.className = "naraMenuTrigger";
    trigger.setAttribute("aria-label", `${name} 메뉴`);
    trigger.setAttribute("aria-haspopup", "menu");
    trigger.setAttribute("aria-expanded", "false");
    trigger.dataset.testid = testId;
    trigger.textContent = "⋯";

    row.append(main, trigger);
    attachOpenHandlers(row, trigger, kind);
    return { row, trigger };
  };

  const boot = () => {
    const params = new URLSearchParams(window.naraParams || location.search);
    screen = params.get("screen") || "";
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
    if (!SCREENS.has(screen)) return;

    const icon = (name, size = 20) => {
      if (window.NaraIcons && typeof window.NaraIcons.icon === "function") {
        return window.NaraIcons.icon(name, size);
      }
      const paths = {
        back: "M19 12H5m6-6-6 6 6 6",
        search: "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14Zm5-2 4 4",
        dots: "M6 12h.01M12 12h.01M18 12h.01",
        d: "m6 9.500 6 6 6-6",
        r: "m9.500 6 6 6-6 6",
        x: "m6 6 12 12M18 6 6 18",
        warn: "M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16ZM12 8.500v4.500M12 16h.01",
        plus: "M12 5v14M5 12h14",
        mic: "M12 15a3 3 0 0 0 3-3V7a3 3 0 0 0-6 0v5a3 3 0 0 0 3 3Zm-6-3a6 6 0 0 0 12 0m-6 6v3",
        up: "M12 19V6m-6 6 6-6 6 6",
      };
      const sw = name === "dots" ? (size < 18 ? 2.7 : 2.2275) : (size < 18 ? 2 : 1.65);
      return `<svg width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="${sw}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${paths[name] || ""}"/></svg>`;
    };

    const faceSvg = size =>
      `<svg class="naraBotFace" width="${size}" height="${size}" viewBox="0 0 100 100" aria-hidden="true"><path d="M31 25a21 21 0 0 1 38-6 19 19 0 0 1 19 25 20 20 0 0 1-9 36 23 23 0 0 1-33 7 22 22 0 0 1-33-14 21 21 0 0 1 4-31 20 20 0 0 1 14-17z"/><rect x="30" y="40" width="17" height="11" rx="5.5"/><rect x="54" y="35" width="15.5" height="10" rx="5"/></svg>`;

    const renderBotHeaderScreen = () => {
      const botName = params.get("botName") || "딥 드릴";
      const initialView = params.get("botView") || "normal";
      const initialQuery = params.get("botQuery") ?? (initialView === "searching" ? "점검" : "");
      const parsedBoard = Number.parseInt(params.get("botBoard") || "0", 10);
      const state = {
        searching: initialView === "searching",
        offline: params.get("botState") !== "online",
        warning: params.get("botWarning") !== "0",
        running: params.get("botRunning") === "1",
        pending: params.get("botPending") === "1",
        boardCount: Number.isFinite(parsedBoard) && parsedBoard >= 0 ? parsedBoard : 0,
        paused: params.get("botPaused") === "1",
        archived: false,
        readOnly: botReadOnly,
        approval: parseApproval(params.get("botApproval")),
        confirm: null,
        activeHit: 0,
        savedScrollTop: 0,
      };
      const themeName = params.get("theme") === "light" ? "light" : "dark";
      const sampleTurns = [
        { role: "me", text: "이번 주 점검할 항목을 정리해 줘." },
        { role: "bot", text: "먼저 변경 파일을 확인하고 점검하겠습니다." },
        { role: "me", text: "오프라인 상태에서도 초안은 그대로 남아야 해." },
        { role: "bot", text: "네, 연결이 끊겨도 작성 중인 초안과 원형 전송 버튼 자리는 그대로 유지합니다." },
        { role: "me", text: "검색을 닫으면 이전 위치와 초점으로 돌아오는지도 점검해 줘." },
        { role: "bot", text: "검색을 열고 Enter와 Shift+Enter로 결과를 오간 뒤 Esc나 닫기로 이전 위치와 찾기 버튼 초점을 복원합니다." },
      ];

      const root = document.createElement("div");
      root.className = "naraBotRoot";
      root.dataset.testid = "screen-botHeader";
      if (isPhone) root.dataset.phone = "1";
      if (isAndroid) root.dataset.android = "1";

      const mid = document.createElement("div");
      mid.className = "naraBotMid";

      const toolbar = document.createElement("div");
      toolbar.className = "naraBotToolbar";

      const head = document.createElement("header");
      head.className = "naraBotHead";
      head.dataset.part = "head";

      const backBtn = document.createElement("button");
      backBtn.type = "button";
      backBtn.className = "ib naraBotBack";
      backBtn.disabled = !isPhone;
      backBtn.setAttribute("aria-label", "뒤로");
      backBtn.title = "뒤로";
      backBtn.innerHTML = icon("back", 20);

      const faceWrap = document.createElement("span");
      faceWrap.className = "naraBotFaceWrap";
      faceWrap.innerHTML = faceSvg(26);

      const titleBox = document.createElement("div");
      titleBox.className = "naraBotTitle";
      const titleEl = document.createElement("h1");
      titleEl.textContent = botName;
      const headOfflineBtn = document.createElement("button");
      headOfflineBtn.type = "button";
      headOfflineBtn.className = "naraBotOffline naraBotHeadOffline";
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
      findBtn.className = "ib naraBotFind";
      findBtn.dataset.testid = "bot-header-search-btn";
      findBtn.setAttribute("aria-label", "대화에서 찾기");
      findBtn.title = "대화에서 찾기";
      findBtn.innerHTML = icon("search", 20);

      const menuBtn = document.createElement("button");
      menuBtn.type = "button";
      menuBtn.className = "ib naraBotMenuBtn";
      menuBtn.dataset.testid = "bot-header-menu-btn";
      menuBtn.setAttribute("aria-label", "봇 메뉴");
      menuBtn.title = "봇 메뉴";
      menuBtn.setAttribute("aria-haspopup", "menu");
      menuBtn.setAttribute("aria-expanded", "false");
      menuBtn.innerHTML = icon("dots", 20);

      head.append(backBtn, faceWrap, titleBox, findBtn, menuBtn);

      const searchHead = document.createElement("header");
      searchHead.className = "naraBotHead naraBotResults";
      searchHead.dataset.testid = "bot-header-search-bar";
      searchHead.setAttribute("aria-label", "대화 내 검색");

      const searchWell = document.createElement("div");
      searchWell.className = "naraBotSk0";
      searchWell.innerHTML = icon("search", 17);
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
      prevBtn.className = "ib naraBotPrev";
      prevBtn.dataset.testid = "bot-header-search-prev";
      prevBtn.setAttribute("aria-label", "이전 결과");
      prevBtn.title = "이전 결과";
      prevBtn.innerHTML = icon("d", 20);

      const nextBtn = document.createElement("button");
      nextBtn.type = "button";
      nextBtn.className = "ib naraBotNext";
      nextBtn.dataset.testid = "bot-header-search-next";
      nextBtn.setAttribute("aria-label", "다음 결과");
      nextBtn.title = "다음 결과";
      nextBtn.innerHTML = icon("d", 20);

      const exitBtn = document.createElement("button");
      exitBtn.type = "button";
      exitBtn.className = "ib naraBotExit";
      exitBtn.dataset.testid = "bot-header-search-close";
      exitBtn.setAttribute("aria-label", "검색 닫기");
      exitBtn.title = "검색 닫기";
      exitBtn.innerHTML = icon("x", 20);

      searchHead.append(searchWell, prevBtn, nextBtn, exitBtn);
      toolbar.append(head, searchHead);

      const events = document.createElement("div");
      events.className = "naraBotEvents";
      events.dataset.testid = "bot-header-events";

      const eventsOfflineBtn = document.createElement("button");
      eventsOfflineBtn.type = "button";
      eventsOfflineBtn.className = "naraBotOffline naraBotEventsOffline";
      eventsOfflineBtn.dataset.testid = "bot-header-events-offline";
      eventsOfflineBtn.setAttribute("aria-label", "오프라인, 다시 연결");
      eventsOfflineBtn.title = "오프라인 · 눌러서 다시 연결";
      eventsOfflineBtn.textContent = "오프라인";

      const noticeBtn = document.createElement("button");
      noticeBtn.type = "button";
      noticeBtn.className = "naraBotNotice";
      noticeBtn.dataset.testid = "bot-header-device-warning";
      noticeBtn.innerHTML = `${icon("warn", 15)}<span>MacBook Pro가 바빠요 <em>CPU 96%</em></span>${icon("r", 15)}`;

      const runningBtn = document.createElement("button");
      runningBtn.type = "button";
      runningBtn.className = "naraBotRunning";
      runningBtn.dataset.testid = "bot-header-running";
      runningBtn.innerHTML = `진행 중 1`;

      const pendingBtn = document.createElement("button");
      pendingBtn.type = "button";
      pendingBtn.className = "naraBotPending";
      pendingBtn.dataset.testid = "bot-header-pending";
      pendingBtn.innerHTML = `확인 필요 1 ${icon("r", 15)}`;

      events.append(eventsOfflineBtn, noticeBtn, runningBtn, pendingBtn);

      const msgs = document.createElement("div");
      msgs.className = "naraBotMsgs";
      msgs.dataset.testid = "bot-header-messages";

      const msgTextNodes = sampleTurns.map(turn => {
        if (turn.role === "me") {
          const p = document.createElement("p");
          p.className = "naraBotMe";
          p.dataset.part = "msg";
          const span = document.createElement("span");
          span.textContent = turn.text;
          p.append(span);
          msgs.append(p);
          return { el: span, text: turn.text };
        }
        const wrap = document.createElement("div");
        wrap.className = "naraBotSay";
        wrap.dataset.part = "msg";
        const avatar = document.createElement("span");
        avatar.innerHTML = faceSvg(20);
        const body = document.createElement("div");
        const nm = document.createElement("div");
        nm.className = "naraBotNm";
        nm.textContent = botName;
        const span = document.createElement("span");
        span.textContent = turn.text;
        body.append(nm, span);
        wrap.append(avatar, body);
        msgs.append(wrap);
        return { el: span, text: turn.text };
      });

      const confirmHost = document.createElement("div");
      confirmHost.className = "naraBotConfirmHost";
      confirmHost.hidden = true;

      const foot = document.createElement("div");
      foot.className = "naraBotFoot";
      const comp = document.createElement("div");
      comp.className = "naraBotComp";
      comp.dataset.part = "input";
      comp.dataset.theme = themeName;
      comp.dataset.testid = "bot-header-composer";

      const draftInput = document.createElement("textarea");
      draftInput.setAttribute("aria-label", "메시지");
      draftInput.placeholder = "메시지";
      draftInput.rows = 1;
      draftInput.dataset.testid = "bot-header-draft";
      draftInput.value = "이번 주 변경 사항도 포함해 줘.";

      const bar = document.createElement("div");
      bar.className = "naraBotBar";

      const attachBtn = document.createElement("button");
      attachBtn.type = "button";
      attachBtn.className = "ib";
      attachBtn.setAttribute("aria-label", "붙이기");
      attachBtn.innerHTML = icon("plus", 20);

      const grow = document.createElement("span");
      grow.className = "grow";

      const toBtn = document.createElement("button");
      toBtn.type = "button";
      toBtn.className = "naraBotTo";
      toBtn.setAttribute("aria-label", `받는 이와 모델: ${botName}, 자동`);
      toBtn.innerHTML = `${faceSvg(16)}<span class="naraBotTn"><b>${botName}</b><i>자동</i></span>`;

      const micBtn = document.createElement("button");
      micBtn.type = "button";
      micBtn.className = "ib";
      micBtn.setAttribute("aria-label", "말하기");
      micBtn.innerHTML = icon("mic", 20);

      const sendBtn = document.createElement("button");
      sendBtn.type = "button";
      sendBtn.className = "send naraBotSend";
      sendBtn.dataset.testid = "bot-header-send";
      sendBtn.setAttribute("aria-label", "보내기");
      sendBtn.innerHTML = icon("up", 20);

      bar.append(attachBtn, grow, toBtn, micBtn, sendBtn);
      comp.append(draftInput, bar);
      foot.append(comp);

      statusEl = document.createElement("div");
      statusEl.className = "naraBotStatus";
      statusEl.setAttribute("role", "status");
      statusEl.setAttribute("aria-live", "polite");
      statusEl.hidden = true;

      mid.append(toolbar, events, msgs, confirmHost, foot, statusEl);
      root.append(mid);
      document.body.append(root);

      let statusTimer = null;
      const showToast = msg => {
        statusEl.textContent = msg;
        statusEl.hidden = false;
        if (statusTimer) clearTimeout(statusTimer);
        statusTimer = setTimeout(() => { statusEl.hidden = true; }, 1800);
      };

      const syncChrome = () => {
        root.classList.toggle("searching", state.searching);
        head.hidden = state.searching;
        searchHead.hidden = !state.searching;
        headOfflineBtn.hidden = !state.offline || state.searching;
        eventsOfflineBtn.hidden = !state.offline || !state.searching;
        noticeBtn.hidden = !state.warning;
        runningBtn.hidden = !state.running;
        pendingBtn.hidden = !state.pending;
        events.hidden = eventsOfflineBtn.hidden && noticeBtn.hidden && runningBtn.hidden && pendingBtn.hidden;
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
        const canSend = !state.offline && !state.readOnly && !state.archived && draftInput.value.trim().length > 0;
        sendBtn.disabled = !canSend;
        draftInput.disabled = state.archived;
      };

      const renderMatches = (delta = 0, scrollActive = false) => {
        const q = state.searching ? searchInput.value.trim().toLocaleLowerCase() : "";
        const hits = [];
        for (const item of msgTextNodes) {
          item.el.replaceChildren();
          if (!q) {
            item.el.append(item.text);
            continue;
          }
          const lower = item.text.toLocaleLowerCase();
          let pos = 0;
          let idx;
          while ((idx = lower.indexOf(q, pos)) >= 0) {
            item.el.append(item.text.slice(pos, idx));
            const mark = document.createElement("mark");
            mark.textContent = item.text.slice(idx, idx + q.length);
            item.el.append(mark);
            hits.push(mark);
            pos = idx + q.length;
          }
          item.el.append(item.text.slice(pos));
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
        title.className = "naraBotConfirmTitle";
        const josa = (() => {
          const ch = botName.charCodeAt(botName.length - 1) - 44032;
          return ch >= 0 && ch < 11172 ? (ch % 28 ? "을" : "를") : "을";
        })();
        title.textContent = kind === "archive" ? `${botName}${josa} 삭제할까요?` : `${botName}${josa} 일시 정지할까요?`;
        box.append(title);

        if (kind === "archive") {
          const body = document.createElement("p");
          body.className = "naraBotConfirmDesc";
          body.textContent = "목록에서 사라지지만 대화와 기억은 남아요. 이 봇이 답하고 있는 그룹 대화가 멈추고, 대기 중인 요청은 거절돼요.";
          box.append(body);
        }

        const actions = document.createElement("div");
        actions.className = "naraBotConfirmActions";
        const cancelBtn = document.createElement("button");
        cancelBtn.type = "button";
        cancelBtn.className = "naraBotConfirmBtn";
        cancelBtn.dataset.testid = kind === "archive" ? "bot-header-archive-cancel" : "bot-header-pause-cancel";
        cancelBtn.textContent = "취소";
        cancelBtn.addEventListener("click", () => closeConfirm(true));

        const submitBtn = document.createElement("button");
        submitBtn.type = "button";
        submitBtn.className = kind === "archive" ? "naraBotConfirmBtn danger" : "naraBotConfirmBtn primary";
        submitBtn.dataset.testid = kind === "archive" ? "bot-header-archive-submit" : "bot-header-pause-submit";
        submitBtn.textContent = kind === "archive" ? "봇 삭제" : "봇 일시 정지";
        submitBtn.addEventListener("click", () => {
          if (state.readOnly || state.archived) return;
          if (kind === "archive") {
            state.archived = true;
            showToast(`${botName}${josa} 보관하고 목록에서 제외했습니다.`);
          } else {
            state.paused = true;
            showToast(`${botName}${josa} 일시 정지했어요.`);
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
        if (active) {
          state.savedScrollTop = msgs.scrollTop;
          state.searching = true;
          state.activeHit = 0;
          syncChrome();
          renderMatches(0, true);
          searchInput.focus({ preventScroll: true });
        } else {
          state.searching = false;
          state.activeHit = 0;
          syncChrome();
          renderMatches(0, false);
          msgs.scrollTop = state.savedScrollTop;
          findBtn.focus({ preventScroll: true });
        }
      };

      const openHeaderMenu = point => {
        if (state.confirm) closeConfirm(false);
        const r = menuBtn.getBoundingClientRect();
        const pt = point || { x: r.right - 224, y: r.bottom + 4 };
        openMenu("bot", menuBtn, pt, {
          headerMode: true,
          name: botName,
          paused: state.paused,
          approval: state.approval,
          readOnly: state.readOnly,
          archived: state.archived,
          boardCount: state.boardCount,
          onSettings: () => showToast(`${botName} 설정을 열었어요.`),
          onApproval: next => {
            if (state.readOnly || state.archived) return;
            state.approval = next;
            const labels = { always: "매번 확인", risky: "위험할 때만 확인", direct: "바로 실행" };
            showToast(`확인 기준: ${labels[next]}`);
          },
          onTogglePause: () => {
            if (state.readOnly || state.archived) return;
            if (state.paused) {
              state.paused = false;
              syncChrome();
              showToast(`${botName} 재개했어요.`);
              return;
            }
            openConfirm("pause");
          },
          onDelete: () => {
            if (state.readOnly || state.archived) return;
            openConfirm("archive");
          },
          extraItems: [
            { id: "bot-clone", label: "복제", disabled: state.readOnly || state.archived, onClick: () => showToast(`${botName} 복제 준비 (시안)`) },
            { id: "bot-workdirs", label: "작업 폴더 관리", disabled: state.readOnly || state.archived, onClick: () => showToast("작업 폴더 관리 (시안)") },
          ],
        });
        if (openMenuEl) {
          const boardItem = openMenuEl.querySelector("[data-item-id=bot-board]");
          if (boardItem) {
            boardItem.addEventListener("click", () => {
              showToast(state.boardCount ? `작업 보드 ${state.boardCount}건 열기 (시안)` : "작업 보드 0건 · 메뉴에서만 접근");
            });
          }
          const copyItem = openMenuEl.querySelector("[data-item-id=bot-copy-id]");
          if (copyItem) {
            copyItem.addEventListener("click", () => showToast("봇 ID 복사 (시안)"));
          }
        }
      };

      const recoverOffline = () => {
        state.offline = false;
        syncChrome();
        showToast("다시 연결했어요. 초안은 직접 보내 주세요.");
      };

      headOfflineBtn.addEventListener("click", recoverOffline);
      eventsOfflineBtn.addEventListener("click", recoverOffline);
      noticeBtn.addEventListener("click", () => {
        state.warning = false;
        syncChrome();
        showToast("기기 상태를 확인하고 경고를 해제했어요 (시안).");
      });
      runningBtn.addEventListener("click", () => showToast("진행 중인 작업 1건 (시안)"));
      pendingBtn.addEventListener("click", () => showToast("확인 필요한 일 1건 (시안)"));
      backBtn.addEventListener("click", () => showToast("봇 목록으로 이동 (시안)"));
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
      head.addEventListener("contextmenu", event => {
        event.preventDefault();
        openHeaderMenu({ x: event.clientX, y: event.clientY });
      });
      head.addEventListener("keydown", event => {
        if ((event.shiftKey && event.key === "F10") || event.key === "ContextMenu") {
          event.preventDefault();
          openHeaderMenu(null);
        }
      });
      head.addEventListener("touchstart", event => {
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
      head.addEventListener("touchend", clearHeadLP, { passive: true });
      head.addEventListener("touchmove", clearHeadLP, { passive: true });
      head.addEventListener("touchcancel", clearHeadLP, { passive: true });

      draftInput.addEventListener("input", syncChrome);
      attachBtn.addEventListener("click", () => showToast("파일 붙이기 (시안)"));
      toBtn.addEventListener("click", () => showToast(`${botName} · 자동 모델 (시안)`));
      micBtn.addEventListener("click", () => showToast("말하면 글로 적어요 (시안)"));
      sendBtn.addEventListener("click", () => {
        if (sendBtn.disabled) return;
        showToast("시안에서는 보내지 않고 초안을 유지해요.");
      });

      root.addEventListener("keydown", event => {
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
        }
      });

      window.addEventListener("resize", () => {
        if (openMenuEl && lastTriggerEl === menuBtn) {
          const r = menuBtn.getBoundingClientRect();
          clampPosition(openMenuEl, r.right - 224, r.bottom + 4);
        }
      });

      syncChrome();
      renderMatches(0, false);
      if (initialView === "searching") {
        requestAnimationFrame(() => searchInput.focus({ preventScroll: true }));
      } else if (initialView === "menu") {
        requestAnimationFrame(() => openHeaderMenu(null));
      }
    };

    if (screen === "botHeader") {
      renderBotHeaderScreen();
      return;
    }

    const root = document.createElement("div");
    root.className = "naraMenuDemoRoot";
    root.dataset.testid = `screen-${screen}`;
    if (isPhone) root.dataset.phone = "1";
    if (isAndroid) root.dataset.android = "1";

    const side = document.createElement("aside");
    side.className = "naraMenuDemoSide";
    side.setAttribute("aria-label", "왼쪽 목록");

    const main = document.createElement("main");
    main.className = "naraMenuDemoMain";

    const triggers = {};

    if (screen === "firstProject") {
      const head = document.createElement("div");
      head.className = "naraMenuDemoHead";
      const title = document.createElement("h2");
      title.className = "naraMenuDemoTitle";
      title.textContent = "프로젝트";
      const plus = document.createElement("button");
      plus.type = "button";
      plus.className = "naraMenuDemoPlus";
      plus.setAttribute("aria-label", "프로젝트 추가");
      plus.dataset.testid = "sidebar-add-project";
      plus.textContent = "+";
      plus.addEventListener("click", () => setStatus("프로젝트 추가 열림"));
      head.append(title, plus);
      side.append(head);

      const center = document.createElement("section");
      center.className = "naraFirstProjectCenter";
      center.dataset.testid = "first-project-empty";
      const h1 = document.createElement("h1");
      h1.textContent = "첫 프로젝트를 추가하세요";
      const p = document.createElement("p");
      p.textContent = "프로젝트마다 대화와 작업이 따로 모여요.";
      const acts = document.createElement("div");
      acts.className = "naraFirstProjectActions";
      const addBtn = document.createElement("button");
      addBtn.type = "button";
      addBtn.className = "naraFirstProjectBtn primary";
      addBtn.textContent = "프로젝트 추가";
      addBtn.addEventListener("click", () => setStatus("프로젝트 추가 열림"));
      const skipBtn = document.createElement("button");
      skipBtn.type = "button";
      skipBtn.className = "naraFirstProjectBtn";
      skipBtn.textContent = "프로젝트 없이 시작";
      skipBtn.addEventListener("click", () => setStatus("프로젝트 없이 대화 시작"));
      acts.append(addBtn, skipBtn);
      center.append(h1, p, acts);
      main.append(center);
    } else {
      const botHead = document.createElement("div");
      botHead.className = "naraMenuDemoHead";
      const botTitle = document.createElement("h2");
      botTitle.className = "naraMenuDemoTitle";
      botTitle.textContent = "봇";
      botHead.append(botTitle);
      side.append(botHead);

      const botRow = makeRow("bot", "beta-sheet-bot", botPaused ? "멈춤" : "활성", screen === "menuBot", "trigger-bot");
      botRowBadgeEl = botRow.row.querySelector(".naraMenuDemoBadge");
      side.append(botRow.row);
      triggers.menuBot = botRow.trigger;

      const projHead = document.createElement("div");
      projHead.className = "naraMenuDemoHead";
      const projTitle = document.createElement("h2");
      projTitle.className = "naraMenuDemoTitle";
      projTitle.textContent = "프로젝트";
      const plus = document.createElement("button");
      plus.type = "button";
      plus.className = "naraMenuDemoPlus";
      plus.setAttribute("aria-label", "프로젝트 추가");
      plus.textContent = "+";
      projHead.append(projTitle, plus);
      side.append(projHead);

      const projRow = makeRow("project", "agentflow-desk", "", screen === "menuProject", "trigger-project");
      side.append(projRow.row);
      triggers.menuProject = projRow.trigger;

      const thrHead = document.createElement("div");
      thrHead.className = "naraMenuDemoHead";
      const thrTitle = document.createElement("h2");
      thrTitle.className = "naraMenuDemoTitle";
      thrTitle.textContent = "대화";
      thrHead.append(thrTitle);
      side.append(thrHead);

      const thrRow = makeRow("thread", "대화 검색 속도 개선", "", screen === "menuThread", "trigger-thread");
      side.append(thrRow.row);
      triggers.menuThread = thrRow.trigger;

      const msgCard = document.createElement("article");
      msgCard.className = "naraMenuMsgCard";
      const msgBody = document.createElement("div");
      msgBody.className = "naraMenuMsgBody";
      const speaker = document.createElement("strong");
      speaker.textContent = "한결";
      const text = document.createElement("p");
      text.textContent = "메시지를 저장할 때 색인도 같이 갱신해요. 삭제한 메시지는 결과에서 빠져요.";
      msgBody.append(speaker, text);

      const msgTrigger = document.createElement("button");
      msgTrigger.type = "button";
      msgTrigger.className = "naraMenuTrigger";
      msgTrigger.setAttribute("aria-label", "답변 더 보기");
      msgTrigger.setAttribute("aria-haspopup", "menu");
      msgTrigger.setAttribute("aria-expanded", "false");
      msgTrigger.dataset.testid = "trigger-message";
      msgTrigger.textContent = "⋯";
      msgCard.append(msgBody, msgTrigger);
      attachOpenHandlers(msgCard, msgTrigger, "message");
      triggers.menuMessage = msgTrigger;

      main.append(msgCard);
    }

    statusEl = document.createElement("div");
    statusEl.className = "naraPopupStatus";
    statusEl.setAttribute("role", "status");
    statusEl.setAttribute("aria-live", "polite");
    main.append(statusEl);

    root.append(side, main);
    document.body.append(root);

    window.addEventListener("resize", () => {
      if (openMenuEl && lastTriggerEl) {
        const r = lastTriggerEl.getBoundingClientRect();
        clampPosition(openMenuEl, r.right + 4, r.top);
      }
    });

    if (triggers[screen]) {
      const kindMap = { menuBot: "bot", menuThread: "thread", menuProject: "project", menuMessage: "message" };
      requestAnimationFrame(() => openMenu(kindMap[screen], triggers[screen], null));
    }
  };

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", boot, { once: true });
  } else {
    boot();
  }
})();
