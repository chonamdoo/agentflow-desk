const sx = zr.includes(currentScreen)
  ? "chat"
  : wo.includes(currentScreen)
    ? currentScreen === "updateEntry"
      ? "chat"
      : "updates"
    : currentScreen === "jump"
      ? "chat"
      : currentScreen === "scheduleNew"
        ? "schedule"
        : uT.includes(currentScreen)
          ? "newbot"
          : Du.includes(currentScreen)
            ? "usage"
            : fm[currentScreen] || currentScreen in jx
              ? "accounts"
              : {
                  filters: "search",
                  running: "search",
                  botDetail: "bots",
                  botPaused: "bots",
                  schedulePaused: "schedule",
                  scheduleDetail: "schedule",
                  permissions: "privacy",
                  chooseAccount: "model",
                  settings: "accounts",
                  qr: "devices",
                  device: "devices",
                  mcp: "links",
                  external: "links",
                  accountDaily: "usage",
                  tokens: "usage",
                  cost: "usage",
                  limits: "usage",
                  warning: "usage",
                }[currentScreen] || currentScreen;
function DesktopApp() {
  React.useLayoutEffect(() => NaraLayout.watchSurface(urlParams.get("phone")), []);
  const [l, i] = React.useState(currentScreen === "retrying" ? "auto" : bm ? "lost" : "online"),
    [r, c] = React.useState(
      flowExample?.sample.composer?SkillSelection.draftText(flowExample.sample):zr.includes(currentScreen)
        ? ["answerOne", "answerSolo", "answerChoices", "answerTask"].includes(currentScreen)
          ? ""
          : "검색 결과를 표로 정리해 줘."
        : currentScreen === "action893"
          ? "로그 저장 화면 캡처 부탁해"
          : bm && currentScreen !== "dropNew"
            ? Lm
            : "",
    );
  React.useEffect(() => {
    if (l !== "manual" && l !== "auto" && l !== "auth") return;
    const D = setTimeout(
      () => i(l === "auto" ? "lost" : l === "manual" ? "auth" : "online"),
      l === "auto" ? 4500 : 700,
    );
    return () => clearTimeout(D);
  }, [l]),
    React.useEffect(() => {
      function D() {
        if (urlParams.get("botHeader") !== "1") i("auto");
      }
      return (addEventListener("nara-drop", D), () => removeEventListener("nara-drop", D));
    }, []);
  const [u, d] = React.useState(
      NaraNavigation.initialPins(),
    ),
    h = (D) => {
      l === "online" && d((Z) => (Z.includes(D) ? Z.filter((H) => H !== D) : [D, ...Z]));
    },
    x = D9(),
    j = React.useState([3, 7]),
    p = React.useState([
      { ...XC, paused: currentScreen === "schedulePaused", history: "오늘 오전 9시 · 2분 14초" },
      {
        ...Zu,
        name: "회의록 정리",
        task: "회의록에서 결정 사항과 담당자를 정리해 줘.",
        who: 2,
        repeat: "매주 월요일",
        time: "15:00",
        zone: "Asia/Seoul",
        timezoneRule: "legacy",
        history: "어제 오후 3시",
      },
      {
        ...Zu,
        name: "새 이슈 분류",
        task: "오늘 들어온 이슈를 분류해 줘.",
        time: "18:00",
        zone: "Asia/Seoul",
        timezoneRule: "legacy",
      },
    ]),
    y = useGalleryReleases(),
    usageExample = UsageStatus.samples[urlParams.get("usageState")],
    KP = React.useRef({ vc: null, focus: null }),
    SR = React.useRef(innerWidth < 600),
    activityPreview = ThreadActivity.useExample(urlParams.get("activityCase") || "several"),
    [showActivity, setActivity] = React.useState(urlParams.has("activityCase")),
    [jumpSchedule, setJump] = React.useState(false),
    teamPreview = TeamWork.useExample(urlParams.get("teamCase")),
    S = {
      activityPreview, jumpSchedule,
      clearScheduleJump:()=>setJump(false),
      showSchedule:id=>{
        activityPreview.items.forEach(row=>row.change({view:id===row.id?"open":null}));
        setActivity(true);
        setJump(true);
      },
      team: urlParams.has("teamCase") ? teamPreview : null,
      keep: KP,
      conversation: React.useState(MenuExamples.first || currentScreen === "dropNew" ? "새 대화" : Om),
      project: React.useState(MenuExamples.first || currentScreen === "dropNew" ? -1 : 0),
      drafts: React.useState({}),
      work: React.useState({}),
      readThreads: React.useState([]),
      firstProject: MenuExamples.useFirstProject(),
      preferences: React.useState(["providerCreated", "customMulti"].includes(currentScreen) ? { extras: ["OpenCode"] } : {}),
      appearance: React.useState(isLightTheme),
      answers: C9(),
      releases: y,
      accounts: React.useState(() => {
        const Ie = usageAccounts(usageExample);
        return (
          currentScreen === "unlinked" && (Ie[3] = []),
          currentScreen === "providerCreated" && Ie.push([]),
          currentScreen === "customMulti" &&
            Ie.push([
              ["개인", "구독", null, "세션", "", 0, "personal@example.com", null, 1],
              ["업무", "구독", null, "세션", "", 0, "work@example.com", null, 2],
            ]),
          Ie
        );
      }),
      bots: React.useState(defaultBots),
      usageExample,
      usageLimit: usageExample?.threshold,
      plans: p,
      marks: j,
      demo: x,
      accountExample: React.useState(() => NaraAccounts.active() ? NaraAccounts.initial() : null),
      models: useConversationModels(urlParams.get("handoff")),
      pins: u,
      togglePin: h,
      phase: l,
      blocked: l !== "online",
      retry: () => i("manual"),
      shared: r,
      share: c,
    },
    [v, k] = React.useState(
      /^detail\d+$/.test(currentScreen) ? Number(currentScreen.slice(6)) : -1,
    ),
    [A, z] = React.useState(Number(currentScreen.replace(/^action/, ""))),
    [w, N] = React.useState(innerWidth < 600);
  S.threadActivity = showActivity && S.conversation[0] === defaultThreadTitle && S.project[0] === 0 ? activityPreview : null;
  S.botList = S.bots[0].map((bot,index) => [
    bot[0], bot[1], bot[2], bot[3],
    (!index && urlParams.has("botHeader") && urlParams.has("botPreset") ? NaraBots.clampPreset(urlParams.get("botPreset")) : null) ??
    S.preferences[0]["botSeed" + index] ??
      (index < defaultBots.length ? readSavedBotPreset(bot[0]) : null) ??
      resolveBotPreset(S.bots[0],index),
  ]);
  S.library=NaraNavigation.useLibrary(S);
  S.skillPreview=SkillSelection.useSession(S);
  AssistantExamples.useSession(S);
  const T = React.useRef(w).current,
    useCompactWeb = small => urlParams.has("web") && small && !urlParams.has("desktopPreview"),
    isPhoneView = (sm) =>
      Ru(currentScreen) ||
      currentScreen === "listen" ||
      currentScreen === "action949" ||
      currentScreen === "action950"
        ? urlParams.has("phone") || (urlParams.has("web") && T)
        : detailRegistry[v] || stepRegistry[A]
          ? urlParams.has("phone") || (urlParams.has("web") && sm)
          : urlParams.has("phone") ||
            (useCompactWeb(sm) &&
              [
                ...mm,
                ...zr,
                ...wo,
                ...ym,
                "rendered",
                "packing",
                "packingError",
                "packed",
                "reading",
                "jump",
                "schedule",
                "scheduleDetail",
                "schedulePaused",
                "scheduleNew",
                ...Object.keys(Kc),
                "filters",
                "running",
                ...Du,
                "attach",
                "listen",
                "inbox",
                "chat",
                "offline",
                "paired",
                "reconnect",
                "retrying",
                "confirm",
                "project",
              ].includes(currentScreen));
  React.useEffect(() => {
    const D = () => {
      const next = innerWidth < 600;
      if (isPhoneView(next) !== isPhoneView(SR.current)) {
        const ae = document.activeElement;
        if (ae && ae.tagName === "TEXTAREA") {
          const kind = ae.closest(".replyWrite")
            ? "reply"
            : ae.closest(".compose,.phonewrite")
              ? "chat"
              : null;
          kind &&
            (KP.current.focus = {
              kind,
              start: ae.selectionStart,
              end: ae.selectionEnd,
              dir: ae.selectionDirection || "none",
            });
        } else if (ae && ae.dataset && ae.dataset.opt && ae.closest(".replyScroll")) {
          KP.current.focus = { kind: "opt", opt: ae.dataset.opt };
        }
      }
      (SR.current = next), N(next);
    };
    return (
      window.addEventListener("resize", D),
      document.documentElement.classList.toggle("web", urlParams.has("web")),

      () => window.removeEventListener("resize", D)
    );
  }, []),
    React.useLayoutEffect(() => {
      SR.current = w;
      const fk = KP.current.focus;
      if (fk && fk.kind === "chat") {
        const el = document.querySelector(".compose textarea,.phonewrite textarea");
        el && (el.focus({ preventScroll: !0 }), el.setSelectionRange(fk.start, fk.end, fk.dir));
      }
      KP.current.focus = null;
    }, [w]);
  React.useLayoutEffect(() => {
    const root = document.documentElement;
    root.classList.toggle("light", S.appearance[0]);
    root.classList.toggle("dark", !S.appearance[0]);
    root.dataset.theme = S.appearance[0] ? "light" : "dark";
  }, [S.appearance[0]]);
  if (
    Ru(currentScreen) ||
    currentScreen === "listen" ||
    currentScreen === "action949" ||
    currentScreen === "action950"
  )
    return urlParams.has("phone") || (urlParams.has("web") && T)
      ? e.jsx(PhoneApp, { network: S })
      : e.jsx(DesktopWorkspace, { network: S });
  if (detailRegistry[v]) {
    const D = urlParams.has("phone") || (urlParams.has("web") && w);
    return e.jsxs(e.Fragment, {
      children: [
        !D && e.jsx(DesktopWorkspace, { network: { ...S, covered: !0 } }),
        e.jsx(DetailScreenDialog, { number: v, mobile: D, network: S, dismiss: () => k(-1) }),
      ],
    });
  }
  if (stepRegistry[A]) {
    const D = urlParams.has("phone") || (urlParams.has("web") && w);
    return e.jsxs(e.Fragment, {
      children: [
        !D && e.jsx(DesktopWorkspace, { network: { ...S, covered: !0 } }),
        e.jsx(StepScreenDialog, { mobile: D, line: A, network: S, dismiss: () => z(0) }),
      ],
    });
  }
  return urlParams.has("phone") ||
    (useCompactWeb(w) &&
      [
        ...mm,
        ...zr,
        ...wo,
        ...ym,
        "rendered",
        "packing",
        "packingError",
        "packed",
        "reading",
        "jump",
        "schedule",
        "scheduleDetail",
        "schedulePaused",
        "scheduleNew",
        ...Object.keys(Kc),
        "filters",
        "running",
        ...Du,
        "attach",
        "listen",
        "inbox",
        "chat",
        "offline",
        "paired",
        "reconnect",
        "retrying",
        "confirm",
        "project",
      ].includes(currentScreen))
    ? e.jsx(PhoneApp, { network: S })
    : e.jsx(DesktopWorkspace, { network: S });
}
