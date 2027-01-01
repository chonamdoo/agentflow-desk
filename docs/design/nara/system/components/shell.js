function TitleBar({ project, thread, showMenu, onMenu, panelOpen, onPanel, locked, expanded, onThread }) {
  return e.jsxs("div", {
    className: "titlebar",
    "data-part": "title-bar",
    children: [
      showMenu && e.jsx(Button, { title: "사이드바 열기", icon: uI, onClick: onMenu }),
      project && e.jsxs(e.Fragment, {
        children: [
          e.jsx(NaraText, { className: "crumb", children: project }),
          e.jsx(Bi, { className: "crumb", size: 13 }),
        ],
      }),
      e.jsx(NaraText, { as: "b", className: "cut", children: thread }),
      e.jsx("span", { className: "grow" }),
      e.jsx(Button, { icon: Sk, title: "작업 패널", "aria-pressed": panelOpen, active: panelOpen, onClick: onPanel }),
      e.jsx(Button, {
        className: "threadButton",
        icon: gx,
        title: locked ? "미러를 닫거나 원래 크기로 돌아가면 스레드를 볼 수 있어요" : "스레드",
        "aria-label": "스레드",
        disabled: locked,
        active: expanded && !locked,
        "aria-expanded": expanded && !locked,
        onClick: onThread,
        children: "스레드",
      }),
    ],
  });
}

function ThreadDock({ hidden, mobile, children }) {
  return e.jsx("aside", {
    "data-part": "thread-dock",
    className: joinClasses("threadDock", mobile && "touchDock"),
    "aria-label": "선택한 대화의 스레드",
    hidden,
    children,
  });
}

function PhoneHeader({ title, page, leading, menuButton, back, filter, showFilter, chat, onFilter, onThread, expanded, docked, fixedList }) {
  const start = page ? "뒤로" : docked ? "메뉴 접기" : "메뉴";
  return e.jsxs("div", {
    className: "phoneheader",
    "data-part": "phone-header",
    children: [
      fixedList && !page ? e.jsx("span", { "data-spacer":true, "aria-hidden":true })
        : e.jsx(NaraControls.Button, { ref: menuButton, "aria-label": start, onClick: back, children: leading }),
      e.jsx(NaraText, { as: "b", className: "cut", children: NaraText.example(title) }),
      showFilter
        ? e.jsx(Button, {
            title: "사용량 필터", "aria-expanded": filter, active: filter, icon: zI, size: 19, onClick: onFilter,
          })
        : chat
          ? e.jsx(Button, { title: "스레드", icon: gx, "aria-expanded": expanded, onClick: onThread })
          : e.jsx("span", {}),
    ],
  });
}

function PhoneTabs({ items, active, select }) {
  return e.jsx("nav", {
    className: "phonetabs",
    "data-part": "phone-tabs",
    "aria-label": "기본 탭",
    children: items.map((name, index) => e.jsx(NaraControls.Button, {
      "aria-label": name,
      "aria-current": index === active ? "page" : undefined,
      onClick: () => select(index),
      children: e.jsx([rm, ox, Nu][index], { "aria-hidden": true, size: 24 }),
    }, name)),
  });
}

function PhoneMenu({ docked, close, closeRef, scrollRef, footer, children, locked }) {
  return e.jsxs("div", {
    className: joinClasses("mobilemenu", docked && "docked"),
    "data-part": "phone-menu",
    inert: locked,
    children: [
      !docked && e.jsx("div", { className: "shade", onClick: close }),
      e.jsxs("div", {
        role: docked ? "navigation" : "dialog",
        "aria-modal": docked ? undefined : "true",
        "aria-label": "왼쪽 메뉴",
        children: [
          e.jsxs("div", {
            className: "line",
            children: [
              e.jsx("img", { width: "26", height: "26", alt: "", src: appLogoSrc }),
              e.jsx("h2", { children: "Nara" }),
              e.jsx("span", { className: "grow" }),
              e.jsx(NaraControls.Button, {
                className: "icon",
                ref: closeRef,
                "aria-label": "메뉴 닫기",
                onClick: close,
                children: e.jsx(or, { size: 19 }),
              }),
            ],
          }),
          e.jsx("div", { className: "drawerBody", ref: scrollRef, children }),
          e.jsx("div", { className: "drawerFooter", children: footer }),
        ],
      }),
    ],
  });
}

function usePanelSpace(enabled) {
  const workspace = React.useRef(null);
  React.useLayoutEffect(() => {
    const panel = workspace.current;
    const chat = panel?.querySelector(":scope > .chat");
    if (!enabled || !chat) return;
    const measure = () => {
      const base = panel.getBoundingClientRect();
      const protectedArea = [...chat.children].filter(node =>
        node.matches(".compose,.replyDock,.mirDock,.naraApprovalsDock,.skillStrip,.inputChip") && node.offsetHeight);
      const bottom = Math.min(base.bottom,...protectedArea.map(node=>node.getBoundingClientRect().top));
      panel.style.setProperty("--panel-bottom", Math.max(0,base.bottom-bottom) + "px");
    };
    const observer = new ResizeObserver(measure);
    const refresh = () => {
      observer.disconnect();
      observer.observe(panel);
      for (const child of chat.children) observer.observe(child);
      measure();
    };
    const changes = new MutationObserver(refresh);
    changes.observe(chat,{childList:true});
    refresh();
    return () => {
      observer.disconnect();
      changes.disconnect();
      panel.style.removeProperty("--panel-bottom");
    };
  },[enabled]);
  return workspace;
}
function useSidebarFocus(drawer) {
  const ref = React.useRef(null);
  React.useLayoutEffect(() => {
    if (!drawer) return;
    const pane = ref.current;
    const buttons = () => [...pane.querySelectorAll('button:not(:disabled),a[href],input:not(:disabled),[tabindex="0"]')]
      .filter(button=>button.getClientRects().length && !button.closest("[inert],[hidden]"));
    const cycle = event => {
      if (event.key !== "Tab" || event.defaultPrevented || document.querySelector('dialog[open],[role="menu"]')) return;
      const items = buttons();
      if (!items.length) return;
      const from = event.shiftKey ? items[0] : items.at(-1);
      if (event.target !== from && pane.contains(event.target)) return;
      event.preventDefault();
      (event.shiftKey ? items.at(-1) : items[0]).focus();
    };
    buttons()[0]?.focus({preventScroll:true});
    document.addEventListener("keydown",cycle);
    return () => {
      document.removeEventListener("keydown",cycle);
      queueMicrotask(()=>{
        if (document.activeElement === document.body && !document.querySelector("dialog[open]"))
          document.querySelector('.titlebar [aria-label="사이드바 열기"]')?.focus({preventScroll:true});
      });
    };
  },[drawer]);
  return ref;
}
