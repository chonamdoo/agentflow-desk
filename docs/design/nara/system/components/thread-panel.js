function ThreadPanel({
  activity,
  worker = {},
  team,
  editable = false,
  visible: l = !0,
  offset: i,
  inPanel: r = !1,
  showMirror: c,
  thread: u,
  work: x,
  saveWork: j,
  openPanel: p,
  mobile: y,
  inside: g,
  insideSet: S,
  blocked: v,
}) {
  const [k, A] = React.useState("thread"),
    [z, w] = React.useState(""),
    [N, T] = React.useState(""),
    D = g || k,
    Z = (Me) => (Me === "liveView" ? c() : (S || A)(Me)),
    H = React.useRef();
  ReactDefault.useLayoutEffect(() => {
    var Me;
    l &&
      i &&
      H.current &&
      ((Me = i.current) == null ? void 0 : Me.key) === u + D &&
      (H.current.scrollTop = i.current.top);
  }, [u, D, i, l]);
  const U = u === defaultThreadTitle,
    W = vx.includes(u),
    q = Bm.includes(u),
    oe = x[u] || {
      items: U
        ? [
            ["검색 색인 갱신", "끝냄", "검색 테스트 8개 통과"],
            ["검색 응답 시간 측정", "끝냄", "중앙값 86 ms"],
            ["기존 대화 호환성 확인", "진행 중", "이전 버전에서 저장한 대화로 검사"],
            ["검토 의견 반영", "할 일", "리뷰가 끝난 뒤 변경 사항 확인"],
          ]
        : W
          ? [["변경 범위 확인", "할 일", ""]]
          : q
            ? [["연결 테스트", "진행 중", ""]]
            : [],
      log: U ? ["검색 응답 시간 측정 · 끝냄", "검색 색인 갱신 · 끝냄"] : [],
    },
    { items: J, log: se } = oe,
    F = (Me) => {
      v || j({ ...x, [u]: { ...oe, ...Me } });
    },
    de = (Me, tt) =>
      F({
        items: J.map((it, ft) => (ft === Me ? [it[0], tt, it[2]] : it)),
        log: [J[Me][0] + " · " + tt, ...se],
      }),
    B = () => {
      v ||
        !z.trim() ||
        (F({
          items: J.concat([[z.trim(), "할 일", N.trim()]]),
          log: [z.trim() + " · 추가", ...se],
        }),
        w(""),
        T(""),
        Z("todo"));
    },
    [Y, Q] = React.useState(0),
    [O, ne] = React.useState(!1),
    [ie, E] = React.useState(!1),
    L = oe.assigned ?? worker.assigned,
    re = oe.recovered || !worker.lost,
    pe = oe.completed || worker.done,
    Ke = [
      ["웹 테스트", (oe.plan ?? Y) === 1 ? "이 Mac" : "클라우드 · 서울", wu],
      ["iPhone 호환성 검사", "이 Mac", sa],
    ].map(([Me, tt, it], ft) =>
      e.jsx(
        SettingRow,
        {
          title: Me,
          icon: it,
          sub: tt,
          children: e.jsx("small", {
            children:
              D === "fleetView" || D === "workerLost" || D === "workerDone"
                ? ft === 0 || pe
                  ? "통과"
                  : re
                    ? "실행 중"
                    : "확인 필요"
                : "예정",
          }),
        },
        Me,
      ),
    ),
    Xe = (Me, tt, it = !1) =>
      e.jsx(NaraControls.Button, {
        className: "primary railCTA",
        disabled: v || it,
        onClick: tt,
        children: Me,
      }),
    Ge = J.filter((Me) => Me[1] === "끝냄").length,
    De =
      oe.steps ||
      (U
        ? ["색인 갱신", "검색 테스트", "호환성 검사", "변경 검토"]
        : W
          ? ["설정 읽기", "변경 범위 확인"]
          : q
            ? ["기기 찾기", "연결 테스트"]
            : []),
    Re = U ? De.indexOf("호환성 검사") : 1,
    Le = (Me, tt, it, ft) =>
      e.jsx(SettingRow, {
        title: it || Kc[Me],
        icon: tt,
        onClick: () => Z(Me),
        children: e.jsx("span", { children: ft }),
      }),
    [bt, Pe] = React.useState(null),
    jt = (Me, tt) => {
      const it = bt.slice();
      ([it[Me], it[tt]] = [it[tt], it[Me]]), Pe(it);
    },
    He = e.jsxs(e.Fragment, {
      children: [
        e.jsxs("div", {
          className: "threadTop",
          children: [
            e.jsx("b", { children: u }),
            e.jsx("span", {
              className: "stateTag" + (q ? " active" : ""),
              children: pe && U ? "결과 도착" : Hv(u),
            }),
          ],
        }),
        e.jsxs(NaraControls.Button, {
          className: "machine",
          onClick: () => Z("hostView"),
          children: [
            e.jsx(sa, { size: 15 }),
            U ? "클라우드 · 서울" : "이 Mac",
            " ",
            U &&
              e.jsxs(e.Fragment, {
                children: [e.jsx("span", { children: "·" }), e.jsx(km, { size: 14 }), "main"],
              }),
            e.jsx(Bi, { size: 14 }),
          ],
        }),
        U && L && Le("fleetView", Mu, null, pe ? "결과 2개" : "작업 2개"),
        De.length > 0 &&
          !pe &&
          e.jsxs(NaraControls.Button, {
            className: "flowCard",
            onClick: () => Z("progressView"),
            children: [
              e.jsxs("span", {
                className: "between",
                children: [
                  e.jsx("b", { children: De[Re] }),
                  e.jsxs("small", {
                    children: [Re + 1, " / ", De.length, " ", e.jsx(Bi, { size: 13 })],
                  }),
                ],
              }),
              e.jsx("span", {
                className: "progressParts",
                children: De.map((Me, tt) =>
                  e.jsx("i", { className: tt === Re ? "now" : tt < Re ? "past" : "" }, Me),
                ),
              }),
            ],
          }),
        e.jsxs("div", {
          className: "railGroup",
          children: [
            U &&
              e.jsxs(e.Fragment, {
                children: [
                  Le("schedulesView", Tu, "스레드 자동화", ThreadActivity.summary(activity).schedules),
                  Le("agentsView", HI, "실행 중인 에이전트", ThreadActivity.summary(activity).agents),
                  Le("serversView", Su, null, "1개"),
                  Le("resultsView", Mu, null, "2개"),
                ],
              }),
            Le("todo", lx, null, J.length ? Ge + " / " + J.length : "없음"),
            U &&
              e.jsxs(e.Fragment, {
                children: [
                  Le(
                    "diffView",
                    Fc,
                    null,
                    e.jsxs(e.Fragment, {
                      children: [
                        e.jsx("span", { className: "positive", children: "+38" }),
                        " ",
                        e.jsx("span", { className: "negative", children: "−12" }),
                      ],
                    }),
                  ),
                  Le("issuesView", am, null, "2개"),
                  !r && Le("liveView", aI, null, "3개"),
                ],
              }),
          ],
        }),
        !U && !De.length && e.jsx("p", { children: "결과가 나오면 여기에 모여요." }),
        U &&
          e.jsxs("div", {
            className: "railGroup",
            children: [
              e.jsx(SettingRow, {
                title: "백그라운드 작업",
                icon: nm,
                onClick: p ? () => p(5) : () => Z("progressView"),
                children: "검색 테스트",
              }),
              Le("resumeView", Yc, "다른 기기에서 이어보기"),
            ],
          }),
      ],
    }),
    Ee = ([Me, tt, it], ft) =>
      e.jsxs(
        "div",
        {
          className: "todoLine",
          children: [
            e.jsxs("div", {
              className: "grow",
              children: [e.jsx("b", { children: Me }), it && e.jsx("small", { children: it })],
            }),
            v
              ? e.jsx("small", { children: tt })
              : e.jsx(SelectField, {
                  label: Me + " 상태",
                  list: ["할 일", "진행 중", "끝냄", "제외"],
                  index: ["할 일", "진행 중", "끝냄", "제외"].indexOf(tt),
                  set: (At) => de(ft, ["할 일", "진행 중", "끝냄", "제외"][At]),
                }),
          ],
        },
        ft,
      ),
    lt = {
      thread: team ? e.jsxs(e.Fragment, { children:[
      U && activity && e.jsx(ThreadActivity.Panel, { model:activity, blocked:v }),
      e.jsx(TeamWork.Board, { model:team }),
    ] }) : He,
      threadActivity: activity ? e.jsx(ThreadActivity.Panel, { model: activity, blocked: v }) : He,
      schedulesView: activity ? e.jsx(ThreadActivity.Schedules, { model: activity, blocked: v }) : He,
      agentsView: activity ? e.jsx(ThreadActivity.Agents, { model: activity, standalone: true, blocked: v, close: () => Z("thread") }) : He,
      progressView: e.jsxs(e.Fragment, {
        children: [
          bt
            ? e.jsxs(e.Fragment, {
                children: [
                  bt.map((Me, tt) =>
                    e.jsxs(
                      SettingRow,
                      {
                        title: Me,
                        children: [
                          e.jsx(Button, {
                            title: Me + " 위로",
                            icon: Eu,
                            disabled: !tt || v,
                            onClick: () => jt(tt, tt - 1),
                          }),
                          e.jsx(Button, {
                            title: Me + " 아래로",
                            icon: Er,
                            disabled: tt === bt.length - 1 || v,
                            onClick: () => jt(tt, tt + 1),
                          }),
                        ],
                      },
                      Me,
                    ),
                  ),
                  Xe("순서 저장", () => {
                    F({ steps: bt }), Pe(null);
                  }),
                  e.jsx(Button, { onClick: () => Pe(null), children: "취소" }),
                ],
              })
            : e.jsxs(e.Fragment, {
                children: [
                  De.map((Me, tt) =>
                    e.jsx(
                      SettingRow,
                      {
                        title: Me,
                        icon: tt < Re ? Zr : tt === Re ? nm : Bi,
                        children: e.jsx("small", {
                          children: tt < Re ? "완료" : tt > Re ? "예정" : Hv(u),
                        }),
                      },
                      Me,
                    ),
                  ),
                  U &&
                    editable &&
                    !y &&
                    e.jsx(Button, { disabled: v, onClick: () => Pe(De), children: "순서 편집" }),
                ],
              }),
          U &&
            e.jsxs("div", {
              className: "railGroup",
              children: [Le("todo", lx), Le("resultsView", Mu)],
            }),
        ],
      }),
      todo: e.jsxs(e.Fragment, {
        children: [
          e.jsxs("div", {
            className: "between railActions",
            children: [
              e.jsx(Button, { onClick: () => Z("todoLog"), children: "변경 기록" }),
              e.jsx(Button, {
                icon: Sa,
                disabled: v,
                onClick: () => Z("todoNew"),
                children: "할 일 추가",
              }),
            ],
          }),
          J.every((Me) => ["끝냄", "제외"].includes(Me[1])) &&
            e.jsx("p", { children: "남은 할 일이 없어요." }),
          J.map((Me, tt) => !["끝냄", "제외"].includes(Me[1]) && Ee(Me, tt)),
          J.some((Me) => Me[1] === "끝냄") &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx("h4", { children: "완료한 할 일" }),
                J.map((Me, tt) => Me[1] === "끝냄" && Ee(Me, tt)),
              ],
            }),
          U &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx("h4", { children: "AI가 적은 할 일" }),
                e.jsx("p", { children: "이전 대화 저장 형식으로 다시 검색하기" }),
              ],
            }),
        ],
      }),
      todoNew: e.jsxs(NaraControls.Form, {
        className: "railForm",
        onSubmit: (Me) => {
          Me.preventDefault(), B();
        },
        children: [
          e.jsxs(NaraControls.Label, {
            children: [
              "할 일",
              e.jsx(NaraControls.Input, {
                value: z,
                placeholder: "할 일 제목",
                maxLength: 160,
                onChange: (Me) => w(Me.target.value),
              }),
            ],
          }),
          e.jsxs(NaraControls.Label, {
            children: [
              "완료 기준",
              e.jsx(NaraControls.Input, {
                value: N,
                placeholder: "선택 사항",
                maxLength: 300,
                onChange: (Me) => T(Me.target.value),
              }),
            ],
          }),
          e.jsx(NaraControls.Button, { className: "primary", disabled: !z.trim() || v, children: "추가" }),
        ],
      }),
      todoLog: e.jsxs(e.Fragment, {
        children: [
          J.map(
            ([Me, tt], it) =>
              ["끝냄", "제외"].includes(tt) &&
              e.jsx(
                SettingRow,
                {
                  title: Me,
                  sub: tt,
                  children: e.jsx(Button, {
                    disabled: v,
                    onClick: () => de(it, "할 일"),
                    children: "다시 열기",
                  }),
                },
                it,
              ),
          ),
          e.jsx("h4", { children: "최근 변경" }),
          se.length
            ? se.map((Me, tt) => e.jsx("p", { children: Me }, tt))
            : e.jsx("p", { children: "변경 기록이 없어요." }),
        ],
      }),
      resultsView: e.jsxs(e.Fragment, {
        children: [
          Le("reportView", np),
          Le("fileDetail", gd, "결과 파일"),
          e.jsx(SettingRow, {
            title: "검색 테스트",
            icon: Zr,
            sub: "8개 통과 · 12초",
            onClick: () => Z("progressView"),
          }),
        ],
      }),
      reportView: e.jsxs(e.Fragment, {
        children: [
          e.jsx("p", { children: "같은 검색어로 20회 측정" }),
          e.jsx(SettingRow, { title: "중앙값", children: "420 → 86 ms" }),
          e.jsx(SettingRow, { title: "가장 느린 5%", children: "810 → 154 ms" }),
        ],
      }),
      issuesView: e.jsxs(e.Fragment, {
        children: [
          e.jsx(SettingRow, {
            title: "검색 색인 갱신",
            icon: am,
            sub: "PR #128 · 검토 요청",
            onClick: () => Z("prView"),
          }),
          e.jsx(SettingRow, {
            title: "검색 색인 초기화 정리",
            icon: am,
            sub: "PR #125 · 병합됨",
          }),
          e.jsx(SettingRow, {
            title: "검색 속도 개선",
            icon: bx,
            sub: "이슈 #124 · 열림",
            onClick: () => Z("progressView"),
          }),
        ],
      }),
      prView: e.jsxs(e.Fragment, {
        children: [
          e.jsx("h4", { children: "검색 색인 갱신" }),
          e.jsx("p", { children: "PR #128 · main" }),
          e.jsx("p", { children: "검색 테스트 8개 통과" }),
          Le("diffView", Fc, null, "2개"),
        ],
      }),
      diffView: e.jsxs(e.Fragment, {
        children: [
          gm.map(([Me, tt, it]) =>
            e.jsxs(
              SettingRow,
              {
                title: Me,
                icon: Fc,
                onClick: p ? () => p(0) : void 0,
                children: [
                  e.jsx("span", { className: "positive", children: tt }),
                  e.jsx("span", { className: "negative", children: it }),
                ],
              },
              Me,
            ),
          ),
          v &&
            e.jsx("p", {
              role: "alert",
              children: "비교 실패 · 파일을 읽을 수 없어요. 연결을 확인한 뒤 다시 시도하세요.",
            }),
        ],
      }),
      hostView: e.jsxs(e.Fragment, {
        children: [
          e.jsx(SettingRow, {
            icon: Su,
            title: "클라우드 · 서울",
            sub: "대화와 결과를 저장하는 서버",
          }),
          e.jsx(SettingRow, { icon: sa, title: "이 Mac", sub: "iPhone 검사 · 웹 테스트" }),
          e.jsxs("div", {
            className: "railGroup",
            children: [Le("serversView", wu), Le("resumeView", Yc), Le("learnView", cm)],
          }),
          Xe(L ? "기기별 진행 보기" : "작업 나누기", () => Z(L ? "fleetView" : "assignView")),
        ],
      }),
      serversView: e.jsxs(e.Fragment, {
        children: [
          e.jsx(SettingRow, {
            icon: wu,
            title: "대화 검색",
            sub: "로컬 웹 서버 · 5173",
            onClick: () => Z("liveView"),
          }),
          e.jsx("p", { children: "이 Mac에서 실행 중" }),
          e.jsx("small", { children: "포트 사용 중 오류가 나면 다른 포트로 다시 시작할 수 있어요." }),
        ],
      }),
      assignView: e.jsxs(e.Fragment, {
        children: [
          e.jsx("p", { children: "작업별로 실행할 기기를 선택하세요." }),
          e.jsx("h4", { children: "웹 테스트" }),
          e.jsx(SelectField, {
            label: "웹 테스트 기기",
            list: ["클라우드 · 서울 (추천)", "이 Mac"],
            index: Y,
            set: Q,
          }),
          e.jsx("h4", { children: "iPhone 호환성 검사" }),
          e.jsx(SettingRow, { title: "이 Mac", icon: sa, sub: "시뮬레이터 사용 가능" }),
          e.jsx("div", {
            className: "railGroup",
            children: e.jsx("small", { children: "두 작업의 결과는 이 스레드에 모입니다." }),
          }),
          Xe("배정 내용 확인", () => Z("assignCheck")),
        ],
      }),
      assignCheck: e.jsxs(e.Fragment, {
        children: [
          Ke,
          e.jsxs("div", {
            className: "railGroup",
            children: [
              e.jsx("b", { children: "공유할 범위" }),
              e.jsx("p", {
                children:
                  "승인한 커밋의 코드와 테스트 조건만 보냅니다. 대화와 계정 정보는 제외합니다.",
              }),
            ],
          }),
          Xe("승인하고 실행", () => {
            F({ assigned: !0, plan: Y }), Z("fleetView");
          }),
        ],
      }),
      fleetView: e.jsxs(e.Fragment, {
        children: [
          Ke,
          e.jsxs("div", {
            className: "railGroup",
            children: [
              e.jsx("b", {
                children: pe
                  ? "검사 2개 통과"
                  : re
                    ? "1개 완료 · 1개 실행 중"
                    : "1개 완료 · 1개 확인 필요",
              }),
              e.jsx("p", { children: "결과는 클라우드의 원래 대화에 저장됩니다." }),
            ],
          }),
          Xe(pe ? "결과 보기" : re ? "결과 수신 예시" : "기기 상태 확인", () => {
            if (!re) return Z("workerLost");
            F({ completed: !0 }), Z("workerDone");
          }),
        ],
      }),
      workerLost: e.jsxs(e.Fragment, {
        children: [
          Ke,
          e.jsxs("div", {
            className: "railGroup",
            children: [
              e.jsx("b", { children: "Mac 응답을 기다리고 있어요" }),
              e.jsx("p", { children: "기존 작업을 다시 실행하지 않고 상태만 확인합니다." }),
            ],
          }),
          Xe("다시 확인", () => {
            F({ recovered: !0 }), Z("fleetView");
          }),
        ],
      }),
      workerDone: e.jsxs(e.Fragment, {
        children: [
          Ke,
          e.jsxs("div", {
            className: "railGroup",
            children: [
              e.jsx("b", { children: "테스트 결과 2개 도착" }),
              e.jsx("p", { children: "웹 검색 8건, iPhone 검색 4건 통과" }),
              e.jsx("small", { children: "전체 작업은 마지막 검토 후 확정됩니다." }),
            ],
          }),
          Le("fileDetail", np, "결과 파일"),
          Le("todo", lx),
        ],
      }),
      resumeView: e.jsxs(e.Fragment, {
        children: [
          e.jsx(SettingRow, { icon: Su, title: "클라우드 · 서울", sub: "원본 · agentflow-desk" }),
          e.jsx(SettingRow, { icon: gx, title: u, sub: "마지막 반영 · 오후 1:09" }),
          e.jsxs("details", {
            className: "origins",
            children: [
              e.jsx("summary", { children: "같은 제목의 다른 대화" }),
              e.jsx(SettingRow, { icon: Su, title: "사무실 Mac · agentflow-desk", sub: u }),
              e.jsx("small", { children: "원본 서버가 달라 기록을 따로 보관해요." }),
            ],
          }),
          e.jsxs("div", {
            className: "railGroup",
            children: [
              e.jsx("b", { children: "연결한 기기" }),
              e.jsx(SettingRow, { icon: sa, title: "이 Mac", sub: "이어서 보기 가능" }),
              e.jsx(SettingRow, { icon: Yc, title: "iPhone", sub: "이어서 보기 가능" }),
              e.jsx(SettingRow, {
                icon: Yc,
                title: "업무용 휴대폰",
                sub: "권한 확인 필요",
                onClick: () => Z("scopeView"),
              }),
            ],
          }),
          ie
            ? e.jsx("p", {
                role: "status",
                children: "원래 대화의 최신 기록을 불러왔어요. 초안은 이 기기에 남아 있어요.",
              })
            : Xe("최신 기록 확인", () => E(!0)),
        ],
      }),
      scopeView: e.jsxs(e.Fragment, {
        children: [
          e.jsx("h4", { children: "업무용 휴대폰" }),
          e.jsx("p", {
            children: "이 프로젝트를 볼 권한이 필요해요. 원래 서버에서 기기 권한을 확인하세요.",
          }),
          e.jsx(Button, { onClick: () => Z("resumeView"), children: "연결한 기기로 돌아가기" }),
        ],
      }),
      learnView: e.jsx(ProjectReview.Lessons, {
        variant: "lessonList",
        items: oe.lessons ?? ["배포 전 검색 테스트 실행"],
        update: (lessons, forgotten) => F({ lessons, forgotten }),
        removedItems: oe.forgotten ?? [],
        blocked: v ? "연결을 확인해 주세요." : undefined,
        start: () => Z("learnAdd"),
      }, u+"-list"),
      learnAdd: e.jsx(ProjectReview.Lessons, {
        variant: "lessonAdd",
        items: oe.lessons ?? ["배포 전 검색 테스트 실행"],
        update: lessons => F({ lessons }),
        removedItems: oe.forgotten ?? [],
        blocked: v ? "연결을 확인해 주세요." : undefined,
        onlyForm: true,
        leave: () => Z("learnView"),
      }, u+"-edit"),
      fileDetail: e.jsxs(e.Fragment, {
        children: [
          e.jsx(SettingRow, { icon: np, title: "search-report.md", sub: "검사 결과 · 읽기 전용" }),
          e.jsx(SegmentControl, {
            labels: ["미리보기", "원문"],
            active: +O,
            set: (Me) => ne(!!Me),
          }),
          e.jsx("div", {
            className: "railGroup",
            children: O
              ? e.jsxs("code", {
                  children: [
                    "## 검색 테스트",
                    e.jsx("br", {}),
                    "- 통과 8건",
                    e.jsx("br", {}),
                    "- 중앙값 86 ms",
                  ],
                })
              : e.jsxs(e.Fragment, {
                  children: [
                    e.jsx("b", { children: "검색 테스트" }),
                    e.jsx("p", { children: "8건 통과 · 중앙값 86 ms" }),
                  ],
                }),
          }),
        ],
      }),
    };
  return e.jsxs(
    "div",
    {
      ref: H,
      onScroll: (Me) => {
        i &&
          Me.currentTarget.clientHeight &&
          (i.current = { key: u + D, top: Me.currentTarget.scrollTop });
      },
      className: joinClasses("rail", !y && "threadpop"),
      "data-part": "thread-panel",
      role: "region",
      "aria-label": "스레드 상세",
      children: [
        !y &&
          D !== "thread" && !(D === "agentsView" && activity?.agents.selected) &&
          e.jsxs(NaraControls.Button, {
            className: "railBack",
            onClick: () => Z(o1(D)),
            children: [e.jsx(dr, { size: 16 }), D === "agentsView" ? "스레드" : Kc[D]],
          }),
        lt[D],
      ],
    },
    D,
  );
}
