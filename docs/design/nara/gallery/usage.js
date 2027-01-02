const md = ["전체 컴퓨터", "이 Mac", "사무실 Mac"];
const G9 = ["var(--blue)", "var(--a5)", "var(--a4)", "var(--fg3)"];
const Yv = (l) => ["일", "월", "화", "수", "목", "금", "토"][new Date(2026, 11, l).getDay()];
const Y9 = [
  54, 86, 103, 92, 65, 28, 49, 165, 110, 82, 130, 93, 78, 76, 132, 156, 88, 114, 67, 32, 52, 148,
  93, 118, 62, 47, 89, 165, 128,
];
function tx(l, i, r) {
  if (r[7] == null) return null;
  const c = r[7],
    u = Y9[(l - 1 + c * 3 + i * 2) % 29] * (1 + Math.sin(l * (i + 1 + c)) * 0.15),
    d = Math.round(u * [2900, 1900, 1340, 510][i] * (c ? 0.64 : 1)),
    h = Math.round(d * (0.22 + 0.027 * (c + i))),
    x = Math.round(d * (0.07 + 0.01 * i));
  return [h, x, d - h - x, d, Math.round(d * [3e-6, 9e-6, 2e-6, 4e-6][i] * 100)];
}
const Wv = (l) =>
  l.some(Boolean)
    ? l.filter(Boolean).reduce((i, r) => r.map((c, u) => c + i[u]), [0, 0, 0, 0, 0])
    : null;
