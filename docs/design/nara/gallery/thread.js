const bm = [
  "dropDrawer",
  "dropBot",
  "dropCatalog",
  "threadDrop",
  "reconnect",
  "retrying",
  "dropNew",
  "dropPanel",
  "dropSettings",
  "dropUsage",
  "dropProject",
  "dropConfirm",
  "dropLogin",
].includes(currentScreen);
const Lm = "바뀐 파일을 한 번 더 확인해 줘.";
function NetworkBanner({ network: l, cached: i = !1 }) {
  const { phase: r, retry: c } = l;
  if (l.covered || r === "online") return null;
  const u = r !== "lost";
  return e.jsxs("div", {
    className: joinClasses("netline", i && "cached"),
    role: "status",
    "aria-live": "polite",
    "aria-atomic": "true",
    children: [
      u ? e.jsx(J0, { size: 15, className: "spin" }) : e.jsx(Am, { size: 15 }),
      e.jsx("span", {
        className: "netlabel",
        children:
          r === "auth"
            ? "로그인 상태 확인 중"
            : u
              ? "MacBook Pro에 다시 연결하는 중"
              : "연결이 끊겼어요",
      }),
      e.jsx("time", { children: i ? "13:20 기준" : "13:20까지 받음" }),
      r !== "auto" &&
        e.jsx(Button, { disabled: u, onClick: c, children: u ? "확인 중" : "다시 연결" }),
    ],
  });
}
function OfflineNotice({ blocked: l, resume: i, done: r }) {
  return currentScreen !== "limitSwitch"
    ? null
    : e.jsx("div", {
        className: "result altQuota",
        children: r
          ? e.jsxs(e.Fragment, {
              children: [
                e.jsx("b", { children: "업무 계정으로 새 대화를 열었어요" }),
                e.jsx("p", { children: "이전 대화는 그대로 남아 있어요." }),
              ],
            })
          : e.jsxs(e.Fragment, {
              children: [
                e.jsx("b", { children: "개인 계정의 5시간 한도를 다 썼어요" }),
                e.jsx("p", { children: "Codex · 업무 계정은 주간 한도가 48% 남았어요." }),
                e.jsx(Button, {
                  disabled: l,
                  className: "primary",
                  onClick: i,
                  children: "업무 계정으로 이어가기",
                }),
              ],
            }),
      });
}
const bodySlot = document.getElementById("body-slot");
const mountBodySlot = node => node?.replaceChildren(bodySlot.content.cloneNode(true));

