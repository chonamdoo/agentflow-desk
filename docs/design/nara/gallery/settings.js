const fm = {
  dropLogin: "waiting",
  claudeLogin: "ready",
  deviceLogin: "ready",
  terminalLogin: "ready",
  apiDemo: "ready",
  add: "ready",
  loginWait: "waiting",
  verified: "verified",
  loginFailed: "failed",
  expired: "expired",
  duplicate: "duplicate",
};
const h1 = "studio@example.com";
function x1(l, i = "ready") {
  return {
    provider: l,
    phase: i,
    method: currentScreen === "apiDemo" ? "api" : void 0,
    alias: "",
    email: i === "duplicate" ? "personal@example.com" : h1,
  };
}
const jx = {
  dropSettings: 0,
  dropLogin: 1,
  launch: 0,
  envDemo: 0,
  launchGrok: 3,
  customMulti: 4,
  catalog: "catalog",
  manualProvider: "catalog",
  shared: "shared",
  modelList: 0,
  providerAdvanced: 0,
  agyMulti: 2,
  grokMulti: 3,
  claudeLogin: 1,
  terminalLogin: 3,
  apiDemo: 3,
  unlinked: 3,
  providerCreated: 4,
  verified: 0,
  deviceLogin: 0,
  loginWait: 0,
};
function U9(l, i, r = 0, c = 0) {
  return (
    l["scope" + i + "/" + (r + 1) + "/" + (c + 1)] ??
    l["scope" + i + "/" + (r + 1) + "/0"] ??
    l["scope" + i + "/0/" + (c + 1)] ??
    null
  );
}
function j1(l, i, r, c, u) {
  var x;
  const d = U9(l, r, c, u),
    h = ((x = i[r]) == null ? void 0 : x.findIndex((j) => j[6] === d)) ?? -1;
  return h >= 0 ? h : l["default" + r] || 0;
}
const Fv = ["code", "browser", "terminal", "terminal"];
const p1 = ["", "var(--blue)", "var(--green)", "var(--amb)", "var(--red)"];
const Q9 = ["OpenCode", "GitHub Copilot", "Pi", "Kiro", "Amp", "Cline", "Auggie CLI", "Bob"];
const m1 = () =>
  initialQuotas.map((l, i) =>
    l.map((r, c) => [
      ...r,
      c ? "work@example.com" : "personal@example.com",
      c,
      c + 1,
      i === 0 && !c ? { windowMinutes: 300, resetsAt: 102, observedAt: 0 } : null,
    ]),
  );
const Qa = (l, i) => {
  var r;
  return (
    l["alias" + i] ||
    providerNames[i] ||
    ((r = l.extras) == null ? void 0 : r[i - 4]) ||
    "추가한 프로바이더"
  );
};
const b1 = (l, i) => [...(providerModels[i] || []), ...(l["custom" + i] || [])];
const Mo = (l) => [...providerNames, ...(l.extras || [])].map((i, r) => Qa(l, r));
const bd = (l, i) =>
  l["off" + i] ? [] : b1(l, i).filter((r) => !(l["hidden" + i] || []).includes(r));
function g1({ index: l, set: i }) {
  return e.jsx("div", {
    className: "hues",
    children: p1.map((r, c) =>
      e.jsx(
        NaraControls.Button,
        {
          type: "button",
          "aria-pressed": l === c,
          "aria-label": ["기본색", "파랑", "초록", "주황", "빨강"][c],
          style: { "--hue": r || "var(--fg3)" },
          onClick: () => i(c),
          children: l === c && e.jsx(Tr, { size: 13 }),
        },
        c,
      ),
    ),
  });
}
function V9({ values: l, add: i, change: r }) {
  const [c, u] = React.useState(""),
    [d, h] = React.useState(currentScreen === "manualProvider" ? "직접 등록" : ""),
    [x, j] = React.useState(""),
    [p, y] = React.useState(0),
    [g, S] = React.useState(""),
    v = [...providerNames, ...(l.extras || [])],
    k = [...new Set([...v, ...Q9])].filter((N) => N.toLowerCase().includes(c.trim().toLowerCase())),
    A = d === "직접 등록",
    z = Mo(l).some((N) => N.toLowerCase() === x.trim().toLowerCase()),
    w = (N) => {
      const T = v.indexOf(N);
      if (T >= 0) return r(T);
      h(N), j(N === "직접 등록" ? "" : N), y(0), S("");
    };
  return d
    ? e.jsxs(e.Fragment, {
        children: [
          e.jsxs("div", {
            className: "line",
            children: [
              e.jsx(Button, { title: "목록으로 돌아가기", icon: rr, onClick: () => h("") }),
              e.jsx("h2", { children: d }),
            ],
          }),
          e.jsxs("div", {
            className: "editor form",
            children: [
              e.jsxs(NaraControls.Label, {
                children: [
                  "표시 이름",
                  e.jsx(NaraControls.Input, {
                    placeholder: "프로바이더 이름",
                    value: x,
                    onChange: (N) => j(N.target.value),
                    maxLength: 28,
                  }),
                ],
              }),
              z && e.jsx("p", { children: "이미 쓰는 이름이에요." }),
              e.jsxs("div", {
                className: "between",
                children: ["구분 색상", e.jsx(g1, { index: p, set: y })],
              }),
              e.jsxs("details", {
                open: A,
                children: [
                  e.jsxs("summary", { children: [e.jsx(Bi, { size: 15 }), "실행 설정"] }),
                  e.jsxs(NaraControls.Label, {
                    children: [
                      "실행 파일",
                      e.jsx(NaraControls.Input, {
                        value: g,
                        placeholder: A ? "실행 파일 경로" : "자동 감지",
                        onChange: (N) => S(N.target.value),
                      }),
                    ],
                  }),
                ],
              }),
              e.jsxs("div", {
                className: "line",
                children: [
                  e.jsx(Button, { onClick: () => h(""), children: "취소" }),
                  e.jsx(Button, {
                    className: "primary",
                    disabled: z || !x.trim() || (A && !g.trim()),
                    onClick: () => i(A ? x.trim() : d, x.trim(), p, g),
                    children: "등록",
                  }),
                ],
              }),
            ],
          }),
        ],
      })
    : e.jsxs(e.Fragment, {
        children: [
          e.jsxs("div", {
            className: "between",
            children: [
              e.jsx("h2", { children: "프로바이더 추가" }),
              e.jsx(Button, {
                onClick: () => w("직접 등록"),
                className: "soft",
                children: "직접 등록",
              }),
            ],
          }),
          e.jsx("div", {
            className: "finder",
            children: e.jsx(SearchInput, { value: c, set: u, hint: "프로바이더 검색" }),
          }),
          k.length === 0 && e.jsx("small", { children: "목록에 없으면 직접 등록하세요." }),
          ["추가 가능", "등록됨"].map((N, T) => {
            const D = k.filter((Z) => v.includes(Z) === !!T);
            return D.length
              ? e.jsx(
                  ReactDefault.Fragment,
                  {
                    children: SettingsSection(
                      N,
                      D.map((Z) => {
                        const H = v.indexOf(Z);
                        return e.jsx(
                          SettingRow,
                          {
                            title: H < 0 ? Z : Qa(l, H),
                            art:
                              H >= 0
                                ? e.jsx(ProviderLogo, { i: H, n: 19 })
                                : e.jsx(Mm, { size: 18 }),
                            onClick: () => w(Z),
                            children: H >= 0 ? "관리" : "선택",
                          },
                          Z,
                        );
                      }),
                    ),
                  },
                  N,
                )
              : null;
          }),
        ],
      });
}
function K9({ p: l, values: i, set: r, linked: c }) {
  const [u, d] = React.useState(""),
    [h, x] = React.useState(!1),
    [j, p] = React.useState(""),
    y = b1(i, l),
    g = i["hidden" + l] || [],
    S = i["custom" + l] || [],
    v = y.filter((w) => w.toLowerCase().includes(u.trim().toLowerCase())),
    k = (w) => r("hidden" + l, w),
    A = (w, N) => k(N ? g.filter((T) => w !== T) : [...g, w]),
    z = v.every((w) => !g.includes(w));
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs("div", {
        className: "between",
        children: [
          e.jsx("small", {
            children: c
              ? y.filter((w) => !g.includes(w)).length + "개 표시 · 전체 " + y.length + "개"
              : "로그인하면 모델을 확인할 수 있어요.",
          }),
          e.jsx(Button, {
            className: "soft",
            icon: Sa,
            size: 15,
            onClick: () => x(!h),
            children: "모델 추가",
          }),
        ],
      }),
      h &&
        e.jsxs("div", {
          className: "editor form",
          children: [
            e.jsxs(NaraControls.Label, {
              children: [
                "모델 ID",
                e.jsx(NaraControls.Input, {
                  value: j,
                  onChange: (w) => p(w.target.value),
                  placeholder: "모델 이름 또는 ID",
                  maxLength: 50,
                }),
              ],
            }),
            e.jsxs("div", {
              className: "line",
              children: [
                e.jsx(Button, { onClick: () => x(!1), children: "취소" }),
                e.jsx(Button, {
                  className: "primary",
                  disabled: !j.trim() || y.some((w) => w.toLowerCase() === j.trim().toLowerCase()),
                  onClick: () => {
                    r("custom" + l, [...S, j.trim()]), A(j.trim(), !0), x(!1), d(""), p("");
                  },
                  children: "추가",
                }),
              ],
            }),
          ],
        }),
      y.length > 0 &&
        e.jsxs(e.Fragment, {
          children: [
            e.jsxs("div", {
              className: "line finder",
              children: [
                e.jsx(SearchInput, { hint: "모델 검색", value: u, set: d }),
                e.jsxs(Button, {
                  disabled: !v.length,
                  onClick: () =>
                    k(z ? [...new Set([...g, ...v])] : g.filter((w) => !v.includes(w))),
                  children: [u ? "결과" : "전체", " ", z ? "숨기기" : "표시"],
                }),
              ],
            }),
            e.jsxs("div", {
              className: "accountrows",
              children: [
                !v.length && e.jsx("p", { children: "일치하는 모델이 없어요." }),
                v.map((w) =>
                  e.jsx(
                    "div",
                    {
                      children: e.jsxs(SettingRow, {
                        title: w,
                        sub: S.includes(w) ? "직접 추가" : null,
                        children: [
                          S.includes(w) &&
                            e.jsx(Button, {
                              icon: or,
                              title: w + " 삭제",
                              onClick: () => {
                                r(
                                  "custom" + l,
                                  S.filter((N) => N !== w),
                                ),
                                  A(w, !0);
                              },
                            }),
                          e.jsx(ToggleSwitch, {
                            label: w + " 표시",
                            on: !g.includes(w),
                            update: (N) => A(w, N),
                          }),
                        ],
                      }),
                    },
                    w,
                  ),
                ),
              ],
            }),
          ],
        }),
    ],
  });
}
function J9({ p: l, values: i, set: r, accounts: c }) {
  var v;
  const u = (k) => i[k + l],
    d = (k, A) => r(k + l, A),
    [h, x] = React.useState(0),
    [j, p] = React.useState(0),
    y = "scope" + l + "/" + h + "/" + j,
    [g, S] = React.useState(!1);
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs("div", {
        className: "rule prefrows",
        children: [
          e.jsx(SettingRow, {
            title: "프로바이더 사용",
            children: e.jsx(ToggleSwitch, {
              label: "프로바이더 사용",
              on: !u("off"),
              update: (k) => d("off", !k),
            }),
          }),
          e.jsx(SettingRow, {
            title: "사용량에 표시",
            sub: "한도 목록과 알림에 반영해요.",
            children: e.jsx(ToggleSwitch, {
              label: "사용량에 표시",
              on: !u("hideUsage"),
              update: (k) => d("hideUsage", !k),
            }),
          }),
          e.jsx(SettingRow, {
            title: "연결 상태",
            sub: c.length ? (g ? "방금 확인" : "자동 확인 중") : "로그인 필요",
            children: e.jsx(Button, {
              className: "soft",
              disabled: !c.length,
              onClick: () => S(!0),
              children: "다시 확인",
            }),
          }),
        ],
      }),
      e.jsxs("div", {
        className: "editor form",
        children: [
          e.jsxs(NaraControls.Label, {
            children: [
              "표시 이름",
              e.jsx(NaraControls.Input, {
                maxLength: 28,
                placeholder: providerNames[l] || ((v = i.extras) == null ? void 0 : v[l - 4]),
                value: u("alias") ?? "",
                onChange: (k) => d("alias", k.target.value),
              }),
            ],
          }),
          e.jsxs("div", {
            className: "between",
            children: [
              "구분 색상",
              e.jsx(g1, { index: u("color") || 0, set: (k) => d("color", k) }),
            ],
          }),
        ],
      }),
      c.length > 0 &&
        SettingsSection(
          "기본 계정 적용 범위",
          e.jsxs("div", {
            className: "accountrows scoped",
            children: [
              e.jsx(SettingRow, {
                title: "프로젝트",
                children: e.jsx(SelectField, {
                  list: ["전체 프로젝트", ...defaultProjects],
                  label: "적용 프로젝트",
                  index: h,
                  set: x,
                }),
              }),
              e.jsx(SettingRow, {
                title: "컴퓨터",
                children: e.jsx(SelectField, { list: md, label: "적용 컴퓨터", index: j, set: p }),
              }),
              e.jsx(SettingRow, {
                title: "기본 계정",
                children:
                  !h && !j
                    ? e.jsx(SelectField, {
                        list: c.map((k) => k[0]),
                        index: u("default") || 0,
                        label: "전체 기본 계정",
                        set: (k) => d("default", k),
                      })
                    : e.jsx(SelectField, {
                        list: ["기본값 사용", ...c.map((k) => k[0])],
                        index: c.findIndex((k) => k[6] === i[y]) + 1,
                        label: "범위별 기본 계정",
                        set: (k) => r(y, k ? c[k - 1][6] : null),
                      }),
              }),
            ],
          }),
        ),
    ],
  });
}
const q9 = ["codex", "claude", "agy", "grok"];
const X9 = ["CODEX_HOME", "CLAUDE_CONFIG_DIR", "AGY_HOME", "GROK_HOME"];
const Uv = (l) =>
  l
    .trim()
    .normalize("NFC")
    .replace(/\/{2,}/g, "/")
    .replace(/\/$/, "")
    .toLowerCase();
