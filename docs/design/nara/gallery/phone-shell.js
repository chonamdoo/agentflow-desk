function workspaceThread() {
  return {
    editable: urlParams.has("web"),
    worker: {
      assigned: ["fleetView", "workerLost", "workerDone"].includes(currentScreen),
      lost: currentScreen === "workerLost",
      done: currentScreen === "workerDone",
    },
  };
}

function DesktopWorkspace({ network: l }) {
  var Et, Ze;
  const layout = NaraLayout.usePanes(),
    i = GC(currentScreen, l),
    [r, c] = l.readThreads,
    [u, d] = l.work,
    { blocked: h } = l,
    x = currentScreen === "dropNew",
    j = React.useRef(-1),
    p = React.useRef(layout.columns === 3),
    savedThread = React.useRef(null),
    [y, g] = React.useState(innerWidth),
    [S, v] = l.appearance,
    [k, A] = React.useState(
      currentScreen === "sideChat"
        ? 4
        : currentScreen === "dropPanel"
          ? 0
          : ["panel", "file", "terminal"].indexOf(currentScreen),
    ),
    [z, w] = React.useState(
      currentScreen !== "mirrorHidden" &&
        (layout.columns === 3 ||
          currentScreen in Kc ||
          currentScreen === "mirrorThread" ||
          currentScreen === "mirrorTodo"),
    ),
    [N, T] = React.useState(MenuExamples.side ? true : null),
    [D, Z] = React.useState(
      ModelModes.openPicker() ? "model" : UsageTime.initial ? "usage" : currentScreen === "jump"
        ? ""
        : settingsItems.some(([Ie]) => Ie === sx) || px[sx] || sx === "usage"
          ? sx
          : "",
    ),
    [H, U] = React.useState(
      ["cost", "byCost"].includes(currentScreen)
        ? 2
        : ["dropUsage", "tokens", "byAccount", "byProvider", "accountDaily"].includes(currentScreen)
          ? 1
          : 0,
    ),
    [W, q] = l.conversation,
    [oe, J] = l.project,
    [se, X] = l.drafts,
    { history: F, saveHistory: de } = l.demo,
    models = l.models(W),
    { selected: B } = models,
    [Q, ee] = l.preferences,
    [ce, O] = l.accounts,
    [ne, ie] = l.bots,
    E = l.botList,
    [L, re] = React.useState(() =>
      fm[currentScreen] ? x1(jx[currentScreen] ?? 0, fm[currentScreen]) : null,
    );
  NaraAccountFlow.useLogin(L,re,ce,h);
  const [pe, Be] = React.useState([!1, !1, !0]),
    Ke = (B == null ? void 0 : B.i) ?? 0,
    Xe = Mo(Q).findIndex((Ie, Ce) => {
      var Je;
      return ((Je = ce[Ce]) == null ? void 0 : Je.length) && bd(Q, Ce).length;
    }),
    Ge = (B == null ? void 0 : B.x) || providerModels[0][0],
    De = bd(Q, Ke).includes(Ge) && ((Et = ce[Ke]) == null ? void 0 : Et.length),
    Re = De ? Ge : Xe < 0 ? "모델 선택" : bd(Q, Xe)[0],
    Le = De ? Ke : Xe,
    bt = ce[Le] || [],
    Pe = (De && B && bt.find((Ie) => Ie[6] === B.email)) || bt[j1(Q, ce, Le, oe, 0)],
    jt = oe === -2 && ((Ze = E.find((Ie) => Ie[0] === W)) == null ? void 0 : Ze[3]),
    He = jt ? jt.model + " · " + jt.account : Pe ? Re + " · " + Pe[0] : Re,
    activeChoice = jt ? { i:providerModels.findIndex(list=>list.includes(jt.model)), x:jt.model } : { ...B, i:Le, x:Re, email:Pe?.[6] },
    Ee = (i.open || k >= 0) && z && y < 1260,
    compactPanel = layout.columns < 3 && urlParams.get("desktopPreview") !== "1",
    workspace = usePanelSpace(compactPanel && (z || k >= 0) && !l.firstProject.active),
    lt = layout.columns === 1 || Ee,
    Me = N ?? !lt,
    tt = W === defaultThreadTitle ? l.shared : se[W] || "",
    it = F[W] || [],
    ft = (Ie, Ce) => ee((Je) => ({ ...Je, [Ie]: Ce })),
    At = (Ie) => (W === defaultThreadTitle ? l.share(Ie) : X({ ...se, [W]: Ie })),
    Dt = (Ie, Ce) => {
      i.open && i.close(),
        at("thread"),
        (j.current = -1),
        c((Je) => Je.concat(Ie)),
        q(Ie),
        J(Ce),
        A(-1),
        Z(""),
        lt && T(null);
    },
    Mt = () => Z(""),
    ze = (Ie) => {
      if (i.open) i.close();
      if (Ie >= 0 && compactPanel) w(false);
      j.current = Ie;
      A(Ie);
      Mt();
    },
    setThreadPanel = show => {
      if (show && compactPanel) {
        j.current = -1;
        A(-1);
      }
      savedThread.current = show;
      w(show);
    };
  UsageTime.useOpen(Z, U);
  function st(Ie) {
    if (Ie === "panel") return ze(0);
    Z(Ie === "settings" ? "accounts" : Ie), lt && T(null);
  }
  ReactDefault.useLayoutEffect(() => {
      const Ie = () => {
          const Je = NaraLayout.measure().columns === 3;
          Je !== p.current &&
            (Je ? j.current >= 0 && !D && A(j.current) : ((j.current = k), A(-1)),
            (p.current = Je)),
            g(innerWidth);
        },
        Ce = (Je) => {
          if (Je.defaultPrevented || Je.isComposing || D || document.querySelector('dialog[open], .jumpIndex, [role="menu"]:not([hidden]), [role="alertdialog"]:not([hidden])')) return;
          if (Je.key === "Escape") {
            if (lt && Me) T(false);
            else if (k >= 0) ze(-1);
            else if (z && !i.cover) setThreadPanel(false);
            else return;
            Je.preventDefault();
            return;
          }
          if (Je.metaKey || Je.ctrlKey) {
            let be = Je.key.toLowerCase();
            [",", "k", "n", "\\"].includes(be) && Je.preventDefault(),
              be === "," && st("settings"),
              be === "k" && st("search"),
              be === "n" && Dt("새 대화", -1),
              be === "\\" && ze(k < 0 ? 0 : -1);
          }
        };
      return (
        addEventListener("resize", Ie),
        Ie(),
        addEventListener("keydown", Ce),
        () => {
          removeEventListener("resize", Ie), removeEventListener("keydown", Ce);
        }
      );
    });
  React.useLayoutEffect(() => {
    T(MenuExamples.side ? true : null);
    w(savedThread.current ?? ((layout.columns === 3 && currentScreen !== "mirrorHidden") ||
      currentScreen in Kc || currentScreen === "mirrorThread" || currentScreen === "mirrorTodo"));
  }, [layout.columns]);
  const gt = l.usageLimit ?? UsageStatus.threshold(Q["noti계정 한도 임박"]),
    remaining = ce.filter((_, index) => !Q["hideUsage" + index]).flatMap((group) => group.map((item) => item[2])),
    me = React.useRef(0),
    [et, at] = React.useState(currentScreen === "mirrorTodo" ? "todo" : xx());
  React.useLayoutEffect(()=>{
    if (!l.jumpSchedule) return;
    Dt(defaultThreadTitle,0);
    setThreadPanel(true);
    at("threadActivity");
    l.clearScheduleJump();
  },[l.jumpSchedule]);
  const It = e.jsx(
      ThreadPanel,
      {
        ...workspaceThread(),
        activity: l.threadActivity || l.activityPreview,
        team: W === defaultThreadTitle ? l.team : null,
        visible: z,
        offset: me,
        inPanel: i.open,
        showMirror: () => {
          w(!0), A(-1), i.openView();
        },
        inside: et,
        insideSet: at,
        thread: W,
        blocked: h,
        work: u,
        saveWork: d,
        openPanel: ze,
      },
      W,
    ),
    pt = { ...e1(l, W), theme: S ? "light" : "dark" },
    St = {
      network: l,
      blocked: h,
      setThread: Dt,
      accounts: ce,
      extend: () => O((Ie) => [...Ie, []]),
      login: L,
      setLogin: re,
      update: () => {},
      values: Q,
      set: ft,
      width: y,
      go: st,
      theme: S,
      setTheme: v,
      botList: E,
    };
  return e.jsxs("main", {
    className: joinClasses("app", lt && "tightDesk", urlParams.get("desktopPreview")==="1" && !urlParams.get("phone") && "naraDesktopPreview"),
    "data-columns": layout.columns,
    "data-flow":
      i.line ??
      (currentScreen === "action949" || currentScreen === "action950"
        ? +currentScreen.slice(6)
        : void 0),
    children: [
      Me && lt && e.jsx("div", { className: "shade", onClick: () => T(!1) }),
      Me &&
        e.jsx(Sidebar, {
          projects: MenuExamples.first ? l.firstProject.state === "created" ? [l.firstProject.name] : [] : defaultProjects,
          library:l.library, unread: a1,
          firstProject: l.firstProject, menu:MenuExamples,
          updateState: UpdateStatus.available(l.releases),
          settingsOpen: !!D,
          drawer:lt,
          pending: l.demo.queue.length,
          pins: l.pins,
          togglePin: l.library.toggle,
          projectIsBot: oe === -2,
          read: r,
          blocked: h,
          go: st,
          thread: W,
          setThread: Dt,
          usage: { remaining, limit: gt },
          fold: pe,
          setFold: Be,
          collapse: () => T(!1),
          botList: E,
        }),
      e.jsxs("div", {
        className: "stage",
        inert:!!(Me && lt),
        children: [
          e.jsx(TitleBar, {
            project: MenuExamples.first ? l.firstProject.state === "created" && l.firstProject.name : defaultProjects[oe],
            thread: l.library.title(W),
            showMenu: !Me || lt,
            onMenu: () => T(!0),
            panelOpen: k >= 0,
            onPanel: () => ze(k < 0 ? 0 : -1),
            locked: i.cover,
            expanded: z,
            onThread: () => setThreadPanel(!z),
          }),
          !D && !i.open && e.jsx(NetworkBanner, { network: l }),
          e.jsxs("div", {
            className: "workspace",
            ref:workspace,
            "data-floating":compactPanel || undefined,
            children: [
              l.firstProject.active ? e.jsx(MenuExamples.FirstProject, { value:l.firstProject, separate:!Me }) : e.jsx(ComposerArea, {
                network: l,
                composer: pt,
                mirror: i,
                botList: E,
                resume: () => {
                  const Ie = defaultThreadTitle + " · 이어서";
                  defaultConversations[0].includes(Ie) || defaultConversations[0].push(Ie),
                    X({ ...se, [Ie]: tt || Lm }),
                    l.demo.update((Ce) => ({ ...Ce, [Ie]: pt.file })),
                    l.models(Ie).set({ i: 0, x: providerModels[0][0], email: "work@example.com" }),
                    Dt(Ie, 0);
                },
                blocked: h,
                noAccount: !Pe,
                thread: W,
                project: oe,
                model: He, choice:activeChoice,
                onBoard: () => { at("thread"); setThreadPanel(true); },
                models,
                go: st,
                openPanel: ze,
                messages: it,
                draft: tt,
                write: At,
                send: () => {
                  !h && !models.busy &&
                    Pe &&
                    (pt.file || tt.trim()) &&
                    (models.send(),
                    de({ ...F, [W]: [...it, SentMessage.create(tt.trim(), pt.file)] }),
                    pt.changeFile(""),
                    At(""));
                },
              }),
              i.panel,
              i.team,
              k >= 0 &&
                !i.open &&
                e.jsx(MobileThreadSheet, { blocked: h, tab: k, set: A, dismiss: () => ze(-1) }),
              e.jsx(ThreadDock, { hidden: !z || l.firstProject.active, children: It }),
            ],
          }),
        ],
      }),
      l.library.prompt,
      D === "usage"
        ? e.jsx(UsageModal, {
            network: l,
            dismiss: Mt,
            tab: H,
            setTab: U,
            accounts: ce,
            threshold: gt,
            values: Q,
          })
        : px[D] && D !== "voice"
          ? e.jsx(ChatArea, {
              composer: pt,
              draft: tt,
              write: At,
              botList: E,
              read: r,
              network: l,
              values: Q,
              accounts: ce,
              project: oe,
              view: D,
              dismiss: Mt,
              thread: W,
              go: st,
              setThread: Dt,
              currentModel: activeChoice,
              choose: (Ie) => {
                models.choose(Ie, activeChoice, it.length);
                Mt();
              },
              create: (Ie) => {
                D === "project"
                  ? (defaultProjects.push(Ie), defaultConversations.push([]), Be([...pe, !1]), Mt())
                  : (ie([...ne, [Ie.name, No, Ie.role, Ie, Ie.picture]]), Dt(Ie.name, -2));
              },
            })
          : D
            ? React.createElement(iT, {
                ...St,
                start: D,
                dismiss: Mt,
                key: D,
                replaceAccount: (Ie, Ce) => O(replaceAt(ce, Ie, Ce)),
              })
            : null,
    ],
  });
}
const Jv = ["대화", "확인", "프로젝트"];
function MaterialIcon({ name: l }) {
  return e.jsx("i", {
    "aria-hidden": !0,
    className: "material",
    style: { maskImage: "url(" + materialIconSrcs[l] + ")" },
  });
}
function PhoneApp({ network: l }) {
  var Ie;
  const layout = NaraLayout.usePanes(),
    [listHidden, hideList] = React.useState(false),
    [railHidden, hideRail] = React.useState(false),
    i = GC(currentScreen, l, !0),
    [r, c] = l.readThreads,
    [u, d] = l.work,
    { blocked: h, shared: x, share: j } = l,
    p = urlParams.get("phone") === "ios",
    y = urlParams.has("web") || urlParams.get("phone") === "web",
    g = !p && !y,
    [S, v] = React.useState(
      {
        inbox: 1,
        confirm: 1,
        project: 2,
        pairedProject: 2,
        pairedConfirm: 1,
        dropProject: 2,
        dropConfirm: 1,
      }[currentScreen] || 0,
    ),
    [k, A] = React.useState(!1),
    [z, w] = React.useState(0),
    [N, T] = React.useState(
      zr.includes(currentScreen) ||
        wo.includes(currentScreen) ||
        [
          "schedule",
          "scheduleDetail",
          "schedulePaused",
          "scheduleNew",
          "rendered",
          "packing",
          "packingError",
          "packed",
          "reading",
          "jump",
          "action949",
          "action950",
          "attach",
          "listen",
          "inbox",
        ].includes(currentScreen) ||
        Ru(currentScreen) ||
        mm.includes(currentScreen) ||
        ym.includes(currentScreen) ||
        currentScreen in Kc ||
        ["running", "filters"].includes(currentScreen) ||
        currentScreen === "limitSwitch" ||
        bm ||
        Du.includes(currentScreen) ||
        currentScreen.startsWith("paired") ||
        currentScreen === "chat"
        ? "live"
        : "first",
    ),
    [D, Z] = l.conversation,
    [H, U] = l.drafts,
    [replyTargets, setReplyTargets] = React.useState({}),
    replyKey = l.project[0] + ":" + D,
    replyBot = replyTargets[replyKey] ?? "모든 봇",
    setReplyBot = (next) => setReplyTargets((prev) => ({ ...prev, [replyKey]: next })),
    showReplyTarget = l.project[0] === -2 || urlParams.has("botRoom") || defaultBots.some(([name]) => name === D),
    W = { ...e1(l, D), theme: l.appearance[0] ? "light" : "dark" },
    q = D === defaultThreadTitle ? x : H[D] || "",
    oe = (Ce) => (D === defaultThreadTitle ? j(Ce) : U((Je) => ({ ...Je, [D]: Ce }))),
    { history: J, saveHistory: se } = l.demo,
    X = J[D] || [],
    models = l.models(D),
    usageGroups = l.accounts[0].filter((_,index) => !l.preferences[0]["hideUsage"+index]),
    usage = { remaining: usageGroups.flatMap((rows) => rows.map((entry) => entry[2])), limit:l.usageLimit ?? UsageStatus.threshold(l.preferences[0]["noti계정 한도 임박"]) },
    [chooseOpen, setChooseOpen] = React.useState(ModelModes.openPicker),
    currentModel = models.selected ?? { i: 0, x: providerModels[0][0] },
    F = () => {
      h || models.busy ||
        (!W.file && !q.trim()) ||
        (models.send(),
        se((Ce) => ({ ...Ce, [D]: [...X, SentMessage.create(q.trim(), W.file)] })),
        W.changeFile(""),
        oe(""));
    },
    [de, B] = React.useState(currentScreen === "mirrorTodo" ? "todo" : xx()),
    Y = (Ce) => {
      l.project[1](defaultBots.some(([name]) => name === Ce) ? -2 : defaultConversations.findIndex(list => list.includes(Ce)));
      ie(!1), Z(Ce), c((Je) => Je.concat(Ce)), v(0), O(""), B("thread");
    },
    [Q, ee] = React.useState(!1),
    [page, O] = React.useState(
      UsageTime.initial ? "usage" : wo.includes(currentScreen) && currentScreen !== "updateEntry"
        ? "updates"
        : currentScreen.startsWith("schedule")
          ? "schedule"
          : ["attach", "listen"].includes(currentScreen)
            ? currentScreen
            : l.team ? ""
            : currentScreen === "mirrorThread" || currentScreen === "mirrorTodo"
              ? "overview"
              : currentScreen === "prefs"
                ? SettingsDetail.entry("about") || "prefs"
                : ym.includes(currentScreen)
                  ? ["botInstalled", "botTemplate"].includes(currentScreen)
                    ? currentScreen
                    : "bots"
                  : currentScreen in Kc && !Ru(currentScreen)
                    ? "overview"
                    : ["running", "filters"].includes(currentScreen)
                      ? "running"
                      : Du.includes(currentScreen)
                        ? "usage"
                        : ["pair", "check", "manual", "lost"].includes(currentScreen)
                          ? currentScreen
                          : "",
    ),
    [ne, ie] = React.useState(MenuExamples.side || (mm.includes(currentScreen) && currentScreen !== "prefs")),
    [E, L] = React.useState(null),
    [re, pe] = React.useState(
      ["byCost", "cost"].includes(currentScreen)
        ? 2
        : ["byLimits", "limits", "warning"].includes(currentScreen) || !Du.includes(currentScreen)
          ? 0
          : 1,
    ),
    [Be, Ke] = React.useState(""),
    [Xe, Ge] = React.useState(""),
    [ps, sPS] = React.useState(!1),
    [mE, sME] = React.useState(""),
    hub = PreferenceHub.useState(l, y ? "web" : p ? "ios" : "android", O),
    De = N === "live",
    wide = De && layout.columns > 1 && !i.cover,
    docked = wide && (!listHidden || !!layout.split),
    drawer = !wide && ne && !i.cover,
    rail = wide && layout.columns === 3 && !S && !i.open &&
      (page === "overview" || (!page && !railHidden)),
    ce = rail && page === "overview" ? "" : page,
    toggleMenu = () => wide ? !layout.split && hideList(!listHidden) : ie(!ne),
    toggleThread = () => {
      if (l.team && D === defaultThreadTitle && layout.columns < 3) {
        l.team.setPresent(true);
      } else if (rail) {
        hideRail(true);
        O("");
      } else {
        hideRail(false);
        B("thread");
        O("overview");
      }
    },
    Re = () => {
      sPS(!1), sME(""), T("live"), O(""), ie(!1);
    },
    skipPair = () => {
      sPS(!0), sME(""), O("");
    },
    submitManual = () => {
      const hVal = Be.trim(),
        cVal = Xe.trim().replace(/\s+/g, ""),
        hOk = /^(https:\/\/)?(\d{1,3}(\.\d{1,3}){3}|[a-z0-9-]+(\.[a-z0-9-]+)+)(:\d+)?$/i.test(hVal),
        cOk = /^[a-z0-9-]{4,}$/i.test(cVal) && !/^(DEMO-0000|ERROR)$/i.test(cVal);
      if (!hOk || !cOk) {
        sME("Mac 주소나 연결 코드를 다시 확인해 주세요. 입력한 값은 그대로 두었어요.");
        return;
      }
      sME(""), O("check");
    },
    Le = React.useState(null),
    bt = () => {
      if (ce === "prefs" && hub.returnTo()) return;
      if (ce === "usage" && Q) return ee(false);
      if (hub.restore(ce)) return;
      if (ce === "updates" || ce === "schedule" || Object.hasOwn(SettingsDetail.pages, ce)) return O("prefs");
      if (ce === "inbox" && Le[0]) return Le[1](null);
      if (ce === "consent") return O("prefs");
      if (ce === "budget") return O("usage");
      if (ce === "prefs") {
        O(""), ie(!0);
        return;
      }
      if (["botInstalled", "botTemplate"].includes(ce)) return O("bots");
      if (ce === "overview" && de && de !== "thread") {
        B(o1(de));
        return;
      }
      if (Q) return ee(!1);
      ["check", "manual", "lost"].includes(ce) ? (sME(""), O("pair")) : (sME(""), O(""));
    },
    Pe =
      {
        updates: "업데이트",
        schedule: "예약",
        inbox: "확인",
        listen: "말하기",
        attach: "파일 첨부",
        budget: "한도와 경고",
        consent: "전송 승인",
        prefs: hub.title,
        botInstalled: "내 봇",
        botTemplate: "템플릿",
        overview: Kc[de || xx()],
        running: "검색",
        usage: "사용량",
        pair: "Mac 연결",
        manual: "직접 연결",
        check: "코드 확인",
        lost: "카메라 권한",
        detail: defaultProjects[E],
        new: "새 대화",
      }[ce] || SettingsDetail.pages[ce]?.[1] || (k && !S ? "업무 · 이어서" : Jv[S]),
    jt = ce ? (p ? dr : rr) : vk;
  React.useEffect(() => {
    const Ce = (Je) => {
      Je.key === "Escape" && !Je.defaultPrevented && !document.querySelector('dialog[open], .jumpIndex, [role="menu"]:not([hidden]), [role="alertdialog"]:not([hidden])') && (drawer ? ie(!1) : ce ? bt() : rail && toggleThread());
    };
    return (addEventListener("keydown", Ce), () => removeEventListener("keydown", Ce));
  }, [drawer, ce, Q, de, Le[0], rail, hub]);
  const He = () => (ce ? bt() : toggleMenu()),
    Ee = () => {
      sME(""), ie(!1), O("pair");
    },
    lt = g
      ? e.jsx(MaterialIcon, { name: ce ? "arrow_back" : "menu" })
      : ReactDefault.createElement(jt, { size: 22 }),
    Me = (Ce, Je, be, kt, sn) =>
      e.jsxs("div", {
        className: "emptyPhone",
        children: [
          e.jsx("img", { src: appLogoSrc, width: 72, height: 72, alt: "Nara" }),
          e.jsx("h2", { children: Je }),
          sn && e.jsx("p", { children: sn }),
          e.jsx(Button, { className: "primary", onClick: kt, children: be }),
        ],
      }),
    [ft, At] = React.useState([!0, !0]),
    [Dt, Mt] = React.useState(0),
    [ze, st] = React.useState(!0),
    gt = React.useRef(null),
    le = React.useRef(null),
    menuButton = React.useRef(null),
    wasDrawer = React.useRef(false),
    { pinned: me, toggle: et } = l.library;
  React.useEffect(() => {
    if (wide && ne) ie(false);
    if (drawer && !document.querySelector('.naraPopupMenu')) le.current?.focus({ preventScroll: true });
    if (wasDrawer.current && !drawer && !wide && !i.cover && !ce && document.activeElement === document.body) menuButton.current?.focus({ preventScroll: true });
    wasDrawer.current = drawer;
    if (gt.current && currentScreen === "drawerEnd") gt.current.scrollTop = gt.current.scrollHeight;
  }, [wide, drawer, docked]);
  React.useLayoutEffect(()=>{
    if (!l.jumpSchedule) return;
    Y(defaultThreadTitle);
    hideRail(false);
    B("threadActivity");
    O("overview");
    l.clearScheduleJump();
  },[l.jumpSchedule]);
  UsageTime.useOpen(O, pe);
  const at = (Ce) => {
      ie(!1), O(Ce);
    },
    It = (Ce) =>
      e.jsx(
        "div",
        {
          className: joinClasses("phoneThread", me.includes(Ce) && "saved"),
          children: e.jsxs(Button, {
            ...MenuExamples.tag("thread", Ce === defaultThreadTitle, l.library.thread(Ce,()=>Y(Ce))),
            active: D === Ce,
            onClick: () => Y(Ce),
            children: [
              me.includes(Ce) && e.jsx(mI, { size: 14, className: "pinMark", "aria-label": "고정된 대화" }),
              e.jsx(NaraNavigation.Label,{library:l.library,name:Ce,showProject:me.includes(Ce)}),
              e.jsx("time",{children:l.library.find(Ce)?.time}),
            ],
          }),
        },
        Ce,
      ),
    pt = e.jsxs(PhoneMenu, {
      docked,
      locked: chooseOpen,
      close: toggleMenu,
      closeRef: le,
      scrollRef: gt,
      footer: e.jsx(UpdateStatus.Entry, {
        status: UpdateStatus.available(l.releases),
        active: ce === "prefs" || ce === "updates",
        mobile: true,
        onOpen: () => at("prefs"),
      }),
      children: [
        !docked && e.jsx(NetworkBanner, { network: l }),
        De
          ? e.jsxs(e.Fragment, {
              children: [
                e.jsx(SettingRow, {
                  title: "새 대화",
                  icon: EI,
                  onClick: () => Y("새 대화"),
                }),
                e.jsx(SettingRow, {
                  title: "검색",
                  icon: fd,
                  onClick: () => at("running"),
                }),
                e.jsx(SettingRow, {
                  title: "확인",
                  icon: bx,
                  onClick: () => {
                    ie(!1), O("inbox");
                  },
                }),
              ],
            })
          : e.jsx(SettingRow, { title: "Mac 연결", icon: sa, onClick: Ee }),
        e.jsx(SettingRow, { icon: No, title: "내 봇과 그룹", onClick: () => at("bots") }),
        MenuExamples.kind === "bot" && e.jsx(SettingRow, {
          trigger: MenuExamples.tag("bot",true,NaraNavigation.bot(l.botList,0)), title:l.botList[0][0], onClick: () => Y(l.botList[0][0]),
          art: e.jsx(BotFace, {preset:resolveBotPreset(l.botList,0)}),
          children:e.jsx("small", {className:"menuBotStatus", "data-part":"bot-status", children:urlParams.get("botPaused")==="0"?"활성":"멈춤"}),
        }),
        De &&
          e.jsxs(e.Fragment, {
            children: [
              e.jsx(NaraNavigation.Pins,{library:l.library,render:It}),
              e.jsx("h3", { children: "프로젝트" }),
              (MenuExamples.first ? l.firstProject.state==="created"?[0]:[] : l.library.projects).map(Je =>
                e.jsxs(
                  "div",
                  {
                    children: [
                      e.jsx(SettingRow, {
                        trigger: MenuExamples.tag("project", Je === 0, l.library.project(Je)),
                        title: MenuExamples.first?l.firstProject.name:defaultProjects[Je],
                        icon: l.library.favorites.includes(Je)?mI:Nu,
                        onClick: () => {
                          L(Je), v(2), at("detail");
                        },
                      }),
                      !MenuExamples.first && l.library.group(Je).filter(row=>!me.includes(row.key)).map(row=>It(row.key)),
                    ],
                  },
                  Je,
                ),
              ),
              l.library.group(-1).some(row=>!me.includes(row.key)) && e.jsx("h3", { children: "대화" }),
              l.library.group(-1).filter(row=>!me.includes(row.key)).map(row=>It(row.key)),
              e.jsx(UsageStatus.Entry, { ...usage, mobile: true, onOpen: () => at("usage") }),
              e.jsx(SettingRow, { title: "MacBook Pro", icon: sa, onClick: Ee }),
            ],
          }),
      ],
    }),
    St = (Ce) =>
      e.jsx(
        t1,
        {
          detail: ce === "inbox" ? Le : null,
          view: Ce,
          network: l,
          composer: W,
          draft: q,
          write: oe,
          dismiss: bt,
        },
        Ce,
      ),
    Et = {
      inbox: St("inbox"),
      attach: St("attach"),
      listen: St("listen"),
      consent: e.jsxs("div", {
        className: "mobilelist",
        children: [
          e.jsx("h3", { children: "보내기 전에 확인" }),
          ["팀 메일", "개인 메일"].map((Ce, Je) =>
            e.jsx(
              SettingRow,
              {
                title: Ce,
                sub: ft[Je] ? "매번 확인" : "확인 생략",
                children: e.jsx(ToggleSwitch, {
                  label: Ce,
                  on: ft[Je],
                  disabled: h,
                  update: (be) => At((kt) => kt.map((ye, ot) => (Je === ot ? be : ye))),
                }),
              },
              Ce,
            ),
          ),
        ],
      }),
      budget: e.jsxs("div", {
        className: "mobilelist",
        children: [
          e.jsx("h3", { children: "월간 예산" }),
          e.jsx(SettingRow, {
            title: "예산",
            children: e.jsx(SelectField, {
              label: "월간 예산",
              index: Dt,
              set: Mt,
              list: ["설정 안 함", "$10", "$25", "$50"],
            }),
          }),
          e.jsx(SettingRow, {
            title: "예산의 80%를 쓰면 알림",
            children: e.jsx(ToggleSwitch, {
              label: "예산 경고",
              on: ze,
              disabled: !Dt,
              update: st,
            }),
          }),
        ],
      }),
      schedule: e.jsx(_C, { network: l, botList: l.botList, blocked: h }),
      updates: e.jsx(UpdateCenter, { network: l, phone: !0 }),
      prefs: hub.render({
        usage, live: De, pair: Ee, select: Y, currentModel,
        choose: next => models.choose(next, currentModel, X.length),
      }),
      running: e.jsx("div", {
        className: "mobilelist",
        children: e.jsx(r1, { read: r, select: Y }),
      }),
      overview: e.jsx(ThreadPanel, {
        ...workspaceThread(),
        activity: l.threadActivity || l.activityPreview,
        team: D === defaultThreadTitle ? l.team : null,
        showMirror: () => {
          i.openView();
        },
        thread: D,
        mobile: !0,
        work: u,
        saveWork: d,
        blocked: h,
        inside: de,
        insideSet: (next) => {
          B(next);
          if (rail) O("overview");
        },
      }),
      pair: e.jsxs("div", {
        className: "pairflow",
        children: [
          e.jsx(Mk, { size: 48 }),
          e.jsx("h2", { children: "Mac에서 QR 코드를 여세요" }),
          e.jsxs("ol", {
            children: [
              e.jsx("li", { children: "Nara에서 설정을 여세요." }),
              e.jsxs("li", {
                children: [e.jsx("b", { children: "휴대폰과 기기" }), "를 선택하세요."],
              }),
              e.jsxs("li", { children: [e.jsx("b", { children: "휴대폰 연결" }), "을 누르세요."] }),
            ],
          }),
          e.jsx(Button, {
            icon: lm,
            className: "primary",
            onClick: () => {
              sME(""), O("check");
            },
            children: "QR 코드 스캔",
          }),
          e.jsx(Button, {
            onClick: () => {
              sME(""), O("manual");
            },
            children: "주소와 코드로 연결",
          }),
          e.jsx(Button, {
            onClick: De
              ? () => {
                  sME(""), O("");
                }
              : skipPair,
            children: De ? "취소" : "나중에 연결",
          }),
        ],
      }),
      check: e.jsxs("div", {
        className: "pairflow",
        children: [
          e.jsx(sa, { size: 44 }),
          e.jsx("h2", { children: "MacBook Pro" }),
          e.jsx("p", { children: "Mac과 휴대폰에 같은 코드가 보이나요?" }),
          e.jsx("strong", { className: "paircode", children: "482 913" }),
          e.jsx(Button, { className: "primary", onClick: Re, children: "코드가 같아요" }),
          e.jsx(Button, {
            onClick: () => {
              sME(""), O("pair");
            },
            children: "다시 스캔",
          }),
          e.jsx(Button, {
            onClick: () => {
              sME(""), O(De ? "" : "pair");
            },
            children: "취소",
          }),
        ],
      }),
      lost: e.jsxs("div", {
        className: "pairflow",
        children: [
          e.jsx(lm, { size: 44 }),
          e.jsx("h2", { children: "카메라 권한이 필요해요" }),
          e.jsx("p", {
            children: "권한을 거절했어요. 주소와 코드로 연결하거나 나중에 연결할 수 있어요.",
          }),
          e.jsx(Button, {
            className: "primary",
            onClick: () => {
              sME(""), O("manual");
            },
            children: "주소와 코드로 연결",
          }),
          e.jsx(Button, {
            onClick: () => {
              sME(""), O("pair");
            },
            children: "다시 시도",
          }),
          e.jsx(Button, {
            onClick: De
              ? () => {
                  sME(""), O("");
                }
              : skipPair,
            children: De ? "취소" : "나중에 연결",
          }),
        ],
      }),
      manual: e.jsxs("div", {
        className: "pairflow manual",
        children: [
          e.jsx("p", { children: "미리보기에서는 예시 값만 사용하세요." }),
          e.jsxs(NaraControls.Label, {
            children: [
              "Mac 주소",
              e.jsx(NaraControls.Input, {
                className: "phoneinput",
                value: Be,
                placeholder: "nara.example.invalid",
                onChange: (Ce) => {
                  Ke(Ce.target.value), sME("");
                },
              }),
            ],
          }),
          e.jsxs(NaraControls.Label, {
            children: [
              "연결 코드",
              e.jsx(NaraControls.Input, {
                className: "phoneinput",
                value: Xe,
                placeholder: "DEMO-1234",
                onChange: (Ce) => {
                  Ge(Ce.target.value), sME("");
                },
              }),
            ],
          }),
          mE && e.jsx("div", { role: "alert", className: "negative", children: mE }),
          e.jsx(Button, {
            className: "primary",
            disabled: !Be.trim() || !Xe.trim(),
            onClick: submitManual,
            children: mE ? "다시 시도" : "코드 확인",
          }),
          e.jsx(Button, {
            onClick: () => {
              sME(""), O("pair");
            },
            children: "취소",
          }),
        ],
      }),
      detail: e.jsx("div", {
        className: "mobilelist",
        children: !MenuExamples.first && l.library.group(E).sort((a,b)=>
          (me.includes(a.key)?me.indexOf(a.key):Infinity)-(me.includes(b.key)?me.indexOf(b.key):Infinity)).map(row=>It(row.key)),
      }),
      ...Object.fromEntries(
        ["bots", "botTemplate", "botInstalled"].map((Ce) => [
          Ce,
          e.jsx(BotLibraryView, {
            page: ce,
            set: O,
            index: z,
            pickBot: w,
            live: De,
            start: Ee,
            openThread: Y,
          }),
        ]),
      ),
    },
    Ze = De
      ? S === 2
        ? e.jsx("div", {
            className: "mobilelist",
            children: [
              e.jsx(NaraNavigation.Pins,{library:l.library,projectOnly:true,render:It}),
              (MenuExamples.first ? l.firstProject.state==="created"?[0]:[] : l.library.projects).map(Je =>
                e.jsxs(SettingRow,{
                  title:MenuExamples.first?l.firstProject.name:defaultProjects[Je],
                  icon:l.library.favorites.includes(Je)?mI:Nu,
                  onClick:()=>{L(Je);O("detail")},
                  children:[MenuExamples.first?0:l.library.group(Je).length,"개"],
                },Je)),
            ],
          })
        : S === 1
          ? St("inbox")
          : D === defaultThreadTitle && pmIllustration
            ? e.jsx(PmHistory, { models, blocked:h })
          : D === defaultThreadTitle && conversationExample
            ? e.jsx(NaraFlows.Chat, { preview:l.skillPreview, phone:true, messages:X, models, blocked:h })
          : D === defaultThreadTitle && l.team
            ? e.jsx(TeamWork.Chat, {
                model:l.team, phone:true, messages:X, models, blocked:h,
              })
          : D === defaultThreadTitle && currentScreen !== "limitSwitch"
            ? e.jsx(qC, { phone: !0, botList:l.botList, activity: i.trigger, network: l, blocked: h, after: X, models })
            : e.jsxs("div", {
                className: "mobilechat",
                children: [
                  D !== defaultThreadTitle
                    ? e.jsxs("div", {
                        className: "speaker",
                        children: [
                          defaultBots.some((Ce) => Ce[0] === D) &&
                            e.jsx(BotFace, { preset: resolveBotPreset(l.botList,l.botList.findIndex((Ce) => Ce[0] === D)) }),
                          e.jsx("h3", { children: D }),
                        ],
                      })
                    : e.jsxs(e.Fragment, {
                        children: [
                          e.jsx(SentMessage, { text: "새로 쓴 대화도 바로 검색돼?", sentAt: "13:08" }),
                          e.jsxs("div", {
                            className: "speaker",
                            children: [e.jsx(BotFace, { preset: resolveBotPreset(l.botList,0) }), l.botList[0][0]],
                          }),
                          e.jsx("p", {
                            children:
                              "네. 메시지를 저장할 때 색인도 갱신해요. 삭제한 메시지는 결과에서 빠져요.",
                          }),
                          e.jsxs("div", {
                            className: "verified",
                            children: [e.jsx(Zr, { size: 16 }), "검색 테스트 8개 통과"],
                          }),
                        ],
                      }),
                  e.jsx(OfflineNotice, {
                    blocked: h,
                    done: k,
                    resume: () => {
                      A(!0), oe(q || Lm);
                    },
                  }),
                  e.jsx(ConversationTail, { messages: X, models, blocked: h }),
                ],
              })
      : Me(
          null,
          "연결된 Mac이 없어요",
          "Mac 연결",
          Ee,
          ps ? "연결을 건너뛰었어요. 메뉴나 설정의 기기 연결에서 다시 열 수 있어요." : "",
        );
  return e.jsxs("div", {
    "data-flow":
      i.line ??
      (currentScreen === "action949" || currentScreen === "action950"
        ? +currentScreen.slice(6)
        : void 0),
    className: joinClasses("phone", p ? "ios" : g ? "android" : "pweb"),
    "data-columns": layout.columns,
    style: NaraLayout.style(layout),
    children: [
      i.panel,
      i.team,
      e.jsxs("div", {
        className: "phoneMain",
        inert: drawer || i.cover,
        hidden: i.cover,
        children: [
          e.jsx(PhoneHeader, {
            page: ce,
            title: ce === "bots" ? "내 봇과 그룹" : ce||S ? Pe : l.library.title(Pe),
            leading: lt,
            menuButton,
            docked,
            fixedList: docked && !!layout.split,
            back: He,
            filter: Q,
            showFilter: ce === "usage",
            onFilter: () => ee(!Q),
            chat: De && !S && !ce,
            expanded: rail,
            onThread: toggleThread,
          }),
          De &&
            !drawer &&
            !i.open &&
            !["pair", "check", "lost", "manual"].includes(ce) &&
            e.jsx(NetworkBanner, { network: l, cached: ce === "usage" }),
          ce === "usage"
            ? e.jsx(UsageModal, {
                mobile: !0,
                onBudget: () => O("budget"),
                network: l,
                filterOpen: Q,
                filters: ee,
                accounts: l.accounts[0],
                values: l.preferences[0],
                threshold: usage.limit,
                tab: re,
                setTab: pe,
              })
            : !ce && !S && l.firstProject.active ? e.jsx(MenuExamples.FirstProject, { value:l.firstProject, mobile:true, separate:!docked })
            : e.jsx("div", { className: "phonebody", children: Object.hasOwn(SettingsDetail.pages, ce) ? e.jsx(SettingsDetail.Panel, { name: ce, navigate: O }) : Et[ce] || Ze }, S + ce + (ce === "prefs" ? hub.page || "" : "")),
          !ce &&
            De &&
            !S &&
            D === defaultThreadTitle &&
            currentScreen === "limitSwitch" &&
            i.trigger,
          !ce &&
            De &&
            !S &&
            !l.firstProject.active &&
            e.jsxs(e.Fragment, {
              children: [
                D === defaultThreadTitle &&
                  zr.includes(currentScreen) &&
                  !l.answers[0].submitted &&
                  e.jsx(VC, { count: X.length, phone: !0, network: l, blocked: h }),
                D === defaultThreadTitle && l.team && layout.columns < 3 && e.jsx(TeamWork.Phone, { model:l.team }),
                e.jsx(Pm, { ...W, blocked: h }),
                e.jsx(NaraComposer, {
                  skillPreview:l.skillPreview,
                  theme: W.theme,
                  phone: !0,
                  draft: q,
                  write: oe,
                  open: O,
                  send: F,
                  disabled: h || models.busy || (!W.file && !q.trim()),
                  label:
                    D === defaultThreadTitle && zr.includes(currentScreen)
                      ? "메시지 보내기"
                      : "보내기",
                  replyTarget: showReplyTarget
                    ? e.jsx(ReplyTargetPicker, {
                        value: replyBot,
                        options: ["모든 봇", "자동", ...l.botList.map((bot) => bot[0])],
                        onChange: setReplyBot,
                        disabled: h,
                      })
                    : null,
                  model: e.jsx(ModelModes.Trigger, {
                    library:l.accountExample,
                    choice:currentModel, phone:true, disabled:h || models.switching, onOpen:()=>setChooseOpen(true),
                  }),
                  placeholder: "메시지 입력",
                }),
              ],
            }),
          chooseOpen && e.jsx(ChatArea, {
            network: l,
            values: l.preferences[0],
            accounts: l.accounts[0],
            project: l.project[0],
            view: "model",
            dismiss: () => setChooseOpen(false),
            currentModel,
            choose: (next) => {
              models.choose(next, currentModel, X.length);
              setChooseOpen(false);
            },
          }),
          (!ce || ce === "detail") &&
            e.jsx(PhoneTabs, { items: Jv, active: S, select: (index) => {
              v(index);
              O("");
            }}),
        ],
      }),
      (drawer || docked) && pt,
      l.library.prompt,
      rail && e.jsxs(ThreadDock, {
        mobile: true,
        children: [
          de !== "thread" && e.jsxs(NaraControls.Button, {
            className: "railBack",
            onClick: () => B(o1(de)),
            children: [e.jsx(dr, { size: 16 }), Kc[de]],
          }),
          Et.overview,
        ],
      }),
    ],
  });
}