function ComposerArea({
  network: l,
  composer: i,
  mirror: r,
  botList: c,
  resume: u,
  blocked: d,
  noAccount: h,
  thread: x,
  project: j,
  model: p, choice, onBoard,
  models,
  go: y,
  openPanel: g,
  messages: S,
  send: v,
  draft: k,
  write: A,
}) {
  const z = x === defaultThreadTitle,
    naraNarrowJump = currentScreen === "action950",
    w = j === -2 ? x : "한결",
    [replyTargets, setReplyTargets] = React.useState({}),
    replyKey = j + ":" + x,
    replyBot = replyTargets[replyKey] ?? "모든 봇",
    setReplyBot = (next) => setReplyTargets((prev) => ({ ...prev, [replyKey]: next })),
    showReplyTarget = j === -2 || urlParams.has("botRoom"),
    N = (D, Z) =>
      e.jsxs("div", {
        className: "response",
        children: [
          e.jsxs("div", {
            className: "speaker",
            children: [
              e.jsx(BotFace, {
                preset: resolveBotPreset(
                  c,
                  Math.max(
                    0,
                    c.findIndex((H) => H[0] === w),
                  ),
                ),
              }),
              w,
              e.jsx("time", { children: Z }),
            ],
          }),
          e.jsx("div", { className: "prose", children: D }),
        ],
      }),
    T = React.useRef();
  return (
    React.useEffect(() => {
      T.current && (T.current.scrollTop = T.current.scrollHeight);
    }, [x, S.length, models.pending]),
    e.jsxs("div", {
      className: "chat",
      children: [
        z && pmIllustration
          ? e.jsx(PmHistory, { models, blocked:d })
          : z && conversationExample
          ? e.jsx(NaraFlows.Chat, { preview:l.skillPreview, messages:S, models, blocked:d })
          : z && l.team
          ? e.jsx(TeamWork.Chat, { model:l.team, onBoard, messages:S, models, blocked:d })
          : z && currentScreen !== "limitSwitch"
          ? e.jsx(qC, {
              phone: naraNarrowJump,
              activity: naraNarrowJump && !r.open ? r.trigger : void 0,
              after: S,
              models,
              blocked: d,
              network: l,
              botList: c,
              openPanel: g,
            })
          : e.jsx("div", {
              className: "scroll",
              ref: T,
              children: e.jsxs("article", {
                children: [
                  z
                    ? e.jsxs(e.Fragment, {
                        children: [
                          e.jsx(SentMessage, { text: "대화가 많아지면 검색이 느려져. 어디서 시간이 걸리는지 봐줘.", sentAt: "13:02" }),
                          N(
                            e.jsxs(e.Fragment, {
                              children: [
                                e.jsx("p", {
                                  children:
                                    "검색할 때마다 대화 본문을 전부 읽고 있었어요. 검색용 색인을 만들어서 같은 대화 1만 건으로 다시 측정했어요.",
                                }),
                                e.jsxs("div", {
                                  className: "result",
                                  children: [
                                    e.jsxs("div", {
                                      className: "between",
                                      children: [
                                        e.jsx("b", { children: "대화 검색" }),
                                        e.jsx("small", { children: "같은 검색어로 20회 측정" }),
                                      ],
                                    }),
                                    [
                                      ["중앙값", "420 ms", "86 ms"],
                                      ["가장 느린 5%", "810 ms", "154 ms"],
                                    ].map(([D, Z, H]) =>
                                      e.jsxs(
                                        "div",
                                        {
                                          className: "metrics",
                                          children: [
                                            e.jsx("span", { children: D }),
                                            e.jsx("span", { children: Z }),
                                            e.jsx(Cm, { size: 15 }),
                                            e.jsx("b", { children: H }),
                                          ],
                                        },
                                        D,
                                      ),
                                    ),
                                  ],
                                }),
                              ],
                            }),
                            "오후 1:04",
                          ),
                          e.jsx(SentMessage, { text: "새로 쓴 대화도 바로 검색돼?", sentAt: "13:08" }),
                          N(
                            e.jsxs(e.Fragment, {
                              children: [
                                e.jsx("p", {
                                  children:
                                    "네. 메시지를 저장할 때 색인도 같이 갱신해요. 새 메시지와 수정한 메시지는 바로 검색되고, 삭제한 메시지는 결과에서 빠져요.",
                                }),
                                e.jsxs(Button, {
                                  className: "diffLink",
                                  icon: Fc,
                                  onClick: () => g(0),
                                  children: [
                                    "변경 파일 2개 ",
                                    e.jsx("span", { className: "positive", children: "+38" }),
                                    e.jsx("span", { className: "negative", children: "−12" }),
                                    e.jsx("span", { className: "grow" }),
                                    e.jsx("small", { children: "검토" }),
                                    e.jsx(Bi, { size: 15 }),
                                  ],
                                }),
                                e.jsxs("div", {
                                  className: "verified",
                                  children: [e.jsx(Zr, { size: 15 }), "검색 테스트 8개 통과"],
                                }),
                              ],
                            }),
                            "오후 1:09",
                          ),
                        ],
                      })
                    : x !== "새 대화"
                      ? N(
                          j === -2
                            ? "무엇을 도와드릴까요?"
                            : x + "에 관한 대화예요. 이어서 할 일을 알려 주세요.",
                          "오후 1:12",
                        )
                      : null,
                  currentScreen === "limitSwitch" &&
                    (z || x === defaultThreadTitle + " · 이어서") &&
                    e.jsx(OfflineNotice, { blocked: d, resume: u, done: !z }),
                  e.jsx(ConversationTail, { messages: S, models, blocked: d }),
                ],
              }),
            }),
        x === defaultThreadTitle && !conversationExample && !l.team && !r.open && !naraNarrowJump && r.trigger,
        z &&
          zr.includes(currentScreen) &&
          !l.answers[0].submitted &&
          e.jsx(VC, { count: S.length, network: l, blocked: d }),
        e.jsx(NaraComposer, {
          skillPreview:l.skillPreview,
          theme: i.theme,
          draft: k,
          write: A,
          open: y,
          send: v,
          disabled: d || h || models.busy || (!i.file && !k.trim()),
          label: z && zr.includes(currentScreen) ? "메시지 보내기" : "보내기",
          placeholder: w + "에게 메시지 보내기",
          file: e.jsx(Pm, { ...i, blocked: d }),
          replyTarget: showReplyTarget
            ? e.jsx(ReplyTargetPicker, {
                value: replyBot,
                options: ["모든 봇", "자동", ...c.map(bot => bot[0])],
                onChange: setReplyBot,
                disabled: d || h,
              })
            : null,
          model: e.jsx(ModelModes.Trigger, {
            choice, library:l.accountExample, title:p, bot:models.role || w, onOpen:()=>y("model"), disabled:d || models.switching,
          }),
          onKeyDown: (D) => {
            !d &&
              !h &&
              D.key === "Enter" &&
              !D.shiftKey &&
              !D.nativeEvent.isComposing &&
              (D.preventDefault(), v());
          },
        }),
      ],
    })
  );
}
const L9 = [
  ["검토", Fc],
  ["파일", gd],
  ["터미널", Mm],
  ["브라우저", wu],
  ["별도 질문", gx],
  ["백그라운드 작업", nm],
];
const xx = () =>
  urlParams.has("activityCase")
    ? "threadActivity"
    : !Ru(currentScreen) && currentScreen in Kc && !currentScreen.startsWith("thread")
      ? currentScreen
      : "thread";