const Qv = (l, i) => {
  const r = Uv(l),
    c = Uv(i);
  return r === c || r.startsWith(c + "/") || c.startsWith(r + "/");
};
function $9({ p: l, values: i, set: r, accounts: c }) {
  var ee, ce, O, ne;
  const u = i["launch" + l] || { cmd: i["exe" + l] || "", config: "", args: "", dirs: {}, env: [] },
    [d, h] = React.useState(u),
    [x, j] = React.useState((ce = (ee = c[l]) == null ? void 0 : ee[0]) == null ? void 0 : ce[6]),
    [p, y] = React.useState(currentScreen === "envDemo"),
    [g, S] = React.useState(""),
    [v, k] = React.useState(""),
    [A, z] = React.useState(!1),
    w = (ie) => {
      h({ ...d, ...ie }), z(!1);
    },
    N =
      q9[l] ||
      ((ne = (O = i.extras) == null ? void 0 : O[l - 4]) == null
        ? void 0
        : ne.toLowerCase().replace(/\s/g, "-")) ||
      "agent",
    T = ["~/.codex", "~/.claude", "~/.gemini/antigravity", "~/.grok"][l] || "~/." + N,
    D = (ie, E) => "~/Nara/Profiles/" + (ie + 1) + "/account-" + (E[8] || 1),
    Z = c[l] || [],
    H = Z.find((ie) => ie[6] === x);
  H && (d.dirs[x] || D(l, H));
  const U = c.flatMap((ie, E) =>
      ie.map((L) => {
        var re, pe;
        return {
          i: E,
          email: L[6],
          name: L[0],
          path:
            ((pe = (re = E === l ? d : i["launch" + E]) == null ? void 0 : re.dirs) == null
              ? void 0
              : pe[L[6]]) || D(E, L),
        };
      }),
    ),
    W = U.find((ie, E) => U.some((L, re) => E !== re && Qv(L.path, ie.path))),
    q = U.find((ie) => Qv(ie.path, d.config || T)),
    oe = [d.config, ...U.map((ie) => ie.path)].some(
      (ie) =>
        ie && (!/^([~]\/|\/).+/.test(ie) || ie.split("/").some((E) => E === ".." || E === ".")),
    ),
    J = W
      ? "“" + W.name + "” 계정과 폴더가 겹쳐요. 다른 경로를 지정하세요."
      : q
        ? "설정 폴더와 계정 폴더를 분리하세요."
        : oe
          ? "전체 경로나 ~/로 시작하는 폴더를 입력하세요."
          : "",
    se = X9.includes(g.trim().toUpperCase()) || ["HOME", "PATH"].includes(g.trim().toUpperCase()),
    X = /(KEY|SECRET|TOKEN|PASSWORD|CREDENTIAL)/i.test(g),
    F = d.env.some((ie) => ie[0] === g.trim()),
    de = JSON.stringify(u) !== JSON.stringify(d),
    B = () => {
      J || p || (r("launch" + l, d), z(!0));
    },
    Y = () => {
      S(""), k(""), y(!1);
    },
    Q = (ie, E, L) =>
      e.jsxs(NaraControls.Label, {
        className: "entry",
        children: [
          e.jsx("span", { children: ie }),
          e.jsx(NaraControls.Input, {
            spellCheck: !1,
            autoComplete: "off",
            value: d[E],
            placeholder: L,
            onChange: (re) => w({ [E]: re.target.value }),
          }),
        ],
      });
  return e.jsxs("div", {
    className: "launch",
    children: [
      e.jsxs("div", {
        className: "between launchtitle",
        children: [
          e.jsx("h3", { children: "프로바이더 기본값" }),
          e.jsx(Button, {
            className: "resetprefs",
            onClick: () => {
              w({ cmd: "", config: "", args: "", env: [], dirs: {} }), Y();
            },
            children: "기본값 복원",
          }),
        ],
      }),
      e.jsxs("div", {
        className: "launchgroup",
        children: [
          Q("실행 명령", "cmd", N),
          Q("설정 폴더", "config", T),
          Q("실행 인수", "args", "선택 사항"),
          e.jsxs("div", {
            className: "between envline",
            children: [
              e.jsx("span", { children: "환경 변수" }),
              e.jsx(Button, {
                icon: Sa,
                size: 14,
                disabled: p,
                onClick: () => y(!0),
                children: "변수 추가",
              }),
            ],
          }),
          d.env.map(([ie, E]) =>
            e.jsxs(
              "div",
              {
                className: "between envvalue",
                children: [
                  e.jsx("span", { children: ie }),
                  e.jsx("code", { children: E }),
                  e.jsx(Button, {
                    icon: or,
                    title: ie + " 삭제",
                    onClick: () => w({ env: d.env.filter((L) => L[0] !== ie) }),
                  }),
                ],
              },
              ie,
            ),
          ),
          p &&
            e.jsxs("div", {
              className: "envform",
              children: [
                e.jsx(NaraControls.Input, {
                  "aria-label": "변수 이름",
                  placeholder: "변수 이름",
                  value: g,
                  onChange: (ie) => {
                    S(ie.target.value), k("");
                  },
                }),
                X
                  ? e.jsx("small", { children: "인증 정보는 예시 보관함에서 연결해요." })
                  : e.jsx(NaraControls.Input, {
                      "aria-label": "예시 값",
                      placeholder: "예시 값 · 실제 비밀 값 입력 금지",
                      value: v,
                      onChange: (ie) => k(ie.target.value),
                    }),
                (se || F) &&
                  e.jsx("p", {
                    children: F ? "이미 추가한 변수예요." : "Nara에서 관리하는 변수예요.",
                  }),
                e.jsxs("div", {
                  className: "line",
                  children: [
                    e.jsx(Button, { onClick: Y, children: "취소" }),
                    e.jsx(Button, {
                      className: "soft",
                      disabled: se || F || !/^[A-Z_][A-Z0-9_]*$/i.test(g) || (!X && !v.trim()),
                      onClick: () => {
                        w({ env: [...d.env, [g, X ? "예시 보관함 · ••••" : v]] }), Y();
                      },
                      children: X ? "예시 키 연결" : "추가",
                    }),
                  ],
                }),
              ],
            }),
        ],
      }),
      e.jsxs("div", {
        className: "between launchtitle",
        children: [
          e.jsx("h3", { children: "계정별 로그인과 세션" }),
          H &&
            e.jsx(SelectField, {
              label: "실행 계정",
              list: Z.map((ie) => ie[0]),
              index: Z.indexOf(H),
              set: (ie) => {
                j(Z[ie][6]), z(!1);
              },
            }),
        ],
      }),
      H
        ? e.jsxs(e.Fragment, {
            children: [
              e.jsx("div", {
                className: "launchgroup",
                children: e.jsxs(NaraControls.Label, {
                  className: "entry",
                  children: [
                    e.jsx("span", { children: "계정 폴더" }),
                    e.jsx(NaraControls.Input, {
                      "aria-label": "계정 폴더",
                      value: d.dirs[x] || "",
                      placeholder: D(l, H),
                      onChange: (ie) => w({ dirs: { ...d.dirs, [x]: ie.target.value } }),
                    }),
                  ],
                }),
              }),
              e.jsx("small", {
                className: "pathhint",
                children: J || "비워 두면 계정마다 전용 폴더를 만들어요.",
              }),
            ],
          })
        : e.jsx("small", { children: "로그인하면 계정별로 폴더가 생겨요." }),
      e.jsxs("div", {
        className: "line savebar",
        children: [
          e.jsx("small", {
            role: "status",
            children: A
              ? "시안에 저장했어요."
              : J
                ? "경로를 확인하세요."
                : de
                  ? "저장 전 변경 사항"
                  : "",
          }),
          e.jsx("span", { className: "grow" }),
          de &&
            e.jsx(Button, {
              onClick: () => {
                h(u), Y(), z(!1);
              },
              children: "취소",
            }),
          e.jsx(Button, {
            className: "primary",
            disabled: !!J || p || !de,
            onClick: B,
            children: "저장",
          }),
        ],
      }),
    ],
  });
}
function _9({ go: l, values: i, set: r, accounts: c }) {
  const [u, d] = React.useState(null),
    [h, x] = React.useState(null),
    [j, p] = React.useState(0),
    [y, g] = React.useState(0),
    S = c.flatMap((N, T) => N.map((D) => [Qa(i, T) + " · " + D[0], T, D[6]])),
    v = Mo(i).flatMap((N, T) => bd(i, T).map((D) => N + " · " + D)),
    k = i.aux || [],
    A = i.gens || [],
    z = ["대화 제목", "커밋 메시지", "작업 요약"],
    w = (N, T, D) =>
      r(
        N,
        T.filter((Z, H) => D !== H),
      );
  return e.jsxs(e.Fragment, {
    children: [
      e.jsx("h2", { children: "공통 설정" }),
      e.jsxs("div", {
        className: "rule prefrows",
        children: [
          e.jsx(SettingRow, {
            title: "개발 도구 업데이트",
            sub: "이 컴퓨터에 설치한 도구의 버전을 확인하세요.",
            onClick: () => l("updates"),
          }),
          e.jsx(SettingRow, {
            title: "상태 확인 간격",
            children: e.jsx(SelectField, {
              list: ["5분", "10분", "30분", "사용 안 함"],
              index: i.interval || 0,
              set: (N) => r("interval", N),
              label: "상태 확인 간격",
            }),
          }),
          e.jsx(SettingRow, {
            title: "쉬고 있는 대화 압축",
            children: e.jsx(SelectField, {
              list: ["돌아올 때", "캐시 만료 전", "사용 안 함"],
              index: i.compact || 0,
              set: (N) => r("compact", N),
              label: "대화 압축",
            }),
          }),
        ],
      }),
      SettingsSection(
        "추가 사용량 출처",
        e.jsxs("div", {
          className: "accountrows",
          children: [
            !k.length && u === null && e.jsx("p", { children: "별도로 조회할 구독이 없어요." }),
            k.map(([N, T, D], Z) =>
              e.jsx(
                SettingRow,
                {
                  title: N,
                  sub: "한도에서 따로 표시",
                  children: e.jsx(Button, {
                    title: "출처 삭제",
                    icon: or,
                    onClick: () => w("aux", k, Z),
                  }),
                },
                N,
              ),
            ),
            u !== null &&
              e.jsxs("div", {
                className: "editor form",
                children: [
                  e.jsxs(NaraControls.Label, {
                    children: [
                      "조회용 계정",
                      e.jsx(SelectField, {
                        label: "조회용 계정",
                        list: S.map((N) => N[0]),
                        index: j,
                        set: p,
                      }),
                    ],
                  }),
                  e.jsx(NaraControls.Input, {
                    "aria-label": "구독 이름",
                    placeholder: "추가 구독 이름",
                    value: u,
                    onChange: (N) => d(N.target.value),
                    maxLength: 18,
                  }),
                  e.jsxs("div", {
                    className: "line",
                    children: [
                      e.jsx(Button, { onClick: () => d(null), children: "취소" }),
                      e.jsx(Button, {
                        className: "primary",
                        disabled: !u.trim() || k.some((N) => N[0] === u.trim()),
                        onClick: () => {
                          r("aux", [...k, [u.trim(), S[j][1], S[j][2]]]), d(null);
                        },
                        children: "추가",
                      }),
                    ],
                  }),
                ],
              }),
          ],
        }),
        e.jsx(Button, {
          icon: Sa,
          size: 15,
          disabled: !S.length,
          onClick: () => d(""),
          children: "출처 추가",
        }),
      ),
      SettingsSection(
        "짧은 글 생성",
        e.jsxs("div", {
          className: "accountrows",
          children: [
            !A.length &&
              h === null &&
              e.jsx("p", { children: "작업별로 사용할 모델을 정할 수 있어요." }),
            A.map(([N, T], D) =>
              e.jsx(
                SettingRow,
                {
                  title: z[N],
                  sub: T,
                  children: e.jsx(Button, {
                    title: "생성 설정 삭제",
                    icon: or,
                    onClick: () => w("gens", A, D),
                  }),
                },
                N,
              ),
            ),
            h !== null &&
              e.jsxs("div", {
                className: "editor form",
                children: [
                  e.jsxs(NaraControls.Label, {
                    children: [
                      "용도",
                      e.jsx(SelectField, { label: "용도", list: z, index: y, set: g }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    children: [
                      "모델",
                      e.jsx(SelectField, { label: "생성 모델", list: v, index: h, set: x }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "line",
                    children: [
                      e.jsx(Button, { onClick: () => x(null), children: "취소" }),
                      e.jsx(Button, {
                        className: "primary",
                        onClick: () => {
                          r("gens", [...A.filter(([N]) => N !== y), [y, v[h]]]), x(null);
                        },
                        children: "저장",
                      }),
                    ],
                  }),
                ],
              }),
          ],
        }),
        e.jsx(Button, {
          icon: Sa,
          size: 15,
          disabled: !v.length,
          onClick: () => x(0),
          children: "용도 추가",
        }),
      ),
    ],
  });
}
function eT({ login: l, setLogin: i, accounts: r, update: c, blocked: u, n: d, badge, cancel, onVerified, selector }) {
  const access = NaraAccountFlow.access();
  const names = r.map(row=>row[0]);
  const valid = NaraAccountName.validate(l.alias,names);
  const { phase: h, alias: x, email: j, provider: p } = l,
    y = access.mobile ? "browser" : l.method || Fv[p] || "terminal",
    g = y === "code",
    S = y === "terminal",
    v = y === "api",
    [k, A] = React.useState(!1),
    z = cancel || (() => i(null)),
    w = (F) => i({ ...l, ...F }),
    N = h === "ready",
    T = h === "waiting",
    D = h === "verifying",
    Z = h === "verified",
    H = h === "duplicate",
    U = () => {
      u || !valid.ok || !access.manage ||
        (w({ phase: "waiting", alias: valid.name }),
        window.parent !== window &&
          window.parent.dispatchEvent(
            new CustomEvent("demo-browser", {
              detail: { source: window, n: d, existing: r.map((F) => F[6]), email: h1, method: y },
            }),
          ));
    },
    W = !valid.ok || !access.manage,
    q = () => {
      if(h==="verified" && !W && !u && j && !r.some(row=>row[6]===j) && onVerified)return onVerified(valid.name,j);
      h !== "verified" || !j ||
        u ||
        W ||
        r.some((F) => F[6] === j) ||
        (c([
          ...r,
          [
            valid.name,
            v ? "API" : "구독",
            null,
            "세션",
            "",
            0,
            j,
            null,
            Math.max(0, ...r.map((F) => F[8] || 0)) + 1,
          ],
        ]),
        z());
    },
    oe = N
      ? v
        ? "API 키로 연결"
        : g
          ? "기기 코드로 로그인"
          : S
            ? "Mac에서 로그인"
            : "브라우저에서 로그인"
      : T
        ? S
          ? "Mac에서 로그인을 마쳐 주세요"
          : v
            ? "키 확인을 기다리고 있어요"
            : "브라우저에서 로그인을 마쳐 주세요"
        : D
          ? "계정을 확인하는 중"
          : Z
            ? "확인한 계정"
            : H
              ? "이미 연결된 계정이에요"
              : h === "expired"
                ? "로그인 시간이 지났어요"
                : "로그인하지 못했어요",
    J = N
      ? v
        ? "시안에서는 예시 키로만 연결해요."
        : g
          ? "브라우저에서 추가할 계정으로 로그인하고 아래 코드를 입력하세요."
          : S
            ? "이 Mac의 터미널에서 추가할 계정으로 로그인하세요."
            : "추가할 계정으로 로그인하세요. 기존 계정은 그대로 유지돼요."
      : T
        ? "확인이 끝나면 이 화면으로 돌아와 주세요."
        : H
          ? j
          : h === "expired"
            ? "다시 로그인해 주세요."
            : "계정을 확인할 수 없어요. 잠시 후 다시 시도해 주세요.",
    se = v ? "예시 키로 연결" : S ? "터미널에서 로그인" : "브라우저에서 로그인",
    X = async () => {
      try {
        await navigator.clipboard.writeText("DEMO-4829"), A(!0);
      } catch {
        A(!1);
      }
    };
  const body = [
      selector,
      e.jsxs("div", {
        role: "status",
        className: joinClasses("authstate", h === "failed" && "negative"),
        children: [
          T || D
            ? e.jsx(J0, { className: "spin", size: 17 })
            : Z
              ? e.jsx(Zr, { size: 17, className: "positive" })
              : null,
          oe,
        ],
      }),
      Z ? e.jsx("strong", { children:j }) : !D && e.jsx("p", { children:J }),
      (N || Z || !T && !D) && e.jsx(NaraAccountFlow.Field, {
        name:x,names,change:value=>w({alias:value}),onEnter:Z?q:U,description:badge,highlight:!!onVerified,
      }),
      (T || D) && e.jsx("p", { children:x }),
      g &&
        (N || T) &&
        e.jsxs("div", {
          className: "deviceCode",
          children: [
            e.jsx("code", { children: "DEMO-4829" }),
            e.jsx(Button, {
              icon: k ? Tr : ak,
              onClick: X,
              size: 15,
              children: k ? "복사됨" : "코드 복사",
            }),
          ],
        }),
      N && access.owner &&
            e.jsx(Button, {
              className: "altLogin",
              onClick: () => w({ method: v ? Fv[p] || "terminal" : "api" }),
              children: v ? "구독 계정" : "API 키",
            }),
  ];
  const actions = [
          e.jsx(Button, { onClick:z, "data-testid":"nara-acct-cancel", children: N || T || D || Z ? "취소" : "닫기" }),
          Z
            ? e.jsx(Button, {
                className: "primary",
                disabled: u || W, "data-testid":"nara-acct-apply",
                onClick: q,
                children: "계정 추가",
              })
            : !D &&
              e.jsx(Button, {
                className: T ? "soft" : "primary",
                icon: S ? Dk : v ? xk : ok,
                size: 15,
                disabled: u || W, "data-testid":"nara-acct-login",
                  onClick: U,
                children: N
                  ? se
                  : T
                    ? S
                      ? "터미널 다시 열기"
                      : v
                        ? "다시 확인"
                        : "브라우저 다시 열기"
                    : H
                      ? "다른 계정으로 로그인"
                      : "다시 시도",
              }),
  ];
  return onVerified
    ? e.jsxs("div",{className:"modeEditor","data-part":"form",children:[
        e.jsx("div",{className:"modeEditorBody naraAcctForm",children:body}),
        e.jsx(FormActions,{children:actions}),
      ]})
    : e.jsxs("div",{className:"editor signin",children:[...body,e.jsx("div",{className:"line",children:actions})]});
}
function tT({
  go: l,
  accounts: i,
  update: r,
  values: c,
  set: u,
  focus: d,
  setFocus: h,
  login: x,
  setLogin: j,
  blocked: p,
  extend: y,
}) {
  const access = NaraAccountFlow.access();
  const g = d,
    S = i[g] || [],
    [v, k] = React.useState(null),
    [A, z] = React.useState(""),
    [w, N] = React.useState(null),
    [T, D] = React.useState(
      currentScreen === "modelList"
        ? 1
        : currentScreen === "providerAdvanced"
          ? 3
          : ["launch", "envDemo", "launchGrok"].includes(currentScreen)
            ? 2
            : 0,
    ),
    Z = x && x.provider === g,
    peers = S.filter((row,index)=>index!==w).map(row=>row[0]),
    rename = NaraAccountName.validate(A,peers),
    H = c["default" + g] || 0,
    U = !!c["rotate" + g],
    W = Mo(c),
    q = (Q) => {
      k(null), z(""), N(null), D(0), h(Q);
    },
    oe = () => {
      k(null), N(null), z("");
    },
    J = (Q, ee, ce, O) => {
      const ne = W.length;
      u("extras", [...(c.extras || []), Q]),
        u("alias" + ne, ee),
        u("color" + ne, ce),
        u("exe" + ne, O),
        y(),
        q(ne);
    };
  function se() {
    if (!access.manage || p || v==="name" && !rename.ok)return;
    v === "delete"
      ? (r(S.filter((Q, ee) => ee !== w)),
        u("default" + g, H === w ? 0 : H > w ? H - 1 : H),
        u("profile" + g, 0),
        u(
          "aux",
          (c.aux || []).filter(([, Q, ee]) => Q !== g || ee !== S[w][6]),
        ))
      : r(replaceAt(S, w, [rename.name, ...S[w].slice(1)])),
      oe();
  }
  const X = e.jsxs("div", {
      className: "hubtools", hidden: !access.owner,
      children: [
        e.jsx(Button, {
          icon: Sa,
          active: g === "catalog",
          onClick: () => q("catalog"),
          children: "프로바이더 추가",
        }),
        e.jsx(Button, {
          icon: zI,
          active: g === "shared",
          onClick: () => q("shared"),
          children: "공통 설정",
        }),
      ],
    }),
    F = (Q) => {
      var ee;
      return e.jsx("span", {
        className: "state",
        children: c["off" + Q]
          ? "꺼짐"
          : (x == null ? void 0 : x.provider) === Q && x.phase !== "ready"
            ? "진행 중"
            : (ee = i[Q]) != null && ee.length
              ? e.jsxs(e.Fragment, { children: [e.jsx("i", {}), i[Q].length, "개"] })
              : "로그인",
      });
    },
    de = e.jsxs("div", {
      className: "between hubhead",
      children: [
        e.jsx("h2", { children: Z ? W[g] + " 계정 추가" : W[g] }),
        !v &&
          !Z && access.manage &&
          T === 0 &&
          (x
            ? e.jsxs(Button, {
                onClick: () => q(x.provider),
                children: [W[x.provider], " 로그인 이어 하기"],
              })
            : e.jsx(Button, {
                icon: S.length ? Sa : gk,
                className: "primary",
                disabled: p || c["off" + g],
                onClick: () => {
                  N(null), j(x1(g));
                },
                children: S.length ? "계정 추가" : "로그인",
              })),
      ],
    }),
    B =
      g === "catalog"
        ? e.jsx(V9, { values: c, add: J, change: q })
        : g === "shared"
          ? e.jsx(_9, { go: l, values: c, set: u, accounts: i })
          : g == null
            ? null
            : e.jsxs(e.Fragment, {
                children: [
                  de,
                  !Z && access.owner &&
                !v &&
                    e.jsx("div", {
                      className: "hubtabs",
                      children: e.jsx(SegmentControl, {
                        labels: ["계정", "모델", "실행 설정", "고급"],
                        active: T,
                        set: (Q) => {
                          N(null), D(Q);
                        },
                      }),
                    }),
                  Z
                    ? e.jsx(eT, {
                        login: x,
                        setLogin: j,
                        accounts: S,
                        update: r,
                        blocked: p,
                        n: W[g],
                      })
                    : T === 1
                      ? e.jsx(K9, { p: g, values: c, set: u, linked: S.length > 0 })
                      : T === 2
                        ? e.jsx($9, { p: g, values: c, set: u, accounts: i }, g)
                        : T === 3
                          ? e.jsx(J9, { p: g, values: c, set: u, accounts: S })
                          : v
                            ? e.jsxs("div", {
                                className: "editor",
                                children: [
                                  e.jsx("h3", {
                                    children:
                                      v === "name"
                                        ? "계정 이름 변경"
                                        : S[w][0] + " 계정 연결을 끊을까요?",
                                  }),
                                  v !== "delete" && e.jsx(NaraAccountFlow.Field, {name:A,names:peers,change:z,onEnter:se,highlight:true}),
                                  e.jsxs("div", {
                                    className: "line",
                                    children: [
                                      e.jsx(Button, { onClick: oe, children: "취소" }),
                                      e.jsx(Button, {
                                        className: "primary",
                                        disabled:p || !access.manage || v !== "delete" && !rename.ok,
                                        onClick: se,
                                        children: v === "name" ? "저장" : "연결 끊기",
                                      }),
                                    ],
                                  }),
                                ],
                              })
                            : e.jsxs(e.Fragment, {
                                children: [
                                  e.jsxs("div", {
                                    className: "accountrows",
                                    children: [
                                      !S.length &&
                                        e.jsx("p", {
                                          children: "로그인하면 이곳에 계정과 구독이 표시돼요.",
                                        }),
                                      S.map(([Q, ee, ce, O, , , ne], ie) =>
                                        e.jsxs(
                                          "div",
                                          {
                                            children: [
                                              e.jsx(SettingRow, {
                                                title: e.jsxs(e.Fragment, {
                                                  children: [
                                                    Q,
                                                    ie === H &&
                                                      e.jsx("span", {
                                                        className: "default",
                                                        children: "기본",
                                                      }),
                                                  ],
                                                }),
                                                sub: e.jsxs(e.Fragment, {
                                                  children: [
                                                    ne &&
                                                      ne !== Q &&
                                                      e.jsx("span", {
                                                        className: "email",
                                                        children: ne,
                                                      }),
                                                    ce == null
                                                      ? "한도 미확인"
                                                      : ee + " · " + O + " " + ce + "% 남음",
                                                  ],
                                                }),
                                                children: access.manage && (access.owner || ee!=="API") && e.jsx(Button, {
                                              icon: S0,
                                              title: Q + " 계정 관리",
                                                  active: w === ie,
                                                  onClick: () => N(ie === w ? null : ie),
                                                }),
                                              }),
                                              w === ie &&
                                                e.jsxs("div", {
                                                  className: "manage",
                                                  children: [
                                                    access.owner && H !== ie &&
                                                  e.jsx(Button, {
                                                        onClick: () => {
                                                          u("default" + g, ie), oe();
                                                        },
                                                        children: "기본으로 설정",
                                                      }),
                                                    e.jsx(Button, {
                                                      onClick: () => {
                                                        z(Q), k("name");
                                                      },
                                                      children: "이름 변경",
                                                    }),
                                                    e.jsx(Button, {
                                                      onClick: () => k("delete"),
                                                      children: "연결 끊기",
                                                    }),
                                                  ],
                                                }),
                                            ],
                                          },
                                          ne,
                                        ),
                                      ),
                                    ],
                                  }),
                                  !access.manage && e.jsx(FormNotice, {children:"계정 관리 권한이 없어 여기서는 연결 상태만 볼 수 있어요."}),
                                  S.length >= 2 && e.jsx(NaraAccountFlow.Rotation, {
                                    enabled:U,index:c["at"+g]||0,locked:p,
                                    change:value=>u("rotate"+g,value),select:value=>u("at"+g,value),
                                  }),
                                ],
                              }),
                ],
              }),
    Y = (Q) =>
      e.jsxs("span", {
        className: "line",
        children: [
          e.jsx(ProviderLogo, { i: Q, n: 23 }),
          c["color" + Q] > 0 &&
            e.jsx("span", { className: "pin", style: { background: p1[c["color" + Q]] } }),
        ],
      });
  return isFullMode && innerWidth > 890
    ? e.jsxs("div", {
        className: "foldlist",
        children: [
          X,
          typeof g == "string"
            ? e.jsxs("div", {
                className: "accountDetail",
                children: [
                  e.jsx(Button, { icon: rr, onClick: () => q(0), children: "프로바이더 목록" }),
                  B,
                ],
              })
            : W.map((Q, ee) =>
                e.jsxs(
                  "div",
                  {
                    className: joinClasses("foldrow", g === ee && "expanded"),
                    children: [
                      e.jsxs(NaraControls.Button, {
                        className: "foldhead",
                        "aria-expanded": g === ee,
                        onClick: () => q(g === ee ? null : ee),
                        children: [
                          Y(ee),
                          e.jsx("b", { className: "cut", children: Q }),
                          e.jsx("small", {
                            children: cliVersions[ee] ? "v" + cliVersions[ee] : "직접 등록",
                          }),
                          e.jsx("span", { className: "grow" }),
                          F(ee),
                          g === ee ? e.jsx(Eu, { size: 16 }) : e.jsx(Er, { size: 16 }),
                        ],
                      }),
                      g === ee && e.jsx("div", { className: "accountDetail", children: B }),
                    ],
                  },
                  ee,
                ),
              ),
        ],
      })
    : e.jsxs("div", {
        className: joinClasses("split", g != null && "detailopen"),
        children: [
          e.jsxs("div", {
            className: "master",
            children: [
              W.map((Q, ee) =>
                e.jsxs(
                  NaraControls.Button,
                  {
                    className: joinClasses("provider", ee === g && "on"),
                    onClick: () => q(ee),
                    children: [
                      Y(ee),
                      e.jsxs("div", {
                        className: "grow",
                        children: [
                          e.jsx("b", { className: "cut", children: Q }),
                          e.jsx("small", {
                            children: cliVersions[ee] ? "v" + cliVersions[ee] : "직접 등록",
                          }),
                        ],
                      }),
                      F(ee),
                      e.jsx(Bi, { size: 14 }),
                    ],
                  },
                  ee,
                ),
              ),
              X,
            ],
          }),
          g != null && e.jsx("div", { className: "accountDetail", children: B }, g),
        ],
      });
}
function sT({ focus: l, setFocus: i, values: r, set: c }) {
  const u = [
      ["내 iPhone", "전체 접근", "지금 연결됨"],
      ["업무용 휴대폰", "읽기 전용", "어제 18:20"],
      ["사무실 Mac", "테스트 실행", "지금 연결됨"],
    ].filter((k, A) => !r["lost" + A]),
    [d, h] = React.useState(0),
    [x, j] = React.useState(""),
    [p, y] = React.useState(!1),
    g = ["482913", "705248", "567482"][d];
  React.useEffect(() => {
    QRCode.toDataURL("Nara demo / " + g, { width: 232, margin: 3 }).then(j);
  }, [d]);
  const S = u[l],
    v = l === "pair";
  return e.jsxs("div", {
    className: joinClasses("split devices", l != null && "detailopen"),
    children: [
      e.jsxs("div", {
        className: "master",
        children: [
          e.jsxs("div", {
            className: "between",
            children: [
              e.jsx("h3", { children: "연결한 기기" }),
              !v &&
                e.jsx(Button, {
                  icon: Sa,
                  className: "primary",
                  onClick: () => i("pair"),
                  children: "휴대폰 연결",
                }),
            ],
          }),
          u.map(([k, A, z], w) =>
            e.jsx(
              SettingRow,
              {
                icon: k.includes("Mac") ? sa : Yc,
                title: k,
                sub: A + " · " + z,
                selected: w === l,
                onClick: () => {
                  y(!1), i(w);
                },
              },
              k,
            ),
          ),
          u.length ? e.jsx(NaraDeviceSettings.SignOut,{clear:()=>{
            ["lost0","lost1","lost2"].forEach(key=>c(key,true));
            i(null);
          }}) : e.jsx(FormNotice,{children:"연결한 기기가 없어요."}),
          SettingsSection(
            "원격 접속",
            e.jsx(SettingRow, {
              icon: zk,
              title: "Tailscale",
              sub: "HTTPS",
              children: e.jsxs("span", {
                className: "state",
                children: [e.jsx("i", {}), "연결됨"],
              }),
            }),
          ),
        ],
      }),
      l != null &&
        e.jsx("div", {
          className: "deviceDetail",
          children: v
            ? e.jsxs(e.Fragment, {
                children: [
                  e.jsxs("div", {
                    className: "between",
                    children: [
                      e.jsx("h2", { children: "휴대폰 연결" }),
                      e.jsx(Button, {
                        title: "목록으로",
                        icon: dr,
                        className: "wideBack",
                        onClick: () => i(null),
                      }),
                    ],
                  }),
                  e.jsxs("p", {
                    children: [
                      "휴대폰의 Nara에서 ",
                      e.jsx("b", { children: "Mac 연결" }),
                      "을 눌러 QR 코드를 스캔하세요.",
                    ],
                  }),
                  e.jsx("img", { className: "qr", alt: "시안용 QR 코드", src: x || void 0 }),
                  e.jsx("small", { children: "휴대폰과 대조할 코드" }),
                  e.jsxs("strong", {
                    className: "paircode",
                    children: [g.slice(0, 3), " ", g.slice(3)],
                  }),
                  e.jsx(Button, {
                    icon: zu,
                    size: 14,
                    onClick: () => h((d + 1) % 3),
                    children: "새 코드 받기",
                  }),
                  e.jsx("small", { children: "두 코드가 같을 때만 승인하세요." }),
                  e.jsxs("details", {
                    children: [
                      e.jsxs("summary", { children: [e.jsx(Bi, { size: 14 }), "직접 연결"] }),
                      e.jsx("small", { children: "nara.example.invalid" }),
                      e.jsx("small", { children: "연결 코드 · DEMO-1234" }),
                    ],
                  }),
                ],
              })
            : S
              ? e.jsxs(e.Fragment, {
                  children: [
                    e.jsx("h2", { children: S[0] }),
                    e.jsx(SettingRow, { title: "접근 권한", children: S[1] }),
                    e.jsx(SettingRow, {
                      title: "프로젝트",
                      children: l === 1 ? "nara-mobile" : "전체",
                    }),
                    !l &&
                      e.jsx(SettingRow, {
                        title: "Face ID로 승인",
                        children: e.jsx(ToggleSwitch, {
                          label: "Face ID로 승인",
                          on: r.face ?? !0,
                          update: (k) => c("face", k),
                        }),
                      }),
                    p
                      ? e.jsxs("div", {
                          children: [
                            e.jsx("p", { children: "이 기기의 연결을 끊을까요?" }),
                            e.jsxs("div", {
                              className: "line",
                              children: [
                                e.jsx(Button, { onClick: () => y(!1), children: "취소" }),
                                e.jsx(Button, {
                                  className: "negative",
                                  onClick: () => {
                                    c(
                                      "lost" +
                                        ["내 iPhone", "업무용 휴대폰", "사무실 Mac"].indexOf(S[0]),
                                      !0,
                                    ),
                                      i(null);
                                  },
                                  children: "연결 끊기",
                                }),
                              ],
                            }),
                          ],
                        })
                      : e.jsx(Button, {
                          className: "negative",
                          onClick: () => y(!0),
                          children: "연결 끊기",
                        }),
                  ],
                })
              : null,
        }),
    ],
  });
}
function nT({ focus: l, setFocus: i, values: r, set: c, narrow: u, setThread: d, go: h }) {
  const [x, j] = React.useState(Math.max(0, ["mcp", "links", "external"].indexOf(currentScreen))),
    [p, y] = React.useState("");
  let g = connectionsList[x][l],
    S = connectionsList[x]
      .map((A, z) => [...A, z])
      .filter(([A, , z]) => (A + z).toLowerCase().includes(p.toLowerCase()));
  const v = (A) => {
    j(A), y(""), i(u ? null : 0);
  };
  let k = "service" + x + l;
  return e.jsxs("div", {
    className: joinClasses("hub", l != null && "detailopen"),
    children: [
      e.jsx("div", {
        className: "tabs",
        children: connectionTabs.map((A, z) =>
          e.jsx(Button, { active: x === z, onClick: () => v(z), children: A }, z),
        ),
      }),
      e.jsxs("div", {
        className: joinClasses("split", l != null && "detailopen"),
        children: [
          e.jsxs("div", {
            className: "master",
            children: [
              e.jsx(SearchInput, {
                hint: "연결 검색",
                value: p,
                set: (A) => {
                  y(A), i(null);
                },
              }),
              S.map(([A, z, w, , N]) =>
                e.jsx(
                  SettingRow,
                  {
                    icon: typeof z == "string" ? null : z,
                    art:
                      typeof z == "string"
                        ? e.jsx("img", { alt: "", className: "service", src: serviceLogoSrcs[z] })
                        : null,
                    title: A,
                    sub: w,
                    onClick: () => i(N),
                    selected: l === N,
                    children: r["service" + x + N] === !1 && e.jsx("small", { children: "꺼짐" }),
                  },
                  A,
                ),
              ),
              !S.length && e.jsx("p", { children: "검색 결과가 없어요." }),
            ],
          }),
          g &&
            e.jsxs("div", {
              className: "connectionDetail",
              children: [
                e.jsx("h2", { children: g[0] }),
                e.jsx("p", { children: g[2] }),
                e.jsx(SettingRow, {
                  title: "연결 사용",
                  children: e.jsx(ToggleSwitch, {
                    label: g[0],
                    on: r[k] ?? !0,
                    update: (A) => c(k, A),
                  }),
                }),
                e.jsx(SettingRow, { title: "허용 범위", sub: g[3] }),
                x === 1 &&
                  e.jsx(SettingRow, {
                    title: "보내기 전에 확인",
                    children: e.jsx(ToggleSwitch, {
                      label: "보내기 전에 확인",
                      on: r[k + "confirm"] ?? !0,
                      update: (A) => c(k + "confirm", A),
                    }),
                  }),
                x === 2 &&
                  e.jsxs(e.Fragment, {
                    children: [
                      e.jsx(SettingRow, { title: "도구 실행", children: "꺼짐" }),
                      e.jsxs("div", {
                        className: "exActs",
                        children: [
                          e.jsx(Button, {
                            onClick: () => h("externalBot"),
                            children: "코드로 등록",
                          }),
                          e.jsx(Button, {
                            disabled: r[k] === !1,
                            onClick: () => d(g[2], -1),
                            children: "대화 열기",
                          }),
                        ],
                      }),
                    ],
                  }),
              ],
            }),
        ],
      }),
    ],
  });
}
function RoleModels({ accounts:l, values:i, set:c, focus:d, setFocus:h }) {
  const [x, j] = React.useState(""),
    g = ["총괄", "프로젝트 매니저", "코딩 에이전트", "요약", "이미지 생성"],
    S = d;
  const k = (z) =>
      i["role" + z] ??
      ["GPT-6.3 Astra", "Opus 5.6", "GPT-6.3 Astra", "Gemini 4 Flash", "GPT Image"][z],
    A =
      S === 4
        ? [["GPT Image"], [], ["Gemini 4 Image"], []]
        : Mo(i).map((z, w) => {
            var N;
            return (N = l[w]) != null && N.length ? bd(i, w) : [];
          });
  return d != null
    ? e.jsxs(e.Fragment, {
        children: [
          e.jsxs("div", {
            className: "line",
            children: [
              e.jsx(Button, {
                  title: "역할 목록",
                  icon: dr,
                  onClick: () => {
                    h(null), j("");
                  },
                }),
              e.jsx("h3", { children: g[S] }),
            ],
          }),
          e.jsx(SearchInput, { value: x, set: j, hint: "모델 또는 모드 검색" }),
          !A.flat().length &&
            e.jsx("p", { children: "표시할 모델이 없어요. 프로바이더 설정을 확인하세요." }),
          A.map((z, w) =>
            z
              .filter((N) => ModelModes.matches({i:w,x:N},Qa(i,w),x))
              .map((N) =>
                e.jsx(
                  SettingRow,
                  {
                    title: N,
                    sub: e.jsx(ModelModes.Hint, { choice:{ i:w, x:N }, provider:Qa(i,w) }),
                    art: e.jsx(ProviderLogo, { i: w, n: 19 }),
                    onClick: () => {
                      c("role" + S, N), h(null), j("");
                    },
                    children: k(S) === N && e.jsx(Tr, { size: 16 }),
                  },
                  N,
                ),
              ),
          ),
        ],
      })
    : e.jsxs(e.Fragment, {
        children: [
          SettingsSection(
            "역할별 기본 모델",
            g.map((z, w) =>
              e.jsx(SettingRow, { title: z, onClick: () => h(w), children: k(w) }, z),
            ),
          ),
          SettingsSection(
            "한도에 도달하면",
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(SettingRow, {
                  title: "같은 프로바이더의 다른 모델 사용",
                  children: e.jsx(ToggleSwitch, {
                    label: "다른 모델 사용",
                    on: i.alternate ?? !1,
                    update: (z) => c("alternate", z),
                  }),
                }),
                e.jsx(SettingRow, {
                  title: "기본 모델로 복귀",
                  children: e.jsx(SelectField, {
                    list: ["직접 바꿀 때", "한도가 풀리면"],
                    label: "기본 모델로 복귀",
                    index: i.ret || 0,
                    set: (z) => c("ret", z),
                  }),
                }),
              ],
            }),
          ),
        ],
      });
}
function SettingsModal({
  openDetail,
  network: l,
  page: i,
  go: r,
  theme: c,
  setTheme: u,
  values: d,
  set: h,
  botList: x,
  blocked: j,
}) {
  const edge0 = urlParams.get("state") === "edge" || urlParams.get("voiceExample") === "language" || urlParams.get("saveExample") === "denied",
    isWeb = urlParams.has("web") || urlParams.get("phone") === "web",
    [langFail, setLangFail] = React.useState(edge0),
    [browserPerm, setBrowserPerm] = React.useState(edge0 ? "denied" : "default"),
    notificationSave = NotificationSave.useSave(edge0, h),
    notiLegacy = urlParams.get("noticeServer") === "legacy",
    [voiceHost, setVoiceHost] = React.useState(urlParams.get("voiceExample") === "remote" ? 1 : 0),
    [voiceMsg, setVoiceMsg] = React.useState(() => ({
      denied: "마이크를 사용할 수 없어요. 선택한 모델과 입력한 내용은 그대로예요.",
      cancelled: "다운로드를 취소했어요. 기존 모델을 계속 사용해요.",
      late: "다른 대화에서 시작한 받아쓰기 결과를 현재 초안에 넣지 않았어요.",
    })[urlParams.get("voiceExample")] || ""),
    lang = d._lang || "ko",
    isEn = lang === "en",
    wtOn = d._wtCleanup ?? !edge0,
    wtDays = d._wtDays ?? 7,
    modeLabel = UP_LABELS[l.releases.mode] || "버전 확인";
  React.useEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);
  const p = (y, g, sub) =>
    SettingsSection(
      y,
      g.map(([S, v, k]) => {
        const A = i + S,
          z = d[A];
        return e.jsx(
          SettingRow,
          {
            title: S,
            sub: k,
            children: Array.isArray(v)
              ? e.jsx(SelectField, { list: v, label: S, index: z || 0, set: (w) => h(A, w) })
              : typeof v == "boolean"
                ? e.jsx(ToggleSwitch, { label: S, on: z ?? v, update: (w) => h(A, w) })
                : v,
          },
          A,
        );
      }),
      sub && e.jsx("small", { children: sub }),
    );
  switch (i) {
    case "look":
      return e.jsxs(e.Fragment, {
        children: [
          langFail &&
            e.jsxs("div", {
              className: "netline isError",
              role: "status",
              "aria-live": "polite",
              children: [
                e.jsx("span", {
                  className: "netlabel",
                  children: "표시 언어를 저장하지 못해 한국어로 되돌렸어요.",
                }),
                e.jsx(Button, { onClick: () => setLangFail(!1), children: "다시 시도" }),
              ],
            }),
          SettingsSection(
            isEn ? "Display" : "화면",
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(SettingRow, {
                  title: isEn ? "Theme" : "테마",
                  children: e.jsx(SegmentControl, {
                    labels: isEn ? ["Dark", "Light"] : themeLabels,
                    active: +c,
                    set: (y) => u(!!y),
                  }),
                }),
                e.jsx(SettingRow, {
                  title: isEn ? "Display language" : "표시 언어",
                  sub: e.jsxs(e.Fragment, {
                    children: [
                      isEn
                        ? "Applies to Mac and web menus on this server and default replies in bots and group rooms. Dictation language stays the same."
                        : "같은 서버의 Mac·웹 메뉴와 봇·그룹방의 기본 답변에 적용돼요. 받아쓰기 언어는 그대로예요.",
                      langFail &&
                        e.jsxs(e.Fragment, {
                          children: [
                            e.jsx("br", {}),
                            e.jsx("span", {
                              className: "negative",
                              children: "요청이 거절돼 선택 버튼과 문서 언어를 한국어로 맞췄어요.",
                            }),
                          ],
                        }),
                    ],
                  }),
                  children: e.jsx(SegmentControl, {
                    labels: ["한국어", "English"],
                    active: +isEn,
                    set: (y) => {
                      const next = y ? "en" : "ko";
                      if (langFail && next === "en") {
                        h("_lang", "ko");
                        return;
                      }
                      setLangFail(!1), h("_lang", next);
                    },
                  }),
                }),
              ],
            }),
          ),
          p(isEn ? "Responses" : "답변", [
            [isEn ? "Tone" : "말투", ["쉽게", "간결하게", "자세히"]],
          ]),
          isWeb && SettingsSection(isEn?"Skills":"스킬",e.jsx(SkillAccess.Row,{english:isEn})),
        ],
      });
    case "noti": {
      const permDenied = browserPerm === "denied",
        permGranted = browserPerm === "granted",
        toastsOn = d._nToasts ?? !0,
        browserOn = d._nBrowser ?? !1,
        soundOn = d._nSound ?? !1,
        installMode = urlParams.get("noticeInstall") || "new",
        catDef = (k) =>
          k === "turn_completed"
            ? installMode === "legacy"
              ? (d._nc_needs_you ?? !0)
              : !1
            : k !== "factory",
        catVal = (k) => d["_nc_" + k] ?? catDef(k),
        catKeys = notiLegacy
          ? ["needs_you", "failure", "factory", "automation"]
          : ["needs_you", "failure", "turn_completed", "factory", "automation"],
        allOn = catKeys.every((k) => catVal(k)),
        needsOnly =
          catVal("needs_you") &&
          catVal("failure") &&
          catKeys.filter((k) => k !== "needs_you" && k !== "failure").every((k) => !catVal(k)),
        presetIdx = allOn ? 0 : needsOnly ? 1 : 2,
        allChannelsOff = !toastsOn && !browserOn && !soundOn,
        allCatsOff = catKeys.every((k) => !catVal(k)),
        catMeta = {
          needs_you: [
            "확인 필요",
            "병합해야 하는 PR, 확인이 필요한 결정, 충돌, 예산 보류 항목이에요.",
          ],
          failure: ["실패", "내 대화의 실행 실패, 회귀, 정리하지 못한 작업 폴더예요."],
          turn_completed: [
            "일반 대화 완료",
            "일반 대화의 답변이 끝나면 알려요.",
          ],
          factory: ["팩토리 활동", "자체 결정, 리뷰·병합한 PR, 팩토리 실행 실패, 일일 요약이에요."],
          automation: [
            "자동화",
            "예약하거나 자동화한 작업이 끝나면 알려요.",
          ],
        },
        names = changes => Object.entries(changes).map(
          ([key, value]) => catMeta[key][0] + " " + (value ? "켬" : "끔"),
        ).join(", "),
        setCat = (k, v) => notificationSave.save({ [k]: v }, catMeta[k][0] + " 알림을 " + (v ? "켰어요." : "껐어요."), names),
        applyPreset = (idx) => {
          if (idx === 2) {
            notificationSave.say("아래 세부 분류를 바꾸면 직접 선택으로 전환돼요.");
            return;
          }
          const target = (k) => (idx === 0 ? !0 : k === "needs_you" || k === "failure");
          const changed = {};
          for (const k of catKeys) {
            const nv = target(k);
            if (catVal(k) !== nv) changed[k] = nv;
          }
          if (
            !notiLegacy &&
            d._nc_turn_completed === void 0 &&
            installMode === "legacy" &&
            "needs_you" in changed &&
            changed.needs_you !== target("turn_completed")
          )
            changed.turn_completed = target("turn_completed");
          notificationSave.save(changed,
            idx === 0
              ? "지원하는 모든 분류를 켰어요."
              : notiLegacy
                ? "조치가 필요한 항목만 켰어요. 구형 서버에서는 일반 대화 완료도 확인 필요에 포함돼요."
                : "확인 요청과 실패 알림만 켰어요.",
            names,
          );
        };
      return e.jsxs(e.Fragment, {
        children: [
          e.jsx(NotificationSave.Notice, { state: notificationSave, names }),
          SettingsSection(
            isWeb ? "웹 알림 채널" : "웹 알림",
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(SettingRow, {
                  title: "앱 안 알림",
                  sub: "창이 활성일 때 먼저 보여 줘요. 시스템 알림을 띄우지 못하면 여기서 대신 알려요. 신규 설치 기본은 켬이에요.",
                  children: e.jsx(ToggleSwitch, {
                    label: "앱 안 알림",
                    on: toastsOn,
                    update: (v) => h("_nToasts", v),
                  }),
                }),
                e.jsx(SettingRow, {
                  title: "시스템 알림",
                  sub:
                    isWeb && permDenied
                      ? e.jsx("span", {
                          className: "negative",
                          children:
                            "이 브라우저에서 알림을 차단했어요. 앱 안 알림이 켜져 있으면 거기에서 알려요.",
                        })
                      : "다른 창을 보고 있을 때만 알려요. 앱 안 알림과 중복되지 않아요. 신규 설치 기본은 끔이에요.",
                  children: e.jsxs("div", {
                    className: "rowControls",
                    children: [
                      isWeb &&
                        !permGranted &&
                        e.jsx(Button, {
                          className: "soft",
                          onClick: () => {
                            setBrowserPerm("granted"),
                              h("_nBrowser", !0),
                              setNotiMsg("이 브라우저의 시스템 알림 권한을 허용했어요 (예시).");
                          },
                          children: permDenied ? "권한 다시 확인" : "이 브라우저에서 허용",
                        }),
                      e.jsx(ToggleSwitch, {
                        label: "시스템 알림",
                        on: browserOn,
                        update: (v) => h("_nBrowser", v),
                      }),
                    ],
                  }),
                }),
                e.jsx(SettingRow, {
                  title: "알림음",
                  sub: "승인 요청이나 질문이 오면 한 번만 울려요. 신규 설치 기본은 끔이에요.",
                  children: e.jsxs("div", {
                    className: "rowControls",
                    children: [
                      isWeb &&
                        e.jsx(Button, {
                          className: "soft",
                          onClick: () =>
                            setNotiMsg("알림음은 같은 사건당 최대 한 번만 울려요 (예시)."),
                          children: "소리 테스트",
                        }),
                      e.jsx(ToggleSwitch, {
                        label: "알림음",
                        on: soundOn,
                        update: (v) => h("_nSound", v),
                      }),
                    ],
                  }),
                }),
                isWeb &&
                  e.jsx(SettingRow, {
                    title: "테스트 알림 보내기",
                    sub: "이 기기에서만 확인해요. 실제 승인이나 모델 호출은 만들지 않아요.",
                    children: e.jsx(Button, {
                      className: "soft",
                      onClick: () =>
                        setNotiMsg(
                          "이 기기에서만 확인했어요. 실제 승인이나 모델 호출은 만들지 않았어요.",
                        ),
                      children: "테스트",
                    }),
                  }),
              ],
            }),
            e.jsx("small", {
              children: isWeb
                ? "채널 선택은 서버에 저장돼요. 시스템 권한과 테스트는 이 브라우저 기준이며, 웹 설정은 Mac 시스템 알림을 제어하지 않아요."
                : "이 서버에 연결한 웹에서만 적용돼요. 웹 설정은 Mac 시스템 알림을 제어하지 않아요.",
            }),
          ),
          SettingsSection(
            "알림 받을 항목",
            e.jsxs(e.Fragment, {
              children: [
                (allChannelsOff || allCatsOff) &&
                  e.jsx(SettingRow, {
                    title: "대기 유지 안내",
                    sub: e.jsx("span", {
                      className: "warning",
                      role: "status",
                      "aria-live": "polite",
                      children:
                        "알림을 꺼도 승인 요청과 질문은 확인함에 남아요.",
                    }),
                  }),
                e.jsx(SettingRow, {
                  title: "요약 선택",
                  sub: "세부 항목을 바꾸면 선택이 함께 바뀌어요.",
                  children: e.jsx(SegmentControl, {
                    labels: ["전체", "확인 필요", "직접 선택"],
                    active: presetIdx,
                    set: applyPreset,
                    disabled: notificationSave.busy,
                  }),
                }),
                notiLegacy && e.jsx("small", {
                  role: "status", children: "이 서버에서는 일반 대화 완료도 확인 필요에 포함돼요.",
                }),
                catKeys.map((k) =>
                  e.jsx(
                    SettingRow,
                    {
                      title: catMeta[k][0],
                      sub: catMeta[k][1],
                      children: e.jsx(ToggleSwitch, {
                        label: catMeta[k][0],
                        on: catVal(k),
                        disabled: notificationSave.busy,
                        update: (v) => setCat(k, v),
                      }),
                    },
                    k,
                  ),
                ),
              ],
            }),
            e.jsx("small", {
              children:
                "웹과 모바일에 함께 쓰이는 분류예요. 승인·질문은 분류를 꺼도 확인 대기로 남아요. 실제 알림 전달은 전달 권한과 기기 채널에 따라 달라져요.",
            }),
          ),
          notificationSave.message && notificationSave.status !== "saved" &&
            e.jsx("small", {
              role: "status",
              style: { display: "block", marginTop: 12 },
              children: notificationSave.message,
            }),
          notificationSave.detail && urlParams.get("noticeLog") === "visible" &&
            e.jsx("small", {
              role: "status",
              style: { display: "block", marginTop: 6, color: "var(--fg3)" },
              children: notificationSave.detail,
            }),
        ],
      });
    }
    case "voice": {
      const vHosts = [
          {
            name: "이 Mac 서버",
            localOk: !0,
            installed: ["base.en", "base"],
            note: "음성 인식 도구 준비됨",
          },
          {
            name: "원격 작업 서버",
            localOk: !1,
            installed: ["base.en"],
            note: "음성 인식 도구 미준비 · 사용 불가",
          },
        ],
        vEngs = ["browser", "local", "openai", "elevenlabs"],
        vEngLabels = ["브라우저", "로컬 Whisper", "OpenAI", "ElevenLabs"],
        vLangs = ["auto", "ko", "en-US"],
        vLangLabels = ["자동 (기본 보존)", "한국어 (ko)", "English (en-US)"],
        vModels = ["tiny.en", "tiny", "base.en", "base", "small.en", "small"],
        host = vHosts[voiceHost] || vHosts[0],
        vEngine = d._vEngine ?? (edge0 ? "local" : "browser"),
        vLang = d._vLang ?? (edge0 ? "ko" : "auto"),
        vModel = d._vModel ?? "base.en",
        vEngOnly = vModel.endsWith(".en"),
        vInstalled = host.installed.includes(vModel),
        vLocalReady = host.localOk && vInstalled,
        vMulti = host.installed.find((m) => !m.endsWith(".en")),
        vWarnKo = vEngine === "local" && vEngOnly && vLang === "ko",
        vTarget =
          vEngine === "browser"
            ? "브라우저 음성 기능 · 기기 내 전용 미보장 (음성이 브라우저 제공자 서버로 전달될 수 있어요)"
            : vEngine === "local"
              ? !host.localOk
                ? "연결한 서버 · " +
                  host.name +
                  " · 사용 불가 (외부 제공자 미전송 · " +
                  host.note +
                  ")"
                : !vInstalled
                  ? "연결한 서버 · " +
                    host.name +
                    " · 모델 미설치 · 사용 불가 (외부 제공자 미전송 · 자동 다운로드 없음)"
                  : "연결한 서버 · " +
                    host.name +
                    " · 사용 가능 (외부 제공자 미전송 · " +
                    host.note +
                    ")"
              : "외부 제공자 · " +
                (vEngine === "openai" ? "OpenAI" : "ElevenLabs") +
                " · 기기와 연결 서버를 벗어남 (유료 호출 · API 키 필요)",
        vModelLabels = vModels.map(
          (m) =>
            m +
            (host.installed.includes(m) ? " (설치됨)" : " (미설치)") +
            (m.endsWith(".en") ? " · 영어 전용" : " · 다국어"),
        );
      return e.jsxs(e.Fragment, {
        children: [
          isWeb && SettingsSection("듣기", e.jsx(SettingRow, {
            title: "답변 읽기",
            sub: "답변 메뉴에서 한 번 읽거나 멈출 수 있어요.",
            onClick: () => openDetail("readReply"),
          })),
          !isWeb &&
            SettingsSection(
              "이 Mac 받아쓰기 (기기 내 도우미)",
              e.jsxs(e.Fragment, {
                children: [
                  e.jsx(SettingRow, {
                    title: "처리 위치",
                    sub: "Mac 기기 내 도우미가 이 Mac에서 처리해요. 음성이 기기를 벗어나지 않으며 아래 웹·서버 설정과 따로 동작해요.",
                    children: e.jsx("span", {
                      className: "positive",
                      children: "이 Mac · 기기 내 처리",
                    }),
                  }),
                  e.jsx(SettingRow, {
                    title: "인식 언어",
                    sub: "Mac 기기 내 도우미는 시스템 언어를 따라요.",
                    children: "시스템 설정 따름",
                  }),
                  e.jsx(SettingRow, {
                    title: "녹음을 마치면",
                    children: e.jsx(SelectField, {
                      list: ["초안에 추가", "바로 전송"],
                      label: "녹음을 마치면",
                      index: d.voiceAfter || 0,
                      set: (w) => h("voiceAfter", w),
                    }),
                  }),
                ],
              }),
            ),
          SettingsSection(
            isWeb ? "받아쓰기 (녹음 전 확인)" : "웹 · 서버에 저장되는 받아쓰기 설정",
            e.jsxs(e.Fragment, {
              children: [
                vWarnKo &&
                  e.jsxs("div", {
                    className: "netline cached",
                    role: "status",
                    "aria-live": "polite",
                    children: [
                      e.jsx("span", {
                        className: "netlabel",
                        children:
                          host.localOk && vMulti
                            ? "한국어와 영어 전용 모델(" +
                              vModel +
                              ")은 맞지 않아요. 설치된 다국어 모델(" +
                              vMulti +
                              ") 모델로 바꿔 보세요."
                            : "한국어와 영어 전용 모델(" +
                              vModel +
                              ")은 맞지 않고 바로 쓸 다국어 모델이 없어요. 기존 모델(" +
                              vModel +
                              ")을 유지하고 외부 제공자로 바꾸지 않아요.",
                      }),
                      host.localOk &&
                        vMulti &&
                        e.jsx(Button, {
                          onClick: () => {
                            h("_vModel", vMulti),
                              setVoiceMsg(
                                "직접 선택으로 " +
                                  vMulti +
                                  "(다국어 · 설치됨)로 바꿨어요.",
                              );
                          },
                          children: vMulti + "로 바꾸기",
                        }),
                    ],
                  }),
                e.jsx(SettingRow, {
                  title: "연결 서버 (처리 대상)",
                  sub: "서버를 바꾸면 처리 대상·설치 모델·사용 가능 상태를 새로 확인해요.",
                  children: e.jsx(SelectField, {
                    list: vHosts.map((x) => x.name),
                    label: "연결 서버",
                    index: voiceHost,
                    set: (idx) => {
                      setVoiceHost(idx),
                        setVoiceMsg(
                          "연결 서버를 바꿨어요. 처리 대상: " +
                            vHosts[idx].name +
                            " · 설치 모델: " +
                            vHosts[idx].installed.join(", ") +
                            " · " +
                            vHosts[idx].note +
                            " · 기존 모델 유지",
                        );
                    },
                  }),
                }),
                e.jsx(SettingRow, {
                  title: "받아쓰기 엔진",
                  children: e.jsx(SegmentControl, {
                    labels: vEngLabels,
                    active: Math.max(0, vEngs.indexOf(vEngine)),
                    set: (idx) => {
                      h("_vEngine", vEngs[idx]),
                        setVoiceMsg(
                          "녹음 전에 음성이 전송될 곳을 확인해 주세요.",
                        );
                    },
                  }),
                }),
                e.jsx(SettingRow, {
                  title: "녹음 전 처리 위치",
                  sub: e.jsx("span", {
                    className:
                      vEngine === "local" && !vLocalReady
                        ? "negative"
                        : vEngine === "browser" || vEngine === "openai" || vEngine === "elevenlabs"
                          ? "warning"
                          : "positive",
                    children: vTarget,
                  }),
                }),
                e.jsx(SettingRow, {
                  title: "인식 언어",
                  sub:
                    vEngine === "browser"
                      ? "자동은 브라우저 언어를 따르며 기기 내 전용을 보장하지 않아요."
                      : vEngOnly && vEngine === "local"
                        ? "현재 모델(" +
                          vModel +
                          ")은 영어 전용이라 한국어 힌트를 반영하지 않아요. 기본값 자동과 기존 설치를 보존해요."
                        : "기본값 자동을 보존해요.",
                  children: e.jsx(SelectField, {
                    list: vLangLabels,
                    label: "인식 언어",
                    index: Math.max(0, vLangs.indexOf(vLang)),
                    set: (idx) => {
                      h("_vLang", vLangs[idx]), setVoiceMsg("");
                    },
                  }),
                }),
                vEngine === "local" &&
                  e.jsx(SettingRow, {
                    title: "로컬 모델",
                    sub:
                      "설치됨: " +
                      host.installed.join(", ") +
                      " · 선택 모델: " +
                      (vInstalled ? "설치됨" : "미설치") +
                      " · " +
                      (vEngOnly ? "영어 전용" : "다국어") +
                      " (자동 다운로드 없음)",
                    children: e.jsx(SelectField, {
                      list: vModelLabels,
                      label: "로컬 모델",
                      index: Math.max(0, vModels.indexOf(vModel)),
                      set: (idx) => {
                        h("_vModel", vModels[idx]),
                          setVoiceMsg("사용할 모델을 바꿨어요.");
                      },
                    }),
                  }),
              ],
            }),
          ),
          voiceMsg &&
            e.jsx("small", {
              role: "status",
              style: { display: "block", marginTop: 12 },
              children: voiceMsg,
            }),
        ],
      });
    }
    case "keys":
      return p("대화와 이동", [
        ["새 대화", "⌘ N"],
        ["검색", "⌘ K"],
        ["설정 열기", "⌘ ,"],
        ["작업 패널", "⌘ \\"],
        ["창 닫기", "Esc"],
      ]);
    case "safety":
      return e.jsxs(e.Fragment, {
        children: [
          p("실행 권한", [
            ["새 대화", ["먼저 묻기", "읽기 전용", "자동"]],
            ["예약 작업", ["읽기 전용", "먼저 묻기"]],
          ]),
          SettingsSection("적용 범위", e.jsx(SettingRow, {
            title: SettingsDetail.pages.permissionScope[1],
            sub: "현재 대화에 적용한 권한과 프로젝트 예외를 확인해요.",
            onClick: () => openDetail("permissionScope"),
          })),
          p("휴대폰에서 허용할 작업", [
            ["계정 선택", !0],
            ["계정 관리", !1],
            ["비밀 값 입력", !1],
          ]),
          isWeb && e.jsx(SkillEvaluation.Entry,{}),
        ],
      });
    case "conversation":
      return e.jsx(ConversationSettings.Panel, { values: d, set: h, detail: openDetail });
    case "jobs":
      return e.jsxs(e.Fragment, {
        children: [
          e.jsx(RestartStatus.Preferences, {values:d,set:h,disconnected:j}),
          p("자동 실행", [["PR 피드백 알림", !0]]),
          SettingsSection(
            "작업 폴더",
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(SettingRow, {
                  title: "대화를 보관하거나 영구 삭제할 때",
                  sub: "앱에서 만든 폴더에 변경 사항이 없으면 바로 정리할 수 있어요. 기간을 7일로 정해도 그전에 삭제될 수 있어요.",
                }),
                e.jsx(SettingRow, {
                  title: "보관한 작업 폴더 다시 정리",
                  sub: "끄면 기간에 따른 정리만 멈춰요. 사용 중이거나 변경 사항이 있는 폴더는 보존해요. 대화를 복구해도 이미 삭제한 폴더는 돌아오지 않아요.",
                  children: e.jsx(ToggleSwitch, {
                    label: "보관한 작업 폴더 다시 정리",
                    on: wtOn,
                    update: (v) => h("_wtCleanup", v),
                  }),
                }),
                e.jsx(SettingRow, {
                  title: "기간 정리 기준",
                  sub: "보관한 대화를 마지막으로 갱신한 날부터 계산해요. 1~365일 중에서 선택할 수 있어요. 기본은 7일이에요.",
                  children: e.jsxs("div", {
                    className: "numBox",
                    "aria-label": "기간 정리 일수",
                    children: [
                      e.jsx(Button, {
                        title: "하루 줄이기",
                        disabled: !wtOn || wtDays <= 1,
                        onClick: () => h("_wtDays", Math.max(1, wtDays - 1)),
                        children: "−",
                      }),
                      e.jsx(NaraControls.Input, {
                        type: "number",
                        min: 1,
                        max: 365,
                        value: wtDays,
                        "aria-label": "보관 폴더 정리 기준 일수",
                        disabled: !wtOn,
                        onChange: (ev) =>
                          h(
                            "_wtDays",
                            Math.min(365, Math.max(1, parseInt(ev.target.value, 10) || 7)),
                          ),
                      }),
                      e.jsx("span", { className: "numUnit", children: "일" }),
                      e.jsx(Button, {
                        title: "하루 늘리기",
                        disabled: !wtOn || wtDays >= 365,
                        onClick: () => h("_wtDays", Math.min(365, wtDays + 1)),
                        children: "+",
                      }),
                    ],
                  }),
                }),
              ],
            }),
          ),
          SettingsSection(
            "업데이트",
            e.jsx(SettingRow, {
              title: "업데이트 확인 방식",
              sub: "업데이트 화면 한 곳에서만 바꿀 수 있어요.",
              onClick: () => r("updates"),
              children: e.jsx("span", { className: "rowValue", children: modeLabel }),
            }),
          ),
        ],
      });
    case "review":
      return e.jsx(e.Fragment, {
        children: p("리뷰 방식", [
          ["저장소", defaultProjects],
          ["최대 검토 횟수", ["3회", "2회", "1회"]],
        ]),
      });
    case "schedule":
      return e.jsx(_C, { network: l, blocked: j, botList: x });
    case "bots":
      return e.jsx(E9, { kind: i, values: d, set: h, botList: x, go: r, blocked: j });
    case "privacy":
      return e.jsx(PrivacySettings.Panel, { web:isWeb, values:d, set:h, go:r, blocked:j });
    case "updates":
      return e.jsx(UpdateCenter, { network: l });
    case "server":
      return e.jsxs(e.Fragment, {
        children: [
          SettingsSection(
            isWeb || urlParams.get("controlCase")==="remote" ? "연결된 서버" : "이 Mac",
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(SettingRow, { title: "버전", children: "0.7.14 (6)" }),
                e.jsx(SettingRow, {
                  title: "업데이트 확인 방식",
                  sub: "업데이트 화면 한 곳에서만 바꿀 수 있어요.",
                  onClick: () => r("updates"),
                  children: e.jsx("span", { className: "rowValue", children: modeLabel }),
                }),
              ],
            }),
          ),
          e.jsx(PrivacySettings.Server, { web:isWeb, values:d, set:h, blocked:j }),
          p("원격 접속", [["Tailscale HTTPS", j || urlParams.get("controlCase")==="offline" ? "연결 끊김" : "연결됨"]]),
        ],
      });
  }
}
