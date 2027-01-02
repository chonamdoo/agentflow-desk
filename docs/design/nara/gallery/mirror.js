const Xh = ["Pixel 10", "iPhone 16 Pro", "Chrome"];
const VD = ["Android 에뮬레이터", "iOS 시뮬레이터", "localhost · 5173"];
const KD = [
  ["대화 검색 속도 개선", "한결 · Codex", "진행 중"],
  ["모바일 화면 확인", "보리 · Claude", "진행 중"],
  ["검색 결과 비교", "하루 · Antigravity", "완료"],
];
const ar = (l) => ({ "data-testid": "live-surface-" + l });
const ir = ({ icon: l, label: i, id: r, click: c, children: u, ...d }) =>
  e.jsxs(NaraControls.Button, {
    type: "button",
    ...(r ? ar(r) : {}),
    onClick: c,
    title: i,
    "aria-label": i,
    ...d,
    children: [e.jsx(l, { size: 18 }), u],
  });
const rv = {
  sensitive: "민감한 화면을 가렸어요",
  readonly: "이 기기는 보기 전용이에요",
  "device-locked": "기기 잠금을 해제해 주세요",
  disconnected: "화면 연결이 끊겼어요",
  error: "화면을 불러오지 못했어요",
  loading: "다시 연결하고 있어요",
};
const Ru = (l) =>
  [893, 894, 895, 942].includes(+l.replace(/^action/, "")) ||
  l === "liveView" ||
  l.startsWith("mirror");
