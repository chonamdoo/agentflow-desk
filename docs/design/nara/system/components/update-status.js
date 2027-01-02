const UpdateStatus = (() => {
  const samples = {
    current: { label: "최신", checked: true },
    app: { label: "앱 새 버전", app: true },
    cli: { label: "CLI 새 버전", cli: true },
    both: { label: "앱과 CLI 새 버전", app: true, cli: true },
    deferred: { label: "앱만 나중에", app: true, cli: true, deferred: [0] },
    off: { label: "알림 끔", app: true, cli: true, enabled: false },
    unknown: { label: "미확인", checked: false },
    checking: { label: "확인 중", busy: true },
    failed: { label: "확인 실패", bad: true },
  };
  const labels = { app: "앱 업데이트 있음", cli: "CLI 업데이트 있음", both: "앱과 CLI 업데이트 있음" };
  function state({ app, cli, enabled = true, busy, bad, checked = true }) {
    if (!enabled) return "off";
    if (busy) return "checking";
    if (bad) return "failed";
    if (!checked) return "unknown";
    return app && cli ? "both" : app ? "app" : cli ? "cli" : "current";
  }
  function available({ updates, keys, ready, later, alert, busy, bad, known }) {
    const visible = (index) => ready(index) && !later.includes(keys[index]);
    return state({
      app: visible(0),
      cli: updates.some((_, index) => index > 0 && visible(index)),
      enabled: alert,
      checked: known,
      busy,
      bad,
    });
  }
  function Indicator({ status, active = false }) {
    const label = labels[status];
    if (!label || active) return null;
    return e.jsx("span", {
      className: "releaseDot",
      role: "img",
      "data-update": status,
      "aria-label": label,
      title: label,
    });
  }
  function Entry({ status, onOpen, mobile, settings = false, active }) {
    const dot = e.jsx(Indicator, { status, active });
    if (mobile) {
      return e.jsx(SettingRow, {
        title: settings ? "업데이트" : "설정",
        icon: settings ? m0 : AI,
        onClick: onOpen,
        children: dot,
      });
    }
    return e.jsxs(Button, {
      icon: AI,
      onClick: onOpen,
      children: ["설정", dot, e.jsx("kbd", { children: "⌘ ," })],
    });
  }
  function useCenter({ example, platform, confirm, edge }) {
    const [mode, setMode] = React.useState(example.enabled === false ? "off" : "auto");
    const [checked, setChecked] = React.useState(false);
    const [saveFailed, setSaveFailed] = React.useState(false);
    const [busy, setBusy] = React.useState(!!example.busy);
    const [note, setNote] = React.useState("");
    const [done, setDone] = React.useState([]);
    const enabled = mode !== "off";
    const bad = !checked && (edge || example.bad);
    const known = checked || (enabled && example.checked !== false);
    const result = checked && (example.bad || edge || example.checked === false || example.busy)
      ? samples.both : example;
    const updates = [
      known && !bad && result.app ? "0.7.15" : null,
      known && !bad && result.cli ? "0.181.0" : null,
      null, null, null,
    ];
    const keys = updates.map((version, index) => index + "-" + version);
    const [later, setLater] = React.useState(() => (example.deferred ?? []).map((index) => keys[index]));
    React.useEffect(() => {
      if (!busy) return;
      const timer = setTimeout(() => {
        setChecked(true);
        setBusy(false);
        setSaveFailed(false);
        setNote("방금 확인했어요.");
      }, 550);
      return () => clearTimeout(timer);
    }, [busy]);
    return {
      platform, confirm, known, updates, keys, done, later, busy, note, checked, bad,
      mode, saveFailed, alert: enabled,
      allow: (on) => setMode(on ? (enabled ? mode : "notify") : "off"),
      setMode: (value) => {
        if (edge && !checked) return setSaveFailed(true);
        setSaveFailed(false);
        setMode(value);
      },
      clearSaveFailed: () => setSaveFailed(false),
      ready: (index) => !!updates[index] && !done.includes(keys[index]),
      check: () => {
        setNote("버전 확인 중…");
        setBusy(true);
      },
      undo: (index) => {
        setLater((list) => list.filter((key) => key !== keys[index]));
        setNote("이 버전의 알림을 다시 켰어요.");
      },
      defer: (index) => {
        setLater((list) => [...list, keys[index]]);
        setNote("이 버전의 알림을 숨겼어요. 업데이트는 여기서 할 수 있어요.");
      },
      finish: (index) => {
        setDone((list) => [...list, keys[index]]);
        setNote(index ? "도구 업데이트를 마쳤어요." : "새 버전을 적용했어요.");
      },
    };
  }
  function preview(example) {
    const deferred = example.deferred ?? [];
    return state({ ...example, app: example.app && !deferred.includes(0), cli: example.cli && !deferred.includes(1) });
  }
  return { samples, labels, state, available, preview, Indicator, Entry, useCenter };
})();
const UP_MODES = ["off", "notify", "auto"];
const UP_LABELS = { off: "끄기", notify: "알림 받기", auto: "버전 확인" };
const UP_HELP = {
  off: "새 버전을 자동으로 확인하지 않아요. 위 버튼으로 직접 확인할 수 있어요.",
  notify: "새 버전이 확인되면 설정 옆에 점 하나로 알려요. 자동으로 설치하지 않아요.",
  auto: "주기적으로 새 버전을 확인해요. 설치는 직접 시작해요.",
};
let previewConfirmation = !0;
function UpdateCenter({ network: l, phone: i = false }) {
  const r = l.releases,
    c = r.platform === "web",
    u = i && !c,
    media = React.useMemo(
      () => matchMedia("(width < 600px), (height < 480px), (pointer: coarse)"),
      [],
    ),
    [compact, setCompact] = React.useState(media.matches),
    d = i || (c && compact),
    h = [
      c
        ? "Nara 웹"
        : u
          ? r.platform === "ios"
            ? "Nara iOS"
            : "Nara Android"
          : "Nara Mac",
      ...providerNames,
    ],
    x = c
      ? "새로고침"
      : u
        ? r.platform === "ios"
          ? "App Store에서 보기"
          : "Play 스토어에서 보기"
        : "설치 및 재시작",
    [j, p] = React.useState(r.confirm && !d ? 1 : null),
    [y, g] = React.useState(!1),
    [S, v] = React.useState(
      r.confirm && previewConfirmation && !d ? 1 : null,
    ),
    k = (N) => r.ready(N),
    A = (N) => (N ? "지금 업데이트" : x),
    z = (N) => {
      p(j === N ? null : N), v(null), g(!1);
    },
    w = (N) => {
      const T = r.done.includes(r.keys[N]) ? r.updates[N] : N ? cliVersions[N - 1] : "0.7.14",
        D = k(N),
        Z = r.later.includes(r.keys[N]),
        H = r.bad
          ? "확인 불가"
          : N === 3
            ? "조회 미지원"
            : N === 4
              ? "직접 관리"
              : !r.checked &&
                  (!r.alert ||
                    !r.known)
                ? "미확인"
                : D
                  ? "새 버전"
                  : "최신",
        U = N ? !d && D : D,
        W = D ? T + " → " + r.updates[N] : T,
        q =
          N === 0
            ? c
              ? "작성 중인 초안은 유지돼요. 첨부 파일은 다시 선택해야 할 수 있어요."
              : u
                ? "이 기기의 앱은 스토어에서 업데이트하세요."
                : "작업을 저장하고 Nara를 다시 열어요."
            : N === 4
              ? "설치에 사용한 도구에서 버전을 확인하세요."
              : N === 3
                ? "최신 버전을 확인할 수 없는 설치 방식이에요."
                : d
                  ? "연결한 Mac에서 업데이트할 수 있어요."
                  : "자동 설치 꺼짐 · 같은 도구를 사용하는 모든 계정에 적용돼요.";
      return e.jsxs(
        "div",
        {
          className: "releaseItem",
          children: [
            e.jsxs(NaraControls.Button, {
              className: "releaseLine",
              "aria-expanded": j === N,
              onClick: () => z(N),
              children: [
                N
                  ? e.jsx(ProviderLogo, { i: N - 1, n: 24 })
                  : e.jsx("img", { width: "25", height: "25", alt: "", src: appLogoSrc }),
                e.jsxs("span", {
                  className: "grow",
                  children: [e.jsx("b", { children: h[N] }), e.jsx("small", { children: W })],
                }),
                e.jsx("span", {
                  className: joinClasses("releaseState", D && "releaseNew"),
                  children: H,
                }),
                j === N ? e.jsx(Eu, { size: 16 }) : e.jsx(Er, { size: 16 }),
              ],
            }),
            j === N &&
              e.jsxs("div", {
                className: "releaseBody",
                children: [
                  e.jsx("p", { children: r.bad ? "마지막으로 확인한 설치 버전이에요." : q }),
                  N === 0 &&
                    D &&
                    e.jsxs("details", {
                      children: [
                        e.jsx("summary", { children: "달라진 점" }),
                        e.jsx("small", {
                          children:
                            "새 버전에서는 설정에서 앱과 개발 도구의 버전을 함께 확인할 수 있어요.",
                        }),
                      ],
                    }),
                  S === N && D && !l.blocked && U
                    ? e.jsxs("div", {
                        className: "releaseAsk",
                        children: [
                          e.jsx("b", {
                            children: N
                              ? "Codex를 업데이트할까요?"
                              : c
                                ? "이 탭을 새로고침할까요?"
                                : "Nara를 다시 시작할까요?",
                          }),
                          e.jsx("small", {
                            children: N
                              ? "진행 중인 작업이 있으면 설치하지 않아요."
                              : c
                                ? "열려 있는 다른 탭은 그대로 유지해요."
                                : "진행 중인 작업을 먼저 마쳐 주세요.",
                          }),
                          e.jsxs("div", {
                            className: "releaseButtons",
                            children: [
                              e.jsx(Button, {
                                className: "soft",
                                onClick: () => v(null),
                                children: "취소",
                              }),
                              e.jsx(Button, {
                                className: "primary",
                                disabled: l.blocked,
                                onClick: () => {
                                  r.finish(N), v(null);
                                },
                                children: N ? "업데이트" : x,
                              }),
                            ],
                          }),
                        ],
                      })
                    : D &&
                      e.jsxs("div", {
                        className: "releaseButtons",
                        children: [
                          Z
                            ? e.jsx(Button, {
                                onClick: () => r.undo(N),
                                children: "알림 다시 표시",
                              })
                            : e.jsx(Button, { onClick: () => r.defer(N), children: "나중에" }),
                          U &&
                            e.jsx(Button, {
                              className: "primary",
                              onClick: () => (u ? g(!0) : v(N)),
                              disabled: l.blocked,
                              children: A(N),
                            }),
                        ],
                      }),
                  N === 0 &&
                    y &&
                    e.jsx("small", {
                      role: "status",
                      children: "시안에서는 스토어를 열지 않아요.",
                    }),
                ],
              }),
          ],
        },
        N,
      );
    };
  React.useLayoutEffect(() => {
    previewConfirmation = !1;
    const resize = () => setCompact(media.matches);
    resize();
    media.addEventListener("change", resize);
    return () => media.removeEventListener("change", resize);
  }, [media]);
  React.useLayoutEffect(() => {
    if (l.blocked || (d && S > 0)) v(null);
  }, [l.blocked, d, S]);
  return e.jsxs("div", {
    className: "releaseCenter",
    children: [
      r.saveFailed &&
        e.jsxs("div", {
          className: "netline isError",
          role: "status",
          "aria-live": "polite",
          children: [
            e.jsx("span", {
              className: "netlabel",
              children: `변경을 저장하지 못해 ‘${UP_LABELS[r.mode]}’을 유지했어요.`,
            }),
            e.jsx(Button, {
              onClick: () => {
                r.clearSaveFailed(), r.check();
              },
              children: "다시 확인",
            }),
          ],
        }),
      e.jsxs("div", {
        className: "releaseHead",
        children: [
          e.jsx("small", {
            role: "status",
            children:
              r.note ||
              (r.bad
                ? "버전을 확인할 수 없어요. 연결 상태를 확인해 주세요."
                : !r.alert
                  ? "자동 확인 꺼짐 · 필요할 때 직접 확인할 수 있어요."
                  : !r.known
                    ? "확인 기록 없음"
                    : d
                      ? "마지막 확인 · 10분 전"
                      : "마지막 확인 · 오후 6:40"),
          }),
          (!u || !r.alert || r.bad) &&
            !r.saveFailed &&
            e.jsx(Button, {
              className: "soft",
              icon: zu,
              size: 15,
              disabled: l.blocked || r.busy,
              onClick: () => {
                v(null), r.check();
              },
              children: r.busy ? "확인 중" : r.bad ? "다시 확인" : "업데이트 확인",
            }),
        ],
      }),
      e.jsx("h3", { children: "나라" }),
      e.jsx("div", { className: "releaseRows", children: w(0) }),
      e.jsxs("div", {
        className: "releaseGroup",
        children: [
          e.jsx("h3", { children: "개발 도구" }),
          e.jsx("small", { children: "MacBook Pro" }),
        ],
      }),
      e.jsx("div", { className: "releaseRows", children: h.slice(1).map((N, T) => w(T + 1)) }),
      SettingsSection(
        "확인 방식",
        e.jsx(SettingRow, {
          title: "업데이트 확인 방식",
          sub: UP_HELP[r.mode],
          children: e.jsx(SelectField, {
            list: ["끄기", "알림 받기", "버전 확인"],
            label: "업데이트 확인 방식",
            index: Math.max(0, UP_MODES.indexOf(r.mode)),
            set: (N) => r.setMode(UP_MODES[N]),
          }),
        }),
      ),
      d &&
        e.jsx("small", {
          className: "releaseFoot",
          children: "연결한 Mac에서 확인한 버전이에요. 도구 업데이트는 Mac에서 진행하세요.",
        }),
    ],
  });
}