const o1 = (l) =>
  ({
    learnAdd: "learnView",
    assignCheck: "assignView",
    assignView: "hostView",
    fileDetail: "resultsView",
    scopeView: "resumeView",
    workerLost: "fleetView",
    workerDone: "fleetView",
    todoNew: "todo",
    todoLog: "todo",
    reportView: "resultsView",
    prView: "issuesView",
  })[l] || "thread";
const gm = [
  ["search.rs", "+26", "−9"],
  ["messages.rs", "+12", "−3"],
];
const Gv = [
  [
    ["  ", "pub fn search(query: &str) -> Result {"],
    ["−", "    let rows = read_all()?;"],
    ["−", "    scan(&rows, query)"],
    ["+", "    let index = self.index()?;"],
    ["+", "    let hits = index.search(query)?;"],
    ["+", "    load_messages(hits)"],
    ["  ", "}"],
  ],
  [
    ["  ", "fn save(msg: Message) -> Result {"],
    ["−", "    messages.insert(msg)"],
    ["+", "    let id = messages.insert(&msg)?;"],
    ["+", "    index.update(id, &msg.body)?;"],
    ["+", "    Ok(())"],
    ["  ", "}"],
  ],
];
function MobileThreadSheet({ tab: l, set: i, dismiss: r, blocked: c }) {
  const [u, d] = React.useState(0),
    [h, x] = React.useState(""),
    [j, p] = React.useState("");
  let y = [
    e.jsx("div", {
      children: gm.map(([g, S, v], k) =>
        e.jsxs(
          "details",
          {
            open: !k,
            children: [
              e.jsxs("summary", {
                children: [
                  e.jsx(Bi, { size: 15 }),
                  e.jsx("b", { children: g }),
                  e.jsx("span", { className: "grow" }),
                  e.jsx("span", { className: "positive", children: S }),
                  e.jsx("span", { className: "negative", children: v }),
                ],
              }),
              e.jsx("div", {
                className: "code",
                children: Gv[k].map(([A, z], w) =>
                  e.jsxs(
                    "div",
                    {
                      className: A === "+" ? "add" : A === "−" ? "del" : "",
                      children: [e.jsx("em", { children: w + 42 }), A, " ", z],
                    },
                    w,
                  ),
                ),
              }),
            ],
          },
          g,
        ),
      ),
    }),
    e.jsxs(e.Fragment, {
      children: [
        e.jsx("div", {
          className: "line",
          children: gm.map(([g], S) =>
            e.jsx(Button, { active: u === S, onClick: () => d(S), children: g }, S),
          ),
        }),
        e.jsx("pre", {
          children: Gv[u]
            .filter((g) => g[0] !== "−")
            .map((g) => g[1])
            .join(`
`),
        }),
      ],
    }),
    e.jsxs("pre", {
      children: [
        "~/agentflow-desk  main",
        `

`,
        "$ cargo test search",
        `
`,
        "running 8 tests",
        `

`,
        "test result: ok. 8 passed",
        `
`,
        "$ ",
      ],
    }),
    e.jsxs(e.Fragment, {
      children: [
        e.jsx("div", { className: "search", children: "localhost · 대화 검색" }),
        e.jsx(SettingRow, { title: "대화 검색 속도 개선", sub: "새로 쓴 대화도 바로 검색돼?" }),
      ],
    }),
    e.jsxs(e.Fragment, {
      children: [
        e.jsx("p", { children: "이 스레드의 맥락으로 따로 질문해요." }),
        j && e.jsx(SentMessage, j),
        e.jsxs(NaraControls.Form, {
          className: "line",
          onSubmit: (g) => {
            g.preventDefault();
            if (c || !h.trim()) return;
            p(SentMessage.create(h.trim()));
            x("");
          },
          children: [
            e.jsx(NaraControls.Input, {
              placeholder: "질문 입력",
              value: h,
              onChange: (g) => x(g.target.value),
            }),
            e.jsx(Button, {
              icon: mx,
              title: "질문",
              type: "submit",
              disabled: c || !h.trim(),
            }),
          ],
        }),
      ],
    }),
    e.jsx(SettingRow, { icon: Zr, title: "검색 테스트", sub: "8개 통과 · 12초", children: "완료" }),
  ][l];
  return e.jsxs("div", {
    className: "work",
    children: [
      e.jsxs("div", {
        className: "tools",
        children: [
          L9.map(([g, S], v) =>
            e.jsx(
              Button,
              {
                icon: S,
                title: g,
                "aria-pressed": v === l,
                active: v === l,
                onClick: () => i(v),
                children: v === l ? g : null,
              },
              g,
            ),
          ),
          e.jsx("span", { className: "grow" }),
          CloseButton(r, "작업 패널 닫기"),
        ],
      }),
      e.jsxs("div", {
        className: "workbody",
        children: [
          l === 0 &&
            e.jsxs("div", {
              className: "between",
              children: [
                e.jsx("h3", { children: "변경 파일 2개" }),
                e.jsxs("span", { className: "hint", children: [e.jsx(km, { size: 14 }), "main"] }),
              ],
            }),
          y,
        ],
      }),
    ],
  });
}