function GC(l, i, r = !1) {
  const c = +l.replace(/^action/, ""),
    u = Ru(l),
    [d, h] = React.useState(
      u &&
        !(r && ["mirrorThread", "mirrorTodo"].includes(l)) &&
        c !== 893 &&
        !["mirrorChat", "mirrorAgents"].includes(l),
    ),
    [x, j] = React.useState(l === "mirrorAgents"),
    [p, y] = React.useState(-1),
    [g, S] = React.useState(
      l === "mirrorChrome" ? 2 : ["mirrorIos", "mirrorTools"].includes(l) ? 1 : 0,
    ),
    [v, k] = React.useState(null),
    [A, z] = React.useState([]),
    [w, N] = React.useState(l === "mirrorTools" ? "tools" : l === "mirrorTargets" ? "devices" : ""),
    [T, D] = React.useState(364),
    [Z, H] = React.useState(!1),
    [U, W] = React.useState(l === "mirrorLost" ? "disconnected" : ""),
    [q, oe] = React.useState(!1),
    [J, se] = React.useState("usage"),
    [X, F] = React.useState(""),
    [de, B] = React.useState(""),
    [Y, Q] = React.useState(null),
    [ee, ce] = React.useState(""),
    [O, ne] = React.useState(c === 895),
    [ie, E] = React.useState(!1),
    [L, re] = React.useState(innerWidth),
    [pe, Be] = React.useState(innerWidth),
    Ke = React.useRef(),
    Xe = React.useRef(),
    teamBtnRef = React.useRef(),
    mirMenuSeq = React.useRef(0),
    prevW = React.useRef(""),
    mirInputSeq = React.useRef(0),
    prevO = React.useRef(!1),
    Ge = React.useRef(),
    De = React.useRef(!1),
    Re = React.useRef(),
    Le = React.useRef(),
    _mirSeq =
      (w &&
        w !== prevW.current &&
        (mirMenuSeq.current = window.__naraEscSeq = (window.__naraEscSeq || 0) + 1),
      (prevW.current = w),
      O &&
        !prevO.current &&
        (mirInputSeq.current = window.__naraEscSeq = (window.__naraEscSeq || 0) + 1),
      (prevO.current = O)),
    bt = r || L < 920 || pe < 612,
    Pe = !Z && !bt,
    jt = Math.max(280, Math.floor(pe - 332)),
    He = Math.min(T, jt),
    Ee = (Ze) => D(Math.max(280, Math.min(Ze, jt))),
    lt = g === 2,
    Me = i.blocked ? "disconnected" : U,
    tt = () => {
      clearTimeout(Re.current),
        (De.current = !1),
        (Ge.current = null),
        N(""),
        ne(!1),
        Q(null),
        F(""),
        B(""),
        ce(""),
        E(!1),
        oe(!1),
        se("usage");
    },
    it = () => {
      const wasTeam = x;
      tt(),
        h(!1),
        H(!1),
        j(!1),
        y(-1),
        W(""),
        requestAnimationFrame(() =>
          (wasTeam ? teamBtnRef.current : Xe.current)?.focus({ preventScroll: !0 }),
        );
    },
    ft = () => {
      j(!1), N(""), h(!0);
    },
    At = () => (w ? N("") : x && p >= 0 ? y(-1) : O ? ne(!1) : it());
  React.useEffect(() => {
    const Ze = () => re(innerWidth);
    return (
      window.addEventListener("resize", Ze),
      () => {
        window.removeEventListener("resize", Ze), clearTimeout(Re.current);
      }
    );
  }, []),
    React.useEffect(() => {
      if (!d || !Ke.current) return;
      const Ze = Ke.current.parentElement,
        Ie = Ze.querySelector(".threadDock"),
        Ce = () => Be(Ze.clientWidth - ((Ie == null ? void 0 : Ie.offsetWidth) || 0)),
        Je = new ResizeObserver(Ce);
      return (
        Je.observe(Ze),
        Ie && Je.observe(Ie),
        Ce(),
        Ke.current.focus({ preventScroll: !0 }),
        () => Je.disconnect()
      );
    }, [d]),
    React.useEffect(() => {
      i.blocked ? (tt(), W("disconnected")) : U === "disconnected" && l !== "mirrorLost" && W("");
    }, [i.blocked]),
    React.useEffect(() => {
      if (!x) return;
      const Ze = document.querySelector('.mirTeam button[aria-label="진행 상황 닫기"]');
      Ze?.focus({ preventScroll: !0 });
    }, [x]),
    React.useEffect(() => {
      if (!d && !x) return;
      const Ze = (Ie) => {
        const jumpOpen = Boolean(document.querySelector(".jumpIndex")),
          jumpSeq = Number(window.__naraJumpSeq || 0),
          mirOverlaySeq = Math.max(w ? mirMenuSeq.current : 0, O ? mirInputSeq.current : 0),
          mirTop = x || (d && !Pe) || !jumpOpen || mirOverlaySeq > jumpSeq;
        Ie.key === "Escape" && mirTop && (Ie.stopImmediatePropagation(), Ie.preventDefault(), At());
      };
      return (
        document.addEventListener("keydown", Ze, !0),
        () => document.removeEventListener("keydown", Ze, !0)
      );
    }),
    React.useEffect(() => {
      if (!d) return;
      const Ze = (Ie) => {
        Object.hasOwn(rv, Ie.detail) && ze(Ie.detail);
      };
      return (
        window.addEventListener("nara-mirror-state", Ze),
        () => window.removeEventListener("nara-mirror-state", Ze)
      );
    }, [d]),
    React.useEffect(() => {
      if (!w) return;
      const Ze = Ke.current,
        Ie = Ze.querySelector(".mirMenu button:not(:disabled)");
      return (
        Ie == null || Ie.focus({ preventScroll: !0 }),
        () => {
          var Ce;
          return (Ce = Ze.querySelector(
            w === "devices" ? ".mirName" : '[data-testid="live-surface-more"]',
          )) == null
            ? void 0
            : Ce.focus({ preventScroll: !0 });
        }
      );
    }, [w]);
  const Dt = (Ze) => {
      Ze !== g && (tt(), W(""), k(g), S(Ze)), N("");
    },
    Mt = () => {
      tt(), W("loading"), (Re.current = setTimeout(() => W(""), 550));
    },
    ze = (Ze) => {
      tt(), W(Ze);
    },
    st = (Ze) => {
      var Ie;
      De.current ||
        ((Ie = Ze == null ? void 0 : Ze.nativeEvent) != null && Ie.isComposing) ||
        Me ||
        !X.trim() ||
        (B(X), F(""), se("search"), ce("입력 완료"), ne(!1));
    },
    gt = (Ze) => {
      const Ie = Ze.currentTarget.getBoundingClientRect(),
        Ce = (Je, be) => Math.min(1, Math.max(0, Je / be));
      return [Ce(Ze.clientX - Ie.left, Ie.width), Ce(Ze.clientY - Ie.top, Ie.height)];
    },
    le = (Ze) => {
      const [Ie, Ce] = gt(Ze),
        Je = [Ie, Ce].map((ye) => ye.toFixed(2)).join(", ");
      if ((Q([Ie, Ce]), Ze.type === "pointerdown")) {
        (Ge.current = [Ie, Ce]), Ze.currentTarget.setPointerCapture(Ze.pointerId);
        return;
      }
      if (!Ge.current) return;
      const [be, kt] = Ge.current;
      (Ge.current = null),
        Math.hypot(Ie - be, Ce - kt) > 0.025
          ? (Ze.currentTarget.scrollBy(
              (be - Ie) * Ze.currentTarget.clientWidth,
              (kt - Ce) * Ze.currentTarget.clientHeight,
            ),
            ce("드래그 · " + Je))
          : ce("탭 · " + Je);
    },
    me = e.jsx("div", {
      className: "mirDock",
      children: e.jsxs("div", {
        children: [
          e.jsxs(NaraControls.Button, {
            ref: Xe,
            ...ar("chip"),
            "aria-label": "실행 화면 " + (3 - A.length) + "개 열기",
            "aria-expanded": d,
            onClick: d ? it : ft,
            children: [
              e.jsx(Yc, { size: 18 }),
              e.jsx("b", { children: 3 - A.length }),
              !r && e.jsx("span", { children: "실행 화면" }),
            ],
          }),
          e.jsxs(NaraControls.Button, {
            ref: teamBtnRef,
            "aria-label": "에이전트 진행 상황",
            onClick: () => {
              y(-1), j(!0);
            },
            children: [e.jsx(HI, { size: 17 }), "2 / 3"],
          }),
        ],
      }),
    }),
    et =
      x &&
      e.jsx("div", {
        className: "mirShade",
        onClick: it,
        children: e.jsxs("aside", {
          className: "mirTeam",
          role: "dialog",
          "aria-label": "에이전트 진행 상황",
          onClick: (Ze) => Ze.stopPropagation(),
          children: [
            e.jsxs("header", {
              children: [
                p >= 0 && e.jsx(ir, { label: "이전", icon: rr, click: () => y(-1) }),
                e.jsxs("div", {
                  children: [
                    e.jsx("h2", { children: "에이전트" }),
                    e.jsx("small", { children: "3개 중 2개 진행 중" }),
                  ],
                }),
                e.jsx(ir, { icon: or, label: "진행 상황 닫기", click: it }),
              ],
            }),
            KD.map(([Ze, Ie, Ce], Je) =>
              p >= 0 && p !== Je
                ? null
                : e.jsxs(
                    NaraControls.Button,
                    {
                      disabled: p === Je,
                      onClick: () => y(Je),
                      children: [
                        Je === 2 ? e.jsx(Tr, { size: 16 }) : e.jsx("i", {}),
                        e.jsxs("div", {
                          children: [Ze, e.jsxs("small", { children: [Ce, " · ", Ie] })],
                        }),
                        p !== Je && e.jsx(Bi, { size: 16 }),
                      ],
                    },
                    Ze,
                  ),
            ),
            p >= 0 &&
              e.jsx("p", {
                children: [
                  "저장한 대화에서 검색 시간을 재고 있어요.",
                  "작은 화면에서 메뉴를 끝까지 내리고 있어요.",
                  "검색 결과가 같은지 확인했어요.",
                ][p],
              }),
          ],
        }),
      }),
    at = (Ze, Ie, Ce, Je) => e.jsx(ir, { icon: Ze, label: Ie, click: Ce, id: Je, children: Ie }),
    It = e.jsx("div", {
      className: w === "devices" ? "mirMenu fromHead" : "mirMenu",
      "aria-label": "실행 화면 메뉴",
      children:
        w === "tools"
          ? e.jsxs(e.Fragment, {
              children: [
                v !== null &&
                  !A.includes(v) &&
                  at(rr, Xh[v] + "로 돌아가기", () => Dt(v), "switch-back"),
                at(zu, lt ? "페이지 새로고침" : "스트림 새로고침", Mt, "reload"),
                !Me &&
                  e.jsxs(e.Fragment, {
                    children: [
                      !lt &&
                        e.jsxs(e.Fragment, {
                          children: [
                            at(
                              wk,
                              "기기 회전",
                              () => {
                                oe(!q), Q(null), N("");
                              },
                              "rotate",
                            ),
                            at(
                              Mu,
                              "최근 앱",
                              () => {
                                se("recent"), N("");
                              },
                              "recents",
                            ),
                          ],
                        }),
                      at(Ck, "제어권 내려놓기", () => ze("readonly"), "control-toggle"),
                      at(L0, "도구 버전 확인", () => N("versions")),
                      !lt &&
                        e.jsx("div", {
                          className: "mirDanger",
                          children: at(Nk, "기기 전원 끄기", () => N("power"), "power-off"),
                        }),
                    ],
                  }),
              ],
            })
          : w === "versions"
            ? e.jsxs(e.Fragment, {
                children: [
                  e.jsx("strong", { children: "연결 도구 · 시안" }),
                  e.jsx("p", {
                    children: lt
                      ? "Chrome DevTools · 1.3"
                      : g === 0
                        ? "Android SDK · 36"
                        : "iOS Simulator · 18.5",
                  }),
                  at(rr, "돌아가기", () => N("tools")),
                ],
              })
            : w === "power"
              ? e.jsxs(e.Fragment, {
                  children: [
                    e.jsxs("strong", { children: [Xh[g], " 전원을 끌까요?"] }),
                    e.jsx("p", { children: "기기에서 실행 중인 앱도 닫혀요. 대화는 유지돼요." }),
                    e.jsx(NaraControls.Button, { onClick: () => N(""), children: "취소" }),
                    e.jsx(NaraControls.Button, {
                      className: "mirDanger",
                      onClick: () => {
                        z([...A, g]), Dt(g === 0 && !A.includes(1) ? 1 : 2), k(null);
                      },
                      children: "전원 끄기",
                    }),
                  ],
                })
              : e.jsxs(e.Fragment, {
                  children: [
                    e.jsx("strong", { children: "실행 화면" }),
                    Xh.map((Ze, Ie) =>
                      e.jsxs(
                        NaraControls.Button,
                        {
                          "aria-pressed": Ie === g,
                          disabled: A.includes(Ie),
                          onClick: () => Dt(Ie),
                          children: [
                            Ie === 2 ? e.jsx(aI, { size: 18 }) : e.jsx(Yc, { size: 18 }),
                            e.jsxs("div", {
                              children: [
                                e.jsx("span", { children: Ze }),
                                e.jsx("small", { children: A.includes(Ie) ? "전원 꺼짐" : VD[Ie] }),
                              ],
                            }),
                            Ie === g && e.jsx(Tr, { size: 16 }),
                          ],
                        },
                        Ze,
                      ),
                    ),
                  ],
                }),
    }),
    pt = e.jsxs("header", {
      className: "mirHead",
      children: [
        e.jsxs(NaraControls.Button, {
          className: "mirName",
          ...ar("switcher"),
          onClick: () => N(w === "devices" ? "" : "devices"),
          "aria-expanded": w === "devices",
          children: [e.jsx("span", { children: Xh[g] }), e.jsx(Er, { size: 15 })],
        }),
        !Me &&
          e.jsxs("div", {
            className: "mirConnection",
            ...ar("control-owner"),
            children: [
              e.jsx("i", {}),
              e.jsx("small", {
                role: "status",
                ...ar("text-status"),
                children: ie ? "캡처 예시" : ee || "내가 제어 중",
              }),
            ],
          }),
        e.jsx(ir, { label: "미러링 닫기", id: "close", icon: or, click: it }),
      ],
    }),
    St = e.jsxs("div", {
      className: "mirSample",
      children: [
        e.jsxs("div", {
          className: "mirBrand",
          children: [
            e.jsx("img", { src: appLogoSrc, width: "24", height: "24", alt: "" }),
            "Nara",
            e.jsx("span", { children: lt ? "웹" : g === 1 ? "iOS" : "Android" }),
          ],
        }),
        J === "usage"
          ? e.jsxs(e.Fragment, {
              children: [
                e.jsx("h2", { children: "사용량" }),
                e.jsx("div", {
                  className: "mirTabs",
                  children: ["한도", "토큰", "비용"].map((Ze, Ie) =>
                    e.jsx(
                      NaraControls.Button,
                      {
                        "aria-pressed": de === Ze || (!de && Ie === 1),
                        onClick: () => B(Ze),
                        children: Ze,
                      },
                      Ze,
                    ),
                  ),
                }),
                e.jsx("small", { children: "이번 주 · 전체 계정" }),
                e.jsx("h2", {
                  children:
                    de === "한도" ? "62% 남음" : de === "비용" ? "$12.80" : "1,015,727 토큰",
                }),
                e.jsx("div", {
                  className: "mirPlot",
                  children: [48, 81, 63, 70, 46, 92, 79].map((Ze, Ie) =>
                    e.jsx("div", { style: { height: Ze + "%" } }, Ie),
                  ),
                }),
                e.jsx("div", {
                  className: "mirDays",
                  children: ["월", "화", "수", "목", "금", "토", "일"].map((Ze) =>
                    e.jsx("span", { children: Ze }, Ze),
                  ),
                }),
                e.jsxs(NaraControls.Button, {
                  onClick: () => se("search"),
                  children: [e.jsx(fd, { size: 15 }), "대화 검색", e.jsx(Bi, { size: 16 })],
                }),
                ["개인", "업무", "연구"].map((Ze, Ie) =>
                  e.jsxs(
                    NaraControls.Button,
                    {
                      onClick: () => se(Ze),
                      children: [
                        Ze,
                        e.jsx("span", { children: ["Codex", "Claude", "Antigravity"][Ie] }),
                      ],
                    },
                    Ie,
                  ),
                ),
              ],
            })
          : e.jsxs(e.Fragment, {
              children: [
                e.jsx("h2", {
                  children: { home: "기기 홈", recent: "최근 앱", search: "대화 검색" }[J] || J,
                }),
                J === "search" &&
                  e.jsxs(NaraControls.Button, {
                    onClick: () => ne(!0),
                    children: [e.jsx(fd, { size: 17 }), de || "검색어를 입력하세요"],
                  }),
                e.jsxs(NaraControls.Button, {
                  onClick: () => {
                    se("usage"), B("");
                  },
                  children: [
                    e.jsx("img", { src: appLogoSrc, width: "24", alt: "" }),
                    "Nara · 사용량",
                    e.jsx(Cm, { size: 16 }),
                  ],
                }),
              ],
            }),
      ],
    }),
    Et =
      d &&
      e.jsxs("section", {
        tabIndex: -1,
        ref: Ke,
        className: "mirPanel" + (Pe ? "" : " mirFull") + (r ? " mirPhone" : ""),
        style: { "--panel-width": He + "px" },
        ...ar("dialog"),
        "aria-label": "실행 화면",
        children: [
          Pe &&
            e.jsx("div", {
              role: "separator",
              tabIndex: 0,
              className: "mirEdge",
              "aria-label": "실행 화면 너비",
              "aria-orientation": "vertical",
              "aria-valuemin": 280,
              "aria-valuemax": jt,
              "aria-valuenow": He,
              onKeyDown: (Ze) => {
                (Ze.key === "ArrowLeft" || Ze.key === "ArrowRight") &&
                  (Ze.preventDefault(), Ee(He + (Ze.key === "ArrowLeft" ? 24 : -24)));
              },
              onPointerDown: (Ze) => {
                (Le.current = [Ze.clientX, He]), Ze.currentTarget.setPointerCapture(Ze.pointerId);
              },
              onPointerMove: (Ze) => {
                Le.current && Ee(Le.current[1] + Le.current[0] - Ze.clientX);
              },
              onLostPointerCapture: () => (Le.current = null),
            }),
          pt,
          e.jsx("div", {
            className: "mirWell",
            inert: w ? !0 : void 0,
            children: Me
              ? e.jsx("div", {
                  className: "mirStatus",
                  role: "status",
                  ...ar(Me + "-notice"),
                  children: i.blocked
                    ? e.jsx(JD, { network: i })
                    : e.jsxs(e.Fragment, {
                        children: [
                          Me === "disconnected" ? e.jsx(Am, {}) : e.jsx(Qf, {}),
                          rv[Me],
                          Me !== "loading" &&
                            e.jsx(NaraControls.Button, {
                              ...ar("reconnect"),
                              onClick: Mt,
                              children: Me === "readonly" ? "제어권 요청" : "다시 연결",
                            }),
                        ],
                      }),
                })
              : e.jsxs("div", {
                  className: "mirFrame" + (q ? " landscape" : "") + (lt ? " browser" : ""),
                  ...ar("canvas"),
                  onPointerDown: (Ze) => {
                    Ze.target.closest("button") || le(Ze);
                  },
                  onPointerUp: le,
                  onPointerCancel: () => (Ge.current = null),
                  onWheel: () => ce("스크롤"),
                  children: [
                    lt &&
                      e.jsxs("div", {
                        className: "mirAddress",
                        children: [e.jsx(Qf, { size: 13 }), "localhost:5173"],
                      }),
                    St,
                    Y && e.jsx("i", { style: { left: Y[0] * 100 + "%", top: Y[1] * 100 + "%" } }),
                  ],
                }),
          }),
          !Me &&
            e.jsx(e.Fragment, {
              children:
                O &&
                e.jsxs(NaraControls.Form, {
                  className: "mirInput",
                  ...ar("text-bar"),
                  onSubmit: (Ze) => {
                    Ze.preventDefault(), st(Ze);
                  },
                  children: [
                    e.jsx(NaraControls.Input, {
                      autoFocus: !0,
                      ...ar("text-input"),
                      "aria-label": "기기로 보낼 글",
                      placeholder: "기기로 보낼 글",
                      onCompositionStart: () => (De.current = !0),
                      onCompositionEnd: () => (De.current = !1),
                      onKeyDown: (Ze) => {
                        Ze.key === "Enter" &&
                          (Ze.nativeEvent.isComposing || De.current) &&
                          Ze.preventDefault();
                      },
                      value: X,
                      onChange: (Ze) => F(Ze.target.value),
                    }),
                    e.jsx(ir, {
                      id: "text-send",
                      type: "submit",
                      icon: mx,
                      label: "글 보내기",
                      disabled: !X.trim(),
                    }),
                  ],
                }),
            }),
          e.jsxs("footer", {
            className: "mirFoot",
            role: "group",
            "aria-label": "실행 화면 조작",
            children: [
              !Me &&
                e.jsxs(e.Fragment, {
                  children: [
                    g === 0 &&
                      e.jsx(ir, {
                        id: "key-back",
                        label: "뒤로",
                        icon: rr,
                        click: () => {
                          se("usage"), N("");
                        },
                      }),
                    !lt &&
                      e.jsx(ir, {
                        label: "기기 홈",
                        icon: hk,
                        id: "key-home",
                        click: () => {
                          se("home"), N("");
                        },
                      }),
                    !lt && e.jsx("span", { className: "mirSplit" }),
                    e.jsx(ir, {
                      id: "text-toggle",
                      label: "글 입력",
                      "aria-pressed": O,
                      icon: Nm,
                      click: () => {
                        ne(!O), N("");
                      },
                    }),
                    e.jsx(ir, {
                      id: "capture",
                      label: "화면 캡처",
                      icon: lm,
                      click: () => {
                        N(""),
                          E(!0),
                          clearTimeout(Re.current),
                          (Re.current = setTimeout(() => E(!1), 1600));
                      },
                    }),
                    e.jsx("span", { className: "mirSplit" }),
                  ],
                }),
              !bt &&
                e.jsx(ir, {
                  label: Z ? "옆에 붙이기" : "크게 보기",
                  icon: Z ? Ik : yk,
                  click: () => {
                    N(""), H(!Z);
                  },
                }),
              e.jsx(ir, {
                label: "더보기",
                icon: S0,
                id: "more",
                "aria-expanded": !!w && w !== "devices",
                click: () => N(w && w !== "devices" ? "" : "tools"),
              }),
            ],
          }),
          w &&
            e.jsxs(e.Fragment, {
              children: [e.jsx("div", { className: "mirDismiss", onClick: () => N("") }), It],
            }),
        ],
      });
  return {
    trigger: me,
    panel: Et,
    team: et,
    open: d,
    agents: x,
    openView: ft,
    close: it,
    cover: (d && !Pe) || x,
    line: u && c ? c : void 0,
    desktop: Pe,
    protect: ze,
  };
}
function JD({ network: l }) {
  return e.jsxs(e.Fragment, {
    children: [
      e.jsx(Am, {}),
      "서버 연결이 끊겼어요",
      e.jsx(NaraControls.Button, {
        disabled: l.phase !== "lost",
        onClick: l.retry,
        children: l.phase === "lost" ? "다시 연결" : "연결 중…",
      }),
    ],
  });
}
