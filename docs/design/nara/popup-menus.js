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