function UsageLimitsView({
  cost: l,
  groups: i,
  by: r,
  drill: c,
  values: u,
  day: d,
  D: h,
  range: x,
  R: j,
  end: p,
  E: y,
}) {
  var se;
  const g = x === 1 ? 1 : x === 2 ? 29 : x === 3 ? 28 : Math.max(1, p - 6),
    S = i.flatMap((X, F) => X.map((de) => ({ i: F, row: de }))),
    v = (X) => Wv(S.map(({ i: F, row: de }) => tx(X, F, de))),
    k = l ? 4 : 3,
    A = (X) => {
      var F;
      return ((F = v(X)) == null ? void 0 : F[k]) ?? 0;
    },
    z = (X) => (X == null ? "미확인" : l ? "$" + (X / 100).toFixed(2) : formatNumber(X)),
    w = Array.from({ length: p - g + 1 }, (X, F) => F + g),
    N = Math.max(...w.map(A), 1),
    T = v(d),
    D = A(d),
    Z = T == null ? void 0 : T[0],
    H = T == null ? void 0 : T[1],
    U = d > 1 ? A(d - 1) : null,
    W = U ? Math.round((D / U - 1) * 100) : 0,
    q = r
      ? S.map(({ i: X, row: F }) => ({
          i: X,
          name: F[0],
          row: F,
          info: Qa(u, X),
          data: tx(d, X, F),
        }))
      : i.flatMap((X, F) =>
          X.length
            ? [
                {
                  i: F,
                  name: Qa(u, F),
                  info: "계정 " + X.length + "개",
                  data: Wv(X.map((de) => tx(d, F, de))),
                },
              ]
            : [],
        ),
    oe = S.some(({ i: X, row: F }) => !tx(d, X, F));
  function J(X) {
    let F = Math.min(29, Math.max(1, d + X));
    h(F), (F < g || F > p) && y(F > p ? Math.min(29, p + 7) : Math.max(7, g - 1));
  }
  return e.jsxs("div", {
    className: "report",
    children: [
      e.jsxs("div", {
        className: "between headStat",
        children: [
          e.jsxs("div", {
            className: "line",
            children: [
              e.jsx(Button, {
                icon: dr,
                title: "이전 날짜",
                disabled: d === 1 || (x > 1 && d === g),
                onClick: () => J(-1),
              }),
              e.jsxs("b", { children: ["12월 ", d, "일 (", Yv(d), ")"] }),
              e.jsx(Button, {
                icon: Bi,
                title: "다음 날짜",
                disabled: d === 29,
                onClick: () => J(1),
              }),
              d !== 29 &&
                e.jsx(Button, {
                  onClick: () => {
                    h(29), y(29);
                  },
                  children: "오늘",
                }),
            ],
          }),
          e.jsx(SegmentControl, {
            labels: ["오늘", "이번 주", "7일", "이번 달"],
            active: [2, 3, 0, 1].indexOf(x),
            set: (X) => {
              const F = [2, 3, 0, 1][X];
              j(F), F > 1 && h(29), y(F || d >= 23 ? 29 : Math.max(7, d));
            },
          }),
        ],
      }),
      T
        ? e.jsxs(e.Fragment, {
            children: [
              e.jsxs("div", {
                className: "total",
                children: [
                  e.jsx("strong", { children: z(D) }),
                  !l && e.jsx("b", { children: "토큰" }),
                  U > 0 &&
                    e.jsxs("small", {
                      children: [
                        "전날보다 ",
                        Math.abs(W),
                        "% ",
                        W > 0 ? "증가" : W < 0 ? "감소" : "변동 없음",
                      ],
                    }),
                ],
              }),
              e.jsx("div", {
                className: joinClasses("bars", x === 1 && "monthly"),
                "aria-label": "일별 사용량",
                children: w.map((X) =>
                  e.jsxs(
                    NaraControls.Button,
                    {
                      title: "12월 " + X + "일 · " + z(A(X)) + (l ? "" : " 토큰"),
                      "aria-pressed": X === d,
                      onClick: () => h(X),
                      children: [
                        e.jsx("span", { style: { height: Math.max(3, (A(X) * 95) / N) + "px" } }),
                        e.jsx("small", {
                          children:
                            x === 1
                              ? X % 5 === 0 || X === 1 || X === 29
                                ? X
                                : ""
                              : X === 29
                                ? "오늘"
                                : X + " " + Yv(X),
                        }),
                      ],
                    },
                    X,
                  ),
                ),
              }),
              !l &&
                e.jsx("div", {
                  className: "parts",
                  children: [Z, H, D - Z - H].map((X, F) =>
                    e.jsxs(
                      "div",
                      {
                        children: [
                          e.jsx("small", { children: ["입력", "출력", "캐시"][F] }),
                          e.jsx("b", { children: formatNumber(X) }),
                        ],
                      },
                      F,
                    ),
                  ),
                }),
              oe && e.jsx("small", { children: "사용 기록이 확인된 계정만 합산했어요." }),
            ],
          })
        : e.jsxs("p", {
            className: "empty",
            children: ["선택한 계정의 ", l ? "비용" : "토큰 사용량", "을 아직 확인할 수 없어요."],
          }),
      e.jsxs("div", {
        className: "between subhead",
        children: [
          e.jsxs("h3", { children: [r ? "계정별" : "프로바이더별", " ", l ? "비용" : "토큰"] }),
          e.jsxs("small", { children: ["12월 ", d, "일"] }),
        ],
      }),
      e.jsxs("div", {
        className: joinClasses("dailyTable", l && "money"),
        children: [
          e.jsxs("div", {
            className: "stathead",
            children: [
              e.jsx("span", { children: r ? "계정" : "프로바이더" }),
              !l &&
                e.jsxs(e.Fragment, {
                  children: [
                    e.jsx("span", { children: "입력" }),
                    e.jsx("span", { children: "출력" }),
                    e.jsx("span", { children: "캐시" }),
                  ],
                }),
              e.jsx("span", { children: "합계" }),
            ],
          }),
          q
            .sort((X, F) => {
              var de, B;
              return (
                (((de = F.data) == null ? void 0 : de[k]) ?? -1) -
                (((B = X.data) == null ? void 0 : B[k]) ?? -1)
              );
            })
            .map(({ i: X, name: F, info: de, row: B, data: Y }) =>
              e.jsxs(
                NaraControls.Button,
                {
                  type: "button",
                  className: "statrow",
                  onClick: () => c(X, B),
                  children: [
                    e.jsxs("span", {
                      className: "line",
                      children: [
                        e.jsx(ProviderLogo, { i: X, n: 19 }),
                        e.jsxs("span", {
                          className: "grow",
                          children: [e.jsx("b", { children: F }), e.jsx("small", { children: de })],
                        }),
                      ],
                    }),
                    !l &&
                      [0, 1, 2].map((Q) =>
                        e.jsx(
                          "span",
                          { className: "col", children: Y ? formatNumber(Y[Q]) : "—" },
                          Q,
                        ),
                      ),
                    e.jsx("b", { children: z(Y == null ? void 0 : Y[k]) }),
                    !l &&
                      e.jsx("small", {
                        className: "compactstats",
                        children: Y
                          ? "입력 " +
                            formatNumber(Y[0]) +
                            "  ·  출력 " +
                            formatNumber(Y[1]) +
                            "  ·  캐시 " +
                            formatNumber(Y[2])
                          : "기록 미확인",
                      }),
                  ],
                },
                X + "/" + ((B == null ? void 0 : B[6]) || ""),
              ),
            ),
        ],
      }),
      !!r &&
        q.length === 1 &&
        q[0].data &&
        e.jsxs("div", {
          className: "modelrow",
          children: [
            e.jsx("small", { children: "모델" }),
            e.jsx("span", { children: (se = providerModels[q[0].i]) == null ? void 0 : se[0] }),
            e.jsx("span", { className: "grow" }),
            e.jsx("small", { children: md[q[0].row[5] + 1] }),
          ],
        }),
    ],
  });
}
function UsageTrack({ remaining, time, limit, color, label }) {
  return e.jsxs("span", {
    className: "track", role: "img", "aria-label": label || "한도 " + remaining + "% 남음",
    children: [
      e.jsx("i", { style: { width: remaining + "%", background: remaining <= limit ? "var(--amb)" : color || "var(--blue)" } }),
      time != null && e.jsx("span", { className: "pace", style: { left: time + "%" }, title: "초기화까지 남은 시간 " + Math.round(time) + "%" }),
    ],
  });
}
function UsageReportView({ mobile: l, groups: i, threshold: r = 20, values: c, by: u }) {
  const [d, h] = React.useState(null),
    x = (c.aux || []).filter(([, p, y]) => {
      var g;
      return (g = i[p]) == null ? void 0 : g.some((S) => S[6] === y);
    }),
    j = i.flatMap((p, y) =>
      p.length ? (u ? p.map((g) => ({ i: y, rows: [g] })) : [{ i: y, rows: p }]) : [],
    );
  return (
    u && j.sort((p, y) => (p.rows[0][2] ?? 101) - (y.rows[0][2] ?? 101)),
    e.jsxs(e.Fragment, {
      children: [
        !j.length &&
          e.jsx("p", { className: "empty", children: "선택한 조건에 맞는 계정이 없어요." }),
        e.jsxs("div", {
          className: "quotagrid",
          children: [
            j.map(({ i: p, rows: y }) =>
              e.jsxs(
                "section",
                {
                  children: [
                    e.jsxs("div", {
                      className: "line",
                      children: [
                        e.jsx(ProviderLogo, { i: p, n: 21 }),
                        e.jsx("h3", { children: u ? y[0][0] : Qa(c, p) }),
                        e.jsx("span", { className: "grow" }),
                        e.jsx("small", { children: u ? Qa(c, p) : "계정 " + y.length + "개" }),
                      ],
                    }),
                    y.map(([g, S, v, k, A, z, w], N) => {
                      let T = p + "-" + w;
                      if (y[N][10]) return e.jsx(UsageTime.Row, {
                        name: u ? S : g, first: !N, provider: Qa(c, p) + " · " + md[z + 1], windows: y[N][10], limit: r,
                      }, T);
                      const D = y[N][9],
                        Z =
                          (D == null ? void 0 : D.windowMinutes) > 0 &&
                          (D == null ? void 0 : D.resetsAt) != null &&
                          D.observedAt != null
                            ? Math.max(
                                0,
                                Math.min(
                                  100,
                                  (100 * (D.resetsAt - D.observedAt)) / D.windowMinutes,
                                ),
                              )
                            : null,
                        H = u || !N || d === T;
                      return e.jsxs(
                        NaraControls.Button,
                        {
                          className: "quota",
                          "aria-expanded": H && ((!u && N > 0) || d === T),
                          onClick: () => h(T === d ? null : T),
                          children: [
                            e.jsxs("div", {
                              className: "between",
                              children: [
                                e.jsxs("b", {
                                  children: [u ? S : g, e.jsxs("small", { children: [" · ", k] })],
                                }),
                                e.jsx(UsageStatus.Balance, { remaining: v, limit: r }),
                              ],
                            }),
                            v != null &&
                              H &&
                              e.jsxs(e.Fragment, {
                                children: [
                                  e.jsx(UsageTrack, { remaining: v, limit: r, time: Z, color: G9[p] }),
                                  e.jsxs("small", {
                                    children: [
                                      Z != null &&
                                        e.jsxs(e.Fragment, {
                                          children: [
                                            v > Z + 10
                                              ? "여유 있음"
                                              : v < Z - 10
                                                ? "빠른 소진"
                                                : "적정 속도",
                                            " · ",
                                          ],
                                        }),
                                      A,
                                      A.includes("내일") ? "" : " 뒤",
                                      " 초기화",
                                    ],
                                  }),
                                ],
                              }),
                            d === T &&
                              e.jsxs("small", {
                                className: "hint",
                                children: [w, " · ", md[z + 1], " · ", S],
                              }),
                          ],
                        },
                        T,
                      );
                    }),
                  ],
                },
                p + "/" + y[0][6],
              ),
            ),
            x.map(([p, y, g]) =>
              e.jsxs(
                "section",
                {
                  children: [
                    e.jsx("h3", { children: p }),
                    e.jsxs("small", { children: [Qa(c, y), " · ", g] }),
                    e.jsx("p", { children: "한도 미확인" }),
                  ],
                },
                p,
              ),
            ),
          ],
        }),
      ],
    })
  );
}
const Du = [
  "staleUsage",
  "dropUsage",
  "accountDaily",
  "byAccount",
  "byProvider",
  "byLimits",
  "byCost",
  "tokens",
  "cost",
  "limits",
  "warning",
];
function UsageModal({
  onBudget: l,
  network: i,
  mobile: r = !1,
  filterOpen: c,
  filters: u,
  dismiss: d,
  tab: h,
  setTab: x,
  accounts: j,
  values: p = {},
  threshold: y = 20,
}) {
  var O;
  const [g, S] = React.useState(currentScreen === "staleUsage"),
    v =
      g &&
      !i.blocked &&
      e.jsxs("div", {
        role: "status",
        className: "netline cached",
        children: [
          e.jsx(zu, { size: 15 }),
          e.jsx("span", { className: "netlabel", children: "갱신 실패" }),
          e.jsx("time", { children: "13:20 기준" }),
          e.jsx(Button, { onClick: () => S(!1), children: "새로고침" }),
        ],
      }),
    [k, A] = React.useState(currentScreen === "accountDaily" ? 3 : 0),
    [z, w] = React.useState(0),
    [N, T] = React.useState(!1),
    [D, Z] = React.useState(currentScreen === "accountDaily" ? "2/work@example.com" : ""),
    [H, U] = React.useState(
      UsageTime.byAccount || ["dropUsage", "byAccount", "byCost", "accountDaily", "byLimits"].includes(currentScreen)
        ? 1
        : 0,
    ),
    [W, q] = React.useState(0),
    [oe, J] = React.useState(29),
    [se, X] = React.useState(29),
    F = e.jsx(Button, {
      hidden: g,
      disabled: i.blocked || N,
      title: N ? "방금 확인" : "다시 확인",
      icon: N ? Tr : zu,
      size: 16,
      onClick: () => {
        T(!0), setTimeout(() => T(!1), 1400);
      },
    }),
    de = (ne, ie) =>
      (h !== 0 || !p["hideUsage" + ie]) && (!z || z === ne[5] + 1) && (!k || ie === k - 1),
    B = j.flatMap((ne, ie) =>
      ne
        .filter((E) => de(E, ie))
        .map((E) => [ie + "/" + E[6], (k ? "" : Qa(p, ie) + " · ") + E[0]]),
    ),
    Y = j.map((ne, ie) => ne.filter((E) => de(E, ie) && (!D || D === ie + "/" + E[6])));
  function Q(ne, ie) {
    A(ne + 1), Z(ie ? ne + "/" + ie[6] : ""), U(1);
  }
  const ee = e.jsx(SegmentControl, {
      labels: ["프로바이더별", "계정별"],
      active: H,
      set: (ne) => {
        U(ne), Z("");
      },
    }),
    ce = e.jsx(
      "div",
      {
        className: joinClasses("usagecontent", UsageTime.active && "nut-shell"),
        children:
          h === 0
            ? e.jsx(UsageReportView, { mobile: r, groups: Y, threshold: y, values: p, by: H })
            : e.jsx(UsageLimitsView, {
                groups: Y,
                by: H,
                drill: Q,
                values: p,
                day: oe,
                D: J,
                range: W,
                R: q,
                end: se,
                E: X,
                cost: h === 2,
              }),
      },
      h + "/" + H + "/" + k + "/" + D,
    );
  return r
    ? e.jsxs("div", {
        className: "usage mobileUsage",
        children: [
          v,
          e.jsx("div", {
            className: "metricSwitch",
            children: e.jsx(SegmentControl, {
              labels: ["한도", "토큰", "비용"],
              active: h,
              set: x,
            }),
          }),
          e.jsxs("div", {
            className: "useScroll",
            children: [
              e.jsxs("div", {
                className: "usageMode",
                children: [
                  ee,
                  F,
                  (k > 0 || z > 0 || D) &&
                    e.jsx(Button, {
                      title: "필터 해제",
                      icon: or,
                      size: 14,
                      onClick: () => {
                        A(0), w(0), Z("");
                      },
                      children: e.jsx("span", {
                        className: "cut",
                        children: D
                          ? (O = B.find((ne) => ne[0] === D)) == null
                            ? void 0
                            : O[1]
                          : k
                            ? Qa(p, k - 1)
                            : md[z],
                      }),
                    }),
                ],
              }),
              c &&
                e.jsxs("div", {
                  className: "mobileFilter",
                  children: [
                    e.jsx(SettingRow, {
                      title: "프로바이더",
                      children: e.jsx(SelectField, {
                        list: ["전체 프로바이더", ...Mo(p)],
                        index: k,
                        set: (ne) => {
                          A(ne), Z("");
                        },
                        label: "프로바이더",
                      }),
                    }),
                    !!H &&
                      e.jsx(SettingRow, {
                        title: "계정",
                        children: e.jsx(SelectField, {
                          label: "계정",
                          list: ["전체 계정", ...B.map((ne) => ne[1])],
                          index: B.findIndex((ne) => ne[0] === D) + 1,
                          set: (ne) => Z(ne ? B[ne - 1][0] : ""),
                        }),
                      }),
                    e.jsx(SettingRow, {
                      title: "컴퓨터",
                      children: e.jsx(SelectField, {
                        list: md,
                        index: z,
                        set: (ne) => {
                          w(ne), Z("");
                        },
                        label: "컴퓨터",
                      }),
                    }),
                    e.jsxs("div", {
                      className: "between",
                      children: [
                        e.jsx(Button, {
                          onClick: () => {
                            Z(""), A(0), w(0);
                          },
                          children: "초기화",
                        }),
                        e.jsx(Button, { onClick: () => u(!1), children: "완료" }),
                      ],
                    }),
                  ],
                }),
              ce,
              l &&
                e.jsx(SettingRow, { title: "한도와 경고", sub: "예산 관리", icon: Sm, onClick: l }),
            ],
          }),
        ],
      })
    : e.jsxs(ModalDialog, {
        dismiss: d,
        label: "사용량",
        cls: "usage",
        children: [
          e.jsxs("div", {
            className: "modalhead",
            children: [
              e.jsx("h2", { children: "사용량" }),
              e.jsx(SegmentControl, { labels: ["한도", "토큰", "비용"], active: h, set: x }),
              e.jsx("span", { className: "grow" }),
              CloseButton(d, "사용량 닫기"),
            ],
          }),
          e.jsx(NetworkBanner, { network: i, cached: !0 }),
          v,
          e.jsxs("div", {
            className: "filter",
            children: [
              ee,
              e.jsx(SelectField, {
                list: ["전체 프로바이더", ...Mo(p)],
                index: k,
                set: (ne) => {
                  A(ne), Z("");
                },
                label: "프로바이더",
              }),
              !!H &&
                e.jsx(SelectField, {
                  label: "계정",
                  list: ["전체 계정", ...B.map((ne) => ne[1])],
                  index: B.findIndex((ne) => ne[0] === D) + 1,
                  set: (ne) => Z(ne ? B[ne - 1][0] : ""),
                }),
              e.jsx(SelectField, {
                list: md,
                index: z,
                set: (ne) => {
                  w(ne), Z("");
                },
                label: "컴퓨터",
              }),
              e.jsx("span", { className: "grow" }),
              F,
            ],
          }),
          ce,
        ],
      });
}
