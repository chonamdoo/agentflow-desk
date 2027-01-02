function readSavedBotPreset(l) {
  try {
    const i = sessionStorage.getItem("nara-demo/profile/" + l);
    return i !== null && Number.isInteger(+i) && +i >= 0 && +i < 16 ? +i : null;
  } catch {
    return null;
  }
}
const Bm = [defaultConversations[0][0], defaultConversations[1][0]];
const vx = [defaultConversations[0][1], defaultConversations[1][1]];
const a1 = [defaultConversations[0][2], "이번 주 작업 정리"];
const Kc = {
  thread: "스레드",
  threadActivity: "이 대화의 예약과 에이전트",
  schedulesView: "스레드 자동화",
  agentsView: "실행 중인 에이전트",
  progressView: "진행",
  todo: "할 일",
  todoNew: "할 일 추가",
  todoLog: "변경 기록",
  resultsView: "결과",
  issuesView: "이슈 · PR",
  liveView: "실행 화면",
  diffView: "변경 파일",
  reportView: "검색 성능 보고서",
  prView: "리뷰 요청",
  hostView: "실행 컴퓨터",
  serversView: "실행 중인 서버",
  assignView: "작업 나누기",
  assignCheck: "배정 확인",
  fleetView: "기기별 진행",
  workerLost: "기기 확인 필요",
  workerDone: "결과 모아보기",
  resumeView: "다른 기기에서 이어보기",
  scopeView: "접근 권한 확인",
  learnView: "배운 것",
  learnAdd: "배운 것 적기",
  fileDetail: "결과 파일 보기",
  threadWait: "답 기다림",
  threadEmpty: "새 대화",
  threadDrop: "연결 끊김",
};
const mm = ["updateEntry", "drawerTop", "drawerEnd", "dropDrawer", "pinned", "prefs"];
const Om =
  currentScreen === "threadWait"
    ? vx[0]
    : currentScreen === "threadEmpty"
      ? "새 대화"
      : defaultThreadTitle;
const Hv = (l) =>
  Bm.includes(l) ? "진행 중" : vx.includes(l) ? "답 기다림" : l === "새 대화" ? "시작 전" : "완료";
function r1({ select: l, read: i }) {
  const [r, c] = React.useState(""),
    [u, d] = React.useState(currentScreen === "running" ? 1 : 0),
    [h, x] = React.useState(0),
    j = defaultConversations.flat().concat("이번 주 작업 정리", "회의록 요약"),
    p = j.filter(
      (y, g) =>
        (!h || g % 4 === h - 1) &&
        (!u || ([j, Bm, vx, a1][u].includes(y) && (u !== 3 || !i.includes(y)))) &&
        (y + (defaultProjects[defaultConversations.findIndex((S) => S.includes(y))] || ""))
          .toLowerCase()
          .includes(r.trim().toLowerCase()),
    );
  return e.jsxs("div", {
    className: "searchResults",
    children: [
      e.jsx(SearchInput, { value: r, set: c, hint: "프로젝트와 대화 검색" }),
      e.jsxs("div", {
        className: "queryfilters",
        children: [
          e.jsx(SelectField, {
            list: ["모든 상태", "진행 중", "답 기다림", "안 읽음"],
            index: u,
            set: d,
            label: "대화 상태",
          }),
          e.jsx(SelectField, {
            list: ["모든 프로바이더", ...providerNames],
            index: h,
            set: x,
            label: "프로바이더",
          }),
        ],
      }),
      p.map((y) => {
        const g = defaultConversations.findIndex((S) => S.includes(y));
        return e.jsx(
          SettingRow,
          {
            title: y,
            sub: (defaultProjects[g] || "일반 대화") + " · " + providerNames[j.indexOf(y) % 4],
            onClick: () => l(y, g),
          },
          y,
        );
      }),
      !p.length && e.jsx("p", { children: "일치하는 대화가 없어요." }),
    ],
  });
}
