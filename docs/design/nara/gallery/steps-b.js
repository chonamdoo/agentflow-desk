const Wa = [
  {
    id: "transcribe",
    name: "받아적기 봇",
    preset: 2,
    role: "발언 정리·받아쓰기",
    provider: "로컬 음성 엔진",
    active: !0,
  },
  {
    id: "edit",
    name: "편집 봇",
    preset: 8,
    role: "영상 구성·가편집",
    provider: "Nara 표준 모델",
    active: !0,
  },
  {
    id: "consent",
    name: "동의 확인 봇",
    preset: 5,
    role: "초상권·동의서 점검",
    provider: "Nara 표준 모델",
    active: !0,
  },
  {
    id: "market",
    name: "시장 조사 봇",
    preset: 15,
    role: "자료 수집·요약 리포트",
    provider: "Nara 연구 모델",
    active: !0,
  },
  {
    id: "fridge",
    name: "냉장고 봇",
    preset: 12,
    role: "재고 확인·알림",
    provider: "로컬 연결",
    active: !0,
  },
  {
    id: "deposit",
    name: "입금 봇",
    preset: 7,
    role: "입금 내역 대조",
    provider: "로컬 연결",
    active: !0,
  },
];
const fM = [
  {
    id: "room-video",
    name: "마을 이야기 영상",
    memberIds: ["transcribe", "edit", "consent"],
    turnMode: "차례로",
    fsmState: "running",
    deliveryStatus: "pending",
    deliveryCheckedAt: "오후 2:10",
    tokenBudget: "12,400 / 40,000 토큰",
    dispatchError: {
      summary: "영상 요약 요청 전달 중 시간 초과가 발생했어요 (코드 504).",
      full: "요청 ID req-4321-err1 · 대상: 편집 봇 · 오류: Gateway Timeout (504) after 30,000ms. 서버가 응답을 기다리다 연결을 닫았어요. 재전송 전에 전달 상태를 먼저 확인하세요.",
      body: "인터뷰 영상 42시간에서 해녀 할머니 발언을 포함해 10분 가편집 목록을 다시 묶어줘.",
    },
    messages: [
      {
        id: "m1",
        author: "나",
        text: "인터뷰 영상 42시간에서 물이 사라졌다는 발언을 모아 10분 가편집을 만들어줘.",
        time: "오후 2:01",
        botId: null,
      },
      {
        id: "m2",
        author: "받아적기 봇",
        text: "사투리가 많은 7시간 구간을 다시 확인해 새 발언 19개(36분 12초)를 찾았어요.",
        time: "오후 2:04",
        botId: "transcribe",
      },
    ],
    workingBots: [
      { botId: "edit", step: "장면 순서와 자막 시간표를 맞추는 중" },
      { botId: "consent", step: "출연자 동의서 3건 대조 중" },
    ],
    ownerCards: {
      awaitingReply: "해녀 할머니 발언 19개를 가편집에 바로 넣을까요?",
      handoff: "1차 가편집 목록이 준비됐어요. 검토 후 인수 확인이 필요해요.",
    },
  },
  {
    id: "room-event",
    name: "주말 행사 기획",
    memberIds: ["fridge", "deposit", "market"],
    turnMode: "차례로",
    fsmState: "waiting",
    deliveryStatus: "delivered",
    deliveryCheckedAt: "오후 2:08",
    tokenBudget: "4,200 / 30,000 토큰",
    dispatchError: null,
    messages: [
      {
        id: "e1",
        author: "나",
        text: "주말 행사 음료 재고와 사전 입금 현황을 함께 정리해줘.",
        time: "오후 1:52",
        botId: null,
      },
      {
        id: "e2",
        author: "입금 봇",
        text: "사전 입금 28건 확인 완료했어요. 미확인 2건은 따로 표시했어요.",
        time: "오후 1:55",
        botId: "deposit",
      },
    ],
    workingBots: [],
    ownerCards: null,
  },
];
const fo = [
  {
    id: "task-build",
    title: "검색 색인 테스트 정리",
    status: "running",
    provider: "로컬 실행기",
    activity: "실패하던 통합 테스트 3건 다시 실행 중",
    todo: "실패 원인 요약 문서 갱신",
    changedFiles: 4,
    sessionId: "sess-wt-build",
    summary: "검색 색인 갱신 뒤 간헐적으로 깨지는 테스트를 정리해요.",
    result: "현재 11/14건 통과했고 남은 3건 로그를 비교 중이에요.",
    pastAttempts: ["1차 시도: 타임아웃 5초 → 15초 확인", "2차 시도: 테스트 데이터 분리"],
  },
  {
    id: "task-copy",
    title: "첫 화면 안내 문구 검토",
    status: "needs_attention",
    provider: "Nara 표준 모델",
    activity: "짧은 문구 후보 2개 중 선택 대기",
    todo: null,
    changedFiles: null,
    sessionId: "sess-wt-copy",
    summary: "첫 화면 안내 문구를 중학생도 바로 이해할 말투로 다듬어요.",
    result: "후보 A와 후보 B를 제안했어요.",
    pastAttempts: [],
  },
  {
    id: "task-unknown",
    title: "외부 연동 응답 확인",
    status: "mystery_backend_code",
    provider: "연구 전용 모델",
    activity: "서버에서 보내온 상태 값을 아직 해석하지 못함",
    todo: "관리자 확인 필요",
    changedFiles: 1,
    sessionId: null,
    summary: "새로 추가된 연동 응답 상태를 시험 중이에요.",
    result: "확인 전까지 안전하게 확인 필요 상태로 표시해요.",
    pastAttempts: ["1차 시도: 응답 스키마 검사"],
  },
  {
    id: "task-done",
    title: "주간 보고서 초안 작성",
    status: "completed",
    provider: "Nara 표준 모델",
    activity: "초안 저장 완료",
    todo: null,
    changedFiles: 2,
    sessionId: "sess-wt-done",
    summary: "이번 주 완료 항목과 다음 주 계획을 묶었어요.",
    result: "보고서 초안 1건이 저장됐어요.",
    pastAttempts: [],
  },
];
const yM = [
  {
    id: "chat-walk",
    title: "주말 산책 코스",
    project: "집안일",
    archived: !1,
    hasOpenWork: !1,
    purpose: "normal",
  },
  {
    id: "chat-pm",
    title: "운동 기록 앱 정리",
    project: "운동 기록 앱",
    archived: !1,
    hasOpenWork: !0,
    purpose: "pm",
  },
  {
    id: "chat-old",
    title: "첫 화면 글 다듬기",
    project: "운동 기록 앱",
    archived: !0,
    hasOpenWork: !1,
    purpose: "normal",
  },
];
const vM = [
  {
    id: "sch-deposit",
    name: "매일 오전 9시 입금 내역 점검",
    nextRun: "내일 오전 9:00",
    paused: !1,
  },
  { id: "sch-market", name: "매주 금요일 시장 요약", nextRun: "금요일 오후 4:00", paused: !1 },
];
const IM = {
  not_started: "시작 전",
  queued: "대기",
  running: "진행 중",
  needs_attention: "확인 필요",
  paused: "멈춤",
  failed: "실패",
  completed: "완료",
};
const CM = {
  running: "진행 중",
  waiting: "대기",
  manual_halt: "직접 멈춤",
  loop_limit: "반복 상한 도달",
  budget_limit: "예산 상한 도달",
  archived: "보관됨",
};
function cd(l) {
  return IM[l] || "확인 필요";
}
function SM(l) {
  return l < 1024
    ? `${l}B`
    : l < 1024 * 1024
      ? `${Math.round(l / 1024)}KB`
      : `${(l / (1024 * 1024)).toFixed(1)}MB`;
}
function od({ preset: l, size: i = 28 }) {
  return NaraBots.renderFace(React.createElement, {
    preset: l,
    size: i,
    seed: true,
    display: "inline-block",
    imgCover: true,
  });
}
function kM(l) {
  const i = Number(l);
  return i === 107
    ? {
        section: "room",
        device: "Mac",
        roomState: "running",
        composerMode: "connected",
        retryActive: !1,
        showReplyOpen: !1,
        showErrorFull: !1,
      }
    : i === 108
      ? {
          section: "room",
          device: "Web",
          roomState: "loop_limit",
          composerMode: "connected",
          retryActive: !1,
          showReplyOpen: !1,
          showErrorFull: !1,
        }
      : i === 110
        ? {
            section: "room",
            device: "iPhone",
            roomState: "running",
            composerMode: "connected",
            retryActive: !1,
            showReplyOpen: !1,
            showErrorFull: !1,
          }
        : i === 111
          ? {
              section: "room",
              device: "Android",
              roomState: "manual_halt",
              composerMode: "viewer",
              retryActive: !1,
              showReplyOpen: !1,
              showErrorFull: !1,
            }
          : i === 112
            ? {
                section: "room",
                device: "Web",
                roomState: "waiting",
                composerMode: "retry_wait",
                retryActive: !0,
                showReplyOpen: !1,
                showErrorFull: !1,
              }
            : i === 121
              ? {
                  section: "room",
                  device: "Web",
                  roomState: "waiting",
                  composerMode: "connected",
                  retryActive: !1,
                  showReplyOpen: !1,
                  showErrorFull: !1,
                }
              : i === 122
                ? {
                    section: "room",
                    device: "Web",
                    roomState: "waiting",
                    composerMode: "connected",
                    retryActive: !1,
                    showReplyOpen: !0,
                    showErrorFull: !1,
                  }
                : i === 175
                  ? {
                      section: "room",
                      device: "Web",
                      roomState: "waiting",
                      composerMode: "connected",
                      retryActive: !1,
                      showReplyOpen: !1,
                      showErrorFull: !1,
                    }
                  : i === 179
                    ? {
                        section: "room",
                        device: "Web",
                        roomState: "waiting",
                        composerMode: "connected",
                        retryActive: !1,
                        showReplyOpen: !1,
                        showErrorFull: !1,
                      }
                    : i === 266
                      ? { section: "catalog", device: "iPhone" }
                      : i === 267
                        ? { section: "catalog", device: "Android" }
                        : i === 481
                          ? {
                              section: "archive",
                              archiveTarget: "chat-walk",
                              archiveDialogOpen: !0,
                              archiveMenuOpen: !1,
                              deleteCap: !0,
                            }
                          : i === 482
                            ? {
                                section: "archive",
                                archiveTarget: "chat-walk",
                                archiveDialogOpen: !1,
                                archiveMenuOpen: !0,
                                deleteCap: !0,
                              }
                            : i === 574
                              ? {
                                  section: "room",
                                  device: "Web",
                                  roomState: "waiting",
                                  composerMode: "connected",
                                  retryActive: !1,
                                  showReplyOpen: !1,
                                  showErrorFull: !1,
                                }
                              : i === 575
                                ? {
                                    section: "room",
                                    device: "Web",
                                    roomState: "waiting",
                                    composerMode: "sending",
                                    retryActive: !1,
                                    showReplyOpen: !1,
                                    showErrorFull: !1,
                                  }
                                : i === 577
                                  ? {
                                      section: "room",
                                      device: "Web",
                                      roomState: "waiting",
                                      composerMode: "connected",
                                      retryActive: !1,
                                      showReplyOpen: !1,
                                      showErrorFull: !1,
                                    }
                                  : i === 578
                                    ? {
                                        section: "room",
                                        device: "Web",
                                        roomState: "waiting",
                                        composerMode: "connected",
                                        retryActive: !1,
                                        showReplyOpen: !1,
                                        showErrorFull: !1,
                                      }
                                    : i === 861
                                      ? { section: "pm", pmView: "parent", pmExpanded: !1 }
                                      : i === 862
                                        ? { section: "pm", pmView: "parent", pmExpanded: !0 }
                                        : i === 863
                                          ? { section: "pm", pmView: "parent", pmExpanded: !0 }
                                          : i === 864
                                            ? { section: "pm", pmView: "child", pmExpanded: !0 }
                                            : i === 882
                                              ? {
                                                  section: "archive",
                                                  archiveTarget: "chat-pm",
                                                  archiveDialogOpen: !1,
                                                  archiveMenuOpen: !0,
                                                  deleteCap: !1,
                                                }
                                              : i === 883 || i === 884 || i === 885
                                                ? {
                                                    section: "archive",
                                                    archiveTarget: "chat-pm",
                                                    archiveDialogOpen: !0,
                                                    archiveMenuOpen: !1,
                                                    deleteCap: !1,
                                                  }
                                                : {
                                                    section: "room",
                                                    device: "Web",
                                                    roomState: "waiting",
                                                    composerMode: "connected",
                                                    retryActive: !1,
                                                    showReplyOpen: !1,
                                                    showErrorFull: !1,
                                                  };
}
const dd = { display: "grid", gap: 10, minWidth: 0, maxWidth: "100%", overflowWrap: "anywhere" };
const as = { display: "flex", flexWrap: "wrap", alignItems: "center", gap: 8, minWidth: 0 };
const Fa = (l = "default") => ({
  display: "inline-flex",
  alignItems: "center",
  gap: 4,
  padding: "2px 8px",
  borderRadius: 999,
  fontSize: 12,
  background: l === "warn" ? "var(--ambs)" : "var(--s2)",
  color:
    l === "warn"
      ? "var(--amb)"
      : l === "ok"
        ? "var(--green)"
        : l === "err"
          ? "var(--red)"
          : "var(--fg2)",
  border: "1px solid var(--line)",
});
const hi = {
  padding: 12,
  borderRadius: 12,
  background: "var(--card)",
  border: "1px solid var(--line)",
  display: "grid",
  gap: 8,
  minWidth: 0,
};
function NM({ line: l }) {
  const i = Number(l),
    r = React.useMemo(() => kM(i), [i]),
    [c, u] = React.useState(r.section),
    [d, h] = React.useState(r.device || "Web"),
    [x, j] = React.useState(() =>
      fM.map(($) => ($.id === "room-video" && r.roomState ? { ...$, fsmState: r.roomState } : $)),
    ),
    [p, y] = React.useState("room-video"),
    [g, S] = React.useState(r.composerMode || "connected"),
    [v, k] = React.useState("지금 답이 끝난 뒤에"),
    [A, z] = React.useState(""),
    [w, N] = React.useState(!1),
    [T, D] = React.useState(""),
    [Z, H] = React.useState(""),
    [U, W] = React.useState(!1),
    [q, oe] = React.useState(!1),
    [J, se] = React.useState([]),
    [X, F] = React.useState(() => ({
      active: !!r.retryActive,
      requestId: "req-4321-8f2a",
      text: "동의서 3건 중 빠진 서명 항목을 표로 정리해줘.",
      serverOutcome: "ok",
      conflictMode: null,
      notice: r.retryActive ? "이전 요청의 전송 결과를 확인하지 못했어요." : "",
    })),
    [de, B] = React.useState({ id: "auto", label: "자동 (기본)" }),
    [Y, Q] = React.useState(!!r.showReplyOpen),
    [ee, ce] = React.useState(!!r.showErrorFull),
    [O, ne] = React.useState(!1),
    [ie, E] = React.useState(""),
    [L, re] = React.useState(["transcribe", "edit"]),
    [pe, Be] = React.useState(""),
    [Ke, Xe] = React.useState(!1),
    [Ge, De] = React.useState([]),
    [Re, Le] = React.useState(""),
    [bt, Pe] = React.useState(!1),
    [jt, He] = React.useState(!1),
    [Ee, lt] = React.useState(!1),
    [Me, tt] = React.useState(!1),
    [it, ft] = React.useState("물이 사라졌다 가편집 v1"),
    [At, Dt] = React.useState("10분"),
    [Mt, ze] = React.useState(!0),
    [st, gt] = React.useState(null),
    [le, me] = React.useState(""),
    [et, at] = React.useState(!1),
    [It, pt] = React.useState("시스템"),
    [St, Et] = React.useState({}),
    [Ze, Ie] = React.useState(vM),
    Ce = Wa.every(($) => St[$.id]),
    [Je, be] = React.useState("market"),
    [kt, ye] = React.useState(!1),
    [ot, dt] = React.useState(""),
    [ct, Jt] = React.useState([
      "최근 6개월 소비자 설문 1,200건 기준, 재구매 의사 상위 3개 요인을 정리했어요.",
    ]),
    [cs, Bs] = React.useState(r.pmView || "parent"),
    [Ds, Vs] = React.useState(r.pmExpanded ?? !1),
    [ts, Os] = React.useState({}),
    [yn, Ys] = React.useState("task-build"),
    [Ft, _t] = React.useState(i === 864 ? 2 : 0),
    [es, zs] = React.useState(yM),
    [fs, wn] = React.useState(r.archiveTarget || "chat-walk"),
    [Ks, ys] = React.useState(!1),
    [Ls, jn] = React.useState(!!r.archiveMenuOpen),
    [Qt, Ue] = React.useState(!1),
    [ht, Gt] = React.useState(!!r.archiveDialogOpen),
    [Ot, vs] = React.useState(!1),
    [Mn] = React.useState(r.deleteCap ?? !0),
    [_s, xs] = React.useState(!1),
    [Yt, en] = React.useState(""),
    [Rs, nn] = React.useState(""),
    [tn, Ws] = React.useState(""),
    [ln, je] = React.useState(null),
    ge = React.useRef(null),
    zt = React.useRef(null),
    Cs = React.useRef(null),
    js = React.useRef([]),
    an = React.useRef(null),
    Rt = x.find(($) => $.id === p) || x[0],
    Hs = Wa.filter(($) => $.active && !St[$.id]).length,
    ps = es.find(($) => $.id === fs) || es.find(($) => !$.archived) || es[0],
    Rn = Rt.fsmState === "loop_limit" || Rt.fsmState === "budget_limit",
    cl = Rt.fsmState === "manual_halt" || Rt.fsmState === "archived",
    An = g === "sending" || g === "retry_wait" || g === "viewer" || g === "all_paused" || Ce,
    tl = An || g === "disconnected" || cl || (!A.trim() && J.length === 0),
    gi =
      g === "all_paused"
        ? "이미 걸린 비상잠금으로 다음 실행이 멈춘 상태예요."
        : Ce
          ? "봇이 모두 일시 정지됐어요. 봇 설정에서 재개해 주세요."
          : g === "viewer"
            ? "보기 전용 권한이라 메시지를 보낼 수 없어요."
            : g === "sending"
              ? "전송 중에는 입력창이 잠겨요."
              : g === "retry_wait"
                ? "이전 요청의 전송 결과를 확인하는 중이에요."
                : g === "disconnected"
                  ? "연결이 끊겨 있어요. 다시 연결되면 보낼 수 있어요."
                  : cl
                    ? Rt.fsmState === "archived"
                      ? "보관된 그룹 대화라 읽기만 할 수 있어요."
                      : "직접 멈춘 방이에요. 이어서 진행하기를 누른 뒤 보내세요."
                    : "",
    Fs = React.useMemo(
      () => [
        { id: "auto", label: "자동 (기본)" },
        { id: "all", label: "모든 봇" },
        ...Rt.memberIds.map(($) => {
          const Ye = Wa.find((yt) => yt.id === $);
          return { id: $, label: Ye ? Ye.name : $ };
        }),
      ],
      [Rt.memberIds],
    );
  React.useEffect(() => {
    var $;
    if (Y) {
      const Ye = Math.max(
        0,
        Fs.findIndex((yt) => yt.id === de.id),
      );
      ($ = js.current[Ye]) == null || $.focus();
    }
  }, [Y, Fs, de.id]);
  const Xl = () => {
      Be(""), E(""), re(["transcribe", "edit"]), ne(!0);
    },
    ke = () => {
      var $;
      Be(""), ne(!1), ($ = ge.current) == null || $.focus();
    },
    rt = ($) => {
      re((Ye) => (Ye.includes($) ? Ye.filter((yt) => yt !== $) : [...Ye, $]));
    },
    Pt = () => {
      const $ = ie.trim();
      if (!$) {
        Be("그룹 이름을 입력하세요.");
        return;
      }
      if ($.length > 60) {
        Be("그룹 이름은 60자 이내로 입력하세요.");
        return;
      }
      if (L.length < 2) {
        Be("봇을 2명 이상 선택하세요.");
        return;
      }
      const Ye = `room-${x.length + 1}`,
        yt = {
          id: Ye,
          name: $,
          memberIds: L,
          turnMode: "차례로",
          fsmState: "waiting",
          deliveryStatus: "delivered",
          deliveryCheckedAt: "방금",
          tokenBudget: "0 / 30,000 토큰",
          dispatchError: null,
          messages: [
            {
              id: `init-${Ye}`,
              author: "안내",
              text: `${$} 그룹 대화를 시작했어요.`,
              time: "방금",
              botId: null,
            },
          ],
          workingBots: [],
          ownerCards: null,
        };
      j((Ss) => [yt, ...Ss]), y(Ye), ne(!1), Be("");
    },
    sl = () => {
      Le(""), De(Rt.memberIds), Xe(!0);
    },
    Bl = () => {
      var $;
      Le(""), Xe(!1), ($ = zt.current) == null || $.focus();
    },
    Cn = ($) => {
      De((Ye) => (Ye.includes($) ? Ye.filter((yt) => yt !== $) : [...Ye, $])), Re && Le("");
    },
    Us = () => {
      var $;
      if (Ge.length < 2) {
        Le("봇을 2명 이상 선택하세요.");
        return;
      }
      j((Ye) => Ye.map((yt) => (yt.id === Rt.id ? { ...yt, memberIds: Ge } : yt))),
        de.id !== "auto" &&
          de.id !== "all" &&
          !Ge.includes(de.id) &&
          B({ id: "auto", label: "자동 (기본)" }),
        Le(""),
        Xe(!1),
        ($ = zt.current) == null || $.focus();
    },
    Ln = ($) => {
      var Ye;
      B($), Q(!1), (Ye = Cs.current) == null || Ye.focus();
    },
    Dn = () => {
      var $;
      Q(!1), ($ = Cs.current) == null || $.focus();
    },
    Sn = ($, Ye) => {
      var yt, Ss;
      $.key === "ArrowDown"
        ? ($.preventDefault(), (yt = js.current[(Ye + 1) % Fs.length]) == null || yt.focus())
        : $.key === "ArrowUp"
          ? ($.preventDefault(),
            (Ss = js.current[(Ye - 1 + Fs.length) % Fs.length]) == null || Ss.focus())
          : $.key === "Escape" && ($.preventDefault(), Dn());
    },
    Jn = () => {
      if (Rn || tl) return;
      if (w) {
        D("메시지를 보내지 못했어요. 연결 상태를 확인한 뒤 다시 보내세요.");
        return;
      }
      const $ = A.trim() || J.map((yt) => yt.name).join(", "),
        Ye = {
          id: `msg-${Date.now()}`,
          author: "나",
          text: `${$}${de.id !== "auto" ? ` (${de.label})` : ""}`,
          time: "방금",
          botId: null,
        };
      j((yt) =>
        yt.map((Ss) =>
          Ss.id === Rt.id ? { ...Ss, fsmState: "running", messages: [...Ss.messages, Ye] } : Ss,
        ),
      ),
        z(""),
        se([]),
        D(""),
        H("");
    },
    Ol = ($) => {
      var Ye;
      if ($.key === "Enter" && !$.shiftKey) {
        if (((Ye = $.nativeEvent) != null && Ye.isComposing) || $.keyCode === 229) return;
        $.preventDefault(), Jn();
      }
    },
    rn = ($) => {
      const Ye = Array.from($ || []);
      if (Ye.length === 0) return;
      if (An) {
        H("잠긴 입력창에는 파일을 놓을 수 없어요.");
        return;
      }
      const yt = [...J];
      for (const Ss of Ye) {
        if (Ss.size === 0) {
          D(`빈 파일(${Ss.name})은 첨부할 수 없어요.`);
          return;
        }
        if (Ss.size > 5 * 1024 * 1024) {
          D(`파일 크기(5MB)를 초과했어요: ${Ss.name}`);
          return;
        }
        if (yt.length >= 3) {
          D("파일은 최대 3개까지 첨부할 수 있어요.");
          return;
        }
        yt.push({ id: `${Ss.name}-${yt.length}`, name: Ss.name, size: Ss.size });
      }
      se(yt), D(""), H("");
    },
    xl = ($) => {
      var Ye;
      if (($.preventDefault(), An)) {
        D(""), H("잠긴 입력창이라 파일 놓기가 막혔어요.");
        return;
      }
      rn((Ye = $.dataTransfer) == null ? void 0 : Ye.files);
    },
    Js = () => {
      j(($) => $.map((Ye) => (Ye.id === Rt.id ? { ...Ye, fsmState: "waiting" } : Ye))),
        g === "retry_wait" && S("connected");
    },
    Zn = () => {
      j(($) =>
        $.map((Ye) =>
          Ye.id === Rt.id
            ? { ...Ye, deliveryStatus: "delivered", deliveryCheckedAt: "방금 확인" }
            : Ye,
        ),
      );
    },
    Zs = () => {
      if (X.serverOutcome === "conflict_unknown" || X.serverOutcome === "conflict_reserved") {
        const $ = X.serverOutcome === "conflict_unknown" ? "unknown" : "reserved";
        F((Ye) => ({
          ...Ye,
          conflictMode: $,
          notice: `서버가 409(${$})를 반환했어요. 다시 보내지 말고 전송 상태를 다시 확인하세요.`,
        }));
        return;
      }
      j(($) =>
        $.map((Ye) =>
          Ye.id === Rt.id
            ? {
                ...Ye,
                messages: [
                  ...Ye.messages,
                  { id: X.requestId, author: "나", text: X.text, time: "재전송 완료", botId: null },
                ],
              }
            : Ye,
        ),
      ),
        F(($) => ({
          ...$,
          active: !1,
          conflictMode: null,
          notice: `요청 ID ${$.requestId} 그대로 다시 보냈어요.`,
        })),
        S("connected");
    },
    us = () => {
      F(($) => ({
        ...$,
        active: !1,
        conflictMode: null,
        notice: `방 상태를 새로고침해 ${$.requestId} 전송 상태를 확인했어요. 메시지를 다시 보내지 않았어요.`,
      })),
        S("connected");
    },
    cn = () => {
      if (!it.trim()) {
        me("가편집 제목을 입력하세요.");
        return;
      }
      me(""), gt({ title: it.trim(), length: At, dialect: Mt });
    },
    Un = ($) => {
      Os((Ye) => {
        var yt;
        return (yt = Ye[$]) != null && yt.open
          ? { ...Ye, [$]: { ...Ye[$], open: !1 } }
          : { ...Ye, [$]: { open: !0, loaded: !0 } };
      });
    },
    qs = () => {
      jn(!1),
        Ue(!0),
        setTimeout(() => {
          Ue(!1), Gt(!0);
        }, 60);
    },
    Xt = ($) => {
      Ot ||
        (vs(!0),
        Ws($ ? "열린 작업은 그대로 유지했어요." : ""),
        setTimeout(() => {
          vs(!1),
            zs((Ye) => Ye.map((yt) => (yt.id === ps.id ? { ...yt, archived: !0 } : yt))),
            Gt(!1),
            je({ ok: !0, text: "대화를 보관했어요", convId: ps.id });
        }, 80));
    },
    Xs = ($) => {
      zs((Ye) => Ye.map((yt) => (yt.id === $ ? { ...yt, archived: !1 } : yt))),
        je({ ok: !0, text: "보관을 해제했어요", convId: $ }),
        wn($),
        ys(!1);
    },
    Sl = () => {
      if (!ps || ps.hasOpenWork) return;
      const $ = ps.title;
      zs((Ye) => Ye.filter((yt) => yt.id !== ps.id)),
        xs(!1),
        en(""),
        je({ ok: !0, text: "대화를 삭제했어요" }),
        nn(`다른 기기에서 이 대화가 삭제됐어요 (${$})`);
    },
    Hn = es.filter(($) => !$.archived && $.purpose !== "work_task"),
    Qs = es.filter(($) => $.archived),
    Gn = fo.filter(($) => $.status === "running").length,
    jl = fo.filter(($) => cd($.status) === "확인 필요").length,
    kl = fo.filter(($) => $.status === "completed").length,
    $l = fo.find(($) => $.id === yn) || fo[0],
    Nl = Hs < 2 || Ce;
  return e.jsxs("div", {
    style: dd,
    "data-preview-theme": It,
    children: [
      e.jsx("div", {
        className: "bar",
        role: "tablist",
        "aria-label": "작업 영역 전환",
        style: as,
        children: [
          ["room", "그룹 대화"],
          ["catalog", "봇 카탈로그"],
          ["pm", "PM 대화"],
          ["archive", "보관 · 삭제"],
          ["controls", "봇 설정 · 예약"],
        ].map(([$, Ye]) =>
          e.jsx(
            NaraControls.Button,
            {
              type: "button",
              role: "tab",
              "aria-selected": c === $,
              className: c === $ ? "primary" : void 0,
              onClick: () => u($),
              children: Ye,
            },
            $,
          ),
        ),
      }),
      c === "room" &&
        e.jsxs("div", {
          style: dd,
          children: [
            e.jsxs("div", {
              className: "unit",
              style: hi,
              children: [
                e.jsxs("div", {
                  style: { ...as, justifyContent: "space-between" },
                  children: [
                    e.jsx("h3", { children: Rt.name }),
                    e.jsx("span", {
                      style: Fa(
                        Rt.fsmState === "loop_limit" || Rt.fsmState === "budget_limit"
                          ? "warn"
                          : "default",
                      ),
                      children: CM[Rt.fsmState] || Rt.fsmState,
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  style: as,
                  children: [
                    e.jsxs(NaraControls.Label, {
                      style: {
                        display: "inline-flex",
                        alignItems: "center",
                        gap: 6,
                        whiteSpace: "nowrap",
                      },
                      children: [
                        e.jsx("small", { style: { whiteSpace: "nowrap" }, children: "방 선택" }),
                        e.jsx(NaraControls.Select, {
                          value: Rt.id,
                          onChange: ($) => y($.target.value),
                          children: x.map(($) =>
                            e.jsx(NaraControls.Option, { value: $.id, children: $.name }, $.id),
                          ),
                        }),
                      ],
                    }),
                    e.jsxs(NaraControls.Label, {
                      style: {
                        display: "inline-flex",
                        alignItems: "center",
                        gap: 6,
                        whiteSpace: "nowrap",
                      },
                      children: [
                        e.jsx("small", { style: { whiteSpace: "nowrap" }, children: "화면 방식" }),
                        e.jsxs(NaraControls.Select, {
                          value: d,
                          onChange: ($) => h($.target.value),
                          children: [
                            e.jsx(NaraControls.Option, { value: "Web", children: "Web" }),
                            e.jsx(NaraControls.Option, { value: "Mac", children: "Mac" }),
                            e.jsx(NaraControls.Option, { value: "iPhone", children: "iPhone" }),
                            e.jsx(NaraControls.Option, { value: "Android", children: "Android" }),
                          ],
                        }),
                      ],
                    }),
                    e.jsx(NaraControls.Button, {
                      ref: ge,
                      type: "button",
                      disabled: Nl,
                      onClick: Xl,
                      children: "새 그룹 대화",
                    }),
                    e.jsx(NaraControls.Button, {
                      ref: zt,
                      type: "button",
                      disabled: g === "viewer" || Rt.fsmState === "archived",
                      onClick: sl,
                      children: "멤버 편집",
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "pair",
                  style: { ...as, justifyContent: "space-between" },
                  children: [
                    e.jsx("small", { children: "참여 봇" }),
                    e.jsx("small", {
                      children: Rt.memberIds
                        .map(($) => {
                          const Ye = Wa.find((yt) => yt.id === $);
                          return Ye ? (St[$] ? `${Ye.name}(다음 실행 일시정지됨)` : Ye.name) : $;
                        })
                        .join(", "),
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "pair",
                  style: { ...as, justifyContent: "space-between" },
                  children: [
                    e.jsx("small", { children: "토큰 예산" }),
                    e.jsx("small", { children: Rt.tokenBudget }),
                  ],
                }),
                e.jsxs("div", {
                  className: "pair",
                  style: { ...as, justifyContent: "space-between" },
                  children: [
                    e.jsxs("small", { children: ["전달 상태 (", Rt.name, ")"] }),
                    e.jsxs("span", {
                      style: as,
                      children: [
                        e.jsx("span", {
                          style: Fa(Rt.deliveryStatus === "pending" ? "warn" : "ok"),
                          children: Rt.deliveryStatus === "pending" ? "전달 보류" : "전달 확인됨",
                        }),
                        e.jsx("small", { children: Rt.deliveryCheckedAt }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: Zn,
                          children: "전달 상태 다시 확인",
                        }),
                      ],
                    }),
                  ],
                }),
                e.jsx("p", {
                  style: { margin: 0 },
                  children: e.jsxs("small", {
                    children: [
                      "다른 방 전달 상태: ",
                      x
                        .filter(($) => $.id !== Rt.id)
                        .map(
                          ($) =>
                            `${$.name} · ${$.deliveryStatus === "pending" ? "전달 보류" : "전달 확인됨"} (${$.deliveryCheckedAt})`,
                        )
                        .join(", ") || "없음",
                    ],
                  }),
                }),
                d === "Android" &&
                  e.jsxs("div", {
                    className: "bar",
                    style: as,
                    children: [
                      e.jsxs(NaraControls.Label, {
                        style: { display: "inline-flex", alignItems: "center", gap: 6 },
                        children: [
                          e.jsx("small", { children: "테마 확인" }),
                          e.jsxs(NaraControls.Select, {
                            value: It,
                            onChange: ($) => pt($.target.value),
                            children: [
                              e.jsx(NaraControls.Option, { value: "시스템", children: "시스템" }),
                              e.jsx(NaraControls.Option, { value: "라이트", children: "라이트" }),
                              e.jsx(NaraControls.Option, { value: "다크", children: "다크" }),
                            ],
                          }),
                        ],
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => at(!0),
                        children: "안내 확인 창 열기",
                      }),
                    ],
                  }),
              ],
            }),
            O &&
              e.jsxs(NaraControls.DialogPanel, {
                className: "unit",
                role: "dialog",
                "aria-label": "새 그룹 대화 만들기",
                style: hi,
                children: [
                  e.jsx("h3", { children: "새 그룹 대화 만들기" }),
                  e.jsxs(NaraControls.Label, {
                    style: { display: "grid", gap: 4 },
                    children: [
                      e.jsxs("small", { children: ["그룹 이름 (", ie.length, "/60)"] }),
                      e.jsx(NaraControls.Input, {
                        type: "text",
                        value: ie,
                        onChange: ($) => {
                          E($.target.value), Be("");
                        },
                        placeholder: "예: 여름 행사 준비",
                      }),
                    ],
                  }),
                  e.jsx("div", {
                    role: "group",
                    "aria-label": "참여할 봇 선택",
                    style: as,
                    children: Wa.map(($) =>
                      e.jsxs(
                        NaraControls.Label,
                        {
                          style: {
                            display: "inline-flex",
                            alignItems: "center",
                            gap: 6,
                            padding: "4px 8px",
                            borderRadius: 8,
                            background: "var(--s1)",
                          },
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              checked: L.includes($.id),
                              onChange: () => rt($.id),
                            }),
                            e.jsx(od, { preset: $.preset, size: 22 }),
                            e.jsx("span", { children: $.name }),
                          ],
                        },
                        $.id,
                      ),
                    ),
                  }),
                  pe &&
                    e.jsx("p", {
                      role: "alert",
                      style: { margin: 0, color: "var(--red)" },
                      children: e.jsx("small", { style: { color: "var(--red)" }, children: pe }),
                    }),
                  e.jsxs("div", {
                    className: "bar",
                    style: as,
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: Pt,
                        children: "만들기",
                      }),
                      e.jsx(NaraControls.Button, { type: "button", onClick: ke, children: "취소" }),
                    ],
                  }),
                ],
              }),
            Ke &&
              e.jsxs(NaraControls.DialogPanel, {
                className: "unit",
                role: "dialog",
                "aria-label": "그룹 멤버 편집",
                style: hi,
                children: [
                  e.jsx("h3", { children: "그룹 멤버 편집" }),
                  e.jsx("div", {
                    role: "group",
                    "aria-label": "편집할 봇 선택",
                    style: as,
                    children: Wa.map(($) =>
                      e.jsxs(
                        NaraControls.Label,
                        {
                          style: {
                            display: "inline-flex",
                            alignItems: "center",
                            gap: 6,
                            padding: "4px 8px",
                            borderRadius: 8,
                            background: "var(--s1)",
                          },
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              checked: Ge.includes($.id),
                              onChange: () => Cn($.id),
                            }),
                            e.jsx(od, { preset: $.preset, size: 22 }),
                            e.jsx("span", { children: $.name }),
                          ],
                        },
                        $.id,
                      ),
                    ),
                  }),
                  Re &&
                    e.jsx("p", {
                      role: "alert",
                      style: { margin: 0 },
                      children: e.jsx("small", { style: { color: "var(--red)" }, children: Re }),
                    }),
                  e.jsxs("div", {
                    className: "bar",
                    style: as,
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: Us,
                        children: "저장",
                      }),
                      e.jsx(NaraControls.Button, { type: "button", onClick: Bl, children: "취소" }),
                    ],
                  }),
                ],
              }),
            Rt.fsmState === "loop_limit" &&
              e.jsxs("div", {
                className: "unit",
                role: "status",
                style: hi,
                children: [
                  e.jsx("strong", { children: "반복 상한 도달" }),
                  e.jsx("p", {
                    style: { margin: 0 },
                    children: e.jsx("small", {
                      children:
                        "같은 내용으로 봇 대화가 반복되어 자동 진행을 멈췄어요. 이어서 진행하거나 봇 설정에서 다음 실행을 조정하세요.",
                    }),
                  }),
                ],
              }),
            Rt.fsmState === "manual_halt" &&
              e.jsxs("div", {
                className: "unit",
                role: "status",
                style: hi,
                children: [
                  e.jsx("strong", { children: "직접 멈춤" }),
                  e.jsx("p", {
                    style: { margin: 0 },
                    children: e.jsx("small", {
                      children:
                        "이 방은 사용자가 직접 멈춘 상태예요. 새 일시정지는 봇 설정과 예약 상세에서만 바꿀 수 있어요.",
                    }),
                  }),
                  e.jsx("div", {
                    className: "bar",
                    style: as,
                    children: e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      disabled: g === "viewer",
                      onClick: Js,
                      children: "이어서 진행하기",
                    }),
                  }),
                ],
              }),
            Rt.workingBots.length > 0 &&
              Rt.fsmState === "running" &&
              e.jsxs("div", {
                className: "unit",
                "aria-label": "진행 중인 봇 목록",
                style: hi,
                children: [
                  e.jsx("h3", { children: "진행 중인 봇" }),
                  Rt.workingBots.map(($) => {
                    const Ye = Wa.find((yt) => yt.id === $.botId);
                    return e.jsxs(
                      "div",
                      {
                        className: "pair",
                        style: as,
                        children: [
                          e.jsx(od, { preset: (Ye == null ? void 0 : Ye.preset) ?? 0, size: 24 }),
                          e.jsx("strong", { children: Ye == null ? void 0 : Ye.name }),
                          e.jsx("small", { children: $.step }),
                        ],
                      },
                      $.botId,
                    );
                  }),
                  e.jsx("p", {
                    style: { margin: 0 },
                    children: e.jsx("small", {
                      children: "다음 실행 일시정지는 봇 설정과 예약 상세에서만 바꿀 수 있어요.",
                    }),
                  }),
                ],
              }),
            Rt.dispatchError &&
              e.jsxs("div", {
                className: "unit",
                "aria-label": "봇 전송 오류",
                style: hi,
                children: [
                  e.jsxs("div", {
                    style: { ...as, justifyContent: "space-between" },
                    children: [
                      e.jsx("strong", { children: "봇 전송 오류" }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => ce(($) => !$),
                        children: ee ? "접기" : "전체 보기",
                      }),
                    ],
                  }),
                  e.jsx("p", {
                    style: { margin: 0 },
                    children: e.jsx("small", { children: Rt.dispatchError.summary }),
                  }),
                  ee &&
                    e.jsxs("div", {
                      style: {
                        display: "grid",
                        gap: 6,
                        padding: 10,
                        borderRadius: 8,
                        background: "var(--s1)",
                      },
                      children: [
                        e.jsxs("div", {
                          className: "pair",
                          children: [
                            e.jsx("small", { children: "오류 원문" }),
                            e.jsx("p", { style: { margin: 0 }, children: Rt.dispatchError.full }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "pair",
                          children: [
                            e.jsx("small", { children: "보낸 본문" }),
                            e.jsx("p", { style: { margin: 0 }, children: Rt.dispatchError.body }),
                          ],
                        }),
                      ],
                    }),
                ],
              }),
            e.jsxs("div", {
              className: "unit",
              "aria-label": "그룹 대화 피드",
              style: hi,
              children: [
                e.jsx("h3", { children: "대화 내용" }),
                Rt.messages.map(($) => {
                  const Ye = $.botId ? Wa.find((yt) => yt.id === $.botId) : null;
                  return e.jsxs(
                    "div",
                    {
                      style: {
                        display: "grid",
                        gap: 4,
                        padding: 8,
                        borderRadius: 8,
                        background: "var(--s1)",
                      },
                      children: [
                        e.jsxs("div", {
                          style: as,
                          children: [
                            Ye && e.jsx(od, { preset: Ye.preset, size: 22 }),
                            e.jsx("strong", { children: $.author }),
                            e.jsx("small", { children: $.time }),
                          ],
                        }),
                        e.jsx("p", { style: { margin: 0 }, children: $.text }),
                      ],
                    },
                    $.id,
                  );
                }),
              ],
            }),
            Rt.ownerCards &&
              e.jsxs("div", {
                className: "unit",
                "aria-label": "소유자 결정 카드",
                style: hi,
                children: [
                  e.jsx("h3", { children: "소유자 결정 필요" }),
                  e.jsxs("div", {
                    style: {
                      padding: 10,
                      borderRadius: 8,
                      background: "var(--s1)",
                      display: "grid",
                      gap: 6,
                    },
                    children: [
                      e.jsx("strong", { children: "답 기다림" }),
                      e.jsx("p", {
                        style: { margin: 0 },
                        children: e.jsx("small", { children: Rt.ownerCards.awaitingReply }),
                      }),
                      e.jsx("div", {
                        className: "bar",
                        style: as,
                        children: bt
                          ? e.jsx("span", { style: Fa("ok"), children: "승인 완료" })
                          : e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => Pe(!0),
                              children: "승인하고 진행",
                            }),
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    style: {
                      padding: 10,
                      borderRadius: 8,
                      background: "var(--s1)",
                      display: "grid",
                      gap: 6,
                    },
                    children: [
                      e.jsx("strong", { children: "결과 인수 확인" }),
                      e.jsx("p", {
                        style: { margin: 0 },
                        children: e.jsx("small", { children: Rt.ownerCards.handoff }),
                      }),
                      e.jsx("div", {
                        className: "bar",
                        style: as,
                        children: jt
                          ? e.jsx("span", { style: Fa("ok"), children: "인수 확인 완료" })
                          : e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => He(!0),
                              children: "내용 확인 완료",
                            }),
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    style: {
                      padding: 10,
                      borderRadius: 8,
                      background: "var(--s1)",
                      display: "grid",
                      gap: 8,
                    },
                    children: [
                      e.jsxs("div", {
                        style: { ...as, justifyContent: "space-between" },
                        children: [
                          e.jsx("strong", { children: "가편집 조건 입력 폼" }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => lt(($) => !$),
                            children: Ee ? "승인 요청 닫기" : "승인 요청 열기",
                          }),
                        ],
                      }),
                      Ee &&
                        e.jsxs("div", {
                          style: {
                            padding: 8,
                            borderRadius: 8,
                            background: "var(--card)",
                            border: "1px solid var(--line)",
                            display: "grid",
                            gap: 6,
                          },
                          children: [
                            e.jsx("strong", { children: "승인 항목 확인" }),
                            e.jsx("p", {
                              style: { margin: 0 },
                              children: e.jsx("small", {
                                children:
                                  "1차 가편집 공개 범위와 자막 검수 조건을 확인한 뒤 승인하세요.",
                              }),
                            }),
                            e.jsx("div", {
                              className: "bar",
                              style: as,
                              children: Me
                                ? e.jsx("span", { style: Fa("ok"), children: "승인 처리됨" })
                                : e.jsx(NaraControls.Button, {
                                    type: "button",
                                    onClick: () => tt(!0),
                                    children: "승인 처리",
                                  }),
                            }),
                          ],
                        }),
                      st
                        ? e.jsx("p", {
                            style: { margin: 0 },
                            children: e.jsxs("small", {
                              children: [
                                "확정됨: ",
                                st.title,
                                " · ",
                                st.length,
                                " · 사투리 재검토 ",
                                st.dialect ? "포함" : "제외",
                              ],
                            }),
                          })
                        : e.jsxs(e.Fragment, {
                            children: [
                              e.jsxs(NaraControls.Label, {
                                style: { display: "grid", gap: 4 },
                                children: [
                                  e.jsx("small", { children: "가편집 제목" }),
                                  e.jsx(NaraControls.Input, {
                                    type: "text",
                                    value: it,
                                    onChange: ($) => ft($.target.value),
                                  }),
                                ],
                              }),
                              e.jsxs(NaraControls.Label, {
                                style: { display: "grid", gap: 4 },
                                children: [
                                  e.jsx("small", { children: "목표 길이" }),
                                  e.jsxs(NaraControls.Select, {
                                    value: At,
                                    onChange: ($) => Dt($.target.value),
                                    children: [
                                      e.jsx(NaraControls.Option, { value: "5분", children: "5분" }),
                                      e.jsx(NaraControls.Option, { value: "10분", children: "10분" }),
                                      e.jsx(NaraControls.Option, { value: "15분", children: "15분" }),
                                    ],
                                  }),
                                ],
                              }),
                              e.jsxs(NaraControls.Label, {
                                style: { display: "inline-flex", alignItems: "center", gap: 6 },
                                children: [
                                  e.jsx(NaraControls.Input, {
                                    type: "checkbox",
                                    checked: Mt,
                                    onChange: ($) => ze($.target.checked),
                                  }),
                                  e.jsx("small", { children: "사투리 구간 자막 재검토 포함" }),
                                ],
                              }),
                              le &&
                                e.jsx("p", {
                                  style: { margin: 0 },
                                  children: e.jsx("small", {
                                    style: { color: "var(--red)" },
                                    children: le,
                                  }),
                                }),
                              e.jsx("div", {
                                className: "bar",
                                style: as,
                                children: e.jsx(NaraControls.Button, {
                                  type: "button",
                                  className: "primary",
                                  onClick: cn,
                                  children: "결정 보내기",
                                }),
                              }),
                            ],
                          }),
                    ],
                  }),
                ],
              }),
            X.notice &&
              e.jsxs("div", {
                className: "unit",
                role: "status",
                "aria-label": "전송 재시도 안내",
                style: hi,
                children: [
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("small", { children: "요청 ID" }),
                      e.jsx("strong", { children: X.requestId }),
                    ],
                  }),
                  e.jsx("p", {
                    style: { margin: 0 },
                    children: e.jsx("small", { children: X.notice }),
                  }),
                  X.active &&
                    e.jsxs(e.Fragment, {
                      children: [
                        e.jsx("p", {
                          style: { margin: 0 },
                          children: e.jsxs("small", { children: ["보관된 본문: ", X.text] }),
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: { display: "inline-flex", alignItems: "center", gap: 6 },
                          children: [
                            e.jsx("small", { children: "재전송 응답" }),
                            e.jsxs(NaraControls.Select, {
                              value: X.serverOutcome,
                              onChange: ($) =>
                                F((Ye) => ({ ...Ye, serverOutcome: $.target.value })),
                              children: [
                                e.jsx(NaraControls.Option, { value: "ok", children: "정상 전송" }),
                                e.jsx(NaraControls.Option, {
                                  value: "conflict_unknown",
                                  children: "409 unknown",
                                }),
                                e.jsx(NaraControls.Option, {
                                  value: "conflict_reserved",
                                  children: "409 reserved",
                                }),
                              ],
                            }),
                          ],
                        }),
                        e.jsx("div", {
                          className: "bar",
                          style: as,
                          children: X.conflictMode
                            ? e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "primary",
                                onClick: us,
                                children: "전송 상태 다시 확인",
                              })
                            : e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "primary",
                                onClick: Zs,
                                children: "같은 요청 다시 보내기",
                              }),
                        }),
                      ],
                    }),
                ],
              }),
            e.jsxs("div", {
              className: "unit",
              role: "group",
              "aria-label": "그룹 대화 입력 영역",
              onDragOver: ($) => $.preventDefault(),
              onDrop: xl,
              style: hi,
              children: [
                e.jsxs("div", {
                  style: { ...as, justifyContent: "space-between" },
                  children: [
                    e.jsx("h3", { children: "메시지 보내기" }),
                    e.jsxs(NaraControls.Label, {
                      style: {
                        display: "inline-flex",
                        alignItems: "center",
                        gap: 6,
                        whiteSpace: "nowrap",
                      },
                      children: [
                        e.jsx("small", { style: { whiteSpace: "nowrap" }, children: "입력 상태" }),
                        e.jsxs(NaraControls.Select, {
                          value: g,
                          onChange: ($) => {
                            S($.target.value), H("");
                          },
                          children: [
                            e.jsx(NaraControls.Option, { value: "connected", children: "연결됨" }),
                            e.jsx(NaraControls.Option, { value: "sending", children: "전송 중" }),
                            e.jsx(NaraControls.Option, { value: "retry_wait", children: "재시도 대기" }),
                            e.jsx(NaraControls.Option, { value: "disconnected", children: "연결 끊김" }),
                            e.jsx(NaraControls.Option, { value: "viewer", children: "보기 전용" }),
                            e.jsx(NaraControls.Option, { value: "all_paused", children: "비상잠금 상태" }),
                          ],
                        }),
                      ],
                    }),
                  ],
                }),
                gi &&
                  e.jsx("p", {
                    role: "status",
                    style: { margin: 0 },
                    children: e.jsxs("small", {
                      children: ["지금은 메시지를 보낼 수 없습니다. ", gi],
                    }),
                  }),
                e.jsxs("div", {
                  className: "bar",
                  style: as,
                  children: [
                    e.jsxs(NaraControls.Button, {
                      ref: Cs,
                      type: "button",
                      disabled: An,
                      onClick: () => Q(($) => !$),
                      children: ["답장할 봇: ", de.label],
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      disabled: An,
                      onClick: () => oe(($) => !$),
                      children: "도구",
                    }),
                    e.jsxs(NaraControls.Label, {
                      style: {
                        display: "inline-flex",
                        alignItems: "center",
                        gap: 6,
                        whiteSpace: "nowrap",
                      },
                      children: [
                        e.jsx("small", { style: { flexShrink: 0 }, children: "전송 순서" }),
                        e.jsxs(NaraControls.Select, {
                          value: v,
                          disabled: An,
                          onChange: ($) => k($.target.value),
                          children: [
                            e.jsx(NaraControls.Option, {
                              value: "지금 답이 끝난 뒤에",
                              children: "지금 답이 끝난 뒤에",
                            }),
                            e.jsx(NaraControls.Option, { value: "차례로 추가", children: "차례로 추가" }),
                          ],
                        }),
                      ],
                    }),
                    d === "Android" &&
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        disabled: An,
                        onClick: () => W(($) => !$),
                        children: U ? "음성 입력 끄기" : "음성 입력",
                      }),
                  ],
                }),
                q &&
                  e.jsx("div", {
                    className: "bar",
                    role: "menu",
                    "aria-label": "입력 도구",
                    style: as,
                    children: e.jsx(NaraControls.Button, {
                      type: "button",
                      role: "menuitem",
                      disabled: An,
                      onClick: () => {
                        var $;
                        oe(!1), ($ = an.current) == null || $.click();
                      },
                      children: "파일 첨부",
                    }),
                  }),
                e.jsx(NaraControls.Input, {
                  ref: an,
                  type: "file",
                  multiple: !0,
                  "aria-label": "그룹 대화 파일 입력",
                  style: {
                    position: "absolute",
                    width: 1,
                    height: 1,
                    overflow: "hidden",
                    opacity: 0,
                    pointerEvents: "none",
                  },
                  onChange: ($) => {
                    rn($.target.files), ($.target.value = "");
                  },
                }),
                Y &&
                  e.jsxs(NaraControls.DialogPanel, {
                    role: "dialog",
                    "aria-label": "답장할 봇 선택",
                    style: {
                      padding: 10,
                      borderRadius: 10,
                      background: "var(--s1)",
                      display: "grid",
                      gap: 6,
                    },
                    children: [
                      e.jsx("strong", { children: "답장할 봇 선택" }),
                      Fs.map(($, Ye) => {
                        const yt = $.id === de.id;
                        return e.jsxs(
                          NaraControls.Button,
                          {
                            ref: (Ss) => {
                              js.current[Ye] = Ss;
                            },
                            type: "button",
                            "aria-selected": yt,
                            onKeyDown: (Ss) => Sn(Ss, Ye),
                            onClick: () => Ln($),
                            style: {
                              justifyContent: "space-between",
                              display: "flex",
                              width: "100%",
                              padding: "8px 10px",
                              borderRadius: 8,
                            },
                            children: [
                              e.jsx("span", { children: $.label }),
                              yt && e.jsx("small", { children: "선택됨" }),
                            ],
                          },
                          $.id,
                        );
                      }),
                      e.jsx("div", {
                        className: "bar",
                        style: as,
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: Dn,
                          children: "취소",
                        }),
                      }),
                    ],
                  }),
                J.length > 0 &&
                  e.jsx("div", {
                    "aria-label": "첨부 파일 목록",
                    style: as,
                    children: J.map(($) =>
                      e.jsxs(
                        "span",
                        {
                          style: Fa(),
                          children: [
                            $.name,
                            " (",
                            SM($.size),
                            ")",
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "aria-label": `${$.name} 제거`,
                              onClick: () => se((Ye) => Ye.filter((yt) => yt.id !== $.id)),
                              children: "×",
                            }),
                          ],
                        },
                        $.id,
                      ),
                    ),
                  }),
                e.jsxs(NaraControls.Label, {
                  style: { display: "grid", gap: 4 },
                  children: [
                    e.jsx("small", { children: "메시지 입력" }),
                    e.jsx(NaraControls.Multiline, {
                      rows: 2,
                      value: A,
                      disabled: An,
                      onChange: ($) => {
                        z($.target.value), T && D("");
                      },
                      onKeyDown: Ol,
                      placeholder: "봇에게 보낼 내용을 입력하세요 (Shift+Enter로 줄바꿈)",
                      style: { width: "100%", resize: "vertical" },
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: { display: "inline-flex", alignItems: "center", gap: 6 },
                  children: [
                    e.jsx(NaraControls.Input, {
                      type: "checkbox",
                      checked: w,
                      onChange: ($) => N($.target.checked),
                    }),
                    e.jsx("small", { children: "전송 오류 확인" }),
                  ],
                }),
                (T || Z) &&
                  e.jsx("p", {
                    role: "alert",
                    style: { margin: 0 },
                    children: e.jsx("small", { style: { color: "var(--red)" }, children: T || Z }),
                  }),
                U &&
                  e.jsx("p", {
                    style: { margin: 0 },
                    children: e.jsx("small", {
                      children: "음성 받아쓰기 대기 중이에요(시안 전용).",
                    }),
                  }),
                e.jsxs("div", {
                  className: "bar",
                  style: as,
                  children: [
                    Rn
                      ? e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          onClick: Js,
                          children: "한도 확인 후 이어가기",
                        })
                      : e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          disabled: tl,
                          onClick: Jn,
                          children: "보내기",
                        }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () =>
                        j(($) =>
                          $.map((Ye) =>
                            Ye.id === Rt.id
                              ? {
                                  ...Ye,
                                  fsmState: Ye.fsmState === "loop_limit" ? "waiting" : "loop_limit",
                                }
                              : Ye,
                          ),
                        ),
                      children: Rt.fsmState === "loop_limit" ? "반복 상한 해제" : "반복 상한 보기",
                    }),
                  ],
                }),
              ],
            }),
            et &&
              e.jsxs(NaraControls.DialogPanel, {
                className: "unit",
                role: "dialog",
                "aria-label": "테마 유지 확인 창",
                style: hi,
                children: [
                  e.jsxs("h3", { children: ["테마 유지 확인 (", It, ")"] }),
                  e.jsx("p", {
                    style: { margin: 0 },
                    children: e.jsx("small", {
                      children: "화면 테마를 바꿔도 열린 확인 창은 그대로 남아 있어요.",
                    }),
                  }),
                  e.jsx("div", {
                    className: "bar",
                    style: as,
                    children: e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => at(!1),
                      children: "닫기",
                    }),
                  }),
                ],
              }),
          ],
        }),
      c === "catalog" &&
        e.jsx("div", {
          style: dd,
          children: e.jsxs("div", {
            className: "unit",
            style: hi,
            children: [
              e.jsxs("h3", { children: ["봇 카탈로그 (", d, ")"] }),
              e.jsx("p", {
                role: "status",
                style: {
                  margin: 0,
                  padding: 10,
                  borderRadius: 8,
                  background: "var(--ambs)",
                  color: "var(--amb)",
                },
                children: e.jsx("small", {
                  style: { color: "var(--amb)" },
                  children: "봇 카탈로그 관리와 새 봇 설치는 데스크톱 전용이에요.",
                }),
              }),
              e.jsxs("div", {
                className: "unit",
                "aria-label": "MCP 도구 사전 미리보기",
                style: {
                  padding: 10,
                  borderRadius: 8,
                  background: "var(--s1)",
                  display: "grid",
                  gap: 6,
                },
                children: [
                  e.jsxs("div", {
                    style: { ...as, justifyContent: "space-between" },
                    children: [
                      e.jsx("strong", { children: "전송 전 도구 미리보기" }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => ye(($) => !$),
                        children: kt ? "간단히 보기" : "권한 자세히",
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("small", { children: "예상 도구" }),
                      e.jsx("span", { children: "문서 검색 · 표 요약 (읽기 전용)" }),
                    ],
                  }),
                  kt &&
                    e.jsx("p", {
                      style: { margin: 0 },
                      children: e.jsx("small", {
                        children:
                          "선택한 프로젝트 폴더 안에서만 읽고 파일 수정이나 외부 전송은 하지 않아요.",
                      }),
                    }),
                ],
              }),
              e.jsxs(NaraControls.Label, {
                style: { display: "grid", gap: 4 },
                children: [
                  e.jsx("small", { children: "대화할 봇 선택" }),
                  e.jsx(NaraControls.Select, {
                    value: Je,
                    onChange: ($) => be($.target.value),
                    children: Wa.map(($) =>
                      e.jsx(NaraControls.Option, { value: $.id, children: $.name }, $.id),
                    ),
                  }),
                ],
              }),
              (() => {
                const $ = Wa.find((Ye) => Ye.id === Je) || Wa[3];
                return e.jsxs("div", {
                  style: {
                    padding: 10,
                    borderRadius: 8,
                    background: "var(--s1)",
                    display: "grid",
                    gap: 8,
                  },
                  children: [
                    e.jsxs("div", {
                      style: as,
                      children: [
                        e.jsx(od, { preset: $.preset, size: 28 }),
                        e.jsx("strong", { children: $.name }),
                        e.jsx("small", { children: $.role }),
                      ],
                    }),
                    e.jsxs("div", {
                      style: {
                        padding: 8,
                        borderRadius: 8,
                        background: "var(--card)",
                        border: "1px solid var(--line)",
                      },
                      children: [
                        e.jsx("strong", { children: "응답 산출물: 2026 상반기 동향 요약" }),
                        e.jsxs("div", {
                          className: "pair",
                          children: [
                            e.jsx("small", { children: "표본 수" }),
                            e.jsx("span", { children: "1,200건" }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "pair",
                          children: [
                            e.jsx("small", { children: "재구매 의사 1위" }),
                            e.jsx("span", { children: "응답 속도 개선" }),
                          ],
                        }),
                      ],
                    }),
                    ct.map((Ye, yt) =>
                      e.jsx(
                        "p",
                        { style: { margin: 0 }, children: e.jsx("small", { children: Ye }) },
                        yt,
                      ),
                    ),
                    e.jsxs(NaraControls.Label, {
                      style: { display: "grid", gap: 4 },
                      children: [
                        e.jsx("small", { children: "추가 질문" }),
                        e.jsx(NaraControls.Input, {
                          type: "text",
                          value: ot,
                          onChange: (Ye) => dt(Ye.target.value),
                          placeholder: "더 궁금한 항목을 적어보세요",
                        }),
                      ],
                    }),
                    e.jsx("div", {
                      className: "bar",
                      style: as,
                      children: e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        disabled: !ot.trim(),
                        onClick: () => {
                          Jt((Ye) => [...Ye, `질문 반영됨: ${ot.trim()} · 요약 표를 갱신했어요.`]),
                            dt("");
                        },
                        children: "보내기",
                      }),
                    }),
                  ],
                });
              })(),
            ],
          }),
        }),
      c === "pm" &&
        e.jsx("div", {
          style: dd,
          children:
            cs === "child"
              ? e.jsxs("div", {
                  className: "unit",
                  style: hi,
                  children: [
                    e.jsxs("div", {
                      className: "bar",
                      style: { ...as, justifyContent: "space-between" },
                      children: [
                        e.jsxs(NaraControls.Button, {
                          type: "button",
                          onClick: () => {
                            Bs("parent"), _t(0);
                          },
                          children: ["PM 대화 ", Ft > 0 ? `+${Ft}` : ""],
                        }),
                        e.jsx("span", { style: Fa(), children: cd($l.status) }),
                      ],
                    }),
                    e.jsx("h3", { children: $l.title }),
                    e.jsxs("div", {
                      className: "pair",
                      children: [
                        e.jsx("small", { children: "제공자" }),
                        e.jsx("span", { children: $l.provider }),
                      ],
                    }),
                    e.jsx("p", {
                      style: { margin: 0 },
                      children: e.jsx("small", { children: $l.activity }),
                    }),
                    e.jsx("div", {
                      className: "bar",
                      style: as,
                      children: e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => _t(($) => $ + 1),
                        children: "새 답변 추가",
                      }),
                    }),
                  ],
                })
              : e.jsxs("div", {
                  className: "unit",
                  style: hi,
                  children: [
                    e.jsxs("div", {
                      style: { ...as, justifyContent: "space-between" },
                      children: [
                        e.jsx("h3", { children: "PM 대화 · 운동 기록 앱" }),
                        e.jsxs(NaraControls.Button, {
                          type: "button",
                          "aria-expanded": Ds,
                          onClick: () => Vs(($) => !$),
                          children: ["작업 세션 (", Ds ? "접기" : "펼치기", ")"],
                        }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "bar",
                      style: as,
                      children: [
                        e.jsxs("span", { style: Fa(), children: ["진행 중 ", Gn] }),
                        e.jsxs("span", { style: Fa("warn"), children: ["확인 필요 ", jl] }),
                        e.jsxs("span", { style: Fa("ok"), children: ["완료 ", kl] }),
                      ],
                    }),
                    Ds &&
                      e.jsx("div", {
                        style: { display: "grid", gap: 8 },
                        children: fo.map(($) => {
                          const Ye = ts[$.id],
                            yt = cd($.status);
                          return e.jsxs(
                            "div",
                            {
                              style: {
                                padding: 10,
                                borderRadius: 10,
                                background: "var(--s1)",
                                display: "grid",
                                gap: 6,
                              },
                              children: [
                                e.jsxs("div", {
                                  style: { ...as, justifyContent: "space-between" },
                                  children: [
                                    e.jsx("strong", { children: $.title }),
                                    e.jsx("span", {
                                      style: Fa(
                                        yt === "확인 필요"
                                          ? "warn"
                                          : yt === "완료"
                                            ? "ok"
                                            : "default",
                                      ),
                                      children: yt,
                                    }),
                                  ],
                                }),
                                e.jsxs("div", {
                                  className: "pair",
                                  children: [
                                    e.jsx("small", { children: "모델" }),
                                    e.jsx("small", { children: $.provider }),
                                  ],
                                }),
                                e.jsx("p", {
                                  style: { margin: 0 },
                                  children: e.jsx("small", { children: $.activity }),
                                }),
                                $.todo &&
                                  e.jsxs("div", {
                                    className: "pair",
                                    children: [
                                      e.jsx("small", { children: "할 일" }),
                                      e.jsx("small", { children: $.todo }),
                                    ],
                                  }),
                                $.changedFiles !== null &&
                                  e.jsxs("div", {
                                    className: "pair",
                                    children: [
                                      e.jsx("small", { children: "바뀐 파일" }),
                                      e.jsxs("small", { children: [$.changedFiles, "개"] }),
                                    ],
                                  }),
                                e.jsxs("div", {
                                  className: "bar",
                                  style: as,
                                  children: [
                                    e.jsx(NaraControls.Button, {
                                      type: "button",
                                      disabled: $.sessionId === null,
                                      onClick: () => {
                                        Ys($.id), Bs("child");
                                      },
                                      children: "대화 열기",
                                    }),
                                    e.jsx(NaraControls.Button, {
                                      type: "button",
                                      onClick: () => Un($.id),
                                      children: "자세히",
                                    }),
                                    e.jsx("small", {
                                      children: "실행 제어는 봇 설정·예약 상세에서",
                                    }),
                                  ],
                                }),
                                (Ye == null ? void 0 : Ye.open) &&
                                  e.jsxs("div", {
                                    style: {
                                      padding: 8,
                                      borderRadius: 8,
                                      background: "var(--card)",
                                      border: "1px solid var(--line)",
                                      display: "grid",
                                      gap: 4,
                                    },
                                    children: [
                                      e.jsxs("div", {
                                        className: "pair",
                                        children: [
                                          e.jsx("small", { children: "요청 요약" }),
                                          e.jsx("small", { children: $.summary }),
                                        ],
                                      }),
                                      e.jsxs("div", {
                                        className: "pair",
                                        children: [
                                          e.jsx("small", { children: "결과" }),
                                          e.jsx("small", { children: $.result }),
                                        ],
                                      }),
                                      $.pastAttempts.length > 0 &&
                                        e.jsxs("div", {
                                          children: [
                                            e.jsx("small", { children: "지난 시도" }),
                                            e.jsx("ul", {
                                              style: { margin: "4px 0 0", paddingLeft: 18 },
                                              children: $.pastAttempts.map((Ss, ks) =>
                                                e.jsx(
                                                  "li",
                                                  { children: e.jsx("small", { children: Ss }) },
                                                  ks,
                                                ),
                                              ),
                                            }),
                                          ],
                                        }),
                                    ],
                                  }),
                              ],
                            },
                            $.id,
                          );
                        }),
                      }),
                    e.jsxs("div", {
                      style: { paddingTop: 6, borderTop: "1px solid var(--line)" },
                      children: [
                        e.jsxs("small", {
                          children: [
                            "사이드바 노출 대화 (",
                            Hn.length,
                            "개): ",
                            Hn.map(($) => $.title).join(", "),
                          ],
                        }),
                        e.jsx("p", {
                          style: { margin: "4px 0 0" },
                          children: e.jsx("small", {
                            children:
                              "하위 작업 세션은 왼쪽 대화 목록과 최근 대화에 나오지 않아요.",
                          }),
                        }),
                      ],
                    }),
                  ],
                }),
        }),
      c === "archive" &&
        e.jsxs("div", {
          style: dd,
          children: [
            e.jsxs("div", {
              className: "unit",
              style: hi,
              children: [
                e.jsxs("div", {
                  style: { ...as, justifyContent: "space-between" },
                  children: [
                    e.jsx("h3", { children: "대화 보관 · 삭제" }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => ys(($) => !$),
                      children: Ks ? "진행 대화 목록" : `보관함 보기 (${Qs.length})`,
                    }),
                  ],
                }),
                Ks
                  ? e.jsxs("div", {
                      style: { display: "grid", gap: 8 },
                      children: [
                        e.jsx("strong", { children: "보관한 대화" }),
                        Qs.length === 0
                          ? e.jsx("p", {
                              style: { margin: 0 },
                              children: e.jsx("small", { children: "보관한 대화가 없어요." }),
                            })
                          : Qs.map(($) =>
                              e.jsxs(
                                "div",
                                {
                                  className: "pair",
                                  style: {
                                    ...as,
                                    justifyContent: "space-between",
                                    padding: 8,
                                    borderRadius: 8,
                                    background: "var(--s1)",
                                  },
                                  children: [
                                    e.jsxs("span", {
                                      children: [
                                        $.title,
                                        " ",
                                        e.jsxs("small", { children: ["· ", $.project] }),
                                      ],
                                    }),
                                    e.jsx(NaraControls.Button, {
                                      type: "button",
                                      onClick: () => Xs($.id),
                                      children: "보관 해제",
                                    }),
                                  ],
                                },
                                $.id,
                              ),
                            ),
                      ],
                    })
                  : e.jsxs("div", {
                      style: { display: "grid", gap: 8 },
                      children: [
                        Hn.map(($) =>
                          e.jsxs(
                            NaraControls.Button,
                            {
                              type: "button",
                              "aria-pressed": (ps == null ? void 0 : ps.id) === $.id,
                              onClick: () => {
                                wn($.id), jn(!1), Gt(!1), xs(!1);
                              },
                              style: {
                                display: "flex",
                                justifyContent: "space-between",
                                padding: "8px 10px",
                                borderRadius: 8,
                              },
                              children: [
                                e.jsx("span", { children: $.title }),
                                e.jsx("small", {
                                  children: $.hasOpenWork ? "열린 작업 있음" : $.project,
                                }),
                              ],
                            },
                            $.id,
                          ),
                        ),
                        ps &&
                          !ps.archived &&
                          e.jsxs("div", {
                            style: {
                              padding: 10,
                              borderRadius: 10,
                              background: "var(--s1)",
                              display: "grid",
                              gap: 8,
                            },
                            children: [
                              e.jsxs("div", {
                                style: { ...as, justifyContent: "space-between" },
                                children: [
                                  e.jsx("strong", { children: ps.title }),
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    onClick: () => jn(($) => !$),
                                    children: "더 보기",
                                  }),
                                ],
                              }),
                              Ls &&
                                e.jsxs("div", {
                                  className: "bar",
                                  role: "menu",
                                  "aria-label": "대화 머리글 메뉴",
                                  style: as,
                                  children: [
                                    e.jsx(NaraControls.Button, {
                                      type: "button",
                                      role: "menuitem",
                                      onClick: qs,
                                      children: "보관하기",
                                    }),
                                    Mn &&
                                      e.jsx(NaraControls.Button, {
                                        type: "button",
                                        role: "menuitem",
                                        onClick: () => {
                                          jn(!1), en(""), xs(!0);
                                        },
                                        children: "영구 삭제",
                                      }),
                                  ],
                                }),
                              Qt &&
                                e.jsx("p", {
                                  style: { margin: 0 },
                                  children: e.jsx("small", {
                                    children: "열린 작업을 확인하는 중이에요…",
                                  }),
                                }),
                            ],
                          }),
                      ],
                    }),
                ln &&
                  e.jsxs("div", {
                    role: "status",
                    style: {
                      padding: 10,
                      borderRadius: 8,
                      background: "var(--s1)",
                      ...as,
                      justifyContent: "space-between",
                    },
                    children: [
                      e.jsx("small", {
                        style: { color: ln.ok ? "var(--green)" : "var(--red)" },
                        children: ln.text,
                      }),
                      ln.ok &&
                        ln.text === "대화를 보관했어요" &&
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => ys(!0),
                          children: "보관함 열기",
                        }),
                    ],
                  }),
                Rs &&
                  e.jsx("div", {
                    role: "status",
                    style: { padding: 10, borderRadius: 8, background: "var(--ambs)" },
                    children: e.jsx("small", { style: { color: "var(--amb)" }, children: Rs }),
                  }),
                tn &&
                  e.jsx("p", {
                    role: "status",
                    style: { margin: 0 },
                    children: e.jsx("small", { children: tn }),
                  }),
              ],
            }),
            ht &&
              ps &&
              e.jsxs(NaraControls.DialogPanel, {
                className: "unit",
                role: "dialog",
                "aria-label": "대화 보관",
                style: hi,
                children: [
                  e.jsx("h3", { children: "대화 보관" }),
                  e.jsx("p", {
                    style: { margin: 0 },
                    children: e.jsxs("small", {
                      children: [ps.title, " 대화를 보관하면 읽기 전용으로 바뀌어요."],
                    }),
                  }),
                  ps.hasOpenWork
                    ? e.jsxs(e.Fragment, {
                        children: [
                          e.jsx("p", {
                            style: { margin: 0 },
                            children: e.jsx("small", {
                              children:
                                "열린 작업 2건이 진행 중이에요. 작업을 그대로 두고 보관하거나, 작업 화면에서 먼저 확인하세요.",
                            }),
                          }),
                          e.jsx("div", {
                            style: { display: "grid", gap: 6 },
                            children: fo
                              .filter(($) => $.status === "running" || cd($.status) === "확인 필요")
                              .slice(0, 2)
                              .map(($) =>
                                e.jsxs(
                                  "div",
                                  {
                                    className: "pair",
                                    style: {
                                      ...as,
                                      justifyContent: "space-between",
                                      padding: 8,
                                      borderRadius: 8,
                                      background: "var(--s1)",
                                    },
                                    children: [
                                      e.jsx("small", { children: $.title }),
                                      e.jsx("span", {
                                        style: Fa(
                                          cd($.status) === "확인 필요" ? "warn" : "default",
                                        ),
                                        children: cd($.status),
                                      }),
                                    ],
                                  },
                                  $.id,
                                ),
                              ),
                          }),
                          e.jsx("p", {
                            style: { margin: 0 },
                            children: e.jsx("small", {
                              children: "실행 일시정지는 봇 설정과 예약 상세에서만 바꿀 수 있어요.",
                            }),
                          }),
                          e.jsxs("div", {
                            className: "bar",
                            style: as,
                            children: [
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                disabled: Ot,
                                onClick: () => {
                                  Gt(!1), Bs("parent"), Vs(!0), u("pm");
                                },
                                children: "진행 중인 작업 보기",
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "cancel",
                                disabled: Ot,
                                onClick: () => {
                                  Gt(!1),
                                    Ws("보관을 취소했어요. 대화와 열린 작업을 그대로 유지해요.");
                                },
                                children: "취소",
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "primary",
                                disabled: Ot,
                                onClick: () => Xt(!0),
                                children: "작업 두고 보관",
                              }),
                            ],
                          }),
                        ],
                      })
                    : e.jsxs("div", {
                        className: "bar",
                        style: as,
                        children: [
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "cancel",
                            disabled: Ot,
                            onClick: () => {
                              Gt(!1), Ws("보관을 취소했어요.");
                            },
                            children: "취소",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            disabled: Ot,
                            onClick: () => Xt(!1),
                            children: "보관하기",
                          }),
                        ],
                      }),
                ],
              }),
            _s &&
              ps &&
              e.jsxs(NaraControls.DialogPanel, {
                className: "unit",
                role: "dialog",
                "aria-label": "대화 영구 삭제",
                style: hi,
                children: [
                  e.jsx("h3", { children: "대화 영구 삭제" }),
                  e.jsx("p", {
                    style: { margin: 0 },
                    children: e.jsxs("small", {
                      children: ["삭제할 대화: ", ps.title, ". 삭제한 뒤에는 되돌릴 수 없어요."],
                    }),
                  }),
                  ps.hasOpenWork &&
                    e.jsx("p", {
                      role: "alert",
                      style: { margin: 0 },
                      children: e.jsx("small", {
                        style: { color: "var(--red)" },
                        children: "끝나지 않은 작업이 있어 영구 삭제할 수 없어요.",
                      }),
                    }),
                  Yt &&
                    e.jsx("p", {
                      role: "alert",
                      style: { margin: 0 },
                      children: e.jsx("small", { style: { color: "var(--red)" }, children: Yt }),
                    }),
                  e.jsxs("div", {
                    className: "bar",
                    style: as,
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "cancel",
                        onClick: () => xs(!1),
                        children: "취소",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        disabled: ps.hasOpenWork,
                        onClick: Sl,
                        children: "영구 삭제 확인",
                      }),
                    ],
                  }),
                ],
              }),
          ],
        }),
      c === "controls" &&
        e.jsxs("div", {
          style: dd,
          children: [
            e.jsxs("div", {
              className: "unit",
              style: hi,
              children: [
                e.jsx("h3", { children: "봇 설정 · 다음 실행 제어" }),
                e.jsx("p", {
                  style: { margin: 0 },
                  children: e.jsx("small", {
                    children: "다음 실행 일시정지는 봇 설정과 예약 상세에서만 바꿀 수 있어요.",
                  }),
                }),
                Wa.map(($) => {
                  const Ye = !!St[$.id];
                  return e.jsxs(
                    "div",
                    {
                      className: "pair",
                      style: {
                        ...as,
                        justifyContent: "space-between",
                        padding: 8,
                        borderRadius: 8,
                        background: "var(--s1)",
                      },
                      children: [
                        e.jsxs("span", {
                          style: as,
                          children: [
                            e.jsx(od, { preset: $.preset, size: 24 }),
                            e.jsx("span", { children: $.name }),
                            e.jsx("small", {
                              children: Ye ? "다음 실행 일시정지됨" : "다음 실행 대기",
                            }),
                          ],
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => Et((yt) => ({ ...yt, [$.id]: !yt[$.id] })),
                          children: Ye ? "다음 실행 재개" : "다음 실행 일시정지",
                        }),
                      ],
                    },
                    $.id,
                  );
                }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: hi,
              children: [
                e.jsx("h3", { children: "예약 상세 · 다음 실행 제어" }),
                Ze.map(($) =>
                  e.jsxs(
                    "div",
                    {
                      className: "pair",
                      style: {
                        ...as,
                        justifyContent: "space-between",
                        padding: 8,
                        borderRadius: 8,
                        background: "var(--s1)",
                      },
                      children: [
                        e.jsxs("span", {
                          children: [
                            e.jsx("strong", { children: $.name }),
                            e.jsx("br", {}),
                            e.jsxs("small", {
                              children: [
                                $.nextRun,
                                " · ",
                                $.paused ? "다음 실행 일시정지됨" : "예정됨",
                              ],
                            }),
                          ],
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () =>
                            Ie((Ye) =>
                              Ye.map((yt) => (yt.id === $.id ? { ...yt, paused: !yt.paused } : yt)),
                            ),
                          children: $.paused ? "다음 실행 재개" : "다음 실행 일시정지",
                        }),
                      ],
                    },
                    $.id,
                  ),
                ),
              ],
            }),
          ],
        }),
    ],
  });
}
const wM = new Set([211, 238, 246, 753]);
const MM = new Set([177, 483, 570, 571, 572, 573]);
const AM = [
  { id: "fridge", name: "냉장고 봇", avatar: 12, paused: !1, interrupted: !1 },
  { id: "deposit", name: "입금 봇", avatar: 7, paused: !0, interrupted: !1 },
  { id: "paytest", name: "결제 테스트", avatar: 1, paused: !1, interrupted: !0 },
];
const DM = [
  {
    id: "inv-40",
    kind: "bot_approval",
    category: "승인",
    title: "초대장 40통 보내기",
    summary: "가을 모임 동의 확인 봇이 메일 40통을 발송하려 해요.",
    botAvatar: 5,
    approvalType: "outbound_send",
    status: "pending",
  },
  {
    id: "pr-482",
    kind: "approval",
    category: "승인",
    title: "PR #482 머지 확인",
    summary: "운동 기록 앱 · 검사 통과 · 변경 파일 2개",
    botAvatar: 0,
    approvalType: "file_change",
    status: "pending",
  },
  {
    id: "ext-tmp",
    kind: "approval",
    category: "승인",
    title: "작업 폴더 밖 내보내기",
    summary: "외부 경로(/tmp/export.csv)에 요약을 저장하려 해요.",
    botAvatar: 7,
    approvalType: "outside_worktree",
    status: "pending",
  },
  {
    id: "bank-mail",
    kind: "question",
    category: "질문",
    title: "은행 메일 연결 점검",
    summary: "입금 봇이 새 메일 토큰을 다시 확인해 달라고 물었어요.",
    botAvatar: 7,
    approvalType: "question",
    status: "pending",
  },
];
const TM = [
  { id: "b1", title: "검색 색인 PR 머지", willFailFirst: !1, status: "pending", count: 0 },
  { id: "b2", title: "알림 문구 배포", willFailFirst: !0, status: "pending", count: 0 },
  { id: "b3", title: "테스트 로그 정리", willFailFirst: !1, status: "pending", count: 0 },
];
const Cy = [
  { id: "bot-fridge", name: "냉장고 봇", retentionVerified: !0 },
  { id: "bot-memo", name: "메모 정리 봇", retentionVerified: !1 },
];
const Fh = [
  { key: "schedule", label: "일정 조회", answer: "오늘 오후 3시에 가을 모임이 있어요." },
  { key: "notif", label: "알림 요약", answer: "읽지 않은 알림 2건이 있어요." },
  { key: "battery", label: "배터리 상태", answer: "현재 배터리는 82%예요." },
];
const zM = {
  실패: "상대 서비스가 요청을 처리하지 못했어요.",
  철회: "승인이 철회되어 실행하지 않았어요.",
  거절: "거절된 작업이라 실행하지 않았어요.",
  만료: "승인 유효 시간이 지나 실행하지 않았어요.",
};
const Uh = [
  {
    id: "dev-iphone-16",
    label: "내 iPhone 16",
    online: !0,
    supported: !0,
    allowed: !0,
    available: !0,
  },
  {
    id: "dev-pixel-9",
    label: "Pixel 9 테스트폰",
    online: !1,
    supported: !0,
    allowed: !1,
    available: !1,
  },
];
const Sy = {
  confirm: {
    label: "확인 모드",
    items: [
      { id: "title", label: "제목 일치", expected: "결제 완료", actual: "결제 완료" },
      { id: "price", label: "가격 노출", expected: "12,000원", actual: "12,000원" },
    ],
  },
  auto: {
    label: "자동 점검",
    items: [
      { id: "btn", label: "버튼 활성", expected: "활성", actual: "활성" },
      { id: "banner", label: "오류 배너 없음", expected: "없음", actual: "있음 (세션 만료)" },
    ],
  },
  manual: {
    label: "수동 검토",
    items: [
      { id: "title", label: "제목 일치", expected: "주문 확인", actual: "주문 확인" },
      { id: "banner", label: "오류 배너 없음", expected: "없음", actual: "없음" },
    ],
  },
};
function Qh({ index: l = 0, size: i = 26 }) {
  return NaraBots.renderFace(React.createElement, {
    preset: l,
    wrap: true,
    size: i,
    display: "inline-flex",
    alignItems: "center",
    justifyContent: "center",
    alt: true,
    imgCover: true,
  });
}
function Ei({ tone: l = "neutral", children: i }) {
  const r = {
      neutral: { color: "var(--fg2)", background: "var(--s2)" },
      ok: { color: "var(--green)", background: "var(--s2)" },
      warn: { color: "var(--amb)", background: "var(--ambs)" },
      bad: { color: "var(--red)", background: "var(--s2)" },
      info: { color: "var(--blue)", background: "var(--s2)" },
    },
    c = r[l] || r.neutral;
  return e.jsx("span", {
    style: {
      display: "inline-flex",
      alignItems: "center",
      padding: "2px 8px",
      borderRadius: "var(--r1)",
      fontSize: "var(--t1)",
      fontWeight: 600,
      color: c.color,
      background: c.background,
      maxWidth: "100%",
      overflowWrap: "anywhere",
    },
    children: i,
  });
}
function ky(l) {
  return wM.has(l) ? "device" : MM.has(l) ? "browser" : "inbox";
}
function RM({ line: l, network: nw }) {
  var Or, Lr;
  const i = Number(l) || 132,
    [r, c] = React.useState(() => ky(i)),
    [u, d] = React.useState(DM),
    [h, x] = React.useState("inv-40"),
    [j, p] = React.useState("모두"),
    [y, g] = React.useState(AM),
    [S, v] = React.useState(!1),
    [k, A] = React.useState(""),
    [z, w] = React.useState(""),
    [N, T] = React.useState(i === 134),
    [D, Z] = React.useState(""),
    [H, U] = React.useState(!1),
    [W, q] = React.useState(!1),
    [oe, J] = React.useState(""),
    [se, X] = React.useState(null),
    [F, de] = React.useState(!1),
    [B, Y] = React.useState({ active: !1, version: 1, note: "" }),
    Q = React.useRef({}),
    ee = React.useRef(null),
    [ce, O] = React.useState(""),
    [ne, ie] = React.useState(""),
    [E, L] = React.useState(0),
    re = React.useRef(null),
    pe = React.useRef(!1),
    [Be, Ke] = React.useState(i === 146),
    [Xe, Ge] = React.useState(null),
    De = React.useRef({}),
    Re = React.useRef(null),
    [Le, bt] = React.useState(!1),
    [Pe, jt] = React.useState(!1),
    [He, Ee] = React.useState(""),
    [lt, Me] = React.useState("pending"),
    [tt, it] = React.useState(0),
    [ft, At] = React.useState(!1),
    [Dt, Mt] = React.useState(""),
    [ze, st] = React.useState(TM),
    [gt, le] = React.useState(0),
    [me, et] = React.useState("완료"),
    [at, It] = React.useState(!1),
    [pt, St] = React.useState(""),
    [Et, Ze] = React.useState(!0),
    [Ie, Ce] = React.useState("성공"),
    [Je, be] = React.useState(!1),
    [kt, ye] = React.useState(null),
    [ot, dt] = React.useState("present"),
    [ct, Jt] = React.useState(!1),
    [cs, Bs] = React.useState(!1),
    [Ds, Vs] = React.useState(""),
    [ts, Os] = React.useState("idle"),
    [yn, Ys] = React.useState(!0),
    [Ft, _t] = React.useState(0),
    [es, zs] = React.useState(""),
    [akOut, setAkOut] = React.useState("open"),
    [akChk, setAkChk] = React.useState("idle"),
    [akSent, setAkSent] = React.useState(1),
    [akAuto, setAkAuto] = React.useState(0),
    [akNote, setAkNote] = React.useState("긴급 공지 40명에게 전달"),
    [akClosed, setAkClosed] = React.useState(""),
    akTm = React.useRef(null);
  React.useEffect(
    () => () => {
      akTm.current && (clearTimeout(akTm.current), (akTm.current = null));
    },
    [],
  );
  React.useEffect(() => {
    nw &&
      nw.blocked &&
      akChk === "checking" &&
      (akTm.current && (clearTimeout(akTm.current), (akTm.current = null)),
      setAkChk("error"),
      Ys(!0),
      zs("연결이 끊겨 확인하지 못했어요. 다시 연결된 뒤 먼저 확인하기를 눌러 주세요."));
  }, [nw && nw.blocked, akChk]);
  const akStop = () => {
      akTm.current && (clearTimeout(akTm.current), (akTm.current = null));
    },
    akBlocked = Boolean(nw && nw.blocked) || ts === "offline",
    akState =
      ts === "done"
        ? "done"
        : akBlocked
          ? "offline"
          : ts === "loading" || akChk === "checking"
            ? "loading"
            : akChk === "error" || ts === "failed"
              ? "failed"
              : "waiting",
    akRun = () => {
      if (akBlocked || ts === "done" || ts === "loading" || akChk === "checking") return;
      akStop();
      _t((_) => _ + 1);
      setAkChk("checking");
      setAkClosed("");
      zs("처리 결과를 확인하는 중이에요. 답을 다시 보내지 않아요.");
      const res = akOut;
      akTm.current = setTimeout(() => {
        akTm.current = null;
        res === "applied"
          ? (setAkChk("idle"),
            Ys(!1),
            setAkClosed("확인했어요. 이미 반영된 답변이어서 재전송 없이 카드를 닫았어요."),
            zs("확인했어요. 이미 반영된 답변이어서 카드를 닫았어요."),
            Os("done"))
          : res === "error"
            ? (setAkChk("error"), Ys(!0), zs("처리 결과를 확인하지 못했어요. 다시 확인해 주세요."))
            : (setAkChk("idle"),
              Ys(!1),
              zs("확인했어요. 아직 답이 반영되지 않았어요. 내용을 확인한 뒤 다시 보내 주세요."));
      }, 180);
    },
    [fs, wn] = React.useState("운동 기록 앱"),
    [Ks, ys] = React.useState("/workspace/fitness-app"),
    [Ls, jn] = React.useState("냉장고 봇"),
    [Qt, Ue] = React.useState(""),
    [ht, Gt] = React.useState(!1),
    [Ot, vs] = React.useState(0),
    [Mn, _s] = React.useState(""),
    [xs, Yt] = React.useState(""),
    [en, Rs] = React.useState(i === 238 ? "dev-iphone-16" : ""),
    [nn, tn] = React.useState(i === 238 ? "bot-fridge" : ""),
    [Ws, ln] = React.useState(i === 238 ? "conv-101" : ""),
    [je, ge] = React.useState(!1),
    [zt, Cs] = React.useState(!1),
    [js, an] = React.useState(null),
    [Rt, Hs] = React.useState(""),
    ps = React.useRef(0),
    Rn = React.useRef(null),
    [cl, An] = React.useState("dev-iphone-16"),
    [tl, gi] = React.useState("bot-fridge"),
    [Fs, Xl] = React.useState("schedule"),
    [ke, rt] = React.useState(!0),
    [Pt, sl] = React.useState({ schedule: !0, notif: !1, battery: !0 }),
    [Bl, Cn] = React.useState(0),
    [Us, Ln] = React.useState("성공"),
    [Dn, Sn] = React.useState(""),
    [Jn, Ol] = React.useState(""),
    [rn, xl] = React.useState(""),
    [Js, Zn] = React.useState([]),
    [Zs, us] = React.useState(0),
    [cn, Un] = React.useState(!0),
    [qs, Xt] = React.useState(!0),
    [Xs, Sl] = React.useState("성공"),
    [Hn, Qs] = React.useState("승인됨"),
    [Gn, jl] = React.useState(0),
    [kl, $l] = React.useState(0),
    [Nl, $] = React.useState(""),
    [Ye, yt] = React.useState("confirm"),
    [Ss, ks] = React.useState({ title: !0, price: !0, btn: !0, banner: !0 }),
    [ol, wl] = React.useState(null),
    [Vt, Ml] = React.useState("냉장고 봇"),
    [Al, gl] = React.useState(!0),
    [nl, _l] = React.useState(!0),
    [Dl, fi] = React.useState(!1),
    [qn, pl] = React.useState(!1),
    [ai, ri] = React.useState(!1),
    [Tl, En] = React.useState(!1),
    [ml, G] = React.useState(""),
    [_e, xt] = React.useState(!1),
    Tt = React.useRef(null),
    Qn = React.useRef(null),
    Xn = React.useRef(!1),
    [yi, os] = React.useState(!0),
    [fl, ls] = React.useState(!1),
    [vn, Ll] = React.useState("pending"),
    [Pa, la] = React.useState(0),
    [ia, ka] = React.useState(0),
    [Na, Qi] = React.useState(!0),
    [K, Ae] = React.useState("성공"),
    [vt, is] = React.useState(!1),
    [aa, Di] = React.useState(!0),
    [ki, Vi] = React.useState(!1),
    [ur, ra] = React.useState(""),
    [Ki, te] = React.useState(0),
    [Ct, yl] = React.useState(!0);
  React.useEffect(() => {
    c(ky(i)), Ke(i === 146), T(i === 134);
  }, [i]),
    React.useLayoutEffect(() => {
      var _, wt;
      _e
        ? (_ = Qn.current) == null || _.focus()
        : Xn.current && ((Xn.current = !1), (wt = Tt.current) == null || wt.focus());
    }, [_e]),
    React.useLayoutEffect(() => {
      var _;
      if (!Xe && Re.current) {
        const wt = Re.current;
        (Re.current = null), (_ = De.current[wt]) == null || _.focus();
      }
    }, [Xe]),
    React.useLayoutEffect(() => {
      var _;
      if (!se && ee.current) {
        const wt = ee.current;
        (ee.current = null), (_ = Q.current[wt]) == null || _.focus();
      }
    }, [se]),
    React.useLayoutEffect(() => {
      var _;
      pe.current && ((pe.current = !1), (_ = re.current) == null || _.focus());
    }, [ne]),
    React.useEffect(() => {
      var zi;
      if (!_e) return;
      const _ = (zi = Qn.current) == null ? void 0 : zi.closest("dialog"),
        wt = (Li) => {
          var La;
          Li.key === "Escape" &&
            (Li.preventDefault(),
            Li.stopPropagation(),
            (La = Li.stopImmediatePropagation) == null || La.call(Li),
            (Xn.current = !0),
            xt(!1));
        },
        ds = (Li) => {
          (_ && Li.target !== _) ||
            (Li.preventDefault(), Li.stopPropagation(), (Xn.current = !0), xt(!1));
        };
      return (
        window.addEventListener("keydown", wt, !0),
        window.addEventListener("cancel", ds, !0),
        () => {
          window.removeEventListener("keydown", wt, !0),
            window.removeEventListener("cancel", ds, !0);
        }
      );
    }, [_e]),
    React.useEffect(
      () => () => {
        Rn.current && clearTimeout(Rn.current);
      },
      [],
    );
  const ae = u.filter((_) =>
      _.status !== "pending"
        ? !1
        : j === "모두"
          ? !0
          : j === "봇 승인"
            ? _.kind === "bot_approval"
            : _.category === j,
    ),
    Nt = u.filter((_) => _.status === "pending").length,
    qt = u.filter((_) => _.status === "pending" && _.kind === "bot_approval"),
    $s = u.find((_) => _.id === h) || ae[0] || null,
    on = (_, wt) => {
      d((ds) => ds.map((zi) => (zi.id === _ ? { ...zi, status: wt } : zi)));
    },
    hr = (_) => {
      g((wt) => wt.map((ds) => (ds.id === _ ? { ...ds, paused: !ds.paused } : ds)));
    },
    Nd = (_) => {
      if (_.approvalType === "file_change" || _.approvalType === "outside_worktree" || ct) {
        X({ itemId: _.id, title: _.title, triggerKey: _.id });
        return;
      }
      on(_.id, "approved");
    },
    Jc = () => {
      (ee.current = (se == null ? void 0 : se.triggerKey) || null), X(null);
    },
    Ti = () => {
      se && (on(se.itemId, "approved"), X(null));
    },
    Va = (_) => {
      if (F) {
        Y((wt) => ({
          active: !0,
          version: wt.version + 1,
          note: `최신 상태와 어긋났어요. 화면과 대화를 v${wt.version + 1} 기준으로 다시 불러왔어요.`,
        }));
        return;
      }
      on(_, "denied"), Y((wt) => ({ ...wt, active: !1, note: "" }));
    },
    To = () => {
      const _ = ce.trim();
      if (!_) return;
      const wt = `[수정 요청 · REQ-482] ${_}`;
      (pe.current = !0),
        ie((ds) =>
          ds
            ? `${ds}
${wt}`
            : wt,
        ),
        O("");
    },
    qc = () => {
      if (ft) {
        Mt("메신저가 받지 못했어요. 보냈다고 처리하지 않았으니 다시 시도하거나 거절해 주세요.");
        return;
      }
      Mt(""), it((_) => _ + 1), Me("sent");
    },
    zo = () => {
      st((_) =>
        _.map((wt) => ({
          ...wt,
          count: wt.count + 1,
          status: wt.willFailFirst ? "failed" : "success",
        })),
      );
    },
    uc = () => {
      st((_) =>
        _.map((wt) =>
          wt.status === "failed"
            ? { ...wt, count: wt.count + 1, status: "success", willFailFirst: !1 }
            : wt,
        ),
      );
    },
    Xc = () => {
      It(!0),
        St(""),
        setTimeout(() => {
          It(!1),
            St(
              me === "완료"
                ? "처리가 완료되었습니다."
                : me === "대기"
                  ? "처리가 대기 중입니다. 잠시 뒤 다시 확인해 주세요."
                  : "처리 실패",
            );
        }, 60);
    },
    $c = () => {
      Et &&
        (be(!0),
        ye(null),
        setTimeout(() => {
          be(!1),
            ye(
              Ie === "성공"
                ? { tone: "ok", text: "다시 붙이기를 요청했습니다. 연결 상태를 확인 중이에요." }
                : { tone: "bad", text: "다시 붙이기 오류: 응답 시간을 초과했어요." },
            );
        }, 60));
    },
    xr = () => {
      if (ht) return;
      if (!fs.trim() || !Ks.trim()) {
        Yt("프로젝트 이름과 경로를 모두 입력해 주세요.");
        return;
      }
      Yt(""), Gt(!0), vs((wt) => wt + 1);
      const _ = !!Qt;
      setTimeout(() => {
        Gt(!1),
          Ue(fs.trim()),
          _s(
            _
              ? `기존 프로젝트 '${fs.trim()}'을 열었어요.`
              : `새 프로젝트 '${fs.trim()}' 초기 설정을 저장했어요.`,
          );
      }, 120);
    },
    jr = () => {
      (ps.current += 1), Rn.current && clearTimeout(Rn.current), Cs(!1), an(null), Hs("");
    },
    Pr = () => {
      if (!en || !nn.trim() || !Ws.trim() || zt) return;
      const _ = ++ps.current;
      Cs(!0),
        an(null),
        Hs(""),
        (Rn.current = setTimeout(() => {
          if (_ !== ps.current) return;
          if ((Cs(!1), je)) {
            Hs("기기를 조회하지 못했어요. 연결 상태를 확인한 뒤 다시 시도해 주세요.");
            return;
          }
          const wt = Uh.find((ds) => ds.id === en) || Uh[0];
          an({
            id: wt.id,
            label: wt.label,
            online: wt.online,
            supported: wt.supported,
            allowed: wt.allowed,
            available: wt.available,
          });
        }, 120));
    },
    Br = Fh.find((_) => _.key === Fs) || Fh[0],
    Ba = (_, wt) => {
      sl((ds) => ({ ...ds, [_]: wt })),
        Cn((ds) => ds + 1),
        _ === Fs && Dn && (Sn(""), xl("허용이 바뀌었거나 꺼져 있어 답을 지웠어요."));
    },
    wa = () => {
      if (ke) {
        if ((us((_) => _ + 1), !Pt[Fs])) {
          Sn(""), xl(`꺼짐: ${Br.label} 허용이 꺼져 있어요.`);
          return;
        }
        if (Us === "거절") {
          Sn(""), xl("거절: 휴대폰에서 이 요청을 거절했어요.");
          return;
        }
        if (Us === "시간 초과") {
          Sn(""), xl("시간 초과: 휴대폰이 10초 안에 응답하지 않았어요.");
          return;
        }
        xl(""), Sn(Br.answer), Ol(`${cl}:${tl}:${Fs}:${Pt[Fs]}`);
      }
    },
    pr = () => {
      if (!Dn) return;
      const _ = `${cl}:${tl}:${Fs}:${Pt[Fs]}`;
      if (!Pt[Fs] || _ !== Jn) {
        Sn(""), xl("허용이 바뀌었거나 꺼져 있어 대화에 넣지 않고 답을 지웠어요.");
        return;
      }
      const wt = Cy.find((ds) => ds.id === tl);
      if (!(wt != null && wt.retentionVerified)) {
        xl("이 봇의 AI가 글을 따로 기억하지 않게 막을 수 있는지 확인되지 않아 넣지 않았어요.");
        return;
      }
      Zn((ds) => [...ds, { bot: wt.name, text: Dn }]),
        xl(`${wt.name} 대화에 한 번 넣었어요.`),
        Sn("");
    },
    hc = () => {
      if (!(!cn || !qs || Hn === "처리 완료")) {
        if (($l((_) => _ + 1), Xs === "불확실")) {
          Qs("불확실"),
            $("실행 결과가 확실하지 않아요. 실행 결과 확인으로 상태를 먼저 조회해 주세요.");
          return;
        }
        if (Xs === "성공") {
          jl((_) => _ + 1),
            Qs("처리 완료"),
            $("최신 승인을 다시 확인한 뒤 외부 작업을 한 번 실행했어요.");
          return;
        }
        Qs(Xs), $(`${Xs}: ${zM[Xs] || "최신 승인 상태가 실행 조건에 맞지 않아요."}`);
      }
    },
    _c = () => {
      if (ai || qn || Tl) return;
      const _ = Al,
        wt = nl,
        ds = !_;
      gl(ds),
        ds || _l(!1),
        G(""),
        Dl &&
          (En(!0),
          setTimeout(() => {
            En(!1), gl(_), _l(wt), G("저장이 거부되어 원래 설정으로 되돌렸어요.");
          }, 60));
    },
    Oa = () => {
      if (ai || qn || Tl || !Al) return;
      const _ = nl;
      _l(!_),
        G(""),
        Dl &&
          (En(!0),
          setTimeout(() => {
            En(!1), _l(_), G("저장이 거부되어 원래 설정으로 되돌렸어요.");
          }, 60));
    },
    Ro = () => {
      qn || fl || (yi && la((_) => _ + 1), Ll("requested"));
    },
    Ka = () => {
      fl || (Qi(!1), yi && ka((_) => _ + 1));
    },
    eo = (_) => {
      vt ||
        (is(!0),
        ra(""),
        setTimeout(() => {
          if ((is(!1), K === "실패")) {
            ra(`${_} 요청이 실패했어요. 보안 확인 화면이 계속 대기 중이에요.`);
            return;
          }
          Di(!1), yl(!1), te((wt) => wt + 1);
        }, 60));
    },
    Zo = ot === "unavailable",
    ll = (_) => _.includes(i),
    to = Sy[Ye],
    ca =
      ot === "present"
        ? {
            cwd: "/workspace/fitness-app",
            toolName: "apply_patch",
            args: '{"files":["src/search.rs"],"lines":38}',
          }
        : ot === "empty"
          ? { cwd: "/workspace/fitness-app", toolName: "list_files", args: "{}" }
          : { cwd: "/workspace/fitness-app", toolName: "run_check", args: null };
  return e.jsxs("div", {
    style: { display: "grid", gap: 12, width: "100%", maxWidth: 760, minWidth: 0 },
    children: [
      e.jsxs("div", {
        className: "bar",
        role: "tablist",
        "aria-label": "영역 이동",
        children: [
          e.jsx(NaraControls.Button, {
            type: "button",
            role: "tab",
            "aria-selected": r === "inbox",
            className: r === "inbox" ? "primary" : "",
            onClick: () => c("inbox"),
            children: "확인·승인",
          }),
          e.jsx(NaraControls.Button, {
            type: "button",
            role: "tab",
            "aria-selected": r === "device",
            className: r === "device" ? "primary" : "",
            onClick: () => c("device"),
            children: "설정·기기",
          }),
          e.jsx(NaraControls.Button, {
            type: "button",
            role: "tab",
            "aria-selected": r === "browser",
            className: r === "browser" ? "primary" : "",
            onClick: () => c("browser"),
            children: "브라우저",
          }),
        ],
      }),
      r === "inbox" &&
        e.jsxs("div", {
          style: { display: "grid", gap: 12, minWidth: 0 },
          children: [
            ll([132]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "확인함 및 개별 봇 설정",
                children: [
                  e.jsx("h3", { children: "확인함 · 개별 봇 설정" }),
                  e.jsx("p", {
                    children: e.jsx("small", {
                      children:
                        "항목을 골라 승인하거나 거절하고, 각 봇의 다음 실행은 개별 설정에서 켜고 꺼요.",
                    }),
                  }),
                  e.jsxs("div", {
                    style: {
                      display: "grid",
                      gridTemplateColumns: "repeat(auto-fit, minmax(220px, 1fr))",
                      gap: 10,
                    },
                    children: [
                      e.jsxs(SurfaceCard, {
                        children: [
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: "확인 목록" }),
                              e.jsxs("strong", { children: [Nt, "건"] }),
                            ],
                          }),
                          e.jsx("div", {
                            style: { display: "grid", gap: 6 },
                            children: u.map((_) =>
                              e.jsxs(
                                NaraControls.Button,
                                {
                                  type: "button",
                                  "aria-pressed": h === _.id,
                                  className: h === _.id ? "primary" : "",
                                  onClick: () => x(_.id),
                                  style: { justifyContent: "space-between", width: "100%" },
                                  children: [
                                    e.jsxs("span", {
                                      style: {
                                        display: "inline-flex",
                                        alignItems: "center",
                                        gap: 6,
                                        minWidth: 0,
                                      },
                                      children: [
                                        e.jsx(Qh, { index: _.botAvatar, size: 20 }),
                                        e.jsx("span", {
                                          style: { overflowWrap: "anywhere" },
                                          children: _.title,
                                        }),
                                      ],
                                    }),
                                    e.jsx("small", {
                                      children:
                                        _.status === "pending"
                                          ? "대기"
                                          : _.status === "approved"
                                            ? "승인됨"
                                            : "거절됨",
                                    }),
                                  ],
                                },
                                _.id,
                              ),
                            ),
                          }),
                        ],
                      }),
                      e.jsx(SurfaceCard, {
                        children: $s
                          ? e.jsxs(e.Fragment, {
                              children: [
                                e.jsxs("div", {
                                  className: "pair",
                                  children: [
                                    e.jsx("span", { children: "선택 항목" }),
                                    e.jsx("strong", { children: $s.title }),
                                  ],
                                }),
                                e.jsx("p", { children: e.jsx("small", { children: $s.summary }) }),
                                e.jsxs("div", {
                                  className: "bar",
                                  children: [
                                    e.jsx(NaraControls.Button, {
                                      type: "button",
                                      className: "primary",
                                      disabled: $s.status !== "pending",
                                      onClick: () => on($s.id, "approved"),
                                      children: "항목 승인",
                                    }),
                                    e.jsx(NaraControls.Button, {
                                      type: "button",
                                      disabled: $s.status !== "pending",
                                      onClick: () => on($s.id, "denied"),
                                      children: "항목 거절",
                                    }),
                                  ],
                                }),
                              ],
                            })
                          : e.jsx("p", {
                              children: e.jsx("small", { children: "선택할 항목이 없어요." }),
                            }),
                      }),
                    ],
                  }),
                  e.jsxs(SurfaceCard, {
                    children: [
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: "개별 봇 다음 실행" }),
                          e.jsx("small", { children: "끊긴 실행은 자동 재시작하지 않아요" }),
                        ],
                      }),
                      e.jsx("div", {
                        style: { display: "grid", gap: 6 },
                        children: y.map((_) =>
                          e.jsxs(
                            "div",
                            {
                              className: "pair",
                              style: { flexWrap: "wrap", gap: 8 },
                              children: [
                                e.jsxs("span", {
                                  style: { display: "inline-flex", alignItems: "center", gap: 6 },
                                  children: [
                                    e.jsx(Qh, { index: _.avatar, size: 20 }),
                                    e.jsx("strong", { children: _.name }),
                                    e.jsx(Ei, {
                                      tone: _.interrupted ? "warn" : _.paused ? "neutral" : "ok",
                                      children: _.interrupted
                                        ? "끊김 · 재시작 안 함"
                                        : _.paused
                                          ? "다음 실행 꺼짐"
                                          : "다음 실행 켜짐",
                                    }),
                                  ],
                                }),
                                !_.interrupted &&
                                  e.jsxs(NaraControls.Button, {
                                    type: "button",
                                    onClick: () => hr(_.id),
                                    children: [
                                      _.name,
                                      " ",
                                      _.paused ? "다음 실행 켜기" : "다음 실행 일시정지",
                                    ],
                                  }),
                              ],
                            },
                            _.id,
                          ),
                        ),
                      }),
                    ],
                  }),
                ],
              }),
            ll([133]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "웹 확인함 및 봇 승인",
                children: [
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("h3", { children: "웹 확인함" }),
                      e.jsx("span", {
                        "aria-label": "남은 확인 건수",
                        children: e.jsxs("strong", { children: ["남은 확인 ", Nt] }),
                      }),
                    ],
                  }),
                  e.jsx("div", {
                    className: "bar",
                    role: "group",
                    "aria-label": "확인 필터",
                    children: ["모두", "승인", "질문", "봇 승인"].map((_) =>
                      e.jsx(
                        NaraControls.Button,
                        {
                          type: "button",
                          "aria-pressed": j === _,
                          className: j === _ ? "primary" : "",
                          onClick: () => p(_),
                          children: _,
                        },
                        _,
                      ),
                    ),
                  }),
                  e.jsx("div", {
                    style: { display: "grid", gap: 8 },
                    children:
                      ae.length === 0
                        ? e.jsx("p", {
                            children: e.jsx("small", {
                              children: "조건에 맞는 대기 항목이 없어요.",
                            }),
                          })
                        : ae.map((_) =>
                            e.jsxs(
                              SurfaceCard,
                              {
                                children: [
                                  e.jsxs("div", {
                                    className: "pair",
                                    children: [
                                      e.jsxs("span", {
                                        style: {
                                          display: "inline-flex",
                                          alignItems: "center",
                                          gap: 6,
                                        },
                                        children: [
                                          e.jsx(Qh, { index: _.botAvatar, size: 22 }),
                                          e.jsx("strong", { children: _.title }),
                                        ],
                                      }),
                                      e.jsx(Ei, { tone: "info", children: _.category }),
                                    ],
                                  }),
                                  e.jsx("p", { children: e.jsx("small", { children: _.summary }) }),
                                  e.jsxs("div", {
                                    className: "bar",
                                    children: [
                                      e.jsxs(NaraControls.Button, {
                                        type: "button",
                                        className: "primary",
                                        onClick: () => on(_.id, "approved"),
                                        children: [_.title, " 승인"],
                                      }),
                                      e.jsxs(NaraControls.Button, {
                                        type: "button",
                                        onClick: () => on(_.id, "denied"),
                                        children: [_.title, " 거절"],
                                      }),
                                    ],
                                  }),
                                ],
                              },
                              _.id,
                            ),
                          ),
                  }),
                  e.jsx("p", {
                    children: e.jsxs("small", {
                      children: ["기다리는 봇 승인 카드: ", qt.length, "개"],
                    }),
                  }),
                ],
              }),
            ll([134]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "iOS 외부 전송 확인",
                children: [
                  e.jsx("h3", { children: "외부 전송 확인" }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => U(!0),
                        children: "승인 알림 열기",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => T((_) => !_),
                        children: N ? "시작 대기 끄기" : "시작 대기 켜기",
                      }),
                    ],
                  }),
                  H &&
                    e.jsxs(SurfaceCard, {
                      role: "status",
                      children: [
                        e.jsx("strong", { children: "승인 알림으로 열었어요" }),
                        e.jsx("p", {
                          children: e.jsx("small", {
                            children: "초대장 40통 보내기 화면으로 바로 이동했어요.",
                          }),
                        }),
                      ],
                    }),
                  e.jsxs(SurfaceCard, {
                    children: [
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: "외부 전송 미리보기" }),
                          e.jsx(Ei, { tone: "warn", children: "이메일 발송" }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: "받는 곳" }),
                          e.jsx("strong", { children: "가을 모임 참가자 40명" }),
                        ],
                      }),
                      e.jsx("p", {
                        children: e.jsx("small", {
                          children: "안녕하세요, 토요일 오후 3시 모임 장소를 확정해 안내드립니다.",
                        }),
                      }),
                      e.jsx("div", {
                        className: "bar",
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => v(!0),
                          children: "거절 사유 입력",
                        }),
                      }),
                      S &&
                        e.jsxs("div", {
                          style: { display: "grid", gap: 8 },
                          children: [
                            e.jsxs(NaraControls.Label, {
                              children: [
                                e.jsx("span", { children: "거절 사유" }),
                                e.jsx(NaraControls.Input, {
                                  type: "text",
                                  value: k,
                                  onChange: (_) => A(_.target.value),
                                  placeholder: "예: 주소 2개를 먼저 확인해 줘",
                                }),
                              ],
                            }),
                            e.jsx("div", {
                              className: "bar",
                              children: e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "primary",
                                disabled: !k.trim(),
                                onClick: () => {
                                  w(k.trim()), v(!1);
                                },
                                children: "거절 보내기",
                              }),
                            }),
                          ],
                        }),
                      z &&
                        e.jsx("p", {
                          role: "status",
                          children: e.jsxs("small", { children: ["거절을 보냈어요 · 사유: ", z] }),
                        }),
                    ],
                  }),
                  N &&
                    e.jsxs(SurfaceCard, {
                      role: "status",
                      children: [
                        e.jsx("strong", { children: "시작 대기 중" }),
                        e.jsxs("div", {
                          className: "bar",
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              onClick: () => {
                                T(!1), Z("재개를 요청했어요.");
                              },
                              children: "시작 재개",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => Z("직전 점검 이후 승인 대기 3건이 남아 있어요."),
                              children: "대기 상세 보기",
                            }),
                          ],
                        }),
                        D && e.jsx("p", { children: e.jsx("small", { children: D }) }),
                      ],
                    }),
                ],
              }),
            ll([135]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "Android 확인함 및 알림함",
                children: [
                  e.jsx("h3", { children: "모바일 확인함" }),
                  e.jsxs(NaraControls.Label, {
                    style: { display: "inline-flex", alignItems: "center", gap: 6 },
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        checked: W,
                        onChange: (_) => q(_.target.checked),
                      }),
                      e.jsx("span", { children: "읽기 전용 권한" }),
                    ],
                  }),
                  e.jsxs(SurfaceCard, {
                    children: [
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: "초대장 40통 보내기" }),
                          e.jsx(Ei, {
                            tone: W ? "warn" : "info",
                            children: W ? "읽기 전용" : "승인 가능",
                          }),
                        ],
                      }),
                      W &&
                        e.jsx("p", {
                          children: e.jsx("small", {
                            children: "읽기 전용 권한에서는 승인할 수 없어요.",
                          }),
                        }),
                      e.jsxs("div", {
                        className: "bar",
                        children: [
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            disabled: W,
                            onClick: () => on("inv-40", "approved"),
                            children: "승인",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            disabled: W,
                            onClick: () => on("inv-40", "denied"),
                            children: "거절",
                          }),
                        ],
                      }),
                    ],
                  }),
                  e.jsxs(SurfaceCard, {
                    children: [
                      e.jsx("strong", { children: "알림함" }),
                      e.jsxs("div", {
                        style: { display: "grid", gap: 6 },
                        children: [
                          [
                            { label: "승인 · PR #482 머지 확인", target: "승인 화면 열림" },
                            { label: "세션 · 검색 속도 개선", target: "세션 화면 열림" },
                            { label: "봇 · 냉장고 봇 요약", target: "봇 화면 열림" },
                            { label: "검토 · 결제 서버 테스트", target: "검토 화면 열림" },
                          ].map((_) =>
                            e.jsx(
                              NaraControls.Button,
                              { type: "button", onClick: () => J(_.target), children: _.label },
                              _.label,
                            ),
                          ),
                          e.jsx("div", {
                            style: {
                              padding: "8px 10px",
                              borderRadius: "var(--r1)",
                              background: "var(--s1)",
                              color: "var(--fg3)",
                              fontSize: "var(--t2)",
                            },
                            children: "시스템 점검 안내 · 이동할 화면 없음",
                          }),
                        ],
                      }),
                      oe &&
                        e.jsx("p", { role: "status", children: e.jsx("small", { children: oe }) }),
                    ],
                  }),
                ],
              }),
            ll([144]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "승인 확인 및 거절 재조회",
                children: [
                  e.jsx("h3", { children: "승인 · 확인 창 · 거절" }),
                  e.jsxs(NaraControls.Label, {
                    style: { display: "inline-flex", alignItems: "center", gap: 6 },
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        checked: F,
                        onChange: (_) => de(_.target.checked),
                      }),
                      e.jsx("span", { children: "상태 어긋남 오류" }),
                    ],
                  }),
                  B.active &&
                    e.jsxs(SurfaceCard, {
                      role: "alert",
                      style: { borderColor: "var(--red)" },
                      children: [
                        e.jsx(Ei, { tone: "bad", children: "상태 다시 맞춤" }),
                        e.jsx("p", { children: e.jsx("small", { children: B.note }) }),
                      ],
                    }),
                  e.jsx("div", {
                    style: { display: "grid", gap: 8 },
                    children: u
                      .filter(
                        (_) =>
                          _.approvalType === "file_change" || _.approvalType === "outside_worktree",
                      )
                      .map((_) =>
                        e.jsxs(
                          SurfaceCard,
                          {
                            children: [
                              e.jsxs("div", {
                                className: "pair",
                                children: [
                                  e.jsx("strong", { children: _.title }),
                                  e.jsx(Ei, {
                                    tone:
                                      _.status === "pending"
                                        ? "warn"
                                        : _.status === "approved"
                                          ? "ok"
                                          : "neutral",
                                    children:
                                      _.status === "pending"
                                        ? "승인 대기"
                                        : _.status === "approved"
                                          ? "1회 승인됨"
                                          : "거절됨",
                                  }),
                                ],
                              }),
                              e.jsx("p", { children: e.jsx("small", { children: _.summary }) }),
                              e.jsxs("div", {
                                className: "bar",
                                children: [
                                  e.jsxs(NaraControls.Button, {
                                    type: "button",
                                    className: "primary",
                                    ref: (wt) => {
                                      Q.current[_.id] = wt;
                                    },
                                    disabled: _.status !== "pending",
                                    onClick: () => Nd(_),
                                    children: [_.title, " 1회 승인"],
                                  }),
                                  e.jsxs(NaraControls.Button, {
                                    type: "button",
                                    disabled: _.status !== "pending",
                                    onClick: () => Va(_.id),
                                    children: [_.title, " 거절"],
                                  }),
                                ],
                              }),
                            ],
                          },
                          _.id,
                        ),
                      ),
                  }),
                  se &&
                    e.jsxs(SurfaceCard, {
                      role: "dialog",
                      "aria-label": "1회 승인 확인 대화창",
                      style: { borderColor: "var(--fg)" },
                      children: [
                        e.jsxs("strong", { children: [se.title, "를 1회 승인할까요?"] }),
                        e.jsx("p", {
                          children: e.jsx("small", {
                            children:
                              "파일 변경 또는 작업 폴더 밖 쓰기는 한 번 더 확인한 뒤 제출해요.",
                          }),
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              onClick: Ti,
                              children: "1회 승인 제출",
                            }),
                            e.jsx(NaraControls.Button, { type: "button", onClick: Jc, children: "취소" }),
                          ],
                        }),
                      ],
                    }),
                ],
              }),
            ll([145]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "수정 제안 초안",
                children: [
                  e.jsx("h3", { children: "수정 제안 초안" }),
                  e.jsxs(SurfaceCard, {
                    children: [
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("strong", { children: "PR #482 머지 확인" }),
                          e.jsx(Ei, { tone: "warn", children: "승인 대기" }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "수정 제안" }),
                          e.jsx(NaraControls.Input, {
                            type: "text",
                            value: ce,
                            onChange: (_) => O(_.target.value),
                            placeholder: "바꿀 내용을 입력해 주세요",
                          }),
                        ],
                      }),
                      e.jsx("div", {
                        className: "bar",
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          disabled: !ce.trim(),
                          onClick: To,
                          children: "초안에 넣기",
                        }),
                      }),
                    ],
                  }),
                  e.jsxs(SurfaceCard, {
                    children: [
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "원래 세션 입력창 초안" }),
                          e.jsx(NaraControls.Multiline, {
                            ref: re,
                            rows: 3,
                            value: ne,
                            onChange: (_) => ie(_.target.value),
                            placeholder: "초안이 여기에 이어 붙어요",
                            style: {
                              width: "100%",
                              background: "var(--s1)",
                              border: "1px solid var(--line)",
                              borderRadius: "var(--r1)",
                              padding: 8,
                            },
                          }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: "전송 횟수" }),
                          e.jsxs("strong", { children: [E, "회"] }),
                        ],
                      }),
                      e.jsx("div", {
                        className: "bar",
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => L((_) => _ + 1),
                          disabled: !ne.trim(),
                          children: "직접 보내기",
                        }),
                      }),
                    ],
                  }),
                ],
              }),
            ll([146]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "상세 검토 복귀",
                children: [
                  e.jsx("h3", { children: "상세 검토 복귀" }),
                  Be
                    ? e.jsxs(SurfaceCard, {
                        role: "alert",
                        children: [
                          e.jsx("strong", { children: "요청을 안전하게 확인할 수 없어요" }),
                          e.jsx("p", {
                            children: e.jsx("small", {
                              children:
                                "잘못된 승인 항목을 열지 않도록 확인 목록으로 돌아가 주세요.",
                            }),
                          }),
                          e.jsx("div", {
                            className: "bar",
                            children: e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              onClick: () => Ke(!1),
                              children: "안전한 목록으로 돌아가기",
                            }),
                          }),
                        ],
                      })
                    : e.jsxs(SurfaceCard, {
                        role: "status",
                        children: [
                          e.jsx("strong", { children: "확인 목록" }),
                          e.jsx("p", {
                            children: e.jsxs("small", {
                              children: [
                                "안전한 목록 화면으로 돌아왔어요. 대기 항목 ",
                                Nt,
                                "건을 볼 수 있어요.",
                              ],
                            }),
                          }),
                          e.jsx("div", {
                            className: "bar",
                            children: e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => Ke(!0),
                              children: "안내 다시 보기",
                            }),
                          }),
                        ],
                      }),
                ],
              }),
            ll([147]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "좁은 화면 상세 복귀",
                children: [
                  e.jsx("h3", { children: "좁은 화면 상세 복귀" }),
                  Xe
                    ? e.jsxs(SurfaceCard, {
                        children: [
                          e.jsx("div", {
                            className: "bar",
                            children: e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => {
                                (Re.current = Xe), Ge(null);
                              },
                              children: "목록으로 돌아가기",
                            }),
                          }),
                          e.jsx("strong", {
                            children: (Or = u.find((_) => _.id === Xe)) == null ? void 0 : Or.title,
                          }),
                          e.jsx("p", {
                            children: e.jsx("small", {
                              children:
                                (Lr = u.find((_) => _.id === Xe)) == null ? void 0 : Lr.summary,
                            }),
                          }),
                        ],
                      })
                    : e.jsx(SurfaceCard, {
                        children: u.slice(0, 3).map((_) =>
                          e.jsx(
                            NaraControls.Button,
                            {
                              type: "button",
                              ref: (wt) => {
                                De.current[_.id] = wt;
                              },
                              onClick: () => Ge(_.id),
                              children: _.title,
                            },
                            _.id,
                          ),
                        ),
                      }),
                ],
              }),
            ll([148]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "PR 피드백 수정",
                children: [
                  e.jsx("h3", { children: "PR 피드백 수정" }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      e.jsxs(NaraControls.Label, {
                        style: { display: "inline-flex", alignItems: "center", gap: 6 },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            checked: Le,
                            onChange: (_) => bt(_.target.checked),
                          }),
                          e.jsx("span", { children: "보기 전용" }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        style: { display: "inline-flex", alignItems: "center", gap: 6 },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            checked: Pe,
                            onChange: (_) => jt(_.target.checked),
                          }),
                          e.jsx("span", { children: "연결 끊김" }),
                        ],
                      }),
                    ],
                  }),
                  e.jsxs(SurfaceCard, {
                    children: [
                      e.jsx("strong", { children: "PR #482 리뷰 피드백 2건" }),
                      e.jsx("div", {
                        className: "bar",
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          disabled: Le || Pe,
                          onClick: () => Ee("PR #482 피드백 수정 턴을 시작했어요."),
                          children: "PR 피드백 수정 시작",
                        }),
                      }),
                      He &&
                        e.jsx("p", { role: "status", children: e.jsx("small", { children: He }) }),
                    ],
                  }),
                ],
              }),
            ll([174]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "봇 메시지 발송 승인",
                children: [
                  e.jsx("h3", { children: "봇 메시지 발송 승인" }),
                  e.jsxs(NaraControls.Label, {
                    style: { display: "inline-flex", alignItems: "center", gap: 6 },
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        checked: ft,
                        onChange: (_) => At(_.target.checked),
                      }),
                      e.jsx("span", { children: "메신저 수신 실패" }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "전송 횟수" }),
                      e.jsxs("strong", { children: [tt, "회"] }),
                    ],
                  }),
                  lt === "pending"
                    ? e.jsxs(SurfaceCard, {
                        children: [
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsxs("span", {
                                style: { display: "inline-flex", alignItems: "center", gap: 6 },
                                children: [
                                  e.jsx(Qh, { index: 12, size: 22 }),
                                  e.jsx("strong", { children: "냉장고 봇 → 가족 메신저" }),
                                ],
                              }),
                              e.jsx(Ei, { tone: "warn", children: "승인 대기" }),
                            ],
                          }),
                          e.jsx("p", {
                            children: e.jsx("small", {
                              children: "우유 2팩이 부족해요. 오늘 장보기에 추가할까요?",
                            }),
                          }),
                          Dt &&
                            e.jsx("p", {
                              role: "alert",
                              style: { color: "var(--red)" },
                              children: e.jsx("small", { children: Dt }),
                            }),
                          e.jsxs("div", {
                            className: "bar",
                            children: [
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "primary",
                                onClick: qc,
                                children: "메시지 승인",
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                onClick: () => {
                                  Mt(""), Me("rejected");
                                },
                                children: "메시지 거절",
                              }),
                            ],
                          }),
                        ],
                      })
                    : e.jsxs(SurfaceCard, {
                        role: "status",
                        children: [
                          e.jsx(Ei, {
                            tone: lt === "sent" ? "ok" : "neutral",
                            children:
                              lt === "sent"
                                ? "메신저에 한 번 보냈어요"
                                : "거절했어요. 보내지 않았어요",
                          }),
                          e.jsx("div", {
                            className: "bar",
                            children: e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => {
                                Me("pending"), Mt("");
                              },
                              children: "카드 다시 열기",
                            }),
                          }),
                        ],
                      }),
                ],
              }),
            ll([180]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "일괄 승인",
                children: [
                  e.jsx("h3", { children: "일괄 승인" }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: zo,
                        children: "전체 일괄 승인",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => le((_) => _ + 1),
                        children: "목록 새로고침",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        disabled: !ze.some((_) => _.status === "failed"),
                        onClick: uc,
                        children: "실패만 재시도",
                      }),
                    ],
                  }),
                  e.jsx("p", {
                    children: e.jsxs("small", { children: ["새로고침 횟수: ", gt, "회"] }),
                  }),
                  e.jsx("div", {
                    style: { display: "grid", gap: 6 },
                    children: ze.map((_) =>
                      e.jsxs(
                        SurfaceCard,
                        {
                          children: [
                            e.jsxs("div", {
                              className: "pair",
                              children: [
                                e.jsx("strong", { children: _.title }),
                                e.jsx(Ei, {
                                  tone:
                                    _.status === "success"
                                      ? "ok"
                                      : _.status === "failed"
                                        ? "bad"
                                        : "neutral",
                                  children:
                                    _.status === "pending"
                                      ? "대기"
                                      : _.status === "success"
                                        ? "성공"
                                        : "실패",
                                }),
                              ],
                            }),
                            e.jsxs("div", {
                              className: "pair",
                              children: [
                                e.jsx("span", { children: "처리 횟수" }),
                                e.jsxs("strong", { children: [_.count, "회"] }),
                              ],
                            }),
                          ],
                        },
                        _.id,
                      ),
                    ),
                  }),
                ],
              }),
            ll([475]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "규격 승인",
                children: [
                  e.jsx("h3", { children: "규격 승인" }),
                  e.jsxs(NaraControls.Label, {
                    children: [
                      e.jsx("span", { children: "처리 결과" }),
                      e.jsxs(NaraControls.Select, {
                        value: me,
                        onChange: (_) => et(_.target.value),
                        children: [
                          e.jsx(NaraControls.Option, { value: "완료", children: "완료" }),
                          e.jsx(NaraControls.Option, { value: "대기", children: "대기" }),
                          e.jsx(NaraControls.Option, { value: "실패", children: "실패" }),
                        ],
                      }),
                    ],
                  }),
                  e.jsxs(SurfaceCard, {
                    children: [
                      e.jsx("strong", { children: "규격 확인 · API v2 응답 형식" }),
                      e.jsx("div", {
                        className: "bar",
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          disabled: at,
                          onClick: Xc,
                          children: at ? "처리 중..." : "규격 승인",
                        }),
                      }),
                      pt &&
                        e.jsx(SurfaceCard, {
                          role: "status",
                          style: { background: "var(--s1)" },
                          children: e.jsx("strong", { children: pt }),
                        }),
                    ],
                  }),
                ],
              }),
            ll([476]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "다시 붙이기",
                children: [
                  e.jsx("h3", { children: "다시 붙이기" }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      e.jsxs(NaraControls.Label, {
                        style: { display: "inline-flex", alignItems: "center", gap: 6 },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            checked: Et,
                            onChange: (_) => Ze(_.target.checked),
                          }),
                          e.jsx("span", { children: "연결 정보 있음" }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "연결 결과" }),
                          e.jsxs(NaraControls.Select, {
                            value: Ie,
                            onChange: (_) => Ce(_.target.value),
                            children: [
                              e.jsx(NaraControls.Option, { value: "성공", children: "성공" }),
                              e.jsx(NaraControls.Option, { value: "실패", children: "실패" }),
                            ],
                          }),
                        ],
                      }),
                    ],
                  }),
                  e.jsxs(SurfaceCard, {
                    children: [
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: "결제 서버" }),
                          e.jsx("strong", { children: "카드 904" }),
                        ],
                      }),
                      e.jsx("p", {
                        children: e.jsx("small", { children: "연결이 잠시 끊긴 작업이에요." }),
                      }),
                      Et &&
                        e.jsx("div", {
                          className: "bar",
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            disabled: Je,
                            onClick: $c,
                            children: Je ? "요청 중..." : "다시 붙이기",
                          }),
                        }),
                      kt &&
                        e.jsx(SurfaceCard, {
                          role: kt.tone === "bad" ? "alert" : "status",
                          style: { background: "var(--s1)" },
                          children: e.jsx("strong", { children: kt.text }),
                        }),
                    ],
                  }),
                ],
              }),
            ll([716]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "도구 승인 인수",
                children: [
                  e.jsx("h3", { children: "도구 승인 인수" }),
                  e.jsx("div", {
                    className: "bar",
                    role: "group",
                    "aria-label": "인수 상태 선택",
                    children: [
                      ["present", "인수 있음"],
                      ["empty", "빈 인수 {}"],
                      ["unavailable", "읽을 수 없음"],
                    ].map(([_, wt]) =>
                      e.jsx(
                        NaraControls.Button,
                        {
                          type: "button",
                          "aria-pressed": ot === _,
                          className: ot === _ ? "primary" : "",
                          onClick: () => dt(_),
                          children: wt,
                        },
                        _,
                      ),
                    ),
                  }),
                  e.jsxs(SurfaceCard, {
                    children: [
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: "실행 위치" }),
                          e.jsx("strong", { children: ca.cwd }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: "도구 이름" }),
                          e.jsx("strong", { children: ca.toolName }),
                        ],
                      }),
                      e.jsxs("div", {
                        style: { display: "grid", gap: 4 },
                        children: [
                          e.jsx("small", {
                            children:
                              ot === "present"
                                ? "변경 파일과 줄 수 인수"
                                : ot === "empty"
                                  ? "추가 인수 없는 호출"
                                  : "인수를 읽지 못함",
                          }),
                          ot === "empty" &&
                            e.jsx(Ei, { tone: "info", children: "{} (빈 인수 · 승인 가능)" }),
                          ot === "unavailable" &&
                            e.jsx(Ei, {
                              tone: "bad",
                              children: "인수를 읽을 수 없어 승인이 막혔어요",
                            }),
                          ot === "present" &&
                            e.jsx("code", {
                              style: {
                                padding: 6,
                                borderRadius: "var(--r1)",
                                background: "var(--s1)",
                                overflowWrap: "anywhere",
                              },
                              children: ca.args,
                            }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "bar",
                        children: [
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            disabled: Zo,
                            onClick: () => Bs(!0),
                            children: "도구 1회 승인",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => Vs("도구 승인을 거절했어요."),
                            children: "도구 거절",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => Jt((_) => !_),
                            children: "상세 검토",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => Vs("원래 대화로 이동했어요."),
                            children: "대화 이동",
                          }),
                        ],
                      }),
                      ct &&
                        e.jsx("p", {
                          children: e.jsxs("small", {
                            children: ["상세 검토 창이 열렸어요. 실행 위치: ", ca.cwd],
                          }),
                        }),
                      cs &&
                        e.jsxs(SurfaceCard, {
                          role: "dialog",
                          "aria-label": "도구 승인 확인 창",
                          children: [
                            e.jsxs("strong", {
                              children: [ca.toolName, " 도구를 1회 실행할까요?"],
                            }),
                            e.jsxs("div", {
                              className: "bar",
                              children: [
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  className: "primary",
                                  onClick: () => {
                                    Bs(!1), Vs(`${ca.toolName} 1회 승인 완료`);
                                  },
                                  children: "확인",
                                }),
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  onClick: () => Bs(!1),
                                  children: "닫기",
                                }),
                              ],
                            }),
                          ],
                        }),
                      Ds &&
                        e.jsx("p", { role: "status", children: e.jsx("small", { children: Ds }) }),
                    ],
                  }),
                ],
              }),
            ll([783]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "질문 카드",
                children: [
                  e.jsx("h3", { children: "발송 확인 질문" }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "카드 상태" }),
                          e.jsxs(NaraControls.Select, {
                            "aria-label": "카드 상태",
                            value: ts,
                            onChange: (_) => {
                              const next = _.target.value;
                              akStop();
                              setAkChk("idle");
                              next !== "done" && setAkClosed("");
                              zs("");
                              Os(next);
                            },
                            children: [
                              e.jsx(NaraControls.Option, { value: "idle", children: "대기" }),
                              e.jsx(NaraControls.Option, { value: "loading", children: "불러오는 중" }),
                              e.jsx(NaraControls.Option, { value: "done", children: "완료" }),
                              e.jsx(NaraControls.Option, { value: "offline", children: "오프라인" }),
                              e.jsx(NaraControls.Option, { value: "failed", children: "실패" }),
                            ],
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "조회 결과" }),
                          e.jsxs(NaraControls.Select, {
                            "aria-label": "조회 결과",
                            value: akOut,
                            onChange: (_) => setAkOut(_.target.value),
                            children: [
                              e.jsx(NaraControls.Option, { value: "open", children: "미반영" }),
                              e.jsx(NaraControls.Option, { value: "applied", children: "반영됨" }),
                              e.jsx(NaraControls.Option, { value: "error", children: "조회 실패" }),
                            ],
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        style: { display: "inline-flex", alignItems: "center", gap: 6 },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            checked: yn,
                            onChange: (_) => {
                              akStop();
                              setAkChk("idle");
                              _.target.checked && setAkClosed("");
                              zs("");
                              Ys(_.target.checked);
                            },
                          }),
                          e.jsx("span", { children: "결과 미확정" }),
                        ],
                      }),
                    ],
                  }),
                  e.jsx("section", {
                    "data-part": "ask",
                    "data-state": akState,
                    "data-unknown": yn && ts !== "done" && ts !== "loading" ? "true" : void 0,
                    style: {
                      background: "var(--card)",
                      border: "1px solid var(--line)",
                      borderRadius: "var(--r3)",
                      padding: 14,
                      display: "grid",
                      gap: 10,
                    },
                    children:
                      ts === "done"
                        ? e.jsxs(e.Fragment, {
                            children: [
                              e.jsxs("div", {
                                className: "pair",
                                children: [
                                  e.jsx("strong", {
                                    children:
                                      akClosed || "외부 전송 결과를 확인해 카드를 닫았어요.",
                                  }),
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    onClick: () => {
                                      akStop();
                                      setAkChk("idle");
                                      setAkClosed("");
                                      zs("");
                                      Ys(!0);
                                      Os("idle");
                                    },
                                    children: "다시 열기",
                                  }),
                                ],
                              }),
                              e.jsxs("div", {
                                className: "pair",
                                children: [
                                  e.jsx("span", { children: "먼저 확인하기 실행 횟수" }),
                                  e.jsxs("strong", { children: [Ft, "회"] }),
                                ],
                              }),
                              e.jsxs("div", {
                                className: "pair",
                                children: [
                                  e.jsx("span", { children: "전송 시도 횟수" }),
                                  e.jsxs("strong", { children: [akSent, "회"] }),
                                ],
                              }),
                              e.jsxs("div", {
                                className: "pair",
                                children: [
                                  e.jsx("span", { children: "자동 재전송" }),
                                  e.jsxs("strong", { children: [akAuto, "회"] }),
                                ],
                              }),
                            ],
                          })
                        : e.jsxs(e.Fragment, {
                            children: [
                              e.jsx("strong", {
                                children: yn
                                  ? "외부 전송 결과를 아직 확인하지 못했어요"
                                  : "외부 전송을 진행할까요?",
                              }),
                              e.jsx("p", {
                                children: e.jsx("small", {
                                  children: yn
                                    ? "답이 전달됐는지 확인하지 못했어요. 다시 보내지 말고 먼저 확인해 주세요."
                                    : "내용을 확인한 뒤 직접 보내거나 닫을 수 있어요.",
                                }),
                              }),
                              e.jsxs("div", {
                                style: {
                                  display: "grid",
                                  gap: 4,
                                  background: "var(--s1)",
                                  borderRadius: "var(--r1)",
                                  padding: 8,
                                },
                                children: [
                                  e.jsxs("div", {
                                    className: "pair",
                                    children: [
                                      e.jsx("span", { children: "함께 바뀜" }),
                                      e.jsx("strong", { children: "알림 이력 1건" }),
                                    ],
                                  }),
                                  e.jsxs("div", {
                                    className: "pair",
                                    children: [
                                      e.jsx("span", { children: "확인 못 함" }),
                                      e.jsx("strong", { children: "메신저 최종 수신 여부" }),
                                    ],
                                  }),
                                  e.jsxs("div", {
                                    className: "pair",
                                    children: [
                                      e.jsx("span", { children: "대상 수" }),
                                      e.jsx("strong", { children: "40명" }),
                                    ],
                                  }),
                                  e.jsxs("div", {
                                    className: "pair",
                                    children: [
                                      e.jsx("span", { children: "되돌림" }),
                                      e.jsx("strong", { children: "보낸 뒤 취소 불가" }),
                                    ],
                                  }),
                                ],
                              }),
                              e.jsxs(NaraControls.Label, {
                                style: {
                                  display: "grid",
                                  gap: 4,
                                  fontSize: 13,
                                  color: "var(--fg2)",
                                },
                                children: [
                                  e.jsx("span", { children: "전달 메모" }),
                                  e.jsx(NaraControls.Input, {
                                    type: "text",
                                    "data-testid": "ask-draft-note",
                                    value: akNote,
                                    disabled: akBlocked || akChk === "checking",
                                    onChange: (_) => setAkNote(_.target.value),
                                  }),
                                ],
                              }),
                              akBlocked &&
                                e.jsx("p", {
                                  children: e.jsx("small", {
                                    children: "연결이 끊겨 답을 보낼 수 없어요.",
                                  }),
                                }),
                              akChk === "error"
                                ? e.jsx("p", {
                                    role: "alert",
                                    style: { color: "var(--red)" },
                                    children: e.jsx("small", {
                                      children:
                                        "처리 결과를 확인하지 못했어요. 다시 확인해 주세요.",
                                    }),
                                  })
                                : ts === "failed" &&
                                  e.jsx("p", {
                                    style: { color: "var(--red)" },
                                    children: e.jsx("small", {
                                      children: "이전 요청이 실패했어요.",
                                    }),
                                  }),
                              e.jsx("div", {
                                className: "bar",
                                "data-ask-actions": "",
                                children:
                                  ts === "loading"
                                    ? e.jsx(Ei, { children: "상태 불러오는 중" })
                                    : yn
                                      ? e.jsx(NaraControls.Button, {
                                          type: "button",
                                          className: "primary",
                                          "data-testid": "nara-ask-check-first",
                                          disabled: akBlocked || akChk === "checking",
                                          "aria-busy": akChk === "checking" || void 0,
                                          onClick: akRun,
                                          children:
                                            akChk === "checking" ? "확인 중…" : "먼저 확인하기",
                                        })
                                      : e.jsxs(e.Fragment, {
                                          children: [
                                            e.jsx(NaraControls.Button, {
                                              type: "button",
                                              disabled: akBlocked,
                                              onClick: () => {
                                                akStop();
                                                setAkClosed("답변을 보내지 않고 닫았어요.");
                                                zs("답변을 보내지 않고 닫았어요.");
                                                Os("done");
                                              },
                                              children: "닫기",
                                            }),
                                            e.jsx(NaraControls.Button, {
                                              type: "button",
                                              className: "primary",
                                              disabled: akBlocked,
                                              onClick: () => {
                                                akStop();
                                                setAkSent((_) => _ + 1);
                                                setAkClosed("수동으로 다시 보냈어요.");
                                                zs("수동으로 다시 보냈어요.");
                                                Os("done");
                                              },
                                              children: ts === "failed" ? "다시 하기" : "확인",
                                            }),
                                          ],
                                        }),
                              }),
                              e.jsxs("div", {
                                className: "pair",
                                children: [
                                  e.jsx("span", { children: "먼저 확인하기 실행 횟수" }),
                                  e.jsxs("strong", { children: [Ft, "회"] }),
                                ],
                              }),
                              e.jsxs("div", {
                                className: "pair",
                                children: [
                                  e.jsx("span", { children: "전송 시도 횟수" }),
                                  e.jsxs("strong", { children: [akSent, "회"] }),
                                ],
                              }),
                              e.jsxs("div", {
                                className: "pair",
                                children: [
                                  e.jsx("span", { children: "자동 재전송" }),
                                  e.jsxs("strong", { children: [akAuto, "회"] }),
                                ],
                              }),
                              es &&
                                akChk !== "error" &&
                                e.jsx("p", {
                                  role: "status",
                                  children: e.jsx("small", { children: es }),
                                }),
                            ],
                          }),
                  }),
                ],
              }),
          ],
        }),
      r === "device" &&
        e.jsxs("div", {
          style: { display: "grid", gap: 12, minWidth: 0 },
          children: [
            ll([211]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "초기 설정 저장",
                children: [
                  e.jsx("h3", { children: "초기 설정 저장" }),
                  e.jsxs(SurfaceCard, {
                    children: [
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "프로젝트 이름" }),
                          e.jsx(NaraControls.Input, {
                            type: "text",
                            value: fs,
                            onChange: (_) => wn(_.target.value),
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "작업 경로" }),
                          e.jsx(NaraControls.Input, {
                            type: "text",
                            value: Ks,
                            onChange: (_) => ys(_.target.value),
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "기본 봇" }),
                          e.jsxs(NaraControls.Select, {
                            value: Ls,
                            onChange: (_) => jn(_.target.value),
                            children: [
                              e.jsx(NaraControls.Option, { value: "냉장고 봇", children: "냉장고 봇" }),
                              e.jsx(NaraControls.Option, { value: "입금 봇", children: "입금 봇" }),
                            ],
                          }),
                        ],
                      }),
                      xs &&
                        e.jsx("p", {
                          role: "alert",
                          style: { color: "var(--red)" },
                          children: e.jsx("small", { children: xs }),
                        }),
                      e.jsx("div", {
                        className: "bar",
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          disabled: ht,
                          onClick: xr,
                          children: ht ? "저장 중..." : "초기 설정 저장",
                        }),
                      }),
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: "저장 요청 횟수" }),
                          e.jsxs("strong", { children: [Ot, "회"] }),
                        ],
                      }),
                      Mn &&
                        e.jsx("p", { role: "status", children: e.jsx("small", { children: Mn }) }),
                    ],
                  }),
                ],
              }),
            ll([238]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "기기 조회",
                children: [
                  e.jsx("h3", { children: "기기 조회" }),
                  e.jsxs(SurfaceCard, {
                    children: [
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "기기 선택" }),
                          e.jsxs(NaraControls.Select, {
                            value: en,
                            onChange: (_) => {
                              Rs(_.target.value), jr();
                            },
                            children: [
                              e.jsx(NaraControls.Option, { value: "", children: "기기를 골라 주세요" }),
                              Uh.map((_) =>
                                e.jsx(NaraControls.Option, { value: _.id, children: _.label }, _.id),
                              ),
                            ],
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "봇 이름" }),
                          e.jsx(NaraControls.Input, {
                            type: "text",
                            value: nn,
                            onChange: (_) => {
                              tn(_.target.value), jr();
                            },
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "대화 이름" }),
                          e.jsx(NaraControls.Input, {
                            type: "text",
                            value: Ws,
                            onChange: (_) => {
                              ln(_.target.value), jr();
                            },
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        style: { display: "inline-flex", alignItems: "center", gap: 6 },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            checked: je,
                            onChange: (_) => ge(_.target.checked),
                          }),
                          e.jsx("span", { children: "연결 오류 상황" }),
                        ],
                      }),
                      e.jsx("div", {
                        className: "bar",
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          disabled: !en || !nn.trim() || !Ws.trim() || zt,
                          onClick: Pr,
                          children: zt ? "조회 중..." : "기기 상태 조회",
                        }),
                      }),
                      Rt &&
                        e.jsx(SurfaceCard, {
                          role: "alert",
                          style: { borderColor: "var(--red)" },
                          children: e.jsx("strong", { children: Rt }),
                        }),
                      js &&
                        e.jsxs(SurfaceCard, {
                          role: "status",
                          children: [
                            e.jsxs("div", {
                              className: "pair",
                              children: [
                                e.jsx("span", { children: "기기" }),
                                e.jsxs("strong", { children: [js.label, " (", js.id, ")"] }),
                              ],
                            }),
                            e.jsxs("div", {
                              className: "pair",
                              children: [
                                e.jsx("span", { children: "연결" }),
                                e.jsx("strong", { children: js.online ? "온라인" : "오프라인" }),
                              ],
                            }),
                            e.jsxs("div", {
                              className: "pair",
                              children: [
                                e.jsx("span", { children: "지원 여부" }),
                                e.jsx("strong", { children: js.supported ? "지원" : "미지원" }),
                              ],
                            }),
                            e.jsxs("div", {
                              className: "pair",
                              children: [
                                e.jsx("span", { children: "허용 여부" }),
                                e.jsx("strong", { children: js.allowed ? "허용" : "거부" }),
                              ],
                            }),
                            e.jsxs("div", {
                              className: "pair",
                              children: [
                                e.jsx("span", { children: "사용 가능" }),
                                e.jsx("strong", { children: js.available ? "가능" : "불가" }),
                              ],
                            }),
                          ],
                        }),
                    ],
                  }),
                ],
              }),
            ll([246]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "휴대폰 질문 및 대화 넣기",
                children: [
                  e.jsx("h3", { children: "휴대폰에 물어보기" }),
                  e.jsxs(SurfaceCard, {
                    children: [
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "휴대폰 선택" }),
                          e.jsx(NaraControls.Select, {
                            value: cl,
                            onChange: (_) => {
                              An(_.target.value), Sn("");
                            },
                            children: Uh.map((_) =>
                              e.jsx(NaraControls.Option, { value: _.id, children: _.label }, _.id),
                            ),
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "봇 선택" }),
                          e.jsx(NaraControls.Select, {
                            value: tl,
                            onChange: (_) => {
                              gi(_.target.value), Sn("");
                            },
                            children: Cy.map((_) =>
                              e.jsxs(
                                NaraControls.Option,
                                {
                                  value: _.id,
                                  children: [
                                    _.name,
                                    _.retentionVerified ? "" : " (기억 차단 미확인)",
                                  ],
                                },
                                _.id,
                              ),
                            ),
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "질문 종류" }),
                          e.jsx(NaraControls.Select, {
                            value: Fs,
                            onChange: (_) => {
                              Xl(_.target.value), Sn(""), xl("");
                            },
                            children: Fh.map((_) =>
                              e.jsx(NaraControls.Option, { value: _.key, children: _.label }, _.key),
                            ),
                          }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "bar",
                        children: [
                          e.jsxs(NaraControls.Label, {
                            style: { display: "inline-flex", alignItems: "center", gap: 6 },
                            children: [
                              e.jsx(NaraControls.Input, {
                                type: "checkbox",
                                checked: ke,
                                onChange: (_) => rt(_.target.checked),
                              }),
                              e.jsx("span", { children: "휴대폰 준비됨" }),
                            ],
                          }),
                          e.jsxs(NaraControls.Label, {
                            children: [
                              e.jsx("span", { children: "응답 상황" }),
                              e.jsxs(NaraControls.Select, {
                                value: Us,
                                onChange: (_) => Ln(_.target.value),
                                children: [
                                  e.jsx(NaraControls.Option, { value: "성공", children: "성공" }),
                                  e.jsx(NaraControls.Option, { value: "거절", children: "거절" }),
                                  e.jsx(NaraControls.Option, { value: "시간 초과", children: "시간 초과" }),
                                ],
                              }),
                            ],
                          }),
                        ],
                      }),
                      e.jsx("div", {
                        className: "bar",
                        role: "group",
                        "aria-label": "질문별 허용",
                        children: Fh.map((_) =>
                          e.jsxs(
                            NaraControls.Label,
                            {
                              style: { display: "inline-flex", alignItems: "center", gap: 6 },
                              children: [
                                e.jsx(NaraControls.Input, {
                                  type: "checkbox",
                                  checked: !!Pt[_.key],
                                  onChange: (wt) => Ba(_.key, wt.target.checked),
                                }),
                                e.jsxs("span", { children: [_.label, " 허용"] }),
                              ],
                            },
                            _.key,
                          ),
                        ),
                      }),
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: "권한 저장" }),
                          e.jsx("strong", { children: Bl > 0 ? `저장됨 (${Bl}회)` : "변경 전" }),
                        ],
                      }),
                      ke
                        ? e.jsxs("div", {
                            className: "bar",
                            children: [
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "primary",
                                onClick: wa,
                                children: "물어보기",
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                onClick: () => Sn(""),
                                children: "지우기",
                              }),
                            ],
                          })
                        : e.jsxs(SurfaceCard, {
                            role: "status",
                            children: [
                              e.jsx("strong", { children: "휴대폰을 먼저 준비해 주세요" }),
                              e.jsx("p", {
                                children: e.jsx("small", {
                                  children: "앱을 열고 권한을 확인하면 물어보기가 나타나요.",
                                }),
                              }),
                            ],
                          }),
                      e.jsxs("small", { children: ["질문 요청 횟수: ", Zs, "회"] }),
                      Dn &&
                        e.jsxs(SurfaceCard, {
                          role: "status",
                          children: [
                            e.jsxs("strong", { children: ["화면 답: ", Dn] }),
                            e.jsx("p", {
                              children: e.jsx("small", {
                                children: "이 대화에 넣으면 AI 회사로 전달되고 대화 기록에 남아요.",
                              }),
                            }),
                            e.jsx("div", {
                              className: "bar",
                              children: e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "primary",
                                onClick: pr,
                                children: "이 대화에 넣기",
                              }),
                            }),
                          ],
                        }),
                      rn &&
                        e.jsx("p", { role: "status", children: e.jsx("small", { children: rn }) }),
                      Js.length > 0 &&
                        e.jsxs(SurfaceCard, {
                          children: [
                            e.jsxs("strong", {
                              children: ["대화 기록에 넣은 답 (", Js.length, "건)"],
                            }),
                            Js.map((_, wt) =>
                              e.jsxs(
                                "div",
                                {
                                  className: "pair",
                                  children: [
                                    e.jsx("span", { children: _.bot }),
                                    e.jsx("small", { children: _.text }),
                                  ],
                                },
                                wt,
                              ),
                            ),
                          ],
                        }),
                    ],
                  }),
                ],
              }),
            ll([753]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "외부 작업 실행 확인",
                children: [
                  e.jsx("h3", { children: "외부 작업 실행 확인" }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      e.jsxs(NaraControls.Label, {
                        style: { display: "inline-flex", alignItems: "center", gap: 6 },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            checked: cn,
                            onChange: (_) => Un(_.target.checked),
                          }),
                          e.jsx("span", { children: "소유자 권한" }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        style: { display: "inline-flex", alignItems: "center", gap: 6 },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            checked: qs,
                            onChange: (_) => Xt(_.target.checked),
                          }),
                          e.jsx("span", { children: "외부 작업 기능 켜짐" }),
                        ],
                      }),
                    ],
                  }),
                  !cn || !qs
                    ? e.jsx(SurfaceCard, {
                        role: "status",
                        children: e.jsx("p", {
                          children: e.jsx("small", {
                            children:
                              "소유자 권한이 있고 외부 작업 기능이 켜져 있을 때만 목록이 보여요.",
                          }),
                        }),
                      })
                    : e.jsxs(SurfaceCard, {
                        role: "region",
                        "aria-label": "승인된 작업 카드",
                        children: [
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("strong", { children: "승인된 작업 · 문자 초안 발송" }),
                              e.jsx(Ei, {
                                tone: Hn === "처리 완료" ? "ok" : Hn === "승인됨" ? "info" : "warn",
                                children: Hn,
                              }),
                            ],
                          }),
                          e.jsxs(NaraControls.Label, {
                            children: [
                              e.jsx("span", { children: "실행 결과" }),
                              e.jsxs(NaraControls.Select, {
                                value: Xs,
                                onChange: (_) => Sl(_.target.value),
                                children: [
                                  e.jsx(NaraControls.Option, { value: "성공", children: "성공" }),
                                  e.jsx(NaraControls.Option, { value: "불확실", children: "불확실" }),
                                  e.jsx(NaraControls.Option, { value: "실패", children: "실패" }),
                                  e.jsx(NaraControls.Option, { value: "철회", children: "철회" }),
                                  e.jsx(NaraControls.Option, { value: "거절", children: "거절" }),
                                  e.jsx(NaraControls.Option, { value: "만료", children: "만료" }),
                                ],
                              }),
                            ],
                          }),
                          e.jsx("div", {
                            className: "bar",
                            children:
                              Hn === "불확실"
                                ? e.jsx(NaraControls.Button, {
                                    type: "button",
                                    className: "primary",
                                    onClick: () => {
                                      Qs("확인 완료(미발송)"),
                                        $(
                                          "최신 상태를 조회했어요. 중복 실행 없이 안전하게 마무리했어요.",
                                        );
                                    },
                                    children: "실행 결과 확인",
                                  })
                                : e.jsx(NaraControls.Button, {
                                    type: "button",
                                    className: "primary",
                                    disabled: Hn === "처리 완료",
                                    onClick: hc,
                                    children: "외부 작업 실행",
                                  }),
                          }),
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: "승인 재확인" }),
                              e.jsxs("strong", { children: [kl, "회"] }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: "실행 횟수" }),
                              e.jsxs("strong", { children: [Gn, "회"] }),
                            ],
                          }),
                          Nl &&
                            e.jsx("p", {
                              role: "status",
                              children: e.jsx("small", { children: Nl }),
                            }),
                        ],
                      }),
                ],
              }),
          ],
        }),
      r === "browser" &&
        e.jsxs("div", {
          style: { display: "grid", gap: 12, minWidth: 0 },
          children: [
            ll([177]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "화면 판단",
                children: [
                  e.jsx("h3", { children: "화면 판단" }),
                  e.jsx("div", {
                    className: "bar",
                    role: "group",
                    "aria-label": "판단 모드",
                    children: Object.entries(Sy).map(([_, wt]) =>
                      e.jsx(
                        NaraControls.Button,
                        {
                          type: "button",
                          "aria-pressed": Ye === _,
                          className: Ye === _ ? "primary" : "",
                          onClick: () => {
                            yt(_), wl(null);
                          },
                          children: wt.label,
                        },
                        _,
                      ),
                    ),
                  }),
                  e.jsxs(SurfaceCard, {
                    children: [
                      to.items.map((_) =>
                        e.jsxs(
                          NaraControls.Label,
                          {
                            style: { display: "inline-flex", alignItems: "center", gap: 6 },
                            children: [
                              e.jsx(NaraControls.Input, {
                                type: "checkbox",
                                checked: !!Ss[_.id],
                                onChange: (wt) =>
                                  ks((ds) => ({ ...ds, [_.id]: wt.target.checked })),
                              }),
                              e.jsxs("span", { children: [_.label, " (목표: ", _.expected, ")"] }),
                            ],
                          },
                          _.id,
                        ),
                      ),
                      e.jsx("div", {
                        className: "bar",
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          onClick: () =>
                            wl(
                              to.items
                                .filter((_) => Ss[_.id])
                                .map((_) => ({ ..._, match: _.expected === _.actual })),
                            ),
                          children: "목표와 상태 대조",
                        }),
                      }),
                      ol &&
                        e.jsx("div", {
                          style: { display: "grid", gap: 4 },
                          children: ol.map((_) =>
                            e.jsxs(
                              "div",
                              {
                                className: "pair",
                                children: [
                                  e.jsx("span", { children: _.label }),
                                  e.jsx(Ei, {
                                    tone: _.match ? "ok" : "bad",
                                    children: _.match
                                      ? `일치 (${_.actual})`
                                      : `불일치 (실제: ${_.actual})`,
                                  }),
                                ],
                              },
                              _.id,
                            ),
                          ),
                        }),
                    ],
                  }),
                ],
              }),
            ll([483]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "내장 브라우저 권한",
                children: [
                  e.jsx("h3", { children: "내장 브라우저 권한" }),
                  e.jsxs(SurfaceCard, {
                    children: [
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "대상 봇" }),
                          e.jsxs(NaraControls.Select, {
                            value: Vt,
                            onChange: (_) => Ml(_.target.value),
                            children: [
                              e.jsx(NaraControls.Option, { value: "냉장고 봇", children: "냉장고 봇" }),
                              e.jsx(NaraControls.Option, { value: "입금 봇", children: "입금 봇" }),
                            ],
                          }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "bar",
                        children: [
                          e.jsxs(NaraControls.Label, {
                            style: { display: "inline-flex", alignItems: "center", gap: 6 },
                            children: [
                              e.jsx(NaraControls.Input, {
                                type: "checkbox",
                                checked: ai,
                                onChange: (_) => ri(_.target.checked),
                              }),
                              e.jsx("span", { children: "보기 전용" }),
                            ],
                          }),
                          e.jsxs(NaraControls.Label, {
                            style: { display: "inline-flex", alignItems: "center", gap: 6 },
                            children: [
                              e.jsx(NaraControls.Input, {
                                type: "checkbox",
                                checked: qn,
                                onChange: (_) => pl(_.target.checked),
                              }),
                              e.jsx("span", { children: "시작 확인 중" }),
                            ],
                          }),
                          e.jsxs(NaraControls.Label, {
                            style: { display: "inline-flex", alignItems: "center", gap: 6 },
                            children: [
                              e.jsx(NaraControls.Input, {
                                type: "checkbox",
                                checked: Dl,
                                onChange: (_) => fi(_.target.checked),
                              }),
                              e.jsx("span", { children: "저장 거부 상황" }),
                            ],
                          }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "settingsRows",
                        children: [
                          e.jsx(SwitchRow, { label: "내장 브라우저", on: Al, disabled: ai || qn || Tl, update: _c }),
                          e.jsx(SwitchRow, { label: "페이지 조작", sub: "페이지를 조작할 때마다 확인해요.", on: nl, disabled: ai || qn || Tl || !Al, update: Oa }),
                        ],
                      }),
                      ml &&
                        e.jsx("p", {
                          role: "alert",
                          style: { color: "var(--red)" },
                          children: e.jsx("small", { children: ml }),
                        }),
                    ],
                  }),
                ],
              }),
            ll([570]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "브라우저 화면 캡처",
                children: [
                  e.jsx("h3", { children: "브라우저 화면 캡처" }),
                  e.jsxs(SurfaceCard, {
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        ref: Tt,
                        "aria-label": "브라우저 캡처 크게 보기",
                        "data-part": "media-preview",
                        onClick: () => xt(!0),
                        style: {
                          width: "min(100%, var(--sz-media-preview-width))",
                          padding: 0,
                          background: "transparent",
                          borderRadius: "var(--r2)",
                          overflow: "hidden",
                        },
                        children: e.jsxs("svg", {
                          viewBox: "0 0 360 180",
                          style: {
                            width: "100%",
                            height: "auto",
                            display: "block",
                            background: "var(--s1)",
                            border: "1px solid var(--line)",
                            borderRadius: "var(--r2)",
                          },
                          children: [
                            e.jsx("rect", {
                              x: "0",
                              y: "0",
                              width: "360",
                              height: "28",
                              fill: "var(--s2)",
                            }),
                            e.jsx("circle", { cx: "16", cy: "14", r: "5", fill: "var(--fg3)" }),
                            e.jsx("circle", { cx: "32", cy: "14", r: "5", fill: "var(--fg3)" }),
                            e.jsx("rect", {
                              x: "52",
                              y: "8",
                              width: "220",
                              height: "12",
                              rx: "4",
                              fill: "var(--s3)",
                            }),
                            e.jsx("rect", {
                              x: "24",
                              y: "48",
                              width: "180",
                              height: "16",
                              rx: "4",
                              fill: "var(--fg2)",
                            }),
                            e.jsx("rect", {
                              x: "24",
                              y: "76",
                              width: "312",
                              height: "10",
                              rx: "3",
                              fill: "var(--s3)",
                            }),
                            e.jsx("rect", {
                              x: "24",
                              y: "96",
                              width: "240",
                              height: "10",
                              rx: "3",
                              fill: "var(--s3)",
                            }),
                            e.jsx("rect", {
                              x: "24",
                              y: "124",
                              width: "110",
                              height: "32",
                              rx: "6",
                              fill: "var(--blue)",
                            }),
                          ],
                        }),
                      }),
                      e.jsx("p", {
                        children: e.jsx("small", {
                          children: "캡처 이미지를 누르면 크게 볼 수 있어요.",
                        }),
                      }),
                    ],
                  }),
                  _e &&
                    e.jsxs(SurfaceCard, {
                      role: "dialog",
                      "aria-label": "브라우저 캡처 크게 보기",
                      tabIndex: -1,
                      ref: Qn,
                      onKeyDown: (_) => {
                        var wt, ds;
                        _.key === "Escape" &&
                          (_.preventDefault(),
                          _.stopPropagation(),
                          (ds =
                            (wt = _.nativeEvent) == null ? void 0 : wt.stopImmediatePropagation) ==
                            null || ds.call(wt),
                          (Xn.current = !0),
                          xt(!1));
                      },
                      style: { borderColor: "var(--fg)" },
                      children: [
                        e.jsxs("div", {
                          className: "pair",
                          children: [
                            e.jsx("strong", { children: "캡처 크게 보기" }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => {
                                (Xn.current = !0), xt(!1);
                              },
                              children: "닫기",
                            }),
                          ],
                        }),
                        e.jsxs("svg", {
                          viewBox: "0 0 360 180",
                          style: {
                            width: "100%",
                            height: "auto",
                            display: "block",
                            background: "var(--s1)",
                            border: "1px solid var(--line)",
                            borderRadius: "var(--r2)",
                          },
                          children: [
                            e.jsx("rect", {
                              x: "0",
                              y: "0",
                              width: "360",
                              height: "28",
                              fill: "var(--s2)",
                            }),
                            e.jsx("rect", {
                              x: "24",
                              y: "48",
                              width: "180",
                              height: "16",
                              rx: "4",
                              fill: "var(--fg2)",
                            }),
                            e.jsx("rect", {
                              x: "24",
                              y: "76",
                              width: "312",
                              height: "10",
                              rx: "3",
                              fill: "var(--s3)",
                            }),
                            e.jsx("rect", {
                              x: "24",
                              y: "124",
                              width: "110",
                              height: "32",
                              rx: "6",
                              fill: "var(--blue)",
                            }),
                          ],
                        }),
                      ],
                    }),
                ],
              }),
            ll([571, 572]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "브라우저 조작 승인",
                children: [
                  e.jsx("h3", { children: "브라우저 조작 승인" }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      e.jsxs(NaraControls.Label, {
                        style: { display: "inline-flex", alignItems: "center", gap: 6 },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            checked: yi,
                            onChange: (_) => os(_.target.checked),
                          }),
                          e.jsx("span", { children: "카드 정보 모두 있음" }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        style: { display: "inline-flex", alignItems: "center", gap: 6 },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            checked: qn,
                            onChange: (_) => pl(_.target.checked),
                          }),
                          e.jsx("span", { children: "시작 확인 중" }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        style: { display: "inline-flex", alignItems: "center", gap: 6 },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            checked: fl,
                            onChange: (_) => ls(_.target.checked),
                          }),
                          e.jsx("span", { children: "처리 중" }),
                        ],
                      }),
                    ],
                  }),
                  Na
                    ? e.jsxs(SurfaceCard, {
                        children: [
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("strong", { children: "결제 확인 버튼 클릭 승인" }),
                              e.jsx(Ei, {
                                tone: vn === "requested" ? "info" : "warn",
                                children:
                                  vn === "requested" ? "승인 요청 전송됨 · 카드 유지" : "승인 대기",
                              }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "bar",
                            children: [
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "primary",
                                disabled: qn || fl,
                                onClick: Ro,
                                children: "승인",
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                disabled: fl,
                                onClick: Ka,
                                children: "거절",
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                disabled: fl,
                                onClick: () => Qi(!1),
                                children: "나중에",
                              }),
                            ],
                          }),
                        ],
                      })
                    : e.jsxs(SurfaceCard, {
                        role: "status",
                        children: [
                          e.jsx("p", {
                            children: e.jsx("small", { children: "카드를 숨겼어요." }),
                          }),
                          e.jsx("div", {
                            className: "bar",
                            children: e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => Qi(!0),
                              children: "카드 다시 보기",
                            }),
                          }),
                        ],
                      }),
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "승인 요청 횟수" }),
                      e.jsxs("strong", { children: [Pa, "회"] }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "거절 요청 횟수" }),
                      e.jsxs("strong", { children: [ia, "회"] }),
                    ],
                  }),
                ],
              }),
            ll([573]) &&
              e.jsxs("section", {
                className: "unit",
                "aria-label": "보안 확인 대기",
                children: [
                  e.jsx("h3", { children: "보안 확인 대기" }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "처리 결과" }),
                          e.jsxs(NaraControls.Select, {
                            value: K,
                            onChange: (_) => Ae(_.target.value),
                            children: [
                              e.jsx(NaraControls.Option, { value: "성공", children: "성공" }),
                              e.jsx(NaraControls.Option, { value: "실패", children: "실패" }),
                            ],
                          }),
                        ],
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => {
                          Ct && Di(!0);
                        },
                        children: "화면 새로 고침",
                      }),
                    ],
                  }),
                  aa
                    ? ki
                      ? e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => Vi(!1),
                          style: { width: "100%" },
                          children: "보안 확인 대기 중 · 눌러서 다시 펼치기",
                        })
                      : e.jsxs(SurfaceCard, {
                          children: [
                            e.jsx("strong", { children: "보안 확인 화면에서 기다리고 있어요" }),
                            e.jsx("p", {
                              children: e.jsx("small", {
                                children: "직접 로그인이나 확인을 마친 뒤 아래에서 골라 주세요.",
                              }),
                            }),
                            ur &&
                              e.jsx("p", {
                                role: "alert",
                                style: { color: "var(--red)" },
                                children: e.jsx("small", { children: ur }),
                              }),
                            e.jsxs("div", {
                              className: "bar",
                              children: [
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  className: "primary",
                                  disabled: vt,
                                  onClick: () => eo("작업 끝내기"),
                                  children: "작업 끝내기",
                                }),
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  disabled: vt,
                                  onClick: () => eo("그만두기"),
                                  children: "그만두기",
                                }),
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  disabled: vt,
                                  onClick: () => Vi(!0),
                                  children: "나중에",
                                }),
                              ],
                            }),
                          ],
                        })
                    : e.jsx(SurfaceCard, {
                        role: "status",
                        children: e.jsxs(Ei, {
                          tone: "ok",
                          children: ["작업 공간 다시 불러옴 (", Ki, "회)"],
                        }),
                      }),
                ],
              }),
          ],
        }),
    ],
  });
}
const dx = [
  {
    id: "workout",
    name: "운동 기록 앱",
    repo: "runner/workout-app",
    path: "/Users/nara/work/workout-app",
    github: !0,
    autonomy: "일반",
  },
  {
    id: "billing",
    name: "결제 서버",
    repo: "pay/billing-api",
    path: "/Users/nara/work/billing-api",
    github: !0,
    autonomy: "팩토리",
  },
  {
    id: "desk",
    name: "agentflow-desk",
    repo: "nara/agentflow-desk",
    path: "/Users/nara/work/agentflow-desk",
    github: !0,
    autonomy: "자동 검토",
  },
  {
    id: "chores",
    name: "집안일",
    repo: "",
    path: "/Users/nara/work/chores",
    github: !1,
    autonomy: "일반",
  },
];
const So = [
  {
    id: 142,
    repo: "runner/workout-app",
    title: "저장 버튼 중복 탭 방지",
    status: "open",
    body: "운동 기록 저장 버튼을 빠르게 두 번 누르면 같은 기록이 두 번 등록됩니다.",
    linkedSession: "저장 중복 탭 재현 로그",
    draftText: "운동 기록 앱 #142 저장 버튼 중복 탭 방지 원인과 수정 범위를 정리해 줘.",
  },
  {
    id: 118,
    repo: "runner/workout-app",
    title: "다크 모드 색상 정리",
    status: "closed",
    body: "보조 버튼 글자 대비를 맞췄습니다.",
    linkedSession: "색상 대비 점검",
    draftText: "운동 기록 앱 #118 다크 모드 색상 정리 결과를 확인해 줘.",
  },
];
const Ny = [
  { id: "astra-6.3", provider: "OpenAI", name: "GPT-6.3 Astra", favorite: !0, effort: !0 },
  { id: "opus-4.5", provider: "Anthropic", name: "Claude Opus 4.5", favorite: !0, effort: !0 },
  {
    id: "sonnet-4.5",
    provider: "Anthropic",
    name: "Claude Sonnet 4.5",
    favorite: !1,
    effort: !0,
  },
  { id: "local-mini", provider: "로컬", name: "Nara Local Mini", favorite: !1, effort: !1 },
];
const mp = [
  { id: "mat-1", projectId: "workout", name: "운동-크래시-로그.txt", kind: "로그" },
  { id: "mat-2", projectId: "billing", name: "결제-웹훅-요청.json", kind: "자료" },
  { id: "mat-3", projectId: "desk", name: "검색-벤치마크.md", kind: "문서" },
  { id: "mat-4", projectId: "chores", name: "장보기-목록.md", kind: "메모" },
];
const yo = Array.from({ length: 12 }, (l, i) => {
  const r = i + 1,
    c = r % 2 === 1,
    u = [
      "결제 웹훅 재시도가 두 번씩 처리되는 이유를 확인해 줘.",
      "중복 요청 식별자 확인이 재시도 분기보다 뒤에 있었습니다.",
      "idempotency 키 검사 순서를 앞당기면 안전한지 봐 줘.",
      "트랜잭션 시작 직후에 키를 확인하고 유일 제약을 같이 두면 안전합니다.",
      "기존 대기 중인 재시도 작업에도 영향이 없을까?",
      "기존 작업은 동일한 키를 유지하므로 한 번만 처리됩니다.",
      "테스트는 어떤 경우를 먼저 추가하는 게 좋을까?",
      "동시 도착, 시간 초과 후 재시도, 잘못된 서명 세 가지를 넣겠습니다.",
      "실패 알림 문구도 운영자가 바로 알 수 있게 바꿔 줘.",
      "재시도 횟수와 마지막 응답 코드를 함께 표시하도록 바꿨습니다.",
      "배포 전에 확인해야 할 체크리스트를 정리해 줘.",
      "마이그레이션 적용, 웹훅 재처리 확인, 실패 알림 수신 확인 순으로 점검하면 됩니다.",
    ];
  return {
    id: `turn-${r}`,
    num: r,
    role: c ? "나" : "한결",
    text: u[i],
    bookmarked: r === 4 || r === 10,
  };
});
const Uc = { display: "grid", gap: 12, minWidth: 0, width: "100%", overflowWrap: "anywhere" };
const $t = {
  background: "var(--lift)",
  border: "1px solid var(--line)",
  borderRadius: 12,
  padding: 12,
  display: "grid",
  gap: 8,
  minWidth: 0,
};
const Ia = {
  background: "var(--well)",
  border: "1px solid var(--line)",
  borderRadius: 8,
  padding: "8px 10px",
  color: "var(--fg)",
  width: "100%",
  minWidth: 0,
};
function PM({ preset: l = 8, size: i = 32 }) {
  return NaraBots.renderFace(React.createElement, { preset: l, size: i });
}
function BM({ line: l }) {
  const [i, r] = React.useState(l === 946 ? dx.slice(0, 2) : dx),
    [c, u] = React.useState(!1),
    [d, h] = React.useState("desk"),
    [x, j] = React.useState("채팅"),
    [p, y] = React.useState(""),
    [g, S] = React.useState([
      { id: "t1", role: "나", text: "대화가 많아지면 검색이 느려져. 어디서 시간이 걸리는지 봐줘." },
      {
        id: "t2",
        role: "한결",
        text: "검색용 색인을 적용해 중앙값 응답 시간을 420ms에서 86ms로 줄였습니다.",
      },
    ]),
    [v, k] = React.useState(!1),
    [A, z] = React.useState(""),
    [w, N] = React.useState(!1),
    [T, D] = React.useState("이 컴퓨터"),
    [Z, H] = React.useState(!1),
    [U, W] = React.useState(!1),
    [q, oe] = React.useState("완료"),
    [J, se] = React.useState(!1),
    [X, F] = React.useState(l === 26),
    [de, B] = React.useState("empty"),
    [Y, Q] = React.useState(""),
    [ee, ce] = React.useState(""),
    [O, ne] = React.useState(""),
    [ie, E] = React.useState(null),
    [L, re] = React.useState(""),
    [pe, Be] = React.useState(!1),
    [Ke, Xe] = React.useState(So[0]),
    [Ge, De] = React.useState("정상"),
    [Re, Le] = React.useState(""),
    [bt, Pe] = React.useState(!1),
    [jt, He] = React.useState(!1),
    [Ee, lt] = React.useState(!1),
    [Me, tt] = React.useState(!1),
    [it, ft] = React.useState("전체"),
    [At, Dt] = React.useState("전체"),
    [Mt, ze] = React.useState(!0),
    [st, gt] = React.useState("10분 전"),
    [le, me] = React.useState(!1),
    [et, at] = React.useState("즐겨찾기"),
    [It, pt] = React.useState(""),
    [St, Et] = React.useState("astra-6.3"),
    [Ze, Ie] = React.useState("보통"),
    [Ce, Je] = React.useState(!1),
    [be, kt] = React.useState("정상"),
    [ye, ot] = React.useState(""),
    [dt, ct] = React.useState(""),
    [Jt, cs] = React.useState("대기"),
    [Bs, Ds] = React.useState(""),
    [Vs, ts] = React.useState("일반"),
    [Os, yn] = React.useState(!1),
    [Ys, Ft] = React.useState(!1),
    [_t, es] = React.useState("세션"),
    [zs, fs] = React.useState("desk"),
    [wn, Ks] = React.useState("mat-3"),
    [ys, Ls] = React.useState([]),
    [jn, Qt] = React.useState("agentflow://session/desk-1"),
    Ue = {
      "agentflow://session/desk-1": "세션 화면 · agentflow-desk",
      "agentflow://bot/fridge": "봇 화면 · 냉장고",
      "agentflow://room/water-10m": "그룹 화면 · 물이 사라졌다 · 10분",
    },
    ht = i.find((je) => je.id === d) || i[0],
    Gt = Ny.find((je) => je.id === St),
    Ot = Ny.filter((je) => {
      const ge = et === "즐겨찾기" ? je.favorite : je.provider === et,
        zt =
          !It.trim() ||
          je.name.toLowerCase().includes(It.trim().toLowerCase()) ||
          je.provider.toLowerCase().includes(It.trim().toLowerCase());
      return ge && zt;
    }),
    vs = [
      ...i.map((je) => ({ kind: "프로젝트", label: je.name })),
      ...g.map((je) => ({ kind: "대화", label: je.text })),
    ].filter((je) => !A.trim() || je.label.toLowerCase().includes(A.trim().toLowerCase())),
    Mn = it !== "전체" || At !== "전체",
    _s = mp.filter((je) => _t === "세션" || je.projectId === zs),
    xs = dt.trim() || ye,
    Yt =
      be === "보기 전용"
        ? "보기 전용 권한에서는 답을 보낼 수 없습니다."
        : be === "연결 끊김"
          ? "연결이 끊겨 답을 보낼 수 없습니다."
          : be === "일시 중지"
            ? "봇 설정에서 일시 중지되어 답을 보낼 수 없습니다."
            : be === "보관됨"
              ? "보관된 대화에서는 답을 보낼 수 없습니다."
              : "",
    en = () => {
      const je = p.trim();
      je &&
        ((l === 24 && q !== "완료") ||
          (S((ge) => [
            ...ge,
            { id: `u-${ge.length}`, role: "나", text: je },
            { id: `a-${ge.length}`, role: "한결", text: `[${ht.name}] 요청을 확인했습니다: ${je}` },
          ]),
          y("")));
    },
    Rs = () => {
      const je = Y.trim();
      if (!je) {
        ne("프로젝트 이름을 입력하세요.");
        return;
      }
      const ge = i.find((js) => js.name === je || js.path.endsWith(`/${je}`));
      if (ge) {
        ne(`같은 이름 폴더가 이미 있습니다: ${ge.path}`), E(ge);
        return;
      }
      if (je === "archive-lab") {
        ne("같은 이름 폴더가 이미 있습니다: /Users/nara/work/archive-lab"), E(null);
        return;
      }
      const zt = `/Users/nara/work/${je.replace(/\s+/g, "-")}`,
        Cs = {
          id: `empty-${i.length + 1}`,
          name: je,
          repo: "",
          path: zt,
          github: !1,
          autonomy: "일반",
        };
      r((js) => [...js, Cs]),
        h(Cs.id),
        re(`빈 프로젝트를 만들었습니다: ${zt}`),
        ne(""),
        E(null),
        Q("");
    },
    nn = () => {
      const je = ee.trim();
      if (!je.startsWith("/")) {
        ne("절대 경로(/)를 입력하세요.");
        return;
      }
      const ge = je.split("/").filter(Boolean).pop() || "로컬 폴더",
        zt = {
          id: `local-${i.length + 1}`,
          name: ge,
          repo: "",
          path: je,
          github: !1,
          autonomy: "일반",
        };
      r((Cs) => [...Cs, zt]), h(zt.id), re(`기존 폴더를 연결했습니다: ${je}`), ne(""), ce("");
    },
    tn = () => {
      if (!(!xs || Yt)) {
        if (be === "거절 후 종료") {
          cs("거절됨"), Ds("질문이 만료되는 사이 요청이 거절되었습니다.");
          return;
        }
        if (be === "전송 실패") {
          cs("거절됨"), Ds("서버 응답이 지연되어 전송에 실패했습니다.");
          return;
        }
        if (be === "만료됨") {
          cs("만료"), Ds("");
          return;
        }
        cs("전송됨"), Ds("");
      }
    },
    Ws = () => {
      kt("정상"), cs("전송됨"), Ds("");
    },
    ln = () => {
      const je = mp.find((ge) => ge.id === wn);
      je && (ys.some((ge) => ge.id === je.id) || Ls((ge) => [...ge, je]), Ft(!1));
    };
  return (
    React.useEffect(() => {
      if (l !== 23) return;
      const je = (ge) => {
        (ge.metaKey || ge.ctrlKey) && ge.key.toLowerCase() === "k" && (ge.preventDefault(), k(!0));
      };
      return (
        window.addEventListener("keydown", je), () => window.removeEventListener("keydown", je)
      );
    }, [l]),
    l === 26 && Ee
      ? e.jsxs("section", {
          className: "unit",
          style: $t,
          "aria-label": "사용량 전체 화면",
          children: [
            e.jsxs("div", {
              className: "between",
              style: { flexWrap: "wrap", gap: 8 },
              children: [
                e.jsx("strong", { children: "사용량" }),
                e.jsxs("div", {
                  className: "bar",
                  style: Wt,
                  children: [
                    e.jsxs(DetailAction, {
                      onClick: () => tt((je) => !je),
                      children: ["거르기", Mn ? " · 적용됨" : ""],
                    }),
                    e.jsx(DetailAction, { onClick: () => lt(!1), children: "닫기" }),
                  ],
                }),
              ],
            }),
            Me &&
              e.jsxs("div", {
                style: Rm,
                children: [
                  e.jsxs(NaraControls.Label, {
                    style: Wl,
                    children: [
                      "컴퓨터",
                      e.jsxs(NaraControls.Select, {
                        style: cc,
                        value: it,
                        onChange: (je) => ft(je.target.value),
                        children: [
                          e.jsx(NaraControls.Option, { value: "전체", children: "전체" }),
                          e.jsx(NaraControls.Option, { value: "이 컴퓨터", children: "이 컴퓨터" }),
                          e.jsx(NaraControls.Option, { value: "원격 빌드 서버", children: "원격 빌드 서버" }),
                        ],
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: Wl,
                    children: [
                      "AI 제공자",
                      e.jsxs(NaraControls.Select, {
                        style: cc,
                        value: At,
                        onChange: (je) => Dt(je.target.value),
                        children: [
                          e.jsx(NaraControls.Option, { value: "전체", children: "전체" }),
                          e.jsx(NaraControls.Option, { value: "OpenAI", children: "OpenAI" }),
                          e.jsx(NaraControls.Option, { value: "Anthropic", children: "Anthropic" }),
                        ],
                      }),
                    ],
                  }),
                ],
              }),
            Mt &&
              e.jsxs("div", {
                className: "unit",
                style: { ...$t, background: "var(--ambs)" },
                children: [
                  e.jsxs("p", {
                    style: { color: "var(--amb)", fontSize: 13 },
                    children: ["오래된 한도 정보입니다 (", st, ")."],
                  }),
                  e.jsx("div", {
                    className: "bar",
                    style: Wt,
                    children: e.jsx(DetailAction, {
                      onClick: () => {
                        ze(!1), gt("방금 전");
                      },
                      children: "다시 재기",
                    }),
                  }),
                ],
              }),
            e.jsxs("div", {
              className: "pair",
              style: On,
              children: [e.jsx("span", { children: "최근 갱신" }), e.jsx("span", { children: st })],
            }),
          ],
        })
      : l === 946
        ? e.jsxs("div", {
            style: Uc,
            children: [
              e.jsx("h3", { children: "프로젝트 추가 진입점" }),
              e.jsxs("div", {
                className: "bar",
                style: Wt,
                children: [
                  e.jsx(DetailAction, { active: !c, onClick: () => u(!1), children: "목록 화면" }),
                  e.jsx(DetailAction, { active: c, onClick: () => u(!0), children: "빈 상태" }),
                ],
              }),
              c
                ? e.jsxs("section", {
                    className: "unit",
                    style: $t,
                    "aria-label": "프로젝트 빈 상태",
                    children: [
                      e.jsx("p", {
                        children: e.jsx("small", { children: "아직 등록된 프로젝트가 없습니다." }),
                      }),
                      e.jsx("div", {
                        className: "bar",
                        style: Wt,
                        children: e.jsx(DetailAction, {
                          primary: !0,
                          onClick: () => F(!0),
                          children: "첫 프로젝트 추가",
                        }),
                      }),
                    ],
                  })
                : e.jsxs("section", {
                    className: "unit",
                    style: $t,
                    "aria-label": "프로젝트 목록",
                    children: [
                      e.jsxs("div", {
                        className: "between",
                        style: { gap: 8, flexWrap: "wrap" },
                        children: [
                          e.jsxs("strong", { children: ["프로젝트 (", i.length, ")"] }),
                          e.jsx(DetailAction, {
                            primary: !0,
                            onClick: () => F(!0),
                            children: "프로젝트 추가",
                          }),
                        ],
                      }),
                      i.map((je) =>
                        e.jsxs(
                          "div",
                          {
                            className: "pair",
                            style: On,
                            children: [
                              e.jsx("span", { children: je.name }),
                              e.jsx("small", { children: je.path }),
                            ],
                          },
                          je.id,
                        ),
                      ),
                    ],
                  }),
              X &&
                e.jsxs("section", {
                  className: "unit",
                  style: $t,
                  "aria-label": "프로젝트 추가 패널",
                  children: [
                    e.jsxs("div", {
                      className: "between",
                      children: [
                        e.jsx("strong", { children: "새 프로젝트 추가" }),
                        e.jsx(DetailAction, { onClick: () => F(!1), children: "닫기" }),
                      ],
                    }),
                    e.jsxs(NaraControls.Label, {
                      style: Wl,
                      children: [
                        "빈 프로젝트 이름",
                        e.jsx(NaraControls.Input, {
                          style: Ia,
                          value: Y,
                          placeholder: "예: 우리 동네 지도",
                          onChange: (je) => {
                            Q(je.target.value), ne(""), E(null);
                          },
                        }),
                      ],
                    }),
                    O &&
                      e.jsx("p", {
                        role: "alert",
                        style: { color: "var(--red)", fontSize: 13 },
                        children: O,
                      }),
                    e.jsx("div", {
                      className: "bar",
                      style: Wt,
                      children: e.jsx(DetailAction, {
                        primary: !0,
                        onClick: Rs,
                        children: "빈 프로젝트 만들기",
                      }),
                    }),
                    L &&
                      e.jsx("p", { style: { color: "var(--green)", fontSize: 13 }, children: L }),
                  ],
                }),
            ],
          })
        : e.jsxs("div", {
            style: Uc,
            children: [
              e.jsx("h3", {
                children:
                  l === 23
                    ? "데스크톱 작업 공간"
                    : l === 24
                      ? "웹 프로젝트 · 새 대화"
                      : l === 25
                        ? "iOS 대화 · 모델 · 질문"
                        : "Android 프로젝트 · 시트 · 질문",
              }),
              e.jsxs("div", {
                className: "unit",
                style: $t,
                children: [
                  e.jsxs("div", {
                    className: "bar",
                    style: Wt,
                    children: [
                      l === 24 &&
                        e.jsx(DetailAction, {
                          onClick: () => se((je) => !je),
                          children: J ? "메뉴 닫기" : "모바일 메뉴",
                        }),
                      e.jsx(DetailAction, { onClick: () => k((je) => !je), children: "전체 검색" }),
                      e.jsx(DetailAction, { onClick: () => N((je) => !je), children: "오른쪽 목록" }),
                      e.jsx(DetailAction, { onClick: () => F((je) => !je), children: "프로젝트 추가" }),
                      l === 26 &&
                        e.jsxs(e.Fragment, {
                          children: [
                            e.jsx(DetailAction, { onClick: () => Be((je) => !je), children: "새 작업 시트" }),
                            e.jsx(DetailAction, { onClick: () => lt((je) => !je), children: "사용량" }),
                          ],
                        }),
                    ],
                  }),
                  (l !== 24 || J) &&
                    e.jsx("nav", {
                      className: "bar",
                      "aria-label": "프로젝트 목록",
                      style: {
                        ...Wt,
                        padding: l === 24 ? 8 : 0,
                        borderRadius: 10,
                        background: l === 24 ? "var(--s1)" : "transparent",
                      },
                      children: i.map((je) =>
                        e.jsx(
                          DetailAction,
                          {
                            active: je.id === d,
                            onClick: () => {
                              h(je.id), se(!1);
                            },
                            children: je.name,
                          },
                          je.id,
                        ),
                      ),
                    }),
                  e.jsxs("div", {
                    className: "pair",
                    style: On,
                    children: [
                      e.jsx("span", { children: "선택 프로젝트" }),
                      e.jsx("strong", { children: ht.name }),
                    ],
                  }),
                  l === 23 &&
                    e.jsx("div", {
                      className: "bar",
                      style: Wt,
                      role: "tablist",
                      "aria-label": "프로젝트 탭",
                      children: ["채팅", "작업 · PR"].map((je) =>
                        e.jsx(
                          DetailAction,
                          {
                            role: "tab",
                            "aria-selected": x === je,
                            active: x === je,
                            onClick: () => j(je),
                            children: je,
                          },
                          je,
                        ),
                      ),
                    }),
                ],
              }),
              v &&
                e.jsxs("section", {
                  className: "unit",
                  style: $t,
                  "aria-label": "전체 검색 창",
                  children: [
                    e.jsxs("div", {
                      className: "between",
                      children: [
                        e.jsx("strong", { children: "전체 검색" }),
                        e.jsx(DetailAction, { onClick: () => k(!1), children: "닫기" }),
                      ],
                    }),
                    e.jsxs(NaraControls.Label, {
                      style: Wl,
                      children: [
                        "검색어",
                        e.jsx(NaraControls.Input, {
                          style: Ia,
                          placeholder: "프로젝트나 대화 검색",
                          value: A,
                          onChange: (je) => z(je.target.value),
                        }),
                      ],
                    }),
                    e.jsx("div", {
                      style: { display: "grid", gap: 6 },
                      children: vs.map((je, ge) =>
                        e.jsxs(
                          "div",
                          {
                            className: "pair",
                            style: On,
                            children: [
                              e.jsx("small", { children: je.kind }),
                              e.jsx("span", { children: je.label }),
                            ],
                          },
                          `${je.kind}-${ge}`,
                        ),
                      ),
                    }),
                  ],
                }),
              w &&
                e.jsxs("section", {
                  className: "unit",
                  style: $t,
                  "aria-label": "오른쪽 목록",
                  children: [
                    e.jsxs("div", {
                      className: "between",
                      style: { flexWrap: "wrap", gap: 8 },
                      children: [
                        e.jsx("strong", { children: "오른쪽 목록" }),
                        e.jsxs(DetailAction, {
                          onClick: () => H((je) => !je),
                          children: ["실행 컴퓨터: ", T],
                        }),
                      ],
                    }),
                    Z &&
                      e.jsx("div", {
                        className: "bar",
                        style: Wt,
                        "aria-label": "실행 컴퓨터 메뉴",
                        children: ["이 컴퓨터", "원격 빌드 서버"].map((je) =>
                          e.jsx(
                            DetailAction,
                            {
                              active: T === je,
                              onClick: () => {
                                D(je), H(!1);
                              },
                              children: je,
                            },
                            je,
                          ),
                        ),
                      }),
                    e.jsx("div", {
                      className: "bar",
                      style: Wt,
                      children: e.jsx(DetailAction, { onClick: () => W((je) => !je), children: "Diff · PR" }),
                    }),
                    U &&
                      e.jsxs("div", {
                        className: "unit",
                        style: { ...$t, background: "var(--well)" },
                        children: [
                          e.jsxs("div", {
                            className: "pair",
                            style: On,
                            children: [
                              e.jsx("span", { children: "search-index.rs" }),
                              e.jsx("small", {
                                style: { color: "var(--green)" },
                                children: "+38 / −12",
                              }),
                            ],
                          }),
                          e.jsx("p", {
                            children: e.jsx("small", {
                              children: "PR #4323 준비됨 · 검색 테스트 8개 통과",
                            }),
                          }),
                        ],
                      }),
                  ],
                }),
              X &&
                e.jsxs("section", {
                  className: "unit",
                  style: $t,
                  "aria-label": "프로젝트 추가 시트",
                  children: [
                    e.jsxs("div", {
                      className: "between",
                      children: [
                        e.jsx("strong", { children: "프로젝트 추가" }),
                        e.jsx(DetailAction, { onClick: () => F(!1), children: "닫기" }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "bar",
                      style: Wt,
                      children: [
                        e.jsx(DetailAction, {
                          active: de === "empty",
                          onClick: () => B("empty"),
                          children: "빈 프로젝트",
                        }),
                        e.jsx(DetailAction, {
                          active: de === "local",
                          onClick: () => B("local"),
                          children: "기존 폴더",
                        }),
                      ],
                    }),
                    de === "empty"
                      ? e.jsxs(e.Fragment, {
                          children: [
                            e.jsxs(NaraControls.Label, {
                              style: Wl,
                              children: [
                                "빈 프로젝트 이름",
                                e.jsx(NaraControls.Input, {
                                  style: Ia,
                                  value: Y,
                                  placeholder: "예: 우리 동네 지도",
                                  onChange: (je) => {
                                    Q(je.target.value), ne(""), E(null);
                                  },
                                }),
                              ],
                            }),
                            e.jsxs("div", {
                              className: "bar",
                              style: Wt,
                              children: [
                                e.jsx(DetailAction, {
                                  primary: !0,
                                  onClick: Rs,
                                  children: "빈 프로젝트 만들기",
                                }),
                                ie &&
                                  e.jsx(DetailAction, {
                                    onClick: () => {
                                      h(ie.id), F(!1);
                                    },
                                    children: "기존 프로젝트 열기",
                                  }),
                              ],
                            }),
                          ],
                        })
                      : e.jsxs(e.Fragment, {
                          children: [
                            e.jsxs(NaraControls.Label, {
                              style: Wl,
                              children: [
                                "절대 경로",
                                e.jsx(NaraControls.Input, {
                                  style: Ia,
                                  value: ee,
                                  placeholder: "/Users/nara/work/my-app",
                                  onChange: (je) => {
                                    ce(je.target.value), ne("");
                                  },
                                }),
                              ],
                            }),
                            e.jsx("div", {
                              className: "bar",
                              style: Wt,
                              children: e.jsx(DetailAction, {
                                primary: !0,
                                disabled: !ee.trim().startsWith("/"),
                                onClick: nn,
                                children: "폴더 추가",
                              }),
                            }),
                          ],
                        }),
                    O &&
                      e.jsx("p", {
                        role: "alert",
                        style: { color: "var(--red)", fontSize: 13 },
                        children: O,
                      }),
                    L &&
                      e.jsx("p", { style: { color: "var(--green)", fontSize: 13 }, children: L }),
                  ],
                }),
              pe &&
                l === 26 &&
                e.jsxs("section", {
                  className: "unit",
                  style: $t,
                  "aria-label": "새 작업 시트",
                  children: [
                    e.jsxs("div", {
                      className: "between",
                      children: [
                        e.jsx("strong", { children: "새 작업 시트" }),
                        e.jsx(DetailAction, { onClick: () => Be(!1), children: "닫기" }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "pair",
                      style: On,
                      children: [
                        e.jsx("span", { children: "연결 이슈" }),
                        e.jsx("span", { children: Ke ? `#${Ke.id} ${Ke.title}` : "없음" }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "bar",
                      style: Wt,
                      children: [
                        e.jsx(DetailAction, { onClick: () => Xe(So[0]), children: "#142 선택" }),
                        e.jsx(DetailAction, { onClick: () => Xe(null), children: "연결 해제" }),
                        e.jsx(DetailAction, {
                          onClick: () => {
                            De("재검증 필요"), Le("이슈 상태를 다시 확인해야 합니다.");
                          },
                          children: "재검증 오류 보기",
                        }),
                        e.jsx(DetailAction, {
                          onClick: () => {
                            De("정상"), Le("");
                          },
                          children: "다시 시도",
                        }),
                      ],
                    }),
                    e.jsx("p", { children: e.jsxs("small", { children: ["이슈 상태: ", Ge] }) }),
                    Re &&
                      e.jsx("p", {
                        role: "alert",
                        style: { color: "var(--red)", fontSize: 13 },
                        children: Re,
                      }),
                  ],
                }),
              x === "작업 · PR" && l === 23
                ? e.jsxs("section", {
                    className: "unit",
                    style: $t,
                    "aria-label": "작업 · PR 화면",
                    children: [
                      e.jsxs("div", {
                        className: "pair",
                        style: On,
                        children: [
                          e.jsx("span", { children: "#142 저장 버튼 중복 탭 방지" }),
                          e.jsx("small", { children: "열림" }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "pair",
                        style: On,
                        children: [
                          e.jsx("span", { children: "PR #4323 대화 검색 색인" }),
                          e.jsx("small", {
                            style: { color: "var(--green)" },
                            children: "검토 가능",
                          }),
                        ],
                      }),
                    ],
                  })
                : e.jsxs("section", {
                    className: "unit",
                    style: $t,
                    "aria-label": "대화 화면",
                    children: [
                      l === 24 &&
                        e.jsxs("div", {
                          className: "between",
                          style: { flexWrap: "wrap", gap: 8 },
                          children: [
                            e.jsxs("small", { children: ["사전 확인: ", q] }),
                            e.jsx(DetailAction, {
                              onClick: () => oe((je) => (je === "완료" ? "확인 중" : "완료")),
                              children: q === "완료" ? "사전 확인 다시" : "사전 확인 완료",
                            }),
                          ],
                        }),
                      l === 25 &&
                        e.jsxs(e.Fragment, {
                          children: [
                            e.jsxs("div", {
                              className: "pair",
                              style: On,
                              children: [
                                e.jsx("span", { children: "실행 중 작업" }),
                                e.jsx("small", {
                                  style: { color: "var(--blue)" },
                                  children: "테스트 확인 중",
                                }),
                              ],
                            }),
                            e.jsxs("div", {
                              className: "bar",
                              style: Wt,
                              children: [
                                e.jsxs(DetailAction, {
                                  onClick: () => me((je) => !je),
                                  children: ["모델: ", Gt ? Gt.name : "호스트 기본 설정"],
                                }),
                                e.jsx(DetailAction, {
                                  onClick: () => Ft((je) => !je),
                                  children: "최근 자료",
                                }),
                              ],
                            }),
                            le &&
                              e.jsxs("section", {
                                className: "unit",
                                style: { ...$t, background: "var(--s1)" },
                                "aria-label": "모델 선택 창",
                                children: [
                                  e.jsxs("div", {
                                    className: "between",
                                    children: [
                                      e.jsx("strong", { children: "모델 선택" }),
                                      e.jsx(DetailAction, { onClick: () => me(!1), children: "뒤로" }),
                                    ],
                                  }),
                                  e.jsx("div", {
                                    className: "bar",
                                    style: Wt,
                                    children: ["즐겨찾기", "OpenAI", "Anthropic", "로컬"].map(
                                      (je) =>
                                        e.jsx(
                                          DetailAction,
                                          {
                                            active: et === je,
                                            onClick: () => at(je),
                                            children: je,
                                          },
                                          je,
                                        ),
                                    ),
                                  }),
                                  e.jsxs(NaraControls.Label, {
                                    style: Wl,
                                    children: [
                                      "모델 검색",
                                      e.jsx(NaraControls.Input, {
                                        style: Ia,
                                        placeholder: "모델 이름 입력",
                                        value: It,
                                        onChange: (je) => pt(je.target.value),
                                      }),
                                    ],
                                  }),
                                  e.jsx("div", {
                                    className: "bar",
                                    style: Wt,
                                    children: e.jsx(DetailAction, {
                                      onClick: () => Et(""),
                                      children: "호스트 기본 설정",
                                    }),
                                  }),
                                  Ot.length === 0
                                    ? e.jsx("p", {
                                        children: e.jsx("small", {
                                          children: "조건에 맞는 모델이 없습니다.",
                                        }),
                                      })
                                    : e.jsx("div", {
                                        className: "bar",
                                        style: Wt,
                                        children: Ot.map((je) =>
                                          e.jsx(
                                            DetailAction,
                                            {
                                              active: St === je.id,
                                              onClick: () => Et(je.id),
                                              children: je.name,
                                            },
                                            je.id,
                                          ),
                                        ),
                                      }),
                                  e.jsxs(NaraControls.Label, {
                                    style: Wl,
                                    children: [
                                      "생각하는 정도",
                                      e.jsxs(NaraControls.Select, {
                                        style: cc,
                                        disabled: !(Gt != null && Gt.effort),
                                        value: Ze,
                                        onChange: (je) => Ie(je.target.value),
                                        children: [
                                          e.jsx(NaraControls.Option, { value: "낮음", children: "낮음" }),
                                          e.jsx(NaraControls.Option, { value: "보통", children: "보통" }),
                                          e.jsx(NaraControls.Option, { value: "높음", children: "높음" }),
                                        ],
                                      }),
                                    ],
                                  }),
                                  e.jsxs("div", {
                                    className: "between",
                                    style: { flexWrap: "wrap", gap: 8 },
                                    children: [
                                      e.jsx("small", {
                                        children: "실행 권한: 읽기 · 편집(보기만)",
                                      }),
                                      e.jsx(DetailAction, {
                                        onClick: () => Je((je) => !je),
                                        children: "권한 설명",
                                      }),
                                    ],
                                  }),
                                  Ce &&
                                    e.jsx("p", {
                                      children: e.jsx("small", {
                                        children:
                                          "실행 권한은 이 화면에서 볼 수만 있으며 바뀌지 않습니다.",
                                      }),
                                    }),
                                ],
                              }),
                            Ys &&
                              e.jsxs("section", {
                                className: "unit",
                                style: { ...$t, background: "var(--s1)" },
                                "aria-label": "최근 자료 선택",
                                children: [
                                  e.jsx("div", {
                                    className: "bar",
                                    style: Wt,
                                    children: ["세션", "봇", "그룹"].map((je) =>
                                      e.jsx(
                                        DetailAction,
                                        { active: _t === je, onClick: () => es(je), children: je },
                                        je,
                                      ),
                                    ),
                                  }),
                                  _t !== "세션" &&
                                    e.jsxs(NaraControls.Label, {
                                      style: Wl,
                                      children: [
                                        "프로젝트 선택",
                                        e.jsx(NaraControls.Select, {
                                          style: cc,
                                          value: zs,
                                          onChange: (je) => {
                                            fs(je.target.value);
                                            const ge = mp.find(
                                              (zt) => zt.projectId === je.target.value,
                                            );
                                            ge && Ks(ge.id);
                                          },
                                          children: i.map((je) =>
                                            e.jsx(
                                              NaraControls.Option,
                                              { value: je.id, children: je.name },
                                              je.id,
                                            ),
                                          ),
                                        }),
                                      ],
                                    }),
                                  e.jsxs(NaraControls.Label, {
                                    style: Wl,
                                    children: [
                                      "자료 선택",
                                      e.jsx(NaraControls.Select, {
                                        style: cc,
                                        value: wn,
                                        onChange: (je) => Ks(je.target.value),
                                        children: _s.map((je) =>
                                          e.jsx(
                                            NaraControls.Option,
                                            { value: je.id, children: je.name },
                                            je.id,
                                          ),
                                        ),
                                      }),
                                    ],
                                  }),
                                  e.jsxs("div", {
                                    className: "bar",
                                    style: Wt,
                                    children: [
                                      e.jsx(DetailAction, {
                                        primary: !0,
                                        onClick: ln,
                                        children: "자료 붙이기",
                                      }),
                                      e.jsx(DetailAction, { onClick: () => Ft(!1), children: "닫기" }),
                                    ],
                                  }),
                                ],
                              }),
                            e.jsx("div", {
                              className: "bar",
                              style: Wt,
                              "aria-label": "알림 링크",
                              children: [
                                ["세션 열기", "agentflow://session/desk-1"],
                                ["봇 열기", "agentflow://bot/fridge"],
                                ["그룹 열기", "agentflow://room/water-10m"],
                              ].map(([je, ge]) =>
                                e.jsx(
                                  DetailAction,
                                  { active: jn === ge, onClick: () => Qt(ge), children: je },
                                  ge,
                                ),
                              ),
                            }),
                            e.jsxs("div", {
                              className: "pair",
                              style: On,
                              children: [
                                e.jsx("span", { children: "열린 링크" }),
                                e.jsx("small", { children: jn }),
                              ],
                            }),
                            e.jsxs("div", {
                              className: "pair",
                              style: On,
                              children: [
                                e.jsx("span", { children: "열린 화면" }),
                                e.jsx("strong", { children: Ue[jn] }),
                              ],
                            }),
                          ],
                        }),
                      (l === 25 || l === 26) &&
                        e.jsxs("section", {
                          className: "unit",
                          style: { ...$t, background: "var(--s1)" },
                          "aria-label": "에이전트의 질문",
                          children: [
                            e.jsxs("div", {
                              className: "between",
                              style: { flexWrap: "wrap", gap: 8 },
                              children: [
                                e.jsx("strong", { children: "에이전트의 질문" }),
                                e.jsxs(NaraControls.Label, {
                                  style: {
                                    display: "flex",
                                    alignItems: "center",
                                    gap: 6,
                                    fontSize: 12,
                                    color: "var(--fg3)",
                                  },
                                  children: [
                                    "미리 보기 상태",
                                    e.jsxs(NaraControls.Select, {
                                      style: { ...cc, width: "auto" },
                                      value: be,
                                      onChange: (je) => {
                                        kt(je.target.value),
                                          je.target.value === "만료됨"
                                            ? cs("만료")
                                            : Jt === "만료" && cs("대기");
                                      },
                                      children: [
                                        e.jsx(NaraControls.Option, { value: "정상", children: "정상" }),
                                        e.jsx(NaraControls.Option, {
                                          value: "보기 전용",
                                          children: "보기 전용",
                                        }),
                                        e.jsx(NaraControls.Option, {
                                          value: "연결 끊김",
                                          children: "연결 끊김",
                                        }),
                                        e.jsx(NaraControls.Option, {
                                          value: "일시 중지",
                                          children: "일시 중지",
                                        }),
                                        e.jsx(NaraControls.Option, { value: "보관됨", children: "보관됨" }),
                                        e.jsx(NaraControls.Option, {
                                          value: "전송 실패",
                                          children: "전송 실패",
                                        }),
                                        e.jsx(NaraControls.Option, {
                                          value: "거절 후 종료",
                                          children: "거절 후 종료",
                                        }),
                                        e.jsx(NaraControls.Option, { value: "만료됨", children: "만료됨" }),
                                      ],
                                    }),
                                  ],
                                }),
                              ],
                            }),
                            e.jsx("p", {
                              children: e.jsx("small", {
                                children: "테스트 실패 시 자동으로 재시도할까요?",
                              }),
                            }),
                            l === 25 &&
                              e.jsxs("div", {
                                className: "bar",
                                style: Wt,
                                children: [
                                  e.jsx(DetailAction, {
                                    active: Vs === "일반",
                                    onClick: () => ts("일반"),
                                    children: "일반 질문",
                                  }),
                                  e.jsx(DetailAction, {
                                    active: Vs === "MCP",
                                    onClick: () => ts("MCP"),
                                    children: "MCP 질문",
                                  }),
                                ],
                              }),
                            l === 25 && Vs === "MCP"
                              ? Os
                                ? e.jsx("p", {
                                    children: e.jsx("small", {
                                      children: "MCP 질문을 닫았습니다.",
                                    }),
                                  })
                                : e.jsx("div", {
                                    className: "bar",
                                    style: Wt,
                                    children: e.jsx(DetailAction, {
                                      onClick: () => yn(!0),
                                      children: "질문 닫기",
                                    }),
                                  })
                              : Jt === "만료"
                                ? e.jsx("p", {
                                    children: e.jsx("small", {
                                      children: "답변 없이 끝난 질문입니다.",
                                    }),
                                  })
                                : Jt === "전송됨"
                                  ? e.jsxs("p", {
                                      style: { color: "var(--green)", fontSize: 13 },
                                      children: ["답변 전송됨: ", xs],
                                    })
                                  : e.jsxs(e.Fragment, {
                                      children: [
                                        e.jsx("div", {
                                          className: "bar",
                                          style: Wt,
                                          children: ["예, 1회 재시도", "아니요, 바로 보고"].map(
                                            (je) =>
                                              e.jsx(
                                                DetailAction,
                                                {
                                                  active: ye === je,
                                                  onClick: () => ot(je),
                                                  children: je,
                                                },
                                                je,
                                              ),
                                          ),
                                        }),
                                        e.jsxs(NaraControls.Label, {
                                          style: Wl,
                                          children: [
                                            "직접 답변 입력",
                                            e.jsx(NaraControls.Input, {
                                              style: Ia,
                                              value: dt,
                                              placeholder: "선택지 대신 직접 입력",
                                              onChange: (je) => ct(je.target.value),
                                            }),
                                          ],
                                        }),
                                        !xs &&
                                          e.jsx("p", {
                                            children: e.jsx("small", {
                                              children: "답을 고르거나 입력하면 보낼 수 있습니다.",
                                            }),
                                          }),
                                        Yt &&
                                          e.jsx("p", {
                                            style: { color: "var(--amb)", fontSize: 13 },
                                            children: Yt,
                                          }),
                                        Jt === "거절됨" &&
                                          e.jsxs("p", {
                                            role: "alert",
                                            style: { color: "var(--red)", fontSize: 13 },
                                            children: [Bs, " (선택한 답: ", xs, ")"],
                                          }),
                                        e.jsx("div", {
                                          className: "bar",
                                          style: Wt,
                                          children:
                                            Jt === "거절됨"
                                              ? e.jsx(DetailAction, {
                                                  primary: !0,
                                                  onClick: Ws,
                                                  children: "답변 다시 보내기",
                                                })
                                              : e.jsx(DetailAction, {
                                                  primary: !0,
                                                  disabled: !xs || !!Yt,
                                                  onClick: tn,
                                                  children: "답변 보내기",
                                                }),
                                        }),
                                      ],
                                    }),
                          ],
                        }),
                      e.jsx("section", {
                        style: { display: "grid", gap: 8 },
                        "aria-label": "대화 턴 목록",
                        children: g.map((je) =>
                          e.jsxs(
                            "div",
                            {
                              style: {
                                background: je.role === "나" ? "var(--s2)" : "var(--well)",
                                padding: "8px 12px",
                                borderRadius: 10,
                              },
                              children: [
                                e.jsx("small", { children: je.role }),
                                e.jsx("p", { style: { fontSize: 13.5 }, children: je.text }),
                              ],
                            },
                            je.id,
                          ),
                        ),
                      }),
                      ys.length > 0 &&
                        e.jsx("div", {
                          className: "bar",
                          style: Wt,
                          children: ys.map((je) =>
                            e.jsxs("small", { children: ["첨부: ", je.name] }, je.id),
                          ),
                        }),
                      l === 26 &&
                        e.jsxs("div", {
                          className: "unit",
                          style: { ...$t, background: "var(--s1)" },
                          children: [
                            e.jsx("div", {
                              className: "bar",
                              style: Wt,
                              children: e.jsx(DetailAction, { onClick: () => Pe(!0), children: "음성 입력" }),
                            }),
                            bt &&
                              e.jsxs("div", {
                                className: "between",
                                style: { flexWrap: "wrap", gap: 8 },
                                children: [
                                  e.jsx("small", { children: "마이크 권한이 필요합니다." }),
                                  e.jsx(DetailAction, { onClick: () => He(!0), children: "권한 설정 열기" }),
                                ],
                              }),
                            jt &&
                              e.jsx("p", {
                                children: e.jsx("small", {
                                  children: "기기 설정에서 Nara 마이크 권한을 허용하세요.",
                                }),
                              }),
                          ],
                        }),
                      e.jsxs(NaraControls.Label, {
                        style: Wl,
                        children: [
                          "메시지 입력",
                          e.jsx(NaraControls.Multiline, {
                            rows: 2,
                            style: { ...Ia, resize: "vertical" },
                            value: p,
                            placeholder: "무엇을 도와드릴까요?",
                            onChange: (je) => y(je.target.value),
                          }),
                        ],
                      }),
                      e.jsx("div", {
                        className: "bar",
                        style: Wt,
                        children: e.jsx(DetailAction, {
                          primary: !0,
                          disabled: !p.trim() || (l === 24 && q !== "완료"),
                          onClick: en,
                          children: "보내기",
                        }),
                      }),
                    ],
                  }),
            ],
          })
  );
}
function OM({ line: l }) {
  const [i, r] = React.useState("workout"),
    [c, u] = React.useState(l === 43 || l === 48 ? "new-session" : "main"),
    [d, h] = React.useState(null),
    [x, j] = React.useState(
      l === 46
        ? So[0].draftText
        : l === 47
          ? "출시 전 체크리스트 정리해 줘."
          : l === 48
            ? "크래시 원인 먼저 요약해 줘."
            : "",
    ),
    [p, y] = React.useState(
      l === 46 ? ["crash-log.txt"] : l === 47 ? ["release-note.md"] : l === 48 ? ["trace.log"] : [],
    ),
    [g, S] = React.useState(l === 46 ? 142 : null),
    [v, k] = React.useState(null),
    [A, z] = React.useState(!1),
    [w, N] = React.useState(""),
    [T, D] = React.useState(0),
    [Z, H] = React.useState(0),
    [U, W] = React.useState(l === 48),
    q = dx.find((Y) => Y.id === i) || dx[0],
    oe = So.find((Y) => Y.id === d) || null,
    J = So.find((Y) => Y.id === g) || null,
    se = J && (J.status === "closed" || A),
    X = (Y, Q = !1) => {
      Q && k(x), S(Y.id), j(Y.draftText), z(!1), N(""), h(null);
    },
    F = () => {
      v !== null && (j(v), k(null));
    },
    de = () => {
      S(null), z(!1), N("");
    },
    B = () => {
      if (se) {
        N("이슈가 닫혀 전송이 차단되었습니다.");
        return;
      }
      D((Y) => Y + 1);
    };
  return e.jsxs("div", {
    style: Uc,
    children: [
      e.jsx("h3", {
        children:
          l === 43
            ? "새 대화 · 프로젝트 확인"
            : l === 44
              ? "프로젝트 담당자 안내"
              : l === 45
                ? "이슈 상세 · 초안 연결"
                : l === 46
                  ? "새 대화 이슈 연결 해제"
                  : l === 47
                    ? "담당자 이슈 질문 교체"
                    : "실패 세션 바로가기",
      }),
      e.jsxs("section", {
        className: "unit",
        style: $t,
        children: [
          e.jsxs("div", {
            className: "between",
            style: { flexWrap: "wrap", gap: 8 },
            children: [
              e.jsxs("div", {
                className: "bar",
                style: Wt,
                children: [
                  e.jsx("small", { children: "상단 프로젝트:" }),
                  e.jsx("strong", { children: q.name }),
                ],
              }),
              e.jsxs("div", {
                className: "bar",
                style: Wt,
                children: [
                  e.jsxs("small", { children: ["생성된 세션 ", Z, "개"] }),
                  e.jsxs("small", { children: ["전송 ", T, "건"] }),
                ],
              }),
            ],
          }),
          l === 44 &&
            e.jsxs("div", {
              className: "bar",
              style: Wt,
              children: [
                e.jsx(DetailAction, {
                  active: i === "workout",
                  onClick: () => r("workout"),
                  children: "운동 기록 앱 (GitHub 연결)",
                }),
                e.jsx(DetailAction, {
                  active: i === "chores",
                  onClick: () => r("chores"),
                  children: "집안일 (GitHub 미연결)",
                }),
              ],
            }),
        ],
      }),
      l === 43 &&
        c === "new-session" &&
        e.jsxs("section", {
          className: "unit",
          style: $t,
          "aria-label": "새 대화 본문",
          children: [
            e.jsx("p", {
              children: e.jsx("small", {
                children: "어느 프로젝트에서 새 대화를 열었는지 확인합니다.",
              }),
            }),
            e.jsx("div", {
              className: "bar",
              style: Wt,
              children: e.jsx(DetailAction, {
                primary: !0,
                onClick: () => u("project-home"),
                children: q.name,
              }),
            }),
          ],
        }),
      l === 43 &&
        c === "project-home" &&
        e.jsxs("section", {
          className: "unit",
          style: $t,
          "aria-label": "프로젝트 화면",
          children: [
            e.jsxs("div", {
              className: "pair",
              style: On,
              children: [
                e.jsx("span", { children: "현재 화면" }),
                e.jsxs("strong", { children: [q.name, " 프로젝트"] }),
              ],
            }),
            e.jsx("p", {
              style: { color: "var(--green)", fontSize: 13 },
              children: "세션을 만들지 않고 프로젝트로 돌아왔습니다.",
            }),
          ],
        }),
      l === 48 &&
        c === "failed-session" &&
        e.jsxs("section", {
          className: "unit",
          style: $t,
          "aria-label": "원본 실패 세션",
          children: [
            e.jsxs("div", {
              className: "between",
              style: { flexWrap: "wrap", gap: 8 },
              children: [
                e.jsx("strong", { children: "운동 저장 시 크래시 분석" }),
                e.jsx("small", { style: { color: "var(--red)" }, children: "실패" }),
              ],
            }),
            e.jsx("p", {
              children: e.jsx("small", {
                children: "마지막 턴에서 테스트가 실패했습니다. 초안과 첨부는 그대로 유지됩니다.",
              }),
            }),
            e.jsxs("div", {
              className: "pair",
              style: On,
              children: [
                e.jsx("span", { children: "유지된 초안" }),
                e.jsx("span", { children: x }),
              ],
            }),
            e.jsxs("div", {
              className: "pair",
              style: On,
              children: [
                e.jsx("span", { children: "유지된 첨부" }),
                e.jsx("span", { children: p.join(", ") }),
              ],
            }),
            e.jsx("div", {
              className: "bar",
              style: Wt,
              children: e.jsx(DetailAction, {
                onClick: () => u("new-session"),
                children: "새 대화로 돌아가기",
              }),
            }),
          ],
        }),
      l === 48 &&
        c === "new-session" &&
        e.jsxs("section", {
          className: "unit",
          style: $t,
          "aria-label": "새 대화 실패 링크 영역",
          children: [
            U
              ? e.jsxs("div", {
                  className: "unit",
                  style: { ...$t, background: "var(--s1)" },
                  children: [
                    e.jsx("div", {
                      className: "bar",
                      style: Wt,
                      children: e.jsx(DetailAction, {
                        danger: !0,
                        onClick: () => u("failed-session"),
                        children: "실패 · 운동 저장 시 크래시 분석",
                      }),
                    }),
                    e.jsx("p", {
                      children: e.jsx("small", {
                        children: "누르면 새 세션을 만들지 않고 원본 실패 세션으로 이동합니다.",
                      }),
                    }),
                  ],
                })
              : e.jsx("p", {
                  children: e.jsx("small", { children: "표시할 최근 실패 세션 링크가 없습니다." }),
                }),
            e.jsxs("div", {
              className: "bar",
              style: Wt,
              children: [
                e.jsx(DetailAction, { onClick: () => W(!1), children: "이후 턴 성공 처리" }),
                e.jsx(DetailAction, {
                  onClick: () => {
                    r("billing"), W(!1);
                  },
                  children: "다른 프로젝트로 전환",
                }),
                e.jsx(DetailAction, { onClick: () => W(!1), children: "로그아웃 전환" }),
              ],
            }),
          ],
        }),
      l === 44 &&
        e.jsxs("section", {
          className: "unit",
          style: $t,
          "aria-label": "담당자 안내 영역",
          children: [
            e.jsxs("div", {
              className: "pair",
              style: On,
              children: [
                e.jsx("span", { children: "담당 프로젝트" }),
                e.jsx("strong", { children: q.name }),
              ],
            }),
            e.jsx("p", {
              children: e.jsx("small", { children: "보내기 전에 내용을 고칠 수 있어요." }),
            }),
            e.jsx("div", {
              className: "bar",
              style: Wt,
              children: ["글 다듬기", "할 일 정리하기", "현재 상태 정리하기"].map((Y) =>
                e.jsx(DetailAction, { onClick: () => j(`${Y}: `), children: Y }, Y),
              ),
            }),
            q.github
              ? e.jsx("div", {
                  className: "bar",
                  style: Wt,
                  "aria-label": "이슈 예시",
                  children: e.jsx(DetailAction, {
                    onClick: () => X(So[0]),
                    children: "#142 저장 버튼 중복 탭 방지",
                  }),
                })
              : e.jsx("p", {
                  children: e.jsx("small", {
                    children: "GitHub가 연결되지 않아 이슈 예시가 보이지 않습니다.",
                  }),
                }),
          ],
        }),
      (l === 45 || l === 47) &&
        e.jsxs("section", {
          className: "unit",
          style: $t,
          "aria-label": "이슈 목록",
          children: [
            e.jsxs("div", {
              className: "between",
              children: [
                e.jsx("strong", { children: "열린 이슈" }),
                e.jsx("small", { children: q.repo }),
              ],
            }),
            e.jsxs("div", {
              className: "bar",
              style: Wt,
              children: [
                e.jsx(DetailAction, { onClick: () => h(142), children: "#142 저장 버튼 중복 탭 방지 상세" }),
                l === 47 &&
                  e.jsx(DetailAction, { onClick: () => X(So[0], !0), children: "이슈 질문으로 교체" }),
              ],
            }),
          ],
        }),
      oe &&
        e.jsxs("section", {
          className: "unit",
          style: { ...$t, background: "var(--s1)" },
          "aria-label": "이슈 상세",
          children: [
            e.jsxs("div", {
              className: "between",
              children: [
                e.jsxs("strong", { children: [oe.repo, " #", oe.id] }),
                e.jsx(DetailAction, { onClick: () => h(null), children: "상세 닫기" }),
              ],
            }),
            e.jsx("p", { children: e.jsx("small", { children: oe.body }) }),
            e.jsxs("div", {
              className: "pair",
              style: On,
              children: [
                e.jsx("span", { children: "연결된 대화" }),
                e.jsx(DetailAction, { onClick: () => u("linked-session"), children: oe.linkedSession }),
              ],
            }),
            e.jsx("div", {
              className: "bar",
              style: Wt,
              children: e.jsx(DetailAction, {
                primary: !0,
                onClick: () => X(oe, l === 47),
                children: "질문을 초안에 넣기",
              }),
            }),
          ],
        }),
      c === "linked-session" &&
        e.jsxs("section", {
          className: "unit",
          style: $t,
          "aria-label": "연결된 대화",
          children: [
            e.jsxs("div", {
              className: "between",
              children: [
                e.jsx("strong", { children: "저장 중복 탭 재현 로그" }),
                e.jsx(DetailAction, { onClick: () => u("main"), children: "새 대화로 돌아가기" }),
              ],
            }),
            e.jsx("p", {
              children: e.jsx("small", {
                children: "버튼 연속 입력 시 POST 요청이 두 번 전송된 로그를 확인했습니다.",
              }),
            }),
          ],
        }),
      l !== 43 &&
        c !== "failed-session" &&
        e.jsxs("section", {
          className: "unit",
          style: $t,
          "aria-label": "초안 작성기",
          children: [
            J &&
              e.jsxs("div", {
                className: "unit",
                style: { ...$t, background: "var(--s1)" },
                children: [
                  e.jsxs("div", {
                    className: "between",
                    style: { flexWrap: "wrap", gap: 8 },
                    children: [
                      e.jsxs("small", { children: ["연결 이슈: #", J.id, " ", J.title] }),
                      e.jsxs("div", {
                        className: "bar",
                        style: Wt,
                        children: [
                          !w && e.jsx(DetailAction, { onClick: de, children: "연결 해제" }),
                          e.jsx(DetailAction, {
                            onClick: () => {
                              z(!0), N("이슈가 닫혀 전송이 차단되었습니다.");
                            },
                            children: "이슈 닫힘 재검증",
                          }),
                        ],
                      }),
                    ],
                  }),
                  w &&
                    e.jsxs("div", {
                      className: "between",
                      style: { flexWrap: "wrap", gap: 8 },
                      children: [
                        e.jsx("p", {
                          role: "alert",
                          style: { color: "var(--red)", fontSize: 13 },
                          children: w,
                        }),
                        e.jsx(DetailAction, { onClick: de, children: "차단된 연결 해제" }),
                      ],
                    }),
                ],
              }),
            l === 47 &&
              v !== null &&
              e.jsx("div", {
                className: "bar",
                style: Wt,
                children: e.jsx(DetailAction, { onClick: F, children: "교체 되돌리기" }),
              }),
            e.jsxs(NaraControls.Label, {
              style: Wl,
              children: [
                "초안 내용",
                e.jsx(NaraControls.Multiline, {
                  rows: 3,
                  style: { ...Ia, resize: "vertical" },
                  value: x,
                  placeholder: "메시지를 입력하세요",
                  onChange: (Y) => j(Y.target.value),
                }),
              ],
            }),
            p.length > 0 &&
              e.jsxs("div", {
                className: "pair",
                style: On,
                children: [
                  e.jsx("span", { children: "첨부 파일" }),
                  e.jsx("small", { children: p.join(", ") }),
                ],
              }),
            e.jsx("div", {
              className: "bar",
              style: Wt,
              children: e.jsx(DetailAction, {
                primary: !0,
                disabled: !x.trim(),
                onClick: B,
                children: "보내기",
              }),
            }),
          ],
        }),
    ],
  });
}
function LM({ line: l }) {
  const [i, r] = React.useState(!0),
    [c, u] = React.useState(!1),
    [d, h] = React.useState([
      { id: "fg-1", bot: "냉장고", title: "우유 유통기한 알림", body: "개봉 후 5일 뒤 알려 주기" },
      { id: "fg-2", bot: "냉장고", title: "달걀 재고 기준", body: "4개 이하일 때 구매 알림" },
      { id: "fg-3", bot: "입금", title: "월세 이체일", body: "매월 25일 확인" },
    ]),
    [x, j] = React.useState([
      {
        id: "m1",
        title: "채소 보관 칸",
        body: "상추는 물기를 닦아 밀폐 보관",
        pinned: !0,
        status: "활성",
        version: 1,
        tokens: 42,
      },
      {
        id: "m2",
        title: "김치 온도",
        body: "영하 1도 유지",
        pinned: !1,
        status: "활성",
        version: 2,
        tokens: 28,
      },
      {
        id: "m3",
        title: "지난주 메모",
        body: "장보기 중복 품목 제외",
        pinned: !1,
        status: "비활성",
        version: 1,
        tokens: 19,
      },
      {
        id: "m4",
        title: "검토 대기 항목",
        body: "냉동실 정리 주기 제안",
        pinned: !1,
        status: "대기",
        version: 1,
        tokens: 21,
      },
    ]),
    [p, y] = React.useState(""),
    [g, S] = React.useState(!1),
    [v, k] = React.useState(!1),
    [A, z] = React.useState(!1),
    [w, N] = React.useState(!1),
    [T, D] = React.useState(!1),
    [Z, H] = React.useState(!1),
    [U, W] = React.useState(""),
    [q, oe] = React.useState(""),
    [J, se] = React.useState(!1),
    [X, F] = React.useState(l === 726 ? "m1" : null),
    [de, B] = React.useState(l === 726 ? "채소 보관 칸" : ""),
    [Y, Q] = React.useState(l === 726 ? "상추는 키친타월을 깔아 밀폐 보관" : ""),
    [ee, ce] = React.useState(1),
    [O, ne] = React.useState(!1),
    [ie, E] = React.useState(l === 726),
    [L, re] = React.useState(!1),
    [pe, Be] = React.useState(""),
    Ke = d.filter((Ee) => Ee.bot === "냉장고"),
    Xe = !A && !w && !T,
    Ge = x.filter((Ee) => {
      if (!v && Ee.status === "비활성") return !1;
      if (g) return !0;
      const lt = p.trim().toLowerCase();
      return lt ? Ee.title.toLowerCase().includes(lt) || Ee.body.toLowerCase().includes(lt) : !0;
    }),
    De = (Ee) => {
      h((lt) => lt.filter((Me) => Me.id !== Ee.id)),
        j((lt) => [
          ...lt,
          {
            id: `restored-${Ee.id}`,
            title: Ee.title,
            body: Ee.body,
            pinned: !1,
            status: "활성",
            version: 1,
            tokens: 24,
          },
        ]),
        Be(`기억을 되살렸습니다: ${Ee.title}`);
    },
    Re = () => {
      if (!(!U.trim() || !q.trim())) {
        if (Z) {
          Be("메모리 추가에 실패했습니다. 잠시 후 다시 시도하세요.");
          return;
        }
        j((Ee) => [
          {
            id: `m-${Ee.length + 1}`,
            title: U.trim(),
            body: q.trim(),
            pinned: J,
            status: "활성",
            version: 1,
            tokens: 30,
          },
          ...Ee,
        ]),
          W(""),
          oe(""),
          se(!1),
          Be("메모리를 추가했습니다.");
      }
    },
    Le = (Ee) => {
      F(Ee.id), B(Ee.title), Q(Ee.body), ce(Ee.version), ne(!1);
    },
    bt = () => {
      if (!(!de.trim() || O)) {
        if (ie) {
          ne(!0), E(!1), Be("다른 곳에서 먼저 수정되어 버전이 충돌했습니다.");
          return;
        }
        j((Ee) =>
          Ee.map((lt) =>
            lt.id === X ? { ...lt, title: de.trim(), body: Y.trim(), version: ee + 1 } : lt,
          ),
        ),
          F(null),
          Be("메모리를 저장했습니다.");
      }
    },
    Pe = () => {
      ce((Ee) => Ee + 1), ne(!1), Be("기준 버전을 최신으로 맞췄습니다. 다시 저장하세요.");
    },
    jt = () => {
      const Ee = x.filter((lt) => lt.status === "비활성").length;
      j((lt) => lt.filter((Me) => Me.status !== "비활성")), Be(`만료 정리 완료: ${Ee}건`);
    },
    He = x.reduce((Ee, lt) => Ee + lt.tokens, 0);
  return e.jsxs("div", {
    style: Uc,
    children: [
      e.jsxs("div", {
        className: "line",
        style: { gap: 10 },
        children: [
          e.jsx(PM, { preset: 12, size: 34 }),
          e.jsxs("div", {
            children: [
              e.jsx("h3", { children: "냉장고 봇 메모리" }),
              e.jsx("small", { children: "이 컴퓨터 소유자 화면" }),
            ],
          }),
        ],
      }),
      e.jsx("section", {
        className: "unit",
        style: $t,
        children: e.jsxs("div", {
          className: "bar",
          style: Wt,
          children: [
            e.jsxs(NaraControls.Label, {
              style: { display: "flex", alignItems: "center", gap: 6, fontSize: 13 },
              children: [
                e.jsx(NaraControls.Input, {
                  type: "checkbox",
                  checked: A,
                  onChange: (Ee) => z(Ee.target.checked),
                }),
                "보기 전용",
              ],
            }),
            l === 90 &&
              e.jsxs(NaraControls.Label, {
                style: { display: "flex", alignItems: "center", gap: 6, fontSize: 13 },
                children: [
                  e.jsx(NaraControls.Input, {
                    type: "checkbox",
                    checked: i,
                    onChange: (Ee) => r(Ee.target.checked),
                  }),
                  "잊은 기억 복구 검토",
                ],
              }),
            l === 723 &&
              e.jsxs(NaraControls.Label, {
                style: { display: "flex", alignItems: "center", gap: 6, fontSize: 13 },
                children: [
                  e.jsx(NaraControls.Input, {
                    type: "checkbox",
                    checked: g,
                    onChange: (Ee) => S(Ee.target.checked),
                  }),
                  "대체 목록 모드",
                ],
              }),
            l === 724 &&
              e.jsxs(e.Fragment, {
                children: [
                  e.jsxs(NaraControls.Label, {
                    style: { display: "flex", alignItems: "center", gap: 6, fontSize: 13 },
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        checked: w,
                        onChange: (Ee) => N(Ee.target.checked),
                      }),
                      "변경 잠금",
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: { display: "flex", alignItems: "center", gap: 6, fontSize: 13 },
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        checked: T,
                        onChange: (Ee) => D(Ee.target.checked),
                      }),
                      "시작 확인 중",
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: { display: "flex", alignItems: "center", gap: 6, fontSize: 13 },
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        checked: Z,
                        onChange: (Ee) => H(Ee.target.checked),
                      }),
                      "추가 실패 시뮬레이션",
                    ],
                  }),
                ],
              }),
          ],
        }),
      }),
      l === 90 &&
        i &&
        e.jsxs("section", {
          className: "unit",
          style: $t,
          "aria-label": "잊은 기억 영역",
          children: [
            e.jsxs("div", {
              className: "between",
              children: [
                e.jsxs("strong", { children: ["잊은 기억 (", Ke.length, ")"] }),
                e.jsx(DetailAction, {
                  onClick: () => u((Ee) => !Ee),
                  children: c ? "접기" : "잊은 기억 펼치기",
                }),
              ],
            }),
            c &&
              e.jsx("section", {
                style: { display: "grid", gap: 8 },
                "aria-label": "이 봇의 잊은 기억 목록",
                children: Ke.map((Ee) =>
                  e.jsxs(
                    "div",
                    {
                      className: "between",
                      style: { ...On, borderBottom: "1px solid var(--line)" },
                      children: [
                        e.jsxs("div", {
                          children: [
                            e.jsx("strong", { children: Ee.title }),
                            e.jsx("p", { children: e.jsx("small", { children: Ee.body }) }),
                          ],
                        }),
                        e.jsx(DetailAction, { onClick: () => De(Ee), children: "되살리기" }),
                      ],
                    },
                    Ee.id,
                  ),
                ),
              }),
          ],
        }),
      e.jsxs("section", {
        className: "unit",
        style: $t,
        children: [
          e.jsxs("div", {
            style: Rm,
            children: [
              e.jsxs(NaraControls.Label, {
                style: Wl,
                children: [
                  "메모리 검색",
                  e.jsx(NaraControls.Input, {
                    style: Ia,
                    value: p,
                    placeholder: "제목·본문 검색",
                    onChange: (Ee) => y(Ee.target.value),
                  }),
                ],
              }),
              e.jsxs(NaraControls.Label, {
                style: {
                  display: "flex",
                  alignItems: "center",
                  gap: 6,
                  fontSize: 13,
                  alignSelf: "end",
                  minHeight: 36,
                },
                children: [
                  e.jsx(NaraControls.Input, {
                    type: "checkbox",
                    checked: v,
                    onChange: (Ee) => k(Ee.target.checked),
                  }),
                  "비활성 메모 포함",
                ],
              }),
            ],
          }),
          g &&
            e.jsx("p", {
              children: e.jsx("small", {
                children: "목록 응답이 없어 대체 목록을 보이며 검색어로 거르지 않습니다.",
              }),
            }),
          e.jsxs("div", {
            className: "bar",
            style: Wt,
            children: [
              e.jsx(DetailAction, { onClick: () => re((Ee) => !Ee), children: "묶음 보기" }),
              !A && e.jsx(DetailAction, { onClick: jt, children: "만료 정리" }),
            ],
          }),
          pe &&
            e.jsx("p", {
              role: "status",
              style: {
                fontSize: 13,
                color: pe.includes("실패") || pe.includes("충돌") ? "var(--red)" : "var(--green)",
              },
              children: pe,
            }),
          L &&
            e.jsxs("section", {
              className: "unit",
              style: { ...$t, background: "var(--well)" },
              "aria-label": "메모리 묶음",
              children: [
                e.jsxs("div", {
                  className: "pair",
                  style: On,
                  children: [e.jsx("span", { children: "gen" }), e.jsx("span", { children: "4" })],
                }),
                e.jsxs("div", {
                  className: "pair",
                  style: On,
                  children: [
                    e.jsx("span", { children: "notes" }),
                    e.jsx("span", { children: x.length }),
                  ],
                }),
                e.jsxs("div", {
                  className: "pair",
                  style: On,
                  children: [
                    e.jsx("span", { children: "tokens" }),
                    e.jsx("span", { children: He }),
                  ],
                }),
                e.jsx("p", {
                  children: e.jsx("small", { children: x.map((Ee) => Ee.title).join(" · ") }),
                }),
              ],
            }),
        ],
      }),
      Xe &&
        (l === 724 || l === 90) &&
        e.jsxs("section", {
          className: "unit",
          style: $t,
          "aria-label": "메모리 추가 폼",
          children: [
            e.jsx("strong", { children: "메모리 추가" }),
            e.jsxs(NaraControls.Label, {
              style: Wl,
              children: [
                "새 메모리 제목",
                e.jsx(NaraControls.Input, { style: Ia, value: U, onChange: (Ee) => W(Ee.target.value) }),
              ],
            }),
            e.jsxs(NaraControls.Label, {
              style: Wl,
              children: [
                "새 메모리 본문",
                e.jsx(NaraControls.Multiline, {
                  rows: 2,
                  style: { ...Ia, resize: "vertical" },
                  value: q,
                  onChange: (Ee) => oe(Ee.target.value),
                }),
              ],
            }),
            e.jsxs(NaraControls.Label, {
              style: { display: "flex", alignItems: "center", gap: 6, fontSize: 13 },
              children: [
                e.jsx(NaraControls.Input, {
                  type: "checkbox",
                  checked: J,
                  onChange: (Ee) => se(Ee.target.checked),
                }),
                "고정",
              ],
            }),
            e.jsx("div", {
              className: "bar",
              style: Wt,
              children: e.jsx(DetailAction, {
                primary: !0,
                disabled: !U.trim() || !q.trim(),
                onClick: Re,
                children: "추가",
              }),
            }),
          ],
        }),
      X &&
        e.jsxs("section", {
          className: "unit",
          style: { ...$t, background: "var(--s1)" },
          "aria-label": "메모리 편집 폼",
          children: [
            e.jsxs("strong", { children: ["메모리 편집 (기준 v", ee, ")"] }),
            e.jsxs(NaraControls.Label, {
              style: Wl,
              children: [
                "편집 제목",
                e.jsx(NaraControls.Input, { style: Ia, value: de, onChange: (Ee) => B(Ee.target.value) }),
              ],
            }),
            e.jsxs(NaraControls.Label, {
              style: Wl,
              children: [
                "편집 본문",
                e.jsx(NaraControls.Multiline, {
                  rows: 2,
                  style: { ...Ia, resize: "vertical" },
                  value: Y,
                  onChange: (Ee) => Q(Ee.target.value),
                }),
              ],
            }),
            O &&
              e.jsxs("section", {
                className: "unit",
                style: { ...$t, background: "var(--ambs)" },
                "aria-label": "충돌 안내 상자",
                children: [
                  e.jsxs("p", {
                    style: { color: "var(--amb)", fontSize: 13 },
                    children: ["최신 버전(v", ee + 1, ")과 충돌했습니다."],
                  }),
                  e.jsx("div", {
                    className: "bar",
                    style: Wt,
                    children: e.jsx(DetailAction, { primary: !0, onClick: Pe, children: "최신 버전 사용" }),
                  }),
                ],
              }),
            e.jsxs("div", {
              className: "bar",
              style: Wt,
              children: [
                e.jsx(DetailAction, {
                  primary: !0,
                  disabled: !de.trim() || O,
                  onClick: bt,
                  children: "저장",
                }),
                e.jsx(DetailAction, { onClick: () => F(null), children: "취소" }),
              ],
            }),
          ],
        }),
      e.jsxs("section", {
        className: "unit",
        style: $t,
        "aria-label": "메모리 목록",
        children: [
          e.jsxs("strong", { children: ["메모리 (", Ge.length, ")"] }),
          Ge.map((Ee) =>
            e.jsxs(
              "div",
              {
                className: "between",
                style: { ...On, flexWrap: "wrap" },
                children: [
                  e.jsxs("div", {
                    style: { minWidth: 0, flex: "1 1 160px" },
                    children: [
                      e.jsx("strong", { children: Ee.title }),
                      e.jsxs("small", {
                        style: { marginLeft: 8 },
                        children: [Ee.status, Ee.pinned ? " · 고정" : ""],
                      }),
                      e.jsx("p", { children: e.jsx("small", { children: Ee.body }) }),
                    ],
                  }),
                  !A &&
                    Ee.status !== "대기" &&
                    e.jsx(DetailAction, { onClick: () => Le(Ee), children: "편집" }),
                ],
              },
              Ee.id,
            ),
          ),
        ],
      }),
    ],
  });
}
function HM({ line: l }) {
  const [i, r] = React.useState(!(l === 680 || l === 681)),
    [c, u] = React.useState("팩토리"),
    [d, h] = React.useState(!1),
    [Z, H] = React.useState("src/billing, tests/billing"),
    [U, W] = React.useState("src/billing, tests/billing"),
    [q, oe] = React.useState(""),
    [J, se] = React.useState("전체"),
    [X, F] = React.useState([
      { id: "s1", title: "정산 배치 오류 수정", level: "읽기" },
      { id: "s2", title: "웹훅 재시도 점검", level: "기본" },
    ]),
    [de, B] = React.useState(!1),
    [Y, Q] = React.useState(!1),
    [ee, ce] = React.useState([]),
    [O, ne] = React.useState(l === 887 ? "retry" : "active"),
    [ie, E] = React.useState(
      l === 887
        ? [{ id: "wt-1", title: "정산 배치 점검", state: "진행 중" }]
        : [
            { id: "wt-1", title: "정산 배치 점검", state: "진행 중" },
            { id: "wt-2", title: "웹훅 로그 점검", state: "대기" },
          ],
    ),
    [L, re] = React.useState(
      l === 887 ? "아직 끝나지 않은 작업이 있어 프로젝트를 유지했습니다." : "",
    ),
    pe = { 읽기: 0, 기본: 1, 전체: 2 },
    Be = X.filter((Re) => Re.level !== J),
    Ke = Be.some((Re) => pe[J] > pe[Re.level]),
    Xe = () => {
      B(!1),
        Q(!0),
        ce([]),
        setTimeout(() => {
          F((Re) => Re.map((Le) => (Le.id === "s1" ? { ...Le, level: J } : Le))),
            ce([
              {
                id: "s2",
                title: "웹훅 재시도 점검",
                reason: "응답 대기 중이라 권한을 바꾸지 못했습니다.",
              },
            ]),
            Q(!1);
        }, 350);
    },
    Ge = () => {
      Be.length !== 0 && (Ke ? B(!0) : Xe());
    };
  if (l === 886 || l === 887) {
    const Re = ie.length,
      Le = (Pe) => {
        E((jt) => jt.filter((He) => He.id !== Pe));
      },
      bt = () => {
        if (Re > 0) {
          re("아직 끝나지 않은 작업이 있어 프로젝트를 유지했습니다."), ne("retry");
          return;
        }
        re(""), ne("done");
      };
    return e.jsxs("div", {
      style: Uc,
      children: [
        e.jsx("h3", { children: "결제 서버 제거" }),
        O === "running"
          ? e.jsxs("section", {
              className: "unit",
              style: $t,
              "aria-label": "진행 중인 작업",
              children: [
                e.jsxs("div", {
                  className: "between",
                  style: { flexWrap: "wrap", gap: 8 },
                  children: [
                    e.jsx("strong", { children: "진행 중인 작업" }),
                    e.jsx("small", { children: "결제 서버 유지됨" }),
                  ],
                }),
                Re > 0
                  ? ie.map((Pe) =>
                      e.jsxs(
                        "div",
                        {
                          className: "between",
                          style: { ...On, flexWrap: "wrap" },
                          children: [
                            e.jsxs("div", {
                              children: [
                                e.jsx("strong", { children: Pe.title }),
                                e.jsx("small", { style: { marginLeft: 8 }, children: Pe.state }),
                              ],
                            }),
                            e.jsx(DetailAction, { onClick: () => Le(Pe.id), children: "완료 확인" }),
                          ],
                        },
                        Pe.id,
                      ),
                    )
                  : e.jsx("p", {
                      style: { color: "var(--green)", fontSize: 13 },
                      children: "모든 작업이 끝났습니다. 이제 프로젝트를 제거할 수 있습니다.",
                    }),
                e.jsxs("div", {
                  className: "bar",
                  style: Wt,
                  children: [
                    e.jsx(DetailAction, { primary: Re === 0, onClick: bt, children: "제거 다시 시도" }),
                    e.jsx(DetailAction, {
                      onClick: () => ne(l === 887 ? "retry" : "active"),
                      children: "돌아가기",
                    }),
                  ],
                }),
              ],
            })
          : O === "done"
            ? e.jsxs("section", {
                className: "unit",
                style: $t,
                "aria-label": "프로젝트 제거 완료",
                children: [
                  e.jsx("p", {
                    style: { color: "var(--green)", fontSize: 14 },
                    children: "진행 중인 작업이 모두 끝나 프로젝트를 제거했습니다.",
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    style: On,
                    children: [
                      e.jsx("span", { children: "프로젝트 상태" }),
                      e.jsx("strong", { children: "제거 완료" }),
                    ],
                  }),
                ],
              })
            : e.jsxs("section", {
                className: "unit",
                style: $t,
                "aria-label": "프로젝트 제거 대화상자",
                children: [
                  e.jsx("p", {
                    children: e.jsx("small", {
                      children:
                        Re > 0
                          ? `진행 중인 작업 ${Re}건이 있어 프로젝트를 유지합니다.`
                          : "진행 중인 작업이 없습니다. 프로젝트를 제거할 수 있습니다.",
                    }),
                  }),
                  L &&
                    e.jsx("p", {
                      role: "alert",
                      style: { color: "var(--amb)", fontSize: 13 },
                      children: L,
                    }),
                  e.jsxs("div", {
                    className: "pair",
                    style: On,
                    children: [
                      e.jsx("span", { children: "프로젝트 상태" }),
                      e.jsx("strong", { children: "유지됨" }),
                    ],
                  }),
                  ie.map((Pe) =>
                    e.jsxs(
                      "div",
                      {
                        className: "pair",
                        style: On,
                        children: [
                          e.jsx("span", { children: Pe.title }),
                          e.jsx("small", { children: Pe.state }),
                        ],
                      },
                      Pe.id,
                    ),
                  ),
                  e.jsx("div", {
                    className: "bar",
                    style: Wt,
                    children:
                      Re > 0
                        ? e.jsxs(e.Fragment, {
                            children: [
                              e.jsx(DetailAction, {
                                primary: !0,
                                onClick: () => ne("running"),
                                children: "진행 중인 작업 보기",
                              }),
                              e.jsx(DetailAction, { onClick: bt, children: "제거 다시 시도" }),
                            ],
                          })
                        : e.jsx(DetailAction, { primary: !0, onClick: bt, children: "프로젝트 제거" }),
                  }),
                ],
              }),
      ],
    });
  }
  const De = c === "팩토리" ? `${c} · exp` : c;
  return e.jsxs("div", {
    style: Uc,
    children: [
      e.jsxs("div", {
        className: "between",
        style: { flexWrap: "wrap", gap: 8 },
        children: [
          e.jsx("h3", { children: "결제 서버" }),
          e.jsxs("div", {
            className: "bar",
            style: Wt,
            children: [
              e.jsx(DetailAction, { onClick: () => h(!0), children: De }),
              e.jsx(DetailAction, {
                active: i,
                "aria-pressed": i,
                onClick: () => r((Re) => !Re),
                children: "설정",
              }),
            ],
          }),
        ],
      }),
      d &&
        e.jsxs("section", {
          className: "unit",
          style: { ...$t, background: "var(--s1)" },
          "aria-label": "자율 모드 대화상자",
          children: [
            e.jsxs("div", {
              className: "between",
              children: [
                e.jsx("strong", { children: "자율 모드 선택" }),
                e.jsx(DetailAction, { onClick: () => h(!1), children: "닫기" }),
              ],
            }),
            e.jsx("div", {
              className: "bar",
              style: Wt,
              children: ["일반", "자동 검토", "팩토리"].map((Re) =>
                e.jsx(
                  DetailAction,
                  {
                    active: c === Re,
                    onClick: () => u(Re),
                    children: Re === "팩토리" ? "팩토리 · exp" : Re,
                  },
                  Re,
                ),
              ),
            }),
            e.jsx("p", { children: e.jsxs("small", { children: ["현재 모드: ", De] }) }),
          ],
        }),
      i
        ? e.jsxs("section", {
            style: Uc,
            "aria-label": "프로젝트 설정 화면",
            children: [
              e.jsx(NaraFlows.Example, { flow: ProjectImprovement, initial: "closed" }),
              e.jsx(SkillAccess.ProjectLink, {}),
              e.jsxs("section", {
                className: "unit",
                style: $t,
                children: [
                  e.jsx("strong", { children: "열린 세션 권한" }),
                  e.jsxs(NaraControls.Label, {
                    style: Wl,
                    children: [
                      "목표 권한 수준",
                      e.jsxs(NaraControls.Select, {
                        style: cc,
                        value: J,
                        onChange: (Re) => se(Re.target.value),
                        children: [
                          e.jsx(NaraControls.Option, { value: "읽기", children: "읽기" }),
                          e.jsx(NaraControls.Option, { value: "기본", children: "기본" }),
                          e.jsx(NaraControls.Option, { value: "전체", children: "전체" }),
                        ],
                      }),
                    ],
                  }),
                  Be.length > 0 &&
                    e.jsx("div", {
                      className: "bar",
                      style: Wt,
                      children: e.jsx(DetailAction, {
                        primary: !0,
                        disabled: Y,
                        onClick: Ge,
                        children: Y ? "Applying…" : `Apply ${J} to open sessions`,
                      }),
                    }),
                  de &&
                    e.jsxs("section", {
                      className: "unit",
                      style: { ...$t, background: "var(--s1)" },
                      "aria-label": "권한 적용 확인 창",
                      children: [
                        e.jsx("strong", { children: "대상 세션 확인" }),
                        Be.map((Re) =>
                          e.jsxs(
                            "div",
                            {
                              className: "pair",
                              style: On,
                              children: [
                                e.jsx("span", { children: Re.title }),
                                e.jsxs("small", { children: [Re.level, " → ", J] }),
                              ],
                            },
                            Re.id,
                          ),
                        ),
                        e.jsxs("div", {
                          className: "bar",
                          style: Wt,
                          children: [
                            e.jsx(DetailAction, { primary: !0, onClick: Xe, children: "확인 적용" }),
                            e.jsx(DetailAction, { onClick: () => B(!1), children: "Cancel" }),
                          ],
                        }),
                      ],
                    }),
                  ee.length > 0 &&
                    e.jsx("section", {
                      className: "unit",
                      style: { ...$t, background: "var(--well)" },
                      "aria-label": "실패한 세션 목록",
                      children: ee.map((Re) =>
                        e.jsxs(
                          "p",
                          {
                            style: { color: "var(--red)", fontSize: 13 },
                            children: [Re.title, ": ", Re.reason],
                          },
                          Re.id,
                        ),
                      ),
                    }),
                ],
              }),
              e.jsxs("section", {
                className: "unit",
                style: $t,
                children: [
                  e.jsxs(NaraControls.Label, {
                    style: Wl,
                    children: [
                      "코드 범위",
                      e.jsx(NaraControls.Input, {
                        style: Ia,
                        value: Z,
                        onChange: (Re) => {
                          H(Re.target.value), oe("");
                        },
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: Wt,
                    children: [
                      e.jsx(DetailAction, {
                        primary: !0,
                        disabled: !Z.trim(),
                        onClick: () => {
                          W(Z.trim()), oe(`저장됨: ${Z.trim()}`);
                        },
                        children: "코드 범위 저장",
                      }),
                      e.jsxs("small", { children: ["현재: ", U] }),
                    ],
                  }),
                  q && e.jsx("p", { style: { color: "var(--green)", fontSize: 13 }, children: q }),
                ],
              }),
            ],
          })
        : e.jsxs("section", {
            className: "unit",
            style: $t,
            "aria-label": "프로젝트 기본 화면",
            children: [
              e.jsxs("div", {
                className: "pair",
                style: On,
                children: [
                  e.jsx("span", { children: "저장소" }),
                  e.jsx("small", { children: "pay/billing-api" }),
                ],
              }),
              e.jsxs("div", {
                className: "pair",
                style: On,
                children: [
                  e.jsx("span", { children: "열린 세션" }),
                  e.jsxs("span", { children: [X.length, "개"] }),
                ],
              }),
            ],
          }),
    ],
  });
}
function GM({ line: l }) {
  const [i, r] = React.useState(6),
    [c, u] = React.useState(!1),
    [d, h] = React.useState(11),
    [x, j] = React.useState(!1),
    [p, y] = React.useState(() => Object.fromEntries(yo.map((T) => [T.id, T.bookmarked]))),
    [g, S] = React.useState(!1),
    v = React.useRef(null),
    k = yo.slice(i).filter((T) => !x || p[T.id]),
    A = yo[d] || yo[0],
    z = i,
    w = () => {
      c ||
        i === 0 ||
        (u(!0),
        setTimeout(() => {
          r((T) => Math.max(0, T - 3)), u(!1);
        }, 450));
    },
    N = (T) => {
      y((D) => ({ ...D, [T]: !D[T] }));
    };
  return e.jsxs("div", {
    style: Uc,
    children: [
      e.jsxs("div", {
        className: "between",
        style: { flexWrap: "wrap", gap: 8 },
        children: [
          e.jsx("h3", { children: "결제 웹훅 재시도 오류 수정" }),
          l === 950 && e.jsx(DetailAction, { onClick: () => S(!0), children: "턴 탐색 열기" }),
        ],
      }),
      l === 949 &&
        e.jsxs("section", {
          className: "unit",
          style: $t,
          "aria-label": "대화 턴 바로가기",
          children: [
            e.jsxs(NaraControls.Label, {
              style: Wl,
              children: [
                "턴 미리 보기 (",
                A.num,
                "번)",
                e.jsx(NaraControls.Input, {
                  type: "range",
                  min: 0,
                  max: yo.length - 1,
                  value: d,
                  onChange: (T) => h(Number(T.target.value)),
                  style: { width: "100%" },
                }),
              ],
            }),
            e.jsxs("section", {
              className: "unit",
              style: { ...$t, background: "var(--s1)" },
              "aria-label": "턴 미리 보기 카드",
              children: [
                e.jsxs("div", {
                  className: "between",
                  children: [
                    e.jsxs("strong", { children: [A.num, "번 · ", A.role] }),
                    e.jsx(DetailAction, {
                      onClick: () => N(A.id),
                      children: p[A.id] ? "북마크 해제" : "북마크 표시",
                    }),
                  ],
                }),
                e.jsx("p", { children: e.jsx("small", { children: A.text }) }),
              ],
            }),
            e.jsxs("div", {
              className: "bar",
              style: Wt,
              children: [
                e.jsx(DetailAction, { active: x, onClick: () => j((T) => !T), children: "표시한 턴만" }),
                e.jsx(DetailAction, { onClick: () => h(yo.length - 1), children: "원래 위치로" }),
              ],
            }),
          ],
        }),
      l === 950 &&
        g &&
        e.jsxs("section", {
          className: "unit",
          style: { ...$t, background: "var(--s1)" },
          "aria-label": "좁은 창 턴 탐색",
          children: [
            e.jsxs("div", {
              className: "between",
              children: [
                e.jsx("strong", { children: "턴 탐색" }),
                e.jsx(DetailAction, { onClick: () => S(!1), children: "닫기" }),
              ],
            }),
            e.jsx("div", {
              style: { display: "grid", gap: 6 },
              children: yo.slice(-4).map((T) =>
                e.jsxs(
                  "div",
                  {
                    className: "pair",
                    style: On,
                    children: [
                      e.jsxs("span", { children: [T.num, "번"] }),
                      e.jsx("small", { children: T.text }),
                    ],
                  },
                  T.id,
                ),
              ),
            }),
            e.jsx("div", {
              role: "button",
              tabIndex: 0,
              "aria-label": "턴 탐색 배경",
              onClick: () => S(!1),
              onKeyDown: (T) => {
                (T.key === "Enter" || T.key === " ") && S(!1);
              },
              style: {
                background: "var(--well)",
                border: "1px dashed var(--edge)",
                borderRadius: 8,
                padding: 10,
                textAlign: "center",
                fontSize: 12,
                color: "var(--fg3)",
                cursor: "pointer",
              },
              children: "배경 눌러 닫기",
            }),
          ],
        }),
      e.jsxs("section", {
        ref: v,
        className: "unit",
        style: { ...$t, maxHeight: 280, overflowY: "auto" },
        onScroll: (T) => {
          l === 690 && T.currentTarget.scrollTop <= 2 && w();
        },
        "aria-label": "대화 턴 목록",
        children: [
          z > 0
            ? e.jsx("div", {
                className: "bar",
                style: Wt,
                children: e.jsx(DetailAction, {
                  disabled: c,
                  onClick: w,
                  children: c ? "Loading earlier turns…" : `${z} earlier turns`,
                }),
              })
            : e.jsx("p", { children: e.jsx("small", { children: "Start of the session" }) }),
          k.map((T) =>
            e.jsxs(
              "div",
              {
                style: {
                  background: T.role === "나" ? "var(--s2)" : "var(--well)",
                  padding: "8px 12px",
                  borderRadius: 10,
                },
                children: [
                  e.jsxs("div", {
                    className: "between",
                    children: [
                      e.jsxs("small", { children: [T.num, "번 · ", T.role] }),
                      p[T.id] &&
                        e.jsx("small", { style: { color: "var(--blue)" }, children: "북마크" }),
                    ],
                  }),
                  e.jsx("p", { style: { fontSize: 13.5 }, children: T.text }),
                ],
              },
              T.id,
            ),
          ),
        ],
      }),
    ],
  });
}
function YM({ line: l }) {
  const i = Number(l);
  return [23, 24, 25, 26, 946].includes(i)
    ? e.jsx(BM, { line: i }, i)
    : [43, 44, 45, 46, 47, 48].includes(i)
      ? e.jsx(OM, { line: i }, i)
      : [90, 723, 724, 725, 726, 727].includes(i)
        ? e.jsx(LM, { line: i }, i)
        : [637, 680, 681, 682, 886, 887, 940, 945].includes(i)
          ? e.jsx(HM, { line: i }, i)
          : e.jsx(GM, { line: i }, i);
}
const WM = `
.af4324{position:relative;display:flex;flex-direction:column;gap:14px;width:100%;min-width:0;color:var(--fg);font-size:14px;line-height:1.5;overflow-wrap:anywhere}
.af4324[data-lightbox=open]{min-height:380px}
.af4324 *{box-sizing:border-box;min-width:0}
.af4324 h3{margin:0;font-size:15px;font-weight:600;color:var(--fg);letter-spacing:-.02em}
.af4324 h4{margin:0;font-size:13px;font-weight:600;color:var(--fg2)}
.af4324 p{margin:0;color:var(--fg2)}
.af4324 small{color:var(--fg3);font-size:12px;line-height:1.45}
.af4324 .unit{display:flex;flex-direction:column;gap:10px;padding:14px;border:1px solid var(--line);border-radius:14px;background:var(--card)}
.af4324 .bar{display:flex;flex-wrap:wrap;align-items:center;gap:8px}
.af4324 .between{display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:8px}
.af4324 .pair{display:flex;align-items:center;justify-content:space-between;gap:10px;padding:7px 0;border-top:1px solid var(--line);font-size:13px}
.af4324 .pair:first-of-type{border-top:none}
.af4324 .pair>span{color:var(--fg3)}
.af4324 .pair>b{color:var(--fg);font-weight:600;text-align:right}
.af4324 label.af-field{display:flex;flex-direction:column;gap:6px;font-size:13px;color:var(--fg2);width:100%}
.af4324 label.af-check{display:flex;flex-direction:row;align-items:center;gap:8px;font-size:13px;color:var(--fg2);cursor:pointer;width:auto}
.af4324 input[type=text],.af4324 input[type=search],.af4324 input[type=file],.af4324 select,.af4324 textarea{width:100%;min-height:36px;padding:8px 11px;border:1px solid var(--line);border-radius:9px;background:var(--well);color:var(--fg);font:inherit;font-size:13px}
.af4324 textarea{min-height:108px;resize:vertical;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px;line-height:1.5}
.af4324 input:focus-visible,.af4324 select:focus-visible,.af4324 textarea:focus-visible,.af4324 button:focus-visible{outline:2px solid var(--blue);outline-offset:1px}
.af4324 input:disabled,.af4324 select:disabled,.af4324 textarea:disabled{opacity:.5;cursor:not-allowed}
.af4324 button{min-height:34px;padding:0 11px;border-radius:9px;border:1px solid var(--line);background:var(--s1);color:var(--fg2);font-size:13px;cursor:pointer;display:inline-flex;align-items:center;justify-content:center;gap:6px}
.af4324 button:hover:not(:disabled){background:var(--hov);color:var(--fg)}
.af4324 button.primary{background:var(--solid);color:var(--ink);border-color:transparent;font-weight:600}
.af4324 button.primary:hover:not(:disabled){background:var(--fg2);color:var(--ink)}
.af4324 button[aria-pressed=true],.af4324 button[aria-selected=true]{background:var(--sel);color:var(--fg);border-color:var(--edge);font-weight:600}
.af4324 button:disabled{opacity:.45;cursor:not-allowed}
.af4324 .af-seg{display:inline-flex;flex-wrap:wrap;gap:4px;padding:3px;border-radius:10px;background:var(--s2);border:1px solid var(--line)}
.af4324 .af-seg button{border:none;background:transparent;min-height:30px;padding:0 10px;font-size:12.5px}
.af4324 .af-seg button[aria-pressed=true],.af4324 .af-seg button[aria-selected=true]{background:var(--card);color:var(--fg);box-shadow:var(--sh1)}
.af4324 .af-badge{display:inline-flex;align-items:center;gap:4px;padding:2px 8px;border-radius:999px;font-size:11.5px;font-weight:500;background:var(--s2);color:var(--fg2);border:1px solid var(--line)}
.af4324 .af-badge.ok{color:var(--green);border-color:var(--green)}
.af4324 .af-badge.warn{color:var(--amb);background:var(--ambs);border-color:var(--amb)}
.af4324 .af-badge.err{color:var(--red);border-color:var(--red)}
.af4324 .af-badge.info{color:var(--blue);border-color:var(--blue)}
.af4324 .af-note{padding:10px 12px;border-radius:10px;border:1px solid var(--line);background:var(--s1);font-size:13px;color:var(--fg2)}
.af4324 .af-note.err{border-color:var(--red);color:var(--red);background:var(--card)}
.af4324 .af-note.ok{border-color:var(--green);color:var(--green);background:var(--card)}
.af4324 .af-note.warn{border-color:var(--amb);color:var(--amb);background:var(--ambs)}
.af4324 .af-board{display:grid;grid-template-columns:repeat(auto-fit,minmax(145px,1fr));gap:10px}
.af4324 .af-col{display:flex;flex-direction:column;gap:8px;padding:10px;border-radius:12px;background:var(--s1);border:1px solid var(--line)}
.af4324 .af-col-card{width:100%;display:flex;flex-direction:column;align-items:flex-start;text-align:left;gap:4px;padding:10px;border-radius:10px;background:var(--card);border:1px solid var(--line)}
.af4324 .af-col-card b{color:var(--fg);font-size:13px}
.af4324 .af-col-card small{color:var(--fg3);font-size:11.5px}
.af4324 .af-fac-shell{position:relative;display:flex;flex-wrap:wrap;gap:10px;align-items:stretch}
.af4324 .af-fac-main{flex:1 1 280px;display:flex;flex-direction:column;gap:10px;min-width:0}
.af4324 .af-floor-wrap{position:relative;display:flex;gap:10px;align-items:stretch;flex-wrap:wrap}
.af4324 .af-floor-scene{position:relative;flex:1 1 260px;min-width:0;max-width:100%;min-height:250px;padding:14px;border-radius:14px;border:1px solid var(--edge);background:var(--well);display:flex;flex-direction:column;gap:12px;overflow:hidden}
.af4324 .af-floor-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,150px),1fr));gap:10px;min-width:0;overflow-wrap:anywhere}
.af4324 .af-zone{padding:10px;border-radius:12px;border:1px dashed var(--edge);background:var(--s1);display:flex;flex-direction:column;gap:8px}
.af4324 .af-zone-title{display:flex;flex-wrap:wrap;gap:4px;align-items:center;justify-content:space-between;font-size:12px;color:var(--fg3);font-weight:600}
.af4324 .af-figure-row{min-width:0;display:flex;flex-wrap:wrap;gap:8px}
.af4324 .af-figure{position:relative;display:flex;flex-direction:column;align-items:center;gap:5px;padding:8px 10px;min-width:86px;border-radius:12px;border:1px solid var(--edge);background:var(--card);color:var(--fg)}
.af4324 .af-figure[data-selected=true]{border-color:var(--blue);background:var(--sel)}
.af4324 .af-figure .avatar{width:34px;height:34px;border-radius:50%;overflow:hidden;display:grid;place-items:center;background:transparent}
.af4324 .af-crate{max-width:100%;padding:8px 10px;border-radius:10px;border:1px solid var(--amb);background:var(--ambs);color:var(--amb);font-size:12px;font-weight:600}
.af4324 .af-floor-foot{display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:8px;margin-top:auto}
.af4324 .af-drawer{flex:0 0 185px;display:flex;flex-direction:column;gap:8px;padding:10px;border-radius:12px;background:var(--s1);border:1px solid var(--line)}
.af4324 .af-drawer-row{width:100%;justify-content:flex-start;padding:7px 8px;gap:8px;background:var(--card);text-align:left}
.af4324 .af-drawer-row .avatar{width:24px;height:24px;flex:none}
.af4324 .af-chat-rail{display:flex;align-items:center;justify-content:center;writing-mode:vertical-rl;text-orientation:mixed;padding:12px 6px;min-height:110px;border-radius:12px;border:1px solid var(--edge);background:var(--s2);color:var(--fg);font-weight:600}
.af4324 .af-chat-panel{flex:0 1 250px;display:flex;flex-direction:column;gap:8px;padding:12px;border-radius:12px;border:1px solid var(--edge);background:var(--card);box-shadow:var(--sh1)}
.af4324 .af-chat-panel[data-placement=sheet-bottom]{flex:1 1 100%;border-radius:16px 16px 10px 10px;box-shadow:var(--sh2)}
.af4324 .af-chat-panel[data-placement=overlay]{position:relative;flex:1 1 100%;border-color:var(--blue);box-shadow:var(--sh2)}
.af4324 .af-chat-fab{margin-left:auto;border-radius:999px;padding:0 14px;box-shadow:var(--sh2)}
.af4324 .af-msg{padding:8px 10px;border-radius:10px;background:var(--s1);font-size:12.5px;color:var(--fg2)}
.af4324 .af-msg.mine{background:var(--s2);color:var(--fg);align-self:flex-end}
.af4324 .af-sheet{padding:12px;border-radius:12px;border:1px solid var(--edge);background:var(--card);box-shadow:var(--sh1);display:flex;flex-direction:column;gap:8px}
.af4324 .af-art-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(125px,1fr));gap:10px}
.af4324 .af-art-tile{display:flex;flex-direction:column;align-items:stretch;gap:6px;padding:8px;border-radius:12px;border:1px solid var(--line);background:var(--s1);text-align:left}
.af4324 .af-art-tile[aria-pressed=true]{border-color:var(--blue);background:var(--sel)}
.af4324 .af-art-row{width:100%;display:flex;align-items:center;justify-content:space-between;gap:10px;padding:9px 12px;border-radius:10px;border:1px solid var(--line);background:var(--s1);text-align:left}
.af4324 .af-art-thumb{width:100%;aspect-ratio:16/10;border-radius:8px;border:1px solid var(--line);background:var(--well);display:grid;place-items:center;overflow:hidden}
.af4324 .af-pre{margin:0;padding:10px;border-radius:10px;background:var(--well);border:1px solid var(--line);font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px;white-space:pre-wrap;color:var(--fg2);overflow:auto;max-height:190px}
.af4324 .af-hit{background:var(--ambs);color:var(--amb);font-weight:600;border-radius:3px;padding:0 2px}
.af4324 .af-backdrop{position:absolute;inset:0;z-index:20;border-radius:14px;background:var(--scrim);display:flex;align-items:flex-start;justify-content:center;padding:12px;overflow:auto}
.af4324 .af-lightbox{width:100%;max-height:100%;overflow:auto;padding:14px;border-radius:14px;border:1px solid var(--edge);background:var(--card);box-shadow:var(--sh2);display:flex;flex-direction:column;gap:12px}
.af4324 .af-stage{min-height:190px;padding:16px;border-radius:12px;border:1px solid var(--line);background:var(--well);display:flex;align-items:center;justify-content:center;overflow:auto}
.af4324 .af-stage-inner{width:100%;max-width:340px;transition:transform .14s ease;transform-origin:center center}
.af4324 .af-modal-card{padding:14px;border-radius:14px;border:1px solid var(--edge);background:var(--s1);display:flex;flex-direction:column;gap:10px;box-shadow:var(--sh1)}
.af4324 .af-code{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px;color:var(--fg);background:var(--s2);padding:1px 6px;border-radius:5px}
.af4324 .af-progress{display:flex;gap:4px;margin-top:2px}
.af4324 .af-progress i{flex:1;height:4px;border-radius:2px;background:var(--edge)}
.af4324 .af-progress i.done{background:var(--green)}
.af4324 .af-progress i.now{background:var(--blue)}
.af4324 .preset .day,.light .af4324 .preset .night{display:none}
.light .af4324 .preset .day{display:block}
.af4324 .preset img{display:block;width:100%;height:100%;object-fit:contain}
.af4324 .af-sr{position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0 0 0 0);white-space:nowrap}
`;
const Oc = [
  {
    id: "off",
    name: "끄기",
    detail: "이미지 생성을 사용하지 않아요. 시험 호출 시 요금이 들지 않아요.",
  },
  { id: "local-flux", name: "로컬 렌더 (schnell)", detail: "이 Mac GPU에서 생성해요." },
  { id: "cloud-v2", name: "클라우드 이미지 v2", detail: "장당 과금이 발생할 수 있어요." },
];
const wy = [
  {
    id: "item-unused-img",
    title: "안 쓰는 그림 삭제",
    stage: "find",
    stageLabel: "찾기",
    meta: "스스로 찾음",
    duration: "2분",
    cost: "40원",
    pr: "아직 없음",
    kind: "정리",
    ownerId: null,
    sessionId: null,
  },
  {
    id: "item-btn-gap",
    title: "버튼 간격 맞추기",
    stage: "plan",
    stageLabel: "계획",
    meta: "계획 승인 기다림 · 이슈 #121",
    duration: "4분",
    cost: "90원",
    pr: "아직 없음",
    kind: "UI 다듬기",
    ownerId: "fig-minsu",
    sessionId: null,
  },
  {
    id: "item-dark-text",
    title: "어두운 화면 글자",
    stage: "build",
    stageLabel: "만들기",
    meta: "만드는 중 · 6분",
    duration: "6분",
    cost: "180원",
    pr: "아직 없음",
    kind: "버그 고치기",
    ownerId: "fig-anna",
    sessionId: "sess-dark-text",
  },
];
const bp = [
  {
    id: "crate-flaky-save",
    label: "수리 상자 1 · 저장 테스트 흔들림",
    title: "저장 테스트 흔들림",
    cause: "가상 기기 저장 파일 잠금 타이밍이 어긋나 3회 중 1회 실패했어요.",
    retries: 2,
    itemId: "item-dark-text",
  },
  {
    id: "crate-img-timeout",
    label: "수리 상자 2 · 이미지 시간 초과",
    title: "이미지 시간 초과",
    cause: "미리보기 썸네일 생성 응답이 15초를 넘겨 대기 구역으로 옮겼어요.",
    retries: 1,
    itemId: "item-btn-gap",
  },
];
const vo = [
  {
    id: "fig-pm",
    name: "한결",
    role: "PM",
    status: "대화 대기",
    storey: "lookout",
    profileIdx: 8,
    isPm: !0,
    itemId: null,
    sessionId: "sess-pm",
    note: "우선순위와 계획 승인을 조율해요.",
  },
  {
    id: "fig-anna",
    name: "안나",
    role: "빌더",
    status: "만드는 중",
    storey: "workshop",
    profileIdx: 1,
    isPm: !1,
    itemId: "item-dark-text",
    sessionId: "sess-dark-text",
    note: "어두운 화면 글자 대비를 고치는 중이에요.",
  },
  {
    id: "fig-minsu",
    name: "민수",
    role: "계획가",
    status: "승인 대기",
    storey: "workshop",
    profileIdx: 2,
    isPm: !1,
    itemId: "item-btn-gap",
    sessionId: null,
    note: "이슈 #121 버튼 간격 계획을 작성했어요.",
  },
  {
    id: "fig-doyoon",
    name: "도윤",
    role: "정찰",
    status: "로그 점검",
    storey: "lookout",
    profileIdx: 3,
    isPm: !1,
    itemId: null,
    sessionId: "sess-log-check",
    note: "세션만 열려 있는 최근 로그 점검 담당이에요.",
  },
];
const FM = {
  "sess-pm": {
    title: "PM 한결 · 운동 기록 앱",
    lines: [
      { who: "한결", text: "오늘 끝낸 일은 9개고, 다시 고친 것은 1개예요." },
      { who: "한결", text: "계획 승인 1개(버튼 간격 맞추기)만 확인해 주세요." },
    ],
  },
  "sess-dark-text": {
    title: "안나 · 어두운 화면 글자",
    lines: [
      { who: "안나", text: "보조 문구 대비가 기준보다 낮아 토큰을 맞췄어요." },
      { who: "안나", text: "가상 기기에서 30회 저장 테스트를 통과했어요." },
    ],
  },
  "sess-log-check": {
    title: "도윤 · 로그 정리 점검",
    lines: [
      { who: "도윤", text: "불필요한 경고 로그 12줄을 묶어 정리했어요." },
      { who: "도윤", text: "추가 이슈로 올릴 항목은 없어요." },
    ],
  },
};
const ac = [
  {
    id: "art-fixed-screen",
    name: "고친 뒤 화면.png",
    path: "docs/고친 뒤 화면.png",
    kind: "image",
    mime: "PNG",
    size: "312KB",
    at: "오늘 13:41",
    variant: "screen",
    caption: "운동 저장 버튼과 확인 문구를 다듬은 화면이에요.",
  },
  {
    id: "art-save-flow",
    name: "운동 저장 흐름도.webp",
    path: "docs/운동 저장 흐름도.webp",
    kind: "image",
    mime: "WebP",
    size: "198KB",
    at: "오늘 13:52",
    variant: "flow",
    caption: "파일 열기 방식 변경 전후 흐름 비교예요.",
  },
  {
    id: "art-night-compare",
    name: "야간 화면 비교.png",
    path: "docs/야간 화면 비교.png",
    kind: "image",
    mime: "PNG",
    size: "284KB",
    at: "오늘 14:05",
    variant: "night",
    caption: "다크 모드 글자 대비 개선 결과예요.",
  },
  {
    id: "art-root-cause",
    name: "저장 실패 원인.md",
    path: "docs/저장 실패 원인.md",
    kind: "markdown",
    mime: "Markdown",
    size: "3KB",
    at: "오늘 14:20",
    caption: "새 OS 저장 실패 원인 분석과 검증 기록이에요.",
    content: [
      "# 저장 실패 원인 분석",
      "",
      "새 OS는 저장 파일을 바로 쓰는 방식을 막아요.",
      "파일을 여는 방식을 바꾸니 가상 기기에서 30번 모두 저장됐어요.",
      "",
      "- 영향 범위: 운동 기록 저장 화면",
      "- 테스트 결과: 자동 검증 30회 통과",
      "- 미확인 항목: 실제 기기에서는 아직 실행하지 않았어요.",
      "",
      "```txt",
      "open_mode: atomic-temp -> rename",
      "status: ok (30/30)",
      "```",
    ].join(`
`),
  },
  {
    id: "art-release-zip",
    name: "릴리즈 체크리스트.zip",
    path: "dist/릴리즈 체크리스트.zip",
    kind: "file",
    mime: "ZIP",
    size: "48KB",
    at: "오늘 14:25",
    caption: "배포 전 점검 문서 묶음 파일이에요.",
  },
];
const UM = [
  { id: "rcp-morning-brief", name: "아침 요약", schedule: "매일 08:30", updatedAt: "오늘 08:30" },
  { id: "rcp-nightly-qa", name: "야간 점검", schedule: "매일 23:00", updatedAt: "어제 23:04" },
];
const Vh = "a1b2c3d4";
function ju({ idx: l = 0, name: i = "봇" }) {
  return NaraBots.renderFace(React.createElement, { preset: l, wrap: true, alt: i });
}
function gp({ variant: l, label: i }) {
  return l === "flow"
    ? e.jsxs("svg", {
        viewBox: "0 0 320 180",
        role: "img",
        "aria-label": i,
        style: { width: "100%", height: "auto", display: "block" },
        children: [
          e.jsx("rect", {
            x: "0",
            y: "0",
            width: "320",
            height: "180",
            rx: "12",
            fill: "var(--well)",
          }),
          e.jsx("rect", {
            x: "20",
            y: "64",
            width: "76",
            height: "52",
            rx: "10",
            fill: "var(--s2)",
            stroke: "var(--edge)",
          }),
          e.jsx("rect", {
            x: "122",
            y: "64",
            width: "76",
            height: "52",
            rx: "10",
            fill: "var(--card)",
            stroke: "var(--blue)",
            strokeWidth: "2",
          }),
          e.jsx("rect", {
            x: "224",
            y: "64",
            width: "76",
            height: "52",
            rx: "10",
            fill: "var(--card)",
            stroke: "var(--green)",
            strokeWidth: "2",
          }),
          e.jsx("line", {
            x1: "96",
            y1: "90",
            x2: "122",
            y2: "90",
            stroke: "var(--fg3)",
            strokeWidth: "2",
          }),
          e.jsx("line", {
            x1: "198",
            y1: "90",
            x2: "224",
            y2: "90",
            stroke: "var(--fg3)",
            strokeWidth: "2",
          }),
          e.jsx("text", {
            x: "58",
            y: "94",
            textAnchor: "middle",
            fill: "var(--fg2)",
            fontSize: "11",
            children: "임시 저장",
          }),
          e.jsx("text", {
            x: "160",
            y: "94",
            textAnchor: "middle",
            fill: "var(--blue)",
            fontSize: "11",
            children: "검증",
          }),
          e.jsx("text", {
            x: "262",
            y: "94",
            textAnchor: "middle",
            fill: "var(--green)",
            fontSize: "11",
            children: "완료 30/30",
          }),
        ],
      })
    : l === "night"
      ? e.jsxs("svg", {
          viewBox: "0 0 320 180",
          role: "img",
          "aria-label": i,
          style: { width: "100%", height: "auto", display: "block" },
          children: [
            e.jsx("rect", {
              x: "0",
              y: "0",
              width: "320",
              height: "180",
              rx: "12",
              fill: "var(--well)",
            }),
            e.jsx("rect", {
              x: "18",
              y: "22",
              width: "134",
              height: "136",
              rx: "10",
              fill: "var(--s1)",
              stroke: "var(--line)",
            }),
            e.jsx("rect", {
              x: "168",
              y: "22",
              width: "134",
              height: "136",
              rx: "10",
              fill: "var(--s2)",
              stroke: "var(--blue)",
            }),
            e.jsx("text", {
              x: "85",
              y: "54",
              textAnchor: "middle",
              fill: "var(--fg4)",
              fontSize: "12",
              children: "수정 전",
            }),
            e.jsx("rect", {
              x: "38",
              y: "74",
              width: "94",
              height: "12",
              rx: "6",
              fill: "var(--edge)",
            }),
            e.jsx("rect", {
              x: "38",
              y: "98",
              width: "70",
              height: "10",
              rx: "5",
              fill: "var(--line)",
            }),
            e.jsx("text", {
              x: "235",
              y: "54",
              textAnchor: "middle",
              fill: "var(--fg)",
              fontSize: "12",
              fontWeight: "600",
              children: "수정 후",
            }),
            e.jsx("rect", {
              x: "188",
              y: "74",
              width: "94",
              height: "12",
              rx: "6",
              fill: "var(--fg)",
            }),
            e.jsx("rect", {
              x: "188",
              y: "98",
              width: "78",
              height: "10",
              rx: "5",
              fill: "var(--blue)",
            }),
            e.jsx("rect", {
              x: "188",
              y: "122",
              width: "60",
              height: "20",
              rx: "6",
              fill: "var(--green)",
            }),
            e.jsx("text", {
              x: "218",
              y: "136",
              textAnchor: "middle",
              fill: "var(--ink)",
              fontSize: "10",
              fontWeight: "600",
              children: "대비 통과",
            }),
          ],
        })
      : e.jsxs("svg", {
          viewBox: "0 0 320 180",
          role: "img",
          "aria-label": i,
          style: { width: "100%", height: "auto", display: "block" },
          children: [
            e.jsx("rect", {
              x: "0",
              y: "0",
              width: "320",
              height: "180",
              rx: "12",
              fill: "var(--well)",
            }),
            e.jsx("rect", {
              x: "78",
              y: "16",
              width: "164",
              height: "148",
              rx: "18",
              fill: "var(--card)",
              stroke: "var(--edge)",
            }),
            e.jsx("text", {
              x: "160",
              y: "48",
              textAnchor: "middle",
              fill: "var(--fg)",
              fontSize: "13",
              fontWeight: "600",
              children: "오늘의 운동",
            }),
            e.jsx("rect", {
              x: "96",
              y: "64",
              width: "128",
              height: "28",
              rx: "8",
              fill: "var(--s2)",
            }),
            e.jsx("text", {
              x: "160",
              y: "82",
              textAnchor: "middle",
              fill: "var(--fg2)",
              fontSize: "11",
              children: "달리기 · 42분",
            }),
            e.jsx("rect", {
              x: "96",
              y: "102",
              width: "128",
              height: "18",
              rx: "6",
              fill: "var(--s1)",
            }),
            e.jsx("rect", {
              x: "104",
              y: "128",
              width: "112",
              height: "26",
              rx: "8",
              fill: "var(--blue)",
            }),
            e.jsx("text", {
              x: "160",
              y: "145",
              textAnchor: "middle",
              fill: "var(--mink)",
              fontSize: "11",
              fontWeight: "600",
              children: "저장",
            }),
          ],
        });
}
function QM(l, i) {
  try {
    const r = new Blob([i], { type: "text/plain;charset=utf-8" }),
      c = URL.createObjectURL(r),
      u = document.createElement("a");
    (u.href = c),
      (u.download = l),
      document.body.appendChild(u),
      u.click(),
      u.remove(),
      setTimeout(() => URL.revokeObjectURL(c), 500);
  } catch {
    return;
  }
}
function My(l, i) {
  const r = i.trim();
  if (!r) return l;
  const c = l.toLowerCase(),
    u = r.toLowerCase(),
    d = [];
  let h = 0;
  for (; h < l.length; ) {
    const x = c.indexOf(u, h);
    if (x === -1) {
      d.push(l.slice(h));
      break;
    }
    x > h && d.push(l.slice(h, x)),
      d.push(
        e.jsx(
          "mark",
          { className: "af-hit", children: l.slice(x, x + r.length) },
          `${x}-${d.length}`,
        ),
      ),
      (h = x + r.length);
  }
  return d;
}
function VM() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState("local-flux"),
    [u, d] = React.useState("local-flux"),
    [h, x] = React.useState(""),
    [j, p] = React.useState(null),
    y = Oc.find((v) => v.id === u) || Oc[0],
    g = () => {
      d(r);
      const v = Oc.find((k) => k.id === r);
      x(`설정을 바꿨어요: ${v ? v.name : r}`), p(null);
    },
    S = () => {
      if (u === "off" || r === "off") {
        p({
          tone: "err",
          text: "이미지 생성 엔진이 꺼져 있어 시험 이미지를 만들 수 없어요. 요금이 발생하지 않았어요.",
        });
        return;
      }
      p({
        tone: "warn",
        text: '시험 이미지는 실제 요금이 들 수 있어요. 엔진을 "끄기"로 바꾸고 설정 변경을 요청한 뒤 거절 문구를 확인해 주세요.',
      });
    };
  return e.jsxs("section", {
    className: "unit",
    "aria-label": "이미지 생성 설정",
    children: [
      e.jsxs("div", {
        className: "between",
        children: [
          e.jsx("h3", { children: "이미지 생성" }),
          e.jsx("span", {
            className: `af-badge ${u === "off" ? "warn" : "ok"}`,
            children: u === "off" ? "꺼짐" : y.name,
          }),
        ],
      }),
      e.jsx("p", {
        children: e.jsx("small", {
          children: "서버에서 받은 엔진 목록으로 기본 이미지 생성 도구를 설정해요.",
        }),
      }),
      l
        ? e.jsxs("div", {
            className: "af-note err",
            role: "alert",
            children: [
              e.jsx("p", { children: "이미지 엔진 목록을 확인하지 못했어요." }),
              e.jsx("div", {
                className: "bar",
                style: { marginTop: 8 },
                children: e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => i(!1),
                  children: "다시 시도",
                }),
              }),
            ],
          })
        : e.jsxs(e.Fragment, {
            children: [
              e.jsxs(NaraControls.Label, {
                className: "af-field",
                children: [
                  e.jsx("span", { children: "이미지 생성 엔진" }),
                  e.jsx(NaraControls.Select, {
                    value: r,
                    onChange: (v) => c(v.target.value),
                    children: Oc.map((v) =>
                      e.jsx(NaraControls.Option, { value: v.id, children: v.name }, v.id),
                    ),
                  }),
                ],
              }),
              e.jsx("p", {
                children: e.jsx("small", {
                  children: (Oc.find((v) => v.id === r) || Oc[0]).detail,
                }),
              }),
              e.jsxs("div", {
                className: "bar",
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    onClick: g,
                    children: "설정 변경 요청",
                  }),
                  e.jsx(NaraControls.Button, { type: "button", onClick: S, children: "시험 이미지" }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () => i(!0),
                    children: "목록 오류 보기",
                  }),
                ],
              }),
              e.jsxs("div", {
                className: "unit",
                children: [
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "적용된 엔진" }),
                      e.jsx("b", { children: y.name }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "선택된 값" }),
                      e.jsx("b", { children: (Oc.find((v) => v.id === r) || Oc[0]).name }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "과금 보호" }),
                      e.jsx("b", { children: u === "off" ? "요금 차단됨" : "주의 필요" }),
                    ],
                  }),
                ],
              }),
              h && e.jsx("div", { className: "af-note ok", role: "status", children: h }),
              j &&
                e.jsx("div", { className: `af-note ${j.tone}`, role: "status", children: j.text }),
            ],
          }),
    ],
  });
}
function KM({ line: l }) {
  var kt;
  const i = [667, 673, 675, 676, 677, 678, 679].includes(l) ? "floor" : "board",
    r = [667, 672, 675].includes(l) ? "wide" : "narrow",
    c = l === 673 || l === 674,
    u = l === 679 ? "fig-anna" : null,
    d = l === 676 ? bp[0].id : null,
    [h, x] = React.useState(i),
    [j, p] = React.useState(i),
    [y, g] = React.useState(!0),
    [S, v] = React.useState(""),
    [k, A] = React.useState("both"),
    [z, w] = React.useState(r),
    [N, T] = React.useState(!1),
    [D, Z] = React.useState("factory"),
    [H, U] = React.useState(null),
    [W, q] = React.useState(u),
    [oe, J] = React.useState(null),
    [se, X] = React.useState(d),
    [F, de] = React.useState(c),
    [B, Y] = React.useState(!1),
    [Q, ee] = React.useState(!0),
    [ce, O] = React.useState(null),
    [E, L] = React.useState(l === 677 ? 1.35 : 1),
    [re, pe] = React.useState([
      { id: "m1", who: "한결", text: "버튼 간격 맞추기 계획 승인을 기다리고 있어요." },
      { id: "m2", who: "나", text: "어두운 화면 글자 작업은 얼마나 남았어?" },
      { id: "m3", who: "한결", text: "지금 6분째 만들고 있어요. 곧 리뷰로 넘어갈게요." },
    ]),
    [Be, Ke] = React.useState(""),
    [Xe, Ge] = React.useState(""),
    [De, Re] = React.useState(""),
    [Le, bt] = React.useState(FM),
    [Pe, jt] = React.useState(""),
    He = React.useRef(null),
    Ee = React.useRef(null),
    lt = React.useRef({}),
    Me = React.useRef(null),
    tt = React.useRef([]),
    it =
      z === "narrow"
        ? [
            { id: "workshop", label: "Workshop" },
            { id: "lookout", label: "Lookout" },
          ]
        : [
            { id: "workshop", label: "Workshop" },
            { id: "lookout", label: "Lookout" },
            { id: "both", label: "Both" },
          ],
    ft = z === "narrow" && k === "both" ? "workshop" : k,
    At = h === "floor" && !y ? "board" : h;
  React.useEffect(() => {
    var ye;
    F && At === "floor" && z === "wide" && ((ye = Me.current) == null || ye.focus());
  }, [F, At, z]);
  const Dt = (ye) => {
      if (ye === "floor" && !y) {
        x("board"), v("Factory floor needs WebGL; showing the board.");
        return;
      }
      v(""), x(ye), p(ye);
      try {
        window.localStorage.setItem("nara-4324-factory-mode", ye);
      } catch {
        return;
      }
    },
    Mt = (ye) => {
      var ot, dt;
      if (["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(ye.key)) {
        ye.preventDefault();
        const ct = At === "board" ? "floor" : "board";
        Dt(ct),
          ct === "floor" && y
            ? (ot = Ee.current) == null || ot.focus()
            : (dt = He.current) == null || dt.focus();
      }
    },
    ze = (ye, ot) => {
      var Jt;
      const dt = it.length;
      let ct = -1;
      if (
        (ye.key === "ArrowRight" && (ct = (ot + 1) % dt),
        ye.key === "ArrowLeft" && (ct = (ot - 1 + dt) % dt),
        ye.key === "Home" && (ct = 0),
        ye.key === "End" && (ct = dt - 1),
        ct >= 0)
      ) {
        ye.preventDefault();
        const cs = it[ct];
        A(cs.id), (Jt = lt.current[cs.id]) == null || Jt.focus();
      }
    },
    st = (ye) => {
      if ((q(ye.id), X(null), ye.isPm)) {
        de(!0), jt(`PM ${ye.name} 채팅을 열었어요.`);
        return;
      }
      if (ye.itemId) {
        U(ye.itemId), jt(`${ye.name} 담당 항목 시트를 열었어요.`);
        return;
      }
      ye.sessionId && (O(ye.sessionId), Z("session"));
    },
    gt = vo.filter((ye) => ft === "both" || ye.storey === ft),
    le = ft === "both" || ft === "workshop",
    me = ft === "both" || ft === "lookout",
    et = le ? bp : [],
    at = [
      ...gt.map((ye) => ({ kind: "crew", data: ye })),
      ...et.map((ye) => ({ kind: "crate", data: ye })),
    ],
    It = (ye, ot) => {
      var Jt;
      const dt = at.length;
      if (!dt) return;
      let ct = -1;
      (ye.key === "ArrowRight" || ye.key === "ArrowDown") && (ct = (ot + 1) % dt),
        (ye.key === "ArrowLeft" || ye.key === "ArrowUp") && (ct = (ot - 1 + dt) % dt),
        ye.key === "Home" && (ct = 0),
        ye.key === "End" && (ct = dt - 1),
        ct >= 0 && (ye.preventDefault(), (Jt = tt.current[ct]) == null || Jt.focus());
    },
    pt = wy.find((ye) => ye.id === H) || null,
    St = vo.find((ye) => ye.id === (oe || W)) || null,
    Et = bp.find((ye) => ye.id === se) || null,
    Ze = (ye, ot) => {
      const dt = ye.trim();
      dt && (pe((ct) => [...ct, { id: `m-${ct.length + 1}`, who: "나", text: dt }]), ot(""));
    };
  if (D === "project")
    return e.jsxs("section", {
      className: "unit",
      "aria-label": "운동 기록 앱 프로젝트 화면",
      children: [
        e.jsxs("div", {
          className: "between",
          children: [
            e.jsx("h3", { children: "운동 기록 앱 · 프로젝트 화면" }),
            e.jsx("span", { className: "af-badge ok", children: "전체 화면 해제됨" }),
          ],
        }),
        e.jsxs("div", {
          className: "pair",
          children: [
            e.jsx("span", { children: "이번 주에 끝낸 일" }),
            e.jsx("b", { children: "9개" }),
          ],
        }),
        e.jsxs("div", {
          className: "pair",
          children: [
            e.jsx("span", { children: "오늘 남은 한도" }),
            e.jsx("b", { children: "3,800원" }),
          ],
        }),
        e.jsxs("div", {
          className: "pair",
          children: [
            e.jsx("span", { children: "진행 중인 작업" }),
            e.jsx("b", { children: "어두운 화면 글자" }),
          ],
        }),
        e.jsx("div", {
          className: "bar",
          children: e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () => Z("factory"),
            children: "팩토리 뷰 다시 열기",
          }),
        }),
      ],
    });
  if (D === "pm-full-chat")
    return e.jsxs("section", {
      className: "unit",
      "aria-label": "프로젝트 PM 전체 채팅",
      children: [
        e.jsxs("div", {
          className: "between",
          children: [
            e.jsx("h3", { children: "PM 전체 채팅 · 운동 기록 앱" }),
            e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => Z("factory"),
              children: "팩토리 뷰로 돌아가기",
            }),
          ],
        }),
        e.jsxs("div", {
          className: "af-msg",
          children: [
            e.jsx("b", { children: "이전 대화 1 · 한결" }),
            e.jsx("p", { children: "이번 주 목표는 저장 실패 버그와 화면 대비 수정이에요." }),
          ],
        }),
        e.jsxs("div", {
          className: "af-msg",
          children: [
            e.jsx("b", { children: "이전 대화 2 · 한결" }),
            e.jsx("p", { children: "가상 기기에서 30회 저장 테스트를 먼저 통과했어요." }),
          ],
        }),
        e.jsxs("div", {
          className: "af-msg",
          children: [
            e.jsx("b", { children: "이전 대화 3 · 나" }),
            e.jsx("p", { children: "실제 기기 확인 전까지는 보수적으로 진행하자." }),
          ],
        }),
        re.map((ye) =>
          e.jsxs(
            "div",
            {
              className: `af-msg ${ye.who === "나" ? "mine" : ""}`,
              children: [e.jsx("b", { children: ye.who }), e.jsx("p", { children: ye.text })],
            },
            ye.id,
          ),
        ),
        e.jsxs("div", {
          className: "bar",
          children: [
            e.jsxs(NaraControls.Label, {
              className: "af-field",
              style: { flex: 1 },
              children: [
                e.jsx("span", { children: "메시지 입력" }),
                e.jsx(NaraControls.Input, {
                  type: "text",
                  value: Xe,
                  onChange: (ye) => Ge(ye.target.value),
                  placeholder: "PM 한결에게 메시지 보내기",
                }),
              ],
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => Ze(Xe, Ge),
              children: "보내기",
            }),
          ],
        }),
      ],
    });
  if (D === "session" && ce) {
    const ye = Le[ce] || { title: "세션 화면", lines: [] };
    return e.jsxs("section", {
      className: "unit",
      "aria-label": "에이전트 세션 화면",
      children: [
        e.jsxs("div", {
          className: "between",
          children: [
            e.jsx("h3", { children: ye.title }),
            e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => Z("factory"),
              children: "팩토리 뷰로 돌아가기",
            }),
          ],
        }),
        e.jsxs("span", { className: "af-badge info", children: ["세션 ID: ", ce] }),
        ye.lines.map((ot, dt) =>
          e.jsxs(
            "div",
            {
              className: `af-msg ${ot.who === "나" ? "mine" : ""}`,
              children: [e.jsx("b", { children: ot.who }), e.jsx("p", { children: ot.text })],
            },
            dt,
          ),
        ),
        e.jsxs("div", {
          className: "bar",
          children: [
            e.jsxs(NaraControls.Label, {
              className: "af-field",
              style: { flex: 1 },
              children: [
                e.jsx("span", { children: "세션 메시지" }),
                e.jsx(NaraControls.Input, {
                  type: "text",
                  value: De,
                  onChange: (ot) => Re(ot.target.value),
                  placeholder: "세션에 후속 질문 남기기",
                }),
              ],
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => {
                const ot = De.trim();
                ot &&
                  (bt((dt) => ({
                    ...dt,
                    [ce]: { ...ye, lines: [...ye.lines, { who: "나", text: ot }] },
                  })),
                  Re(""));
              },
              children: "전송",
            }),
          ],
        }),
      ],
    });
  }
  const Ie =
      At === "floor"
        ? z === "wide"
          ? "docked"
          : "overlay"
        : z === "wide"
          ? "column"
          : "sheet-bottom",
    Ce =
      Ie === "docked"
        ? "붙은 PM 채팅"
        : Ie === "overlay"
          ? "장면 위 PM 채팅"
          : Ie === "column"
            ? "PM 채팅 열"
            : "PM 채팅 아래 시트",
    Je = ["find", "plan", "build", "review", "pr"],
    be = ["찾기", "계획", "만들기", "검토", "PR"];
  return e.jsxs("section", {
    className: "unit",
    "aria-label": "팩토리 뷰",
    "data-fullscreen": N ? "true" : "false",
    style: N ? { borderColor: "var(--blue)", boxShadow: "var(--sh2)" } : void 0,
    children: [
      e.jsxs("div", {
        className: "between",
        children: [
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsx("h3", { children: "자동 개발 · 운동 기록 앱" }),
              N && e.jsx("span", { className: "af-badge info", children: "전체 화면" }),
            ],
          }),
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsxs("div", {
                className: "af-seg",
                role: "group",
                "aria-label": "보기 모드",
                onKeyDown: Mt,
                children: [
                  e.jsx(NaraControls.Button, {
                    ref: He,
                    type: "button",
                    "aria-pressed": At === "board",
                    onClick: () => Dt("board"),
                    children: "Board",
                  }),
                  e.jsx(NaraControls.Button, {
                    ref: Ee,
                    type: "button",
                    "aria-pressed": At === "floor",
                    onClick: () => Dt("floor"),
                    children: "Floor",
                  }),
                ],
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                "aria-pressed": N,
                onClick: () => T((ye) => !ye),
                children: N ? "Exit full screen" : "Full screen",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => {
                  T(!1), Z("project");
                },
                children: "Exit",
              }),
            ],
          }),
        ],
      }),
      e.jsxs("div", {
        className: "between",
        children: [
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsxs("div", {
                className: "af-seg",
                role: "group",
                "aria-label": "화면 폭 기준",
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "aria-pressed": z === "narrow",
                    onClick: () => w("narrow"),
                    children: "좁은 화면",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "aria-pressed": z === "wide",
                    onClick: () => w("wide"),
                    children: "넓은 화면",
                  }),
                ],
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                "aria-pressed": !y,
                onClick: () => {
                  const ye = !y;
                  g(ye),
                    !ye && h === "floor"
                      ? (x("board"), v("Factory floor needs WebGL; showing the board."))
                      : v("");
                },
                children: y ? "WebGL 끄기" : "WebGL 켜기",
              }),
            ],
          }),
          e.jsxs("small", { children: ["기억된 보기: ", j] }),
        ],
      }),
      S && e.jsx("div", { className: "af-note warn", role: "alert", children: S }),
      e.jsxs("div", {
        className: "af-fac-shell",
        children: [
          e.jsxs("div", {
            className: "af-fac-main",
            children: [
              At === "board"
                ? e.jsx("div", {
                    className: "af-board",
                    "aria-label": "자동 개발 보드",
                    children: ["find", "plan", "build"].map((ye) => {
                      const ot = ye === "find" ? "찾기" : ye === "plan" ? "계획" : "만들기",
                        dt = wy.filter((ct) => ct.stage === ye);
                      return e.jsxs(
                        "div",
                        {
                          className: "af-col",
                          children: [
                            e.jsxs("div", {
                              className: "between",
                              children: [
                                e.jsx("h4", { children: ot }),
                                e.jsx("span", { className: "af-badge", children: dt.length }),
                              ],
                            }),
                            dt.map((ct) =>
                              e.jsxs(
                                NaraControls.Button,
                                {
                                  type: "button",
                                  className: "af-col-card",
                                  onClick: () => U(ct.id),
                                  children: [
                                    e.jsx("b", { children: ct.title }),
                                    e.jsx("small", { children: ct.meta }),
                                  ],
                                },
                                ct.id,
                              ),
                            ),
                          ],
                        },
                        ye,
                      );
                    }),
                  })
                : e.jsxs("div", {
                    className: "unit",
                    style: { padding: 10 },
                    children: [
                      e.jsxs("div", {
                        className: "between",
                        children: [
                          e.jsx("div", {
                            className: "af-seg",
                            role: "tablist",
                            "aria-label": "층 선택",
                            children: it.map((ye, ot) =>
                              e.jsx(
                                NaraControls.Button,
                                {
                                  ref: (dt) => {
                                    lt.current[ye.id] = dt;
                                  },
                                  type: "button",
                                  role: "tab",
                                  "aria-selected": ft === ye.id,
                                  onClick: () => A(ye.id),
                                  onKeyDown: (dt) => ze(dt, ot),
                                  children: ye.label,
                                },
                                ye.id,
                              ),
                            ),
                          }),
                          e.jsxs("small", {
                            children: [
                              "현재 층: ",
                              (kt = it.find((ye) => ye.id === ft)) == null ? void 0 : kt.label,
                            ],
                          }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "af-floor-wrap",
                        children: [
                          z === "wide" &&
                            e.jsxs("aside", {
                              className: "af-drawer",
                              "aria-label": "승무원 서랍",
                              children: [
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  onClick: () => ee((ye) => !ye),
                                  "aria-expanded": Q,
                                  children: Q ? "Crew 접기" : `Crew ${vo.length}`,
                                }),
                                Q &&
                                  vo.map((ye) =>
                                    e.jsxs(
                                      NaraControls.Button,
                                      {
                                        type: "button",
                                        className: "af-drawer-row",
                                        onMouseEnter: () => J(ye.id),
                                        onFocus: () => J(ye.id),
                                        onClick: () => st(ye),
                                        children: [
                                          e.jsx(ju, { idx: ye.profileIdx, name: ye.name }),
                                          e.jsxs("span", {
                                            style: {
                                              display: "flex",
                                              flexDirection: "column",
                                              alignItems: "flex-start",
                                            },
                                            children: [
                                              e.jsx("b", {
                                                style: { fontSize: 12.5 },
                                                children: ye.name,
                                              }),
                                              e.jsxs("small", {
                                                children: [ye.role, " · ", ye.status],
                                              }),
                                            ],
                                          }),
                                        ],
                                      },
                                      ye.id,
                                    ),
                                  ),
                              ],
                            }),
                          e.jsxs("div", {
                            className: "af-floor-scene",
                            "aria-label": "팩토리 플로어 장면",
                            children: [
                              e.jsxs("div", {
                                className: "af-floor-grid",
                                style: { zoom: E },
                                children: [
                                  le &&
                                    e.jsxs("div", {
                                      className: "af-zone",
                                      children: [
                                        e.jsxs("div", {
                                          className: "af-zone-title",
                                          children: [
                                            e.jsx("span", { children: "Workshop" }),
                                            e.jsx("small", { children: "작업 구역" }),
                                          ],
                                        }),
                                        e.jsx("div", {
                                          className: "af-figure-row",
                                          children: at
                                            .filter(
                                              (ye) =>
                                                ye.kind === "crew" && ye.data.storey === "workshop",
                                            )
                                            .map((ye) => {
                                              const ot = at.indexOf(ye),
                                                dt = ye.data;
                                              return e.jsxs(
                                                NaraControls.Button,
                                                {
                                                  ref: (ct) => {
                                                    tt.current[ot] = ct;
                                                  },
                                                  type: "button",
                                                  className: "af-figure",
                                                  "aria-label": `인물 ${dt.name} (${dt.role})`,
                                                  "data-selected": W === dt.id ? "true" : "false",
                                                  onClick: () => st(dt),
                                                  onKeyDown: (ct) => It(ct, ot),
                                                  children: [
                                                    e.jsx(ju, {
                                                      idx: dt.profileIdx,
                                                      name: dt.name,
                                                    }),
                                                    e.jsx("b", {
                                                      style: { fontSize: 12 },
                                                      children: dt.name,
                                                    }),
                                                    e.jsx("small", { children: dt.status }),
                                                  ],
                                                },
                                                dt.id,
                                              );
                                            }),
                                        }),
                                        e.jsx("div", {
                                          className: "bar",
                                          children: at
                                            .filter((ye) => ye.kind === "crate")
                                            .map((ye) => {
                                              const ot = at.indexOf(ye),
                                                dt = ye.data;
                                              return e.jsx(
                                                NaraControls.Button,
                                                {
                                                  ref: (ct) => {
                                                    tt.current[ot] = ct;
                                                  },
                                                  type: "button",
                                                  className: "af-crate",
                                                  onFocus: () => X(dt.id),
                                                  onClick: () => {
                                                    X(dt.id), q(null);
                                                  },
                                                  onKeyDown: (ct) => It(ct, ot),
                                                  children: dt.label,
                                                },
                                                dt.id,
                                              );
                                            }),
                                        }),
                                      ],
                                    }),
                                  me &&
                                    e.jsxs("div", {
                                      className: "af-zone",
                                      children: [
                                        e.jsxs("div", {
                                          className: "af-zone-title",
                                          children: [
                                            e.jsx("span", { children: "Lookout" }),
                                            e.jsx("small", { children: "정찰 · 조율" }),
                                          ],
                                        }),
                                        e.jsx("div", {
                                          className: "af-figure-row",
                                          children: at
                                            .filter(
                                              (ye) =>
                                                ye.kind === "crew" && ye.data.storey === "lookout",
                                            )
                                            .map((ye) => {
                                              const ot = at.indexOf(ye),
                                                dt = ye.data;
                                              return e.jsxs(
                                                NaraControls.Button,
                                                {
                                                  ref: (ct) => {
                                                    tt.current[ot] = ct;
                                                  },
                                                  type: "button",
                                                  className: "af-figure",
                                                  "aria-label": `인물 ${dt.name} (${dt.role})`,
                                                  "data-selected": W === dt.id ? "true" : "false",
                                                  onClick: () => st(dt),
                                                  onKeyDown: (ct) => It(ct, ot),
                                                  children: [
                                                    e.jsx(ju, {
                                                      idx: dt.profileIdx,
                                                      name: dt.name,
                                                    }),
                                                    e.jsx("b", {
                                                      style: { fontSize: 12 },
                                                      children: dt.name,
                                                    }),
                                                    e.jsx("small", { children: dt.status }),
                                                  ],
                                                },
                                                dt.id,
                                              );
                                            }),
                                        }),
                                      ],
                                    }),
                                ],
                              }),
                              e.jsxs("div", {
                                className: "af-floor-foot",
                                children: [
                                  e.jsx("small", { "data-testid": "fit-readout", children: E === 1 ? "전체 맞춤됨 (100%)" : "확대됨 (" + Math.round(E * 100) + "%)" }),
                                  e.jsxs("div", {
                                    className: "bar",
                                    children: [
                                      z === "narrow" &&
                                        e.jsx(NaraControls.Button, {
                                          type: "button",
                                          onClick: () => Y(!0),
                                          children: `Crew ${vo.length}`,
                                        }),
                                      e.jsx(NaraControls.Button, {
                                        type: "button",
                                        onClick: () => {
                                          L(1),
                                            jt("작업장 전체를 화면에 맞췄어요.");
                                        },
                                        children: "Fit",
                                      }),
                                    ],
                                  }),
                                ],
                              }),
                            ],
                          }),
                        ],
                      }),
                      B &&
                        z === "narrow" &&
                        e.jsxs(NaraControls.DialogPanel, {
                          className: "af-sheet",
                          role: "dialog",
                          "aria-label": "승무원 목록 시트",
                          children: [
                            e.jsxs("div", {
                              className: "between",
                              children: [
                                e.jsxs("h4", { children: ["승무원 목록 (", vo.length, ")"] }),
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  onClick: () => Y(!1),
                                  children: "닫기",
                                }),
                              ],
                            }),
                            vo.map((ye) =>
                              e.jsxs(
                                NaraControls.Button,
                                {
                                  type: "button",
                                  className: "af-drawer-row",
                                  onClick: () => {
                                    Y(!1), st(ye);
                                  },
                                  children: [
                                    e.jsx(ju, { idx: ye.profileIdx, name: ye.name }),
                                    e.jsxs("span", {
                                      style: {
                                        display: "flex",
                                        flexDirection: "column",
                                        alignItems: "flex-start",
                                      },
                                      children: [
                                        e.jsx("b", { children: ye.name }),
                                        e.jsxs("small", { children: [ye.role, " · ", ye.status] }),
                                      ],
                                    }),
                                  ],
                                },
                                ye.id,
                              ),
                            ),
                          ],
                        }),
                      St &&
                        e.jsxs("div", {
                          className: "af-sheet",
                          "aria-label": "인물 카드",
                          children: [
                            e.jsxs("div", {
                              className: "between",
                              children: [
                                e.jsxs("div", {
                                  className: "bar",
                                  children: [
                                    e.jsx(ju, { idx: St.profileIdx, name: St.name }),
                                    e.jsxs("div", {
                                      children: [
                                        e.jsxs("h4", { children: [St.name, " · ", St.role] }),
                                        e.jsx("small", { children: St.note }),
                                      ],
                                    }),
                                  ],
                                }),
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  onClick: () => {
                                    q(null), J(null);
                                  },
                                  children: "닫기",
                                }),
                              ],
                            }),
                            e.jsxs("div", {
                              className: "bar",
                              children: [
                                e.jsx("span", { className: "af-badge", children: St.status }),
                                St.sessionId &&
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    className: "primary",
                                    onClick: () => {
                                      O(St.sessionId), Z("session");
                                    },
                                    children: "Open session",
                                  }),
                              ],
                            }),
                          ],
                        }),
                      Et &&
                        e.jsxs("div", {
                          className: "af-sheet",
                          "aria-label": "수리 구역 카드",
                          children: [
                            e.jsxs("div", {
                              className: "between",
                              children: [
                                e.jsxs("h4", { children: ["수리 구역 · ", Et.title] }),
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  onClick: () => X(null),
                                  children: "닫기",
                                }),
                              ],
                            }),
                            e.jsx("p", { children: Et.cause }),
                            e.jsxs("div", {
                              className: "pair",
                              children: [
                                e.jsx("span", { children: "재시도 횟수" }),
                                e.jsxs("b", { children: [Et.retries, "회"] }),
                              ],
                            }),
                            e.jsx("div", {
                              className: "bar",
                              children: e.jsx(NaraControls.Button, {
                                type: "button",
                                onClick: () => {
                                  U(Et.itemId), X(null);
                                },
                                children: "관련 항목 열기",
                              }),
                            }),
                          ],
                        }),
                    ],
                  }),
              pt &&
                e.jsxs("div", {
                  className: "af-sheet",
                  role: "region",
                  "aria-label": "항목 옆 시트",
                  children: [
                    e.jsxs("div", {
                      className: "between",
                      children: [
                        e.jsx("h4", { children: pt.title }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => U(null),
                          children: "시트 닫기",
                        }),
                      ],
                    }),
                    e.jsx("div", {
                      className: "af-progress",
                      "aria-hidden": "true",
                      children: Je.map((ye, ot) => {
                        const dt = Je.indexOf(pt.stage);
                        return e.jsx(
                          "i",
                          { className: ot < dt ? "done" : ot === dt ? "now" : "" },
                          ye,
                        );
                      }),
                    }),
                    e.jsx("small", { children: be.join(" · ") }),
                    e.jsxs("div", {
                      className: "pair",
                      children: [
                        e.jsx("span", { children: "걸린 시간" }),
                        e.jsx("b", { children: pt.duration }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "pair",
                      children: [
                        e.jsx("span", { children: "쓴 돈" }),
                        e.jsx("b", { children: pt.cost }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "pair",
                      children: [
                        e.jsx("span", { children: "PR" }),
                        e.jsx("b", { children: pt.pr }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "pair",
                      children: [
                        e.jsx("span", { children: "일 종류" }),
                        e.jsx("b", { children: pt.kind }),
                      ],
                    }),
                    e.jsx("div", {
                      className: "bar",
                      children:
                        pt.sessionId &&
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          onClick: () => {
                            O(pt.sessionId), Z("session");
                          },
                          children: "Open session",
                        }),
                    }),
                  ],
                }),
              !F &&
                z === "narrow" &&
                e.jsx("div", {
                  className: "bar",
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary af-chat-fab",
                    onClick: () => de(!0),
                    children: "PM chat",
                  }),
                }),
            ],
          }),
          !F &&
            z === "wide" &&
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "af-chat-rail",
              "aria-label": "PM chat 세로 띠",
              onClick: () => de(!0),
              children: "PM chat",
            }),
          F &&
            e.jsxs("aside", {
              className: "af-chat-panel",
              "aria-label": Ce,
              "data-placement": Ie,
              children: [
                e.jsxs("div", {
                  className: "between",
                  children: [
                    e.jsx("h4", { children: Ce }),
                    e.jsxs("div", {
                      className: "bar",
                      children: [
                        At === "floor" &&
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "aria-label": "Fold the PM chat",
                            title: "Fold the PM chat",
                            onClick: () => de(!1),
                            children: "-",
                          }),
                        At === "board" &&
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => de(!1),
                            children: "닫기",
                          }),
                      ],
                    }),
                  ],
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  onClick: () => Z("pm-full-chat"),
                  children: "3 earlier turns in the full chat",
                }),
                re.map((ye) =>
                  e.jsxs(
                    "div",
                    {
                      className: `af-msg ${ye.who === "나" ? "mine" : ""}`,
                      children: [
                        e.jsx("small", { children: ye.who }),
                        e.jsx("p", { children: ye.text }),
                      ],
                    },
                    ye.id,
                  ),
                ),
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsxs(NaraControls.Label, {
                      className: "af-field",
                      style: { flex: 1 },
                      children: [
                        e.jsx("span", { className: "af-sr", children: "PM 채팅 입력" }),
                        e.jsx(NaraControls.Input, {
                          ref: Me,
                          type: "text",
                          value: Be,
                          onChange: (ye) => Ke(ye.target.value),
                          placeholder: "PM에게 말 걸기",
                        }),
                      ],
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => Ze(Be, Ke),
                      children: "보내기",
                    }),
                  ],
                }),
              ],
            }),
        ],
      }),
      Pe && e.jsx("p", { children: e.jsx("small", { children: Pe }) }),
    ],
  });
}
function JM({ line: l }) {
  const i = React.useMemo(() => ac.filter((Y) => Y.kind === "image"), []),
    [r, c] = React.useState("grid"),
    [u, d] = React.useState(!1),
    [h, x] = React.useState(l === 935 ? "art-root-cause" : null),
    [j, p] = React.useState("preview"),
    [y, g] = React.useState(""),
    [S, v] = React.useState(""),
    [k, A] = React.useState(""),
    [z, w] = React.useState(l === 700 || l === 941),
    [N, T] = React.useState(0),
    [D, Z] = React.useState(100),
    H = React.useRef(null),
    U = React.useRef({}),
    W = React.useRef(null),
    q = u ? [i[0]] : i,
    oe = q[N % q.length] || i[0],
    J = ac.find((Y) => Y.id === h) || null;
  React.useEffect(() => {
    var Q;
    if (!z) return;
    (Q = H.current) == null || Q.focus();
    const Y = setTimeout(() => {
      var ee;
      return (ee = H.current) == null ? void 0 : ee.focus();
    }, 0);
    return () => clearTimeout(Y);
  }, [z]);
  const se = (Y, Q) => {
      const ee = q.findIndex((ce) => ce.id === Y);
      (W.current = Q || U.current[Y] || null), T(ee >= 0 ? ee : 0), Z(100), A(""), w(!0);
    },
    X = () => {
      var Q;
      const Y = W.current || U.current[(Q = q[0]) == null ? void 0 : Q.id] || U.current[oe.id];
      w(!1), Y && setTimeout(() => Y.focus(), 0);
    },
    F = (Y) => {
      QM(Y.name, Y.content || `${Y.name} (${Y.size})`), v(`내려받기 시작됨: ${Y.name} (${Y.size})`);
    },
    de = React.useMemo(() => {
      if (!J || !J.content || !y.trim()) return 0;
      const Y = y.trim().toLowerCase();
      return J.content.toLowerCase().split(Y).length - 1;
    }, [J, y]),
    B = (Y) => {
      Y.key === "Escape" && (Y.preventDefault(), X()),
        q.length > 1 &&
          Y.key === "ArrowRight" &&
          (Y.preventDefault(), T((Q) => (Q + 1) % q.length), Z(100)),
        q.length > 1 &&
          Y.key === "ArrowLeft" &&
          (Y.preventDefault(), T((Q) => (Q - 1 + q.length) % q.length), Z(100));
    };
  return e.jsxs("section", {
    className: "unit",
    "aria-label": "공유 산출물과 자료",
    "data-lightbox": z ? "open" : "closed",
    style: z ? { position: "relative", minHeight: 380 } : void 0,
    children: [
      e.jsxs("div", {
        className: "between",
        children: [
          e.jsx("h3", { children: "공유 산출물 · 자료" }),
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsxs("div", {
                className: "af-seg",
                role: "group",
                "aria-label": "자료 보기 방식",
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "aria-pressed": r === "grid",
                    onClick: () => c("grid"),
                    children: "격자",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "aria-pressed": r === "list",
                    onClick: () => c("list"),
                    children: "목록",
                  }),
                ],
              }),
              e.jsxs(NaraControls.Label, {
                className: "af-check",
                children: [
                  e.jsx(NaraControls.Input, {
                    type: "checkbox",
                    checked: u,
                    onChange: (Y) => {
                      d(Y.target.checked), T(0);
                    },
                  }),
                  e.jsx("span", { children: "한 장만 보기" }),
                ],
              }),
            ],
          }),
        ],
      }),
      e.jsxs("div", {
        className: "unit",
        "aria-label": "대화 공유 산출물",
        children: [
          e.jsx("small", { children: "안나가 공유한 산출물 알림" }),
          e.jsx("div", {
            className: "af-art-grid",
            children: q.map((Y) =>
              e.jsxs(
                NaraControls.Button,
                {
                  ref: (Q) => {
                    U.current[Y.id] = Q;
                  },
                  type: "button",
                  className: "af-art-tile",
                  "aria-label": `썸네일 ${Y.name}`,
                  onClick: (Q) => se(Y.id, Q.currentTarget),
                  children: [
                    e.jsx("span", {
                      className: "af-art-thumb",
                      children: e.jsx(gp, { variant: Y.variant, label: Y.name }),
                    }),
                    e.jsx("b", { style: { fontSize: 12.5 }, children: Y.name }),
                    e.jsxs("small", { children: [Y.mime, " · ", Y.size] }),
                  ],
                },
                Y.id,
              ),
            ),
          }),
          e.jsxs(NaraControls.Button, {
            type: "button",
            className: "af-art-row",
            onClick: () => F(ac[4]),
            children: [
              e.jsxs("span", {
                children: [
                  e.jsx("b", { children: ac[4].name }),
                  e.jsxs("small", {
                    style: { display: "block" },
                    children: [ac[4].mime, " · ", ac[4].size, " · 내려받기"],
                  }),
                ],
              }),
              e.jsx("span", { className: "af-badge", children: "내려받기" }),
            ],
          }),
        ],
      }),
      e.jsxs("div", {
        className: "unit",
        "aria-label": "자료 목록",
        children: [
          e.jsxs("div", {
            className: "between",
            children: [
              e.jsxs("h4", { children: ["자료 목록 (", ac.length, ")"] }),
              e.jsx("small", { children: r === "grid" ? "격자 보기" : "목록 보기" }),
            ],
          }),
          r === "grid"
            ? e.jsx("div", {
                className: "af-art-grid",
                children: ac.map((Y) =>
                  e.jsxs(
                    NaraControls.Button,
                    {
                      type: "button",
                      className: "af-art-tile",
                      "aria-pressed": h === Y.id,
                      onClick: () => {
                        x(Y.id), p("preview");
                      },
                      children: [
                        e.jsx("b", { style: { fontSize: 12.5 }, children: Y.name }),
                        e.jsxs("small", { children: [Y.mime, " · ", Y.size] }),
                      ],
                    },
                    Y.id,
                  ),
                ),
              })
            : e.jsx("div", {
                style: { display: "flex", flexDirection: "column", gap: 6 },
                children: ac.map((Y) =>
                  e.jsxs(
                    NaraControls.Button,
                    {
                      type: "button",
                      className: "af-art-row",
                      "aria-pressed": h === Y.id,
                      onClick: () => {
                        x(Y.id), p("preview");
                      },
                      children: [
                        e.jsxs("span", {
                          children: [
                            e.jsx("b", { children: Y.name }),
                            e.jsx("small", { style: { display: "block" }, children: Y.path }),
                          ],
                        }),
                        e.jsx("small", { children: Y.at }),
                      ],
                    },
                    Y.id,
                  ),
                ),
              }),
        ],
      }),
      J &&
        e.jsxs("div", {
          className: "unit",
          role: "region",
          "aria-label": "파일 보기",
          children: [
            e.jsxs("div", {
              className: "between",
              children: [
                e.jsxs("div", {
                  children: [
                    e.jsx("h4", { children: J.name }),
                    e.jsxs("small", { children: [J.path, " · ", J.size, " · ", J.at] }),
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsxs("div", {
                      className: "af-seg",
                      role: "group",
                      "aria-label": "파일 표시 방식",
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "aria-pressed": j === "preview",
                          onClick: () => p("preview"),
                          children: "미리보기",
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "aria-pressed": j === "source",
                          onClick: () => p("source"),
                          children: "원문",
                        }),
                      ],
                    }),
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => F(J), children: "내려받기" }),
                    J.kind === "image"
                      ? e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          onClick: (Y) => se(J.id, Y.currentTarget),
                          children: "이미지 확대",
                        })
                      : e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: (Y) => se(i[0].id, Y.currentTarget),
                          children: "이미지 확대",
                        }),
                  ],
                }),
              ],
            }),
            J.kind === "markdown" &&
              e.jsxs("div", {
                className: "bar",
                children: [
                  e.jsxs(NaraControls.Label, {
                    className: "af-field",
                    style: { flex: 1 },
                    children: [
                      e.jsx("span", { children: "찾기" }),
                      e.jsx(NaraControls.Input, {
                        type: "search",
                        value: y,
                        onChange: (Y) => g(Y.target.value),
                        placeholder: "파일 안에서 단어 찾기 (예: 저장, 30번)",
                      }),
                    ],
                  }),
                  e.jsx("small", { children: y.trim() ? `${de}건 일치` : "검색어 없음" }),
                ],
              }),
            J.kind === "image"
              ? j === "preview"
                ? e.jsx("div", {
                    className: "af-stage",
                    children: e.jsx("div", {
                      className: "af-stage-inner",
                      children: e.jsx(gp, { variant: J.variant, label: J.name }),
                    }),
                  })
                : e.jsx("pre", {
                    className: "af-pre",
                    children: `파일: ${J.path}
형식: ${J.mime}
크기: ${J.size}
설명: ${J.caption}`,
                  })
              : J.kind === "markdown"
                ? j === "preview"
                  ? e.jsx("div", {
                      className: "af-note",
                      children: (J.content || "")
                        .split(`
`)
                        .map((Y, Q) =>
                          e.jsx(
                            "p",
                            {
                              style: { minHeight: Y ? "auto" : 8 },
                              children: My(Y.replace(/^# /, ""), y),
                            },
                            Q,
                          ),
                        ),
                    })
                  : e.jsx("pre", { className: "af-pre", children: My(J.content || "", y) })
                : e.jsx("div", {
                    className: "af-note",
                    children: e.jsx("p", { children: J.caption }),
                  }),
          ],
        }),
      S && e.jsx("div", { className: "af-note ok", role: "status", children: S }),
      z &&
        e.jsx("div", {
          className: "af-backdrop",
          role: "presentation",
          onClick: (Y) => {
            Y.target === Y.currentTarget && X();
          },
          children: e.jsxs(NaraControls.DialogPanel, {
            className: "af-lightbox",
            role: "dialog",
            "aria-modal": "true",
            "aria-label": "이미지 뷰어",
            onKeyDown: B,
            children: [
              e.jsxs("div", {
                className: "between",
                children: [
                  e.jsxs("div", {
                    children: [
                      e.jsx("h4", { children: oe.name }),
                      e.jsx("small", {
                        children: `${(N % q.length) + 1} / ${q.length} · 배율 ${D}%`,
                      }),
                    ],
                  }),
                  e.jsx(NaraControls.Button, {
                    ref: H,
                    autoFocus: !0,
                    type: "button",
                    onClick: X,
                    children: "닫기",
                  }),
                ],
              }),
              e.jsx("div", {
                className: "af-stage",
                "data-testid": "media-stage",
                children: e.jsx("div", {
                  className: "af-stage-inner",
                  style: { transform: `scale(${D / 100})` },
                  children: e.jsx(gp, { variant: oe.variant, label: oe.name }),
                }),
              }),
              e.jsxs("div", {
                className: "between",
                children: [
                  e.jsx("div", {
                    className: "bar",
                    children:
                      q.length > 1 &&
                      e.jsxs(e.Fragment, {
                        children: [
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => {
                              T((Y) => (Y - 1 + q.length) % q.length), Z(100);
                            },
                            children: "이전",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => {
                              T((Y) => (Y + 1) % q.length), Z(100);
                            },
                            children: "다음",
                          }),
                        ],
                      }),
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => Z((Y) => Math.max(50, Y - 25)),
                        children: "축소",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => Z(100),
                        children: "원래 크기",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => Z((Y) => Math.min(200, Y + 25)),
                        children: "확대",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => A(`공유 준비됨: ${oe.name}`),
                        children: "공유",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: () => F(oe),
                        children: "다운로드",
                      }),
                    ],
                  }),
                ],
              }),
              k && e.jsx("div", { className: "af-note ok", role: "status", children: k }),
            ],
          }),
        }),
    ],
  });
}
function qM({ line: l }) {
  var Xe;
  const i = React.useId(),
    [r, c] = React.useState(l === 770 ? "recipes" : "overview"),
    [u, d] = React.useState(!1),
    [h, x] = React.useState("오늘 15:30"),
    [j, p] = React.useState(!0),
    [y, g] = React.useState(!1),
    [S, v] = React.useState(l === 768 || l === 769 ? "command" : l === 770 ? "import" : null),
    [k, A] = React.useState(l === 769 ? "run daily-report" : ""),
    [z, w] = React.useState(""),
    [N, T] = React.useState(""),
    [D, Z] = React.useState(
      l === 769 ? { cmd: "run daily-report", verb: "run", sha: "", note: "" } : null,
    ),
    [H, U] = React.useState(!1),
    [W, q] = React.useState(""),
    [oe, J] = React.useState(UM),
    [se, X] = React.useState(""),
    [F, de] = React.useState(!1),
    [B, Y] = React.useState(null),
    Q = React.useMemo(() => {
      const Ge = se.trim();
      if (!Ge) return { state: "empty", data: null, error: "", conflict: !1 };
      try {
        const De = JSON.parse(Ge);
        if (!De || typeof De != "object" || !De.id || !De.name)
          return { state: "error", data: null, error: "id와 name 필드가 필요해요.", conflict: !1 };
        const Re = oe.some((Le) => Le.id === De.id);
        return { state: "ok", data: De, error: "", conflict: Re };
      } catch (De) {
        return { state: "error", data: null, error: `JSON 파싱 오류: ${De.message}`, conflict: !1 };
      }
    }, [se, oe]),
    ee = k.trim(),
    ce = ((Xe = ee.split(/\s+/)[0]) == null ? void 0 : Xe.toLowerCase()) || "",
    O = ce === "approve",
    ne = D && D.verb === "approve" && D.sha.trim() !== Vh,
    ie = React.useRef(null),
    E = React.useRef(null);
  React.useEffect(
    () => () => {
      ie.current && clearTimeout(ie.current), E.current && clearTimeout(E.current);
    },
    [],
  );
  const L = () => {
      u ||
        (d(!0),
        ie.current && clearTimeout(ie.current),
        (ie.current = setTimeout(() => {
          d(!1), x("방금 갱신됨"), (ie.current = null);
        }, 700)));
    },
    re = () => {
      if (ee) {
        if (["recipes", "status", "vault"].includes(ce)) {
          const Ge =
            ce === "recipes"
              ? `레시피 ${oe.length}개: ${oe.map((De) => De.id).join(", ")}`
              : ce === "status"
                ? "스튜디오 상태: 정상 · 대기 작업 0건"
                : "금고 상태: 잠김 해제 안 됨 · 키 3개 보관 중";
          Z(null), q(Ge);
          return;
        }
        if (["create", "run", "approve"].includes(ce)) {
          Z({ cmd: ee, verb: ce, sha: z, note: N }), q("");
          return;
        }
        Z(null), q(`알 수 없는 명령: ${ce} (recipes, status, vault, create, run, approve)`);
      }
    },
    pe = () => {
      if (!D || ne || H) return;
      U(!0);
      const Ge = D;
      E.current && clearTimeout(E.current),
        (E.current = setTimeout(() => {
          U(!1),
            Z(null),
            q(`명령 실행 완료: ${Ge.cmd}${Ge.note ? ` · 메모: ${Ge.note}` : ""}`),
            (E.current = null);
        }, 600));
    },
    Be = async (Ge) => {
      var Re;
      const De = (Re = Ge.target.files) == null ? void 0 : Re[0];
      if (De)
        try {
          const Le = await De.text();
          X(Le), de(!1), Y(null);
        } catch {
          Y({ tone: "err", text: "파일을 읽지 못했어요." });
        }
    },
    Ke = () => {
      if (Q.state !== "ok" || y || (Q.conflict && !F)) return;
      const Ge = Q.data;
      J((De) =>
        De.some((Le) => Le.id === Ge.id)
          ? De.map((Le) => (Le.id === Ge.id ? { ...Le, ...Ge, updatedAt: "방금 덮어씀" } : Le))
          : [...De, { ...Ge, schedule: Ge.schedule || "수동 실행", updatedAt: "방금 가져옴" }],
      ),
        Y({
          tone: "ok",
          text: Q.conflict
            ? `기존 레시피를 덮어썼어요: ${Ge.name} (${Ge.id})`
            : `새 레시피를 가져왔어요: ${Ge.name} (${Ge.id})`,
        });
    };
  return e.jsxs("section", {
    className: "unit",
    "aria-label": "스튜디오 화면",
    children: [
      e.jsxs("div", {
        className: "between",
        children: [
          e.jsxs("div", {
            children: [
              e.jsx("h3", { children: "스튜디오" }),
              e.jsxs("small", { children: ["마지막 동기화: ", h] }),
            ],
          }),
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                disabled: u,
                onClick: L,
                children: u ? "불러오는 중…" : "새로고침",
              }),
              e.jsx(NaraControls.Button, { type: "button", onClick: () => v("backup"), children: "백업" }),
              e.jsx(NaraControls.Button, {
                type: "button",
                disabled: !j,
                onClick: () => v("command"),
                children: "봇 명령",
              }),
              r === "recipes" &&
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => v("import"),
                  children: "레시피 가져오기",
                }),
            ],
          }),
        ],
      }),
      e.jsxs("div", {
        className: "between",
        children: [
          e.jsxs("div", {
            className: "af-seg",
            role: "tablist",
            "aria-label": "스튜디오 탭",
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                role: "tab",
                "aria-selected": r === "overview",
                onClick: () => c("overview"),
                children: "개요",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                role: "tab",
                "aria-selected": r === "recipes",
                onClick: () => c("recipes"),
                children: "레시피",
              }),
            ],
          }),
          e.jsxs(NaraControls.Label, {
            className: "af-check",
            children: [
              e.jsx(NaraControls.Input, {
                type: "checkbox",
                checked: j,
                onChange: (Ge) => {
                  p(Ge.target.checked), !Ge.target.checked && S === "command" && v(null);
                },
              }),
              e.jsx("span", { children: "봇 명령 기능 사용" }),
            ],
          }),
        ],
      }),
      r === "overview"
        ? e.jsxs("div", {
            className: "unit",
            children: [
              e.jsxs("div", {
                className: "pair",
                children: [
                  e.jsx("span", { children: "등록된 레시피" }),
                  e.jsxs("b", { children: [oe.length, "개"] }),
                ],
              }),
              e.jsxs("div", {
                className: "pair",
                children: [
                  e.jsx("span", { children: "최근 백업" }),
                  e.jsx("b", { children: "오늘 03:00 (로컬)" }),
                ],
              }),
              e.jsxs("div", {
                className: "pair",
                children: [
                  e.jsx("span", { children: "봇 명령 권한" }),
                  e.jsx("b", { children: j ? "사용 가능" : "비활성" }),
                ],
              }),
            ],
          })
        : e.jsxs("div", {
            className: "unit",
            children: [
              e.jsx("h4", { children: "레시피 목록" }),
              oe.map((Ge) =>
                e.jsxs(
                  "div",
                  {
                    className: "pair",
                    children: [
                      e.jsxs("span", {
                        children: [
                          Ge.name,
                          " ",
                          e.jsx("span", { className: "af-code", children: Ge.id }),
                        ],
                      }),
                      e.jsxs("b", { children: [Ge.schedule, " · ", Ge.updatedAt] }),
                    ],
                  },
                  Ge.id,
                ),
              ),
            ],
          }),
      S === "backup" &&
        e.jsxs(NaraControls.DialogPanel, {
          className: "af-modal-card",
          role: "dialog",
          "aria-label": "백업 대화상자",
          children: [
            e.jsxs("div", {
              className: "between",
              children: [
                e.jsx("h4", { children: "백업" }),
                e.jsx(NaraControls.Button, { type: "button", onClick: () => v(null), children: "닫기" }),
              ],
            }),
            e.jsx("p", {
              children: e.jsxs("small", {
                children: [
                  "현재 스튜디오 설정과 레시피 ",
                  oe.length,
                  "개를 로컬 스냅샷으로 저장해요.",
                ],
              }),
            }),
            e.jsx("div", {
              className: "bar",
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  x("백업 완료됨"), v(null);
                },
                children: "백업 만들기",
              }),
            }),
          ],
        }),
      S === "command" &&
        j &&
        e.jsxs(NaraControls.DialogPanel, {
          className: "af-modal-card",
          role: "dialog",
          "aria-label": "봇 명령 대화상자",
          children: [
            e.jsxs("div", {
              className: "between",
              children: [
                e.jsx("h4", { children: "봇 명령" }),
                e.jsx(NaraControls.Button, { type: "button", onClick: () => v(null), children: "닫기" }),
              ],
            }),
            e.jsx("div", {
              className: "bar",
              children: [
                "recipes",
                "status",
                "vault",
                "create report",
                "run daily-report",
                "approve deploy-1",
              ].map((Ge) =>
                e.jsx(
                  NaraControls.Button,
                  {
                    type: "button",
                    onClick: () => {
                      A(Ge), Z(null), q("");
                    },
                    children: Ge,
                  },
                  Ge,
                ),
              ),
            }),
            e.jsxs(NaraControls.Label, {
              className: "af-field",
              children: [
                e.jsx("span", { children: "명령어" }),
                e.jsx(NaraControls.Input, {
                  type: "text",
                  value: k,
                  onChange: (Ge) => {
                    A(Ge.target.value), Z(null);
                  },
                  placeholder: "recipes, status, vault, create, run, approve",
                }),
              ],
            }),
            O &&
              e.jsxs(e.Fragment, {
                children: [
                  e.jsxs(NaraControls.Label, {
                    className: "af-field",
                    children: [
                      e.jsx("span", { children: "해시 (SHA)" }),
                      e.jsx(NaraControls.Input, {
                        type: "text",
                        value: z,
                        onChange: (Ge) => w(Ge.target.value),
                        placeholder: `기대 해시: ${Vh}`,
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    className: "af-field",
                    children: [
                      e.jsx("span", { children: "메모" }),
                      e.jsx(NaraControls.Input, {
                        type: "text",
                        value: N,
                        onChange: (Ge) => T(Ge.target.value),
                        placeholder: "승인 사유를 짧게 적으세요",
                      }),
                    ],
                  }),
                ],
              }),
            e.jsx("div", {
              className: "bar",
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                disabled: !ee,
                onClick: re,
                children: "실행",
              }),
            }),
            D &&
              e.jsxs("div", {
                className: "unit",
                role: "region",
                "aria-label": "봇 명령 확인 패널",
                children: [
                  e.jsx("h4", { children: "명령 실행 확인" }),
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "실행할 명령" }),
                      e.jsx("b", { className: "af-code", children: D.cmd }),
                    ],
                  }),
                  D.verb === "approve" &&
                    e.jsxs("div", {
                      className: "pair",
                      children: [
                        e.jsx("span", { children: "해시 확인" }),
                        e.jsxs("b", { children: [D.sha || "(없음)", " / 기대 ", Vh] }),
                      ],
                    }),
                  ne &&
                    e.jsxs("div", {
                      className: "af-note err",
                      role: "alert",
                      children: [
                        "해시 불일치: 입력값과 기대 해시(",
                        Vh,
                        ")가 달라 확인을 누를 수 없어요.",
                      ],
                    }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        disabled: H,
                        onClick: () => Z(null),
                        children: "취소",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        disabled: H || ne,
                        onClick: pe,
                        children: H ? "실행 중…" : "확인",
                      }),
                    ],
                  }),
                ],
              }),
            W && e.jsx("div", { className: "af-note ok", role: "status", children: W }),
          ],
        }),
      S === "import" &&
        e.jsxs(NaraControls.DialogPanel, {
          className: "af-modal-card",
          role: "dialog",
          "aria-label": "레시피 가져오기 대화상자",
          children: [
            e.jsxs("div", {
              className: "between",
              children: [
                e.jsx("h4", { children: "레시피 가져오기" }),
                e.jsx(NaraControls.Button, { type: "button", onClick: () => v(null), children: "닫기" }),
              ],
            }),
            e.jsxs(NaraControls.Label, {
              className: "af-check",
              children: [
                e.jsx(NaraControls.Input, {
                  type: "checkbox",
                  checked: y,
                  onChange: (Ge) => g(Ge.target.checked),
                }),
                e.jsx("span", { children: "읽기 전용 모드" }),
              ],
            }),
            e.jsxs("div", {
              className: "bar",
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  disabled: y,
                  onClick: () => {
                    X(
                      JSON.stringify(
                        { id: "rcp-morning-brief", name: "아침 요약 v2", schedule: "매일 08:00" },
                        null,
                        2,
                      ),
                    ),
                      de(!1),
                      Y(null);
                  },
                  children: "충돌 예시 채우기",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  disabled: y,
                  onClick: () => {
                    X(
                      JSON.stringify(
                        { id: "rcp-weekly-digest", name: "주간 정리", schedule: "매주 월 09:00" },
                        null,
                        2,
                      ),
                    ),
                      de(!1),
                      Y(null);
                  },
                  children: "새 레시피 예시 채우기",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  disabled: y,
                  onClick: () => {
                    X("{ invalid json"), Y(null);
                  },
                  children: "오류 예시 채우기",
                }),
              ],
            }),
            e.jsxs(NaraControls.Label, {
              className: "af-field",
              htmlFor: i,
              children: [
                e.jsx("span", { children: "레시피 JSON 파일" }),
                e.jsx(NaraControls.Input, {
                  id: i,
                  type: "file",
                  accept: ".json,application/json",
                  disabled: y,
                  onChange: Be,
                }),
              ],
            }),
            e.jsxs(NaraControls.Label, {
              className: "af-field",
              children: [
                e.jsx("span", { children: "JSON 직접 붙여넣기" }),
                e.jsx(NaraControls.Multiline, {
                  disabled: y,
                  value: se,
                  onChange: (Ge) => {
                    X(Ge.target.value), de(!1), Y(null);
                  },
                  placeholder:
                    '{"id":"rcp-weekly-digest","name":"주간 정리","schedule":"매주 월 09:00"}',
                }),
              ],
            }),
            Q.state === "error" &&
              e.jsx("div", { className: "af-note err", role: "alert", children: Q.error }),
            Q.state === "ok" &&
              e.jsxs("div", {
                className: "unit",
                "aria-label": "레시피 미리보기",
                children: [
                  e.jsx("h4", { children: "미리보기" }),
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "ID" }),
                      e.jsx("b", { className: "af-code", children: Q.data.id }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "이름" }),
                      e.jsx("b", { children: Q.data.name }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "일정" }),
                      e.jsx("b", { children: Q.data.schedule || "수동 실행" }),
                    ],
                  }),
                  Q.conflict &&
                    e.jsx("div", {
                      className: "af-note warn",
                      children:
                        "같은 ID의 레시피가 이미 있어요. 덮어쓰기를 체크해야 가져올 수 있어요.",
                    }),
                ],
              }),
            Q.state === "ok" &&
              Q.conflict &&
              e.jsxs(NaraControls.Label, {
                className: "af-check",
                children: [
                  e.jsx(NaraControls.Input, {
                    type: "checkbox",
                    checked: F,
                    disabled: y,
                    onChange: (Ge) => de(Ge.target.checked),
                  }),
                  e.jsx("span", { children: "충돌 시 덮어쓰기" }),
                ],
              }),
            e.jsx("div", {
              className: "bar",
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                disabled: y || Q.state !== "ok" || (Q.conflict && !F),
                onClick: Ke,
                children: "가져오기",
              }),
            }),
            B && e.jsx("div", { className: `af-note ${B.tone}`, role: "status", children: B.text }),
          ],
        }),
    ],
  });
}
function XM({ line: l }) {
  const i = Number(l);
  let r = "factory";
  return (
    i === 636
      ? (r = "image")
      : i >= 666 && i <= 679
        ? (r = "factory")
        : [699, 700, 935, 937, 941].includes(i)
          ? (r = "artifacts")
          : [765, 768, 769, 770].includes(i) && (r = "studio"),
    e.jsxs("div", {
      className: "af4324",
      "data-line": i,
      children: [
        e.jsx("style", { children: WM }),
        r === "image" && e.jsx(VM, {}),
        r === "factory" && e.jsx(KM, { line: i }),
        r === "artifacts" && e.jsx(JM, { line: i }),
        r === "studio" && e.jsx(qM, { line: i }),
      ],
    })
  );
}