function useEarlierTurns() {
  const pages = [
    ["검색이 느려진 시점을 확인해 줘.", "지난주 검색 기록과 비교할게요."],
    ["대화 검색 속도를 개선하고 싶어.", "먼저 같은 조건에서 검색 시간을 재 볼게요."],
  ];
  const [count, setCount] = React.useState(0);
  const [phase, setPhase] = React.useState("idle");
  const pending = React.useRef(null);
  const requests = React.useRef(0);
  const anchor = React.useRef(null);
  React.useEffect(() => () => clearTimeout(pending.current), []);
  React.useLayoutEffect(() => {
    if (!anchor.current) return;
    const { log, top, height } = anchor.current;
    log.scrollTop = top + log.scrollHeight - height;
    anchor.current = null;
  }, [count]);
  const load = event => {
    if (pending.current !== null || count === pages.length) return;
    const log = event.currentTarget.closest(".historyWrap").querySelector(".historyLog");
    requests.current++;
    setPhase("loading");
    pending.current = setTimeout(() => {
      pending.current = null;
      if (urlParams.get("historyCase") === "failure" && requests.current === 1) {
        setPhase("failed");
        return;
      }
      anchor.current = { log, top: log.scrollTop, height: log.scrollHeight };
      setCount(count + 1);
      setPhase(count + 1 === pages.length ? "end" : "success");
    }, 650);
  };
  const labels = { idle: "이전 턴 더 보기", loading: "이전 턴을 불러오는 중...", failed: "불러오지 못했어요 · 다시 시도", success: "이전 턴 더 보기", end: "대화의 시작입니다" };
  return {
    control: e.jsx("div", {
      className: "earlierTurns", "data-part": "earlier-turns", "data-state": phase, "data-requests": requests.current,
      "aria-live": "polite",
      children: e.jsx(NaraControls.Button, {
        onClick: load, disabled: phase === "loading" || phase === "end", children: labels[phase],
      }),
    }),
    messages: pages.slice(0, count).reverse().map(([question, answer]) =>
      e.jsxs("div", { className: "turnPair", "data-part": "earlier-turn", children: [
        e.jsx(SentMessage, { text: question }),
        e.jsx("div", { className: "prose", children: answer }),
      ] }, question)),
  };
}
