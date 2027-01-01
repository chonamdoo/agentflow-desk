function Sidebar({
  projects, unread, firstProject, menu, drawer, library,
  updateState,
  settingsOpen,
  pending: i,
  pins: r,
  togglePin: c,
  projectIsBot: u,
  read: d,
  blocked: h,
  go: x,
  thread: j,
  setThread: p,
  usage,
  collapse: g,
  fold: S,
  setFold: v,
  botList: k,
}) {
  const A = (z, w, N = -1, T = !1) =>
    r.includes(z) !== T
      ? null
      : e.jsxs(
          "div",
          {
            className: joinClasses("pinrow", T && "saved", j === z && "chosen"),
            children: [
              e.jsxs(Button, {
                ...menu.tag("thread", z === defaultThreadTitle, library.thread(z,()=>p(z,N))),
                active: j === z,
                className: joinClasses("conversation", N !== -1 && !T && "indent"),
                onClick: () => p(z, N),
                children: [
                  e.jsx(NaraNavigation.Label, { library, name:z, showProject:T }),
                  unread.includes(z) &&
                    !d.includes(z) &&
                    e.jsx("i", { className: "unread", role: "img", "aria-label": "안 읽음" }),
                  e.jsx("time", { children: w }),
                ],
              }),
              e.jsx(Button, {
                icon: mI,
                title: library.title(z) + (T ? " 고정 해제" : " 고정"),
                "aria-pressed": T,
                disabled: h,
                size: 14,
                onClick: () => c(z),
              }),
            ],
          },
          z,
        );
  return e.jsxs("aside", {
    className: "sidebar",
    ref:useSidebarFocus(drawer),
    role:drawer ? "dialog" : undefined,
    "aria-modal":drawer || undefined,
    "aria-label":"대화 목록",
    "data-part": "sidebar",
    children: [
      e.jsxs("header", {
        children: [
          e.jsxs("div", {
            className: "lights",
            children: [e.jsx("i", {}), e.jsx("i", {}), e.jsx("i", {})],
          }),
          e.jsx("img", { width: "24", height: "24", src: appLogoSrc, alt: "" }),
          e.jsx("strong", { children: "Nara" }),
          e.jsx("span", { className: "grow" }),
          e.jsx(Button, { icon: uI, title: "사이드바 접기", onClick: g }),
        ],
      }),
      e.jsxs("nav", {
        children: [
          e.jsxs(Button, {
            icon: EI,
            onClick: () => p("새 대화", -1),
            children: ["새 대화", e.jsx("kbd", { children: "⌘ N" })],
          }),
          e.jsxs(Button, {
            icon: fd,
            onClick: () => x("search"),
            children: ["검색", e.jsx("kbd", { children: "⌘ K" })],
          }),
          e.jsxs(Button, {
            icon: bx,
            onClick: () => x("inbox"),
            children: ["확인", i > 0 && e.jsx("span", { className: "inboxcount", children: i })],
          }),
          e.jsx(NaraNavigation.Pins, {library,render:(key,row)=>A(key,row.time,row.p,true)}),
          e.jsxs("div", {
            className: "botGroup",
            children: [
              e.jsxs("div", {
                className: "caption between",
                children: [
                  "봇",
                  e.jsx(Button, {
                    title: "새 봇",
                    icon: Sa,
                    size: 15,
                    onClick: () => x("newbot"),
                    children: "새 봇",
                  }),
                ],
              }),
              e.jsx("div", {
                className: "bots",
                children: k.map(([z], w) =>
                  e.jsxs(
                    Button,
                    {
                      ...menu.tag("bot", !w, NaraNavigation.bot(k,w)),
                      title: z,
                      onClick: () => p(z, -2),
                      "aria-current": z === j && u ? "page" : void 0,
                      active: z === j && u,
                      children: [
                        e.jsx(BotFace, { preset: resolveBotPreset(k, w) }),
                        !w && menu.kind === "bot" ? e.jsx(menu.BotLabel, { name:z }) : e.jsx(NaraText, { className: "cut", children: z }),
                      ],
                    },
                    z,
                  ),
                ),
              }),
            ],
          }),
          e.jsxs("div", {
            className: "caption between",
            children: [
              "프로젝트",
              e.jsx(Button, {
                "data-testid": "sidebar-add-project",
                title: "프로젝트 추가",
                icon: Sa,
                size: 15,
                onClick: () => firstProject.active ? firstProject.open() : x("project"),
              }),
            ],
          }),
          (firstProject.state==="created"?[0]:library.projects).filter(w=>projects[w]).map(w =>
            e.jsxs(
              "div",
              {
                children: [
                  e.jsxs(Button, {
                    ...menu.tag("project", !w, library.project(w)),
                    className: "project",
                    icon: S[w] ? Nu : uk,
                    "aria-expanded": !S[w],
                    onClick: () => v(replaceAt(S, w, !S[w])),
                    children: [library.favorites.includes(w) && e.jsx(mI,{size:14,"aria-label":"고정한 프로젝트"}),e.jsx(NaraText, { children:projects[w] }), S[w] ? e.jsx(Bi, { size: 14 }) : e.jsx(Er, { size: 14 })],
                  }),
                  !firstProject.active && firstProject.state!=="created" && !S[w] &&
                    library.group(w).map(({key,time})=>A(key,time,w)),
                ],
              },
              projects[w],
            ),
          ),
          !firstProject.active && library.group(-1).some(row=>!r.includes(row.key)) && e.jsx("div", { className: "caption", children: "대화" }),
          !firstProject.active && library.group(-1).map(({key,time})=>A(key,time)),
        ],
      }),
      e.jsx(NavigationFooter, { usage, updateState, settingsOpen, onOpen: x }),
    ],
  });
}
