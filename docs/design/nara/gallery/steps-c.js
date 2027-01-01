const AC = [
  ["ready", "준비됨"],
  ["needs_info", "정보 필요"],
  ["unsafe", "위험"],
  ["out_of_scope", "범위 밖"],
  ["duplicate", "중복"],
];
const Ay = Object.fromEntries(AC);
const $M = ["전체", "Codex", "Claude", "Antigravity", "Grok Build"];
const _M = ["전체", "진행 중", "답 기다림", "안 읽음", "완료"];
const eA = [
  ["all", "전체"],
  ["session", "세션"],
  ["bot", "봇"],
  ["room", "방"],
];
const tA = [
  ["all", "전체 기간"],
  ["24h", "24시간"],
  ["7d", "7일"],
  ["30d", "30일"],
];
const sA = [
  ["all", "전체"],
  ["kpi", "핵심 수치"],
  ["comparison", "항목 비교"],
  ["progress", "진행률"],
  ["table", "표"],
  ["fallback", "기본 표"],
];
const nA = [
  {
    id: "tr-101",
    issueNumber: 478,
    title: "좁은 창 검색 필터 정렬",
    decision: "ready",
    duplicateOf: null,
    summary: "320px 폭에서 필터 버튼과 선택창 줄바꿈이 확인돼 바로 구현할 수 있습니다.",
    allowStart: !0,
    status: "started",
    recordedAt: "오늘 11:20",
  },
  {
    id: "tr-102",
    issueNumber: 471,
    title: "보고서 표 열 너비 중복 신고",
    decision: "duplicate",
    duplicateOf: 465,
    summary: "가로 스크롤 래퍼 누락 이슈 #465와 같은 원인입니다.",
    allowStart: !1,
    status: "recorded",
    recordedAt: "어제 17:45",
  },
];
const lA = [
  {
    surface: "session",
    range: "24h",
    grounded: 5,
    total: 6,
    unverified: 1,
    matched: !0,
    cmd: 3,
    dropped: 1,
    kinds: { command_output: 3, file_read: 2, test_log: 1 },
    codes: { stale_line: 1 },
  },
  {
    surface: "session",
    range: "7d",
    grounded: 4,
    total: 4,
    unverified: 0,
    matched: !0,
    cmd: 2,
    dropped: 0,
    kinds: { command_output: 2, test_log: 2 },
    codes: {},
  },
  {
    surface: "bot",
    range: "24h",
    grounded: 3,
    total: 4,
    unverified: 1,
    matched: !1,
    cmd: 1,
    dropped: 1,
    kinds: { file_read: 2, command_output: 1, note: 1 },
    codes: { unverified_claim: 1 },
  },
  {
    surface: "bot",
    range: "30d",
    grounded: 4,
    total: 5,
    unverified: 1,
    matched: !0,
    cmd: 2,
    dropped: 0,
    kinds: { command_output: 2, file_read: 3 },
    codes: { missing_context: 1 },
  },
  {
    surface: "room",
    range: "7d",
    grounded: 2,
    total: 3,
    unverified: 1,
    matched: !1,
    cmd: 1,
    dropped: 2,
    kinds: { command_output: 1, note: 2 },
    codes: { stale_line: 1, unverified_claim: 1 },
  },
  {
    surface: "session",
    range: "30d",
    grounded: 6,
    total: 6,
    unverified: 0,
    matched: !0,
    cmd: 4,
    dropped: 0,
    kinds: { command_output: 4, test_log: 2 },
    codes: {},
  },
];
const Dy = [
  {
    id: "c1",
    title: "대화 검색 속도 개선",
    project: "agentflow-desk",
    provider: "Codex",
    status: "진행 중",
    time: "방금",
    excerpt: "검색용 색인을 적용해 1만 건 중앙값을 420ms에서 86ms로 줄였습니다.",
  },
  {
    id: "c2",
    title: "설정 화면 정리",
    project: "agentflow-desk",
    provider: "Claude",
    status: "답 기다림",
    time: "24분 전",
    excerpt: "분류 신고 대화상자의 중복 대상 입력 조건을 확인해 주세요.",
  },
  {
    id: "c3",
    title: "배포 전 확인 목록",
    project: "agentflow-desk",
    provider: "Antigravity",
    status: "안 읽음",
    time: "1시간 전",
    excerpt: "모바일 폭 320px에서 표 가로 스크롤 넘침 0px 검증을 마쳤습니다.",
  },
  {
    id: "c4",
    title: "휴대폰 연결 흐름",
    project: "nara-mobile",
    provider: "Grok Build",
    status: "진행 중",
    time: "2시간 전",
    excerpt: "좁은 창 필터 서랍에서 이전 화면 복귀 동선을 정리 중입니다.",
  },
  {
    id: "c5",
    title: "푸시 알림 점검",
    project: "nara-mobile",
    provider: "Codex",
    status: "답 기다림",
    time: "어제",
    excerpt: "분류 보고 완료 알림의 세션 바로가기 동작을 확인합니다.",
  },
  {
    id: "c6",
    title: "메인 화면 문구 검토",
    project: "studio-web",
    provider: "Claude",
    status: "완료",
    time: "어제",
    excerpt: "인라인 보고서 기본 표 대체 배지 문구를 통일했습니다.",
  },
  {
    id: "c7",
    title: "이번 주 작업 정리",
    project: "일반 대화",
    provider: "Antigravity",
    status: "안 읽음",
    time: "이틀 전",
    excerpt: "결정 지표 카드 집계 기준을 문서에 반영했습니다.",
  },
  {
    id: "c8",
    title: "회의록 요약",
    project: "일반 대화",
    provider: "Grok Build",
    status: "완료",
    time: "월요일",
    excerpt: "주간 자동화 점검 항목과 우선순위를 정리했습니다.",
  },
];
const iA = [
  { label: "개선 전 (전체 탐색)", value: 420, barBps: 1e4 },
  { label: "접두 색인 적용", value: 164, barBps: 3905 },
  { label: "개선 후 (FTS5 색인)", value: 86, barBps: 2048 },
];
const Ty = {
  title: "검색 구간별 측정 표",
  columns: ["구간", "개선 전", "개선 후", "변화", "비고"],
  rows: [
    [
      "질의 분석",
      "34 ms",
      "12 ms",
      "−22 ms",
      "한국어 형태소 토큰화 결과 캐시를 재사용해 반복 분석 비용을 줄였습니다.",
    ],
    [
      "본문 탐색",
      "298 ms",
      "41 ms",
      "−257 ms",
      "전체 본문 순차 읽기 대신 역색인 조회로 전환했습니다.",
    ],
    [
      "결과 정렬",
      "62 ms",
      "21 ms",
      "−41 ms",
      "최근 수정 시각 인덱스를 함께 읽어 정렬 단계를 단축했습니다.",
    ],
    [
      "요약 생성",
      "26 ms",
      "12 ms",
      "−14 ms",
      "일치 구간 주변 2줄만 발췌하도록 읽기 범위를 제한했습니다.",
    ],
  ],
};
const zy = {
  unsupported_version: {
    presentation: "report.v2",
    role: "kpi",
    reasonLabel: "새 버전 형식",
    table: {
      title: "색인 요약 표",
      columns: ["항목", "측정값", "비교"],
      rows: [
        ["색인 크기", "18.4 MB", "원본 대비 14%"],
        ["최초 생성", "2.1초", "1만 건 기준"],
      ],
    },
  },
  unknown_role: {
    presentation: "report.v1",
    role: "heatmap",
    reasonLabel: "지원하지 않는 유형",
    table: {
      title: "시간대별 검색 표",
      columns: ["시간대", "검색 횟수", "중앙값"],
      rows: [
        ["오전 9시–12시", "142회", "89 ms"],
        ["오후 1시–6시", "218회", "84 ms"],
      ],
    },
  },
  invalid_payload: {
    presentation: "report.v1",
    role: "progress",
    reasonLabel: "일부 값 누락",
    table: {
      title: "점검 기록 표",
      columns: ["단계", "상태", "기록"],
      rows: [
        ["색인 점검", "정상", "오류 0건"],
        ["표본 대조", "완료", "20회 측정"],
      ],
    },
  },
};
function Ry(l) {
  const i = String(l ?? "").trim();
  if (!/^[1-9]\d*$/.test(i)) return null;
  const r = Number.parseInt(i, 10);
  return Number.isSafeInteger(r) && r > 0 ? r : null;
}
function pu(l, i) {
  if (i <= 0) return 0;
  if (l >= i) return 1e4;
  const r = Math.floor((l * 1e4) / i);
  return Math.min(9999, Math.max(0, r));
}
function fp(l) {
  const i = Math.floor(l / 100),
    r = l % 100;
  return r === 0 ? `${i}%` : `${i}.${String(r).padStart(2, "0").replace(/0+$/, "")}%`;
}
function ax(l) {
  return l.toLocaleString("ko-KR");
}
function aA(l, i) {
  return `${l > 0 ? "+" : l < 0 ? "−" : ""}${ax(Math.abs(l))}${i ? ` ${i}` : ""}`;
}
function Zy(l) {
  return !l ||
    !Array.isArray(l.columns) ||
    !Array.isArray(l.rows) ||
    l.columns.length < 1 ||
    l.columns.length > 6 ||
    l.rows.length < 1 ||
    l.rows.length > 12
    ? !1
    : l.rows.every((i) => Array.isArray(i) && i.length === l.columns.length);
}
function rA(l) {
  if (!l || typeof l.blockId != "string") return null;
  const i = ["kpi", "comparison", "progress", "table"],
    r = l.presentation === "report.v1",
    c = i.includes(l.role);
  if (r && c && !l.invalidData) {
    if (l.role === "table" && !Zy(l.table)) return null;
    if (l.role === "kpi") {
      const u = (l.items || []).map((d) => {
        const h = typeof d.baseline == "number",
          x = h && typeof d.delta == "number",
          j = h && d.baseline > 0 && typeof d.deltaPct == "number";
        return {
          ...d,
          baseline: h ? d.baseline : void 0,
          delta: x ? d.delta : void 0,
          deltaPct: j ? d.deltaPct : void 0,
        };
      });
      return {
        kind: "report",
        blockId: l.blockId,
        role: "kpi",
        title: l.title,
        items: u,
        source: l.source,
        asOf: l.asOf,
      };
    }
    return { kind: "report", ...l };
  }
  return Zy(l.table)
    ? {
        kind: "fallback_table",
        blockId: l.blockId,
        title: l.table.title,
        columns: l.table.columns,
        rows: l.table.rows,
        source: l.source,
        asOf: l.asOf,
        reasonLabel: l.reasonLabel || "기본 표로 표시",
      }
    : null;
}
function cA(l) {
  const i = new Set(),
    r = [];
  let c = 0;
  for (const u of l) {
    if (i.has(u.blockId)) {
      c += 1;
      continue;
    }
    i.add(u.blockId);
    const d = rA(u);
    d && r.push(d);
  }
  return { parsed: r, duplicateCount: c };
}
function oA(l) {
  const i = Number(l);
  return i === 762 || i === 763
    ? "triage"
    : i === 764
      ? "metrics"
      : i >= 832 && i <= 837
        ? "report"
        : i === 943
          ? "search"
          : "report";
}
function dA({ index: l = 0 }) {
  return NaraBots.renderFace(React.createElement, { preset: l, size: 28 });
}
const uA = `
.n4325-root { display:flex; flex-direction:column; gap:12px; min-width:0; max-width:100%; overflow-wrap:anywhere; }
.n4325-kpi-grid { display:grid; grid-template-columns:repeat(2, minmax(0, 1fr)); gap:8px; min-width:0; }
@media (min-width: 1024px) { .n4325-kpi-grid { grid-template-columns:repeat(4, minmax(0, 1fr)); } }
.n4325-metrics-grid { display:grid; grid-template-columns:repeat(2, minmax(0, 1fr)); gap:8px; min-width:0; }
@media (min-width: 600px) { .n4325-metrics-grid { grid-template-columns:repeat(3, minmax(0, 1fr)); } }
.n4325-split { display:grid; grid-template-columns:1fr; gap:8px; min-width:0; }
@media (min-width: 560px) { .n4325-split { grid-template-columns:repeat(2, minmax(0, 1fr)); } }
.n4325-card { background:var(--card); border:1px solid var(--line); border-radius:var(--r2); padding:12px; min-width:0; max-width:100%; }
.n4325-tile { background:var(--s2); border-radius:var(--r1); padding:10px; min-width:0; }
.n4325-field { display:flex; flex-direction:column; gap:4px; min-width:0; font-size:13px; color:var(--fg2); }
.n4325-input { width:100%; min-width:0; box-sizing:border-box; border:1px solid var(--line); border-radius:var(--r1); background:var(--well); color:var(--fg); padding:7px 10px; font:inherit; }
.n4325-badge { display:inline-flex; align-items:center; gap:4px; padding:2px 8px; border-radius:999px; font-size:12px; background:var(--s2); color:var(--fg2); border:1px solid var(--line); white-space:nowrap; }
.n4325-badge-ok { color:var(--green); border-color:var(--green); }
.n4325-badge-warn { color:var(--amb); background:var(--ambs); border-color:var(--amb); }
.n4325-badge-err { color:var(--red); border-color:var(--red); }
.n4325-table-wrap { min-width:0; max-width:100%; overflow-x:auto; border:1px solid var(--line); border-radius:var(--r1); }
.n4325-table { width:max-content; min-width:100%; border-collapse:collapse; text-align:left; font-size:13px; }
.n4325-table th { background:var(--s2); color:var(--fg2); font-weight:600; padding:8px 10px; white-space:nowrap; border-bottom:1px solid var(--line); }
.n4325-table td { color:var(--fg); padding:8px 10px; vertical-align:top; border-top:1px solid var(--line); font-variant-numeric:tabular-nums; }
.n4325-dialog-backdrop { border:1px solid var(--edge); border-radius:var(--r3); background:var(--bg); padding:14px; box-shadow:var(--sh2); display:flex; flex-direction:column; gap:10px; min-width:0; }
.n4325-check { display:flex; align-items:flex-start; gap:8px; font-size:13px; color:var(--fg2); cursor:pointer; }
.n4325-check input { margin-top:3px; flex:none; }
.n4325-row-btn { width:100%; display:flex; flex-direction:column; align-items:stretch; gap:4px; padding:10px 12px; border:1px solid var(--line); border-radius:var(--r2); background:var(--card); color:var(--fg); text-align:left; }
.n4325-row-btn:hover { background:var(--hov); }
.n4325-progress-track { position:relative; height:10px; width:100%; overflow:hidden; border-radius:999px; background:var(--s3); }
.n4325-progress-fill { height:100%; border-radius:999px; background:var(--fg2); }
.n4325-progress-fill-accent { height:100%; border-radius:999px; background:var(--blue); }
.n4325-notice { border:1px solid var(--line); border-radius:var(--r2); padding:9px 12px; font-size:13px; background:var(--s1); color:var(--fg); }
.n4325-error { border:1px solid var(--red); border-radius:var(--r2); padding:9px 12px; font-size:13px; background:var(--s1); color:var(--red); }
.n4325-btn-outline { border:1px solid var(--line); background:var(--s1); color:var(--fg); border-radius:var(--r1); padding:6px 12px; min-height:34px; font-size:13px; }
.n4325-btn-outline:disabled { opacity:.45; cursor:not-allowed; }
.n4325-btn-nav { border:1px solid var(--line); background:var(--s1); color:var(--fg2); border-radius:999px; padding:5px 11px; min-height:32px; font-size:12.5px; }
.n4325-btn-nav.on { background:var(--sel); color:var(--fg); border-color:var(--edge); font-weight:600; }
.n4325-root button.primary:disabled { opacity:.45; cursor:not-allowed; }
.n4325-sep { height:1px; background:var(--line); margin:4px 0; }
.n4325-muted { color:var(--fg3); font-size:12px; }
`;
function hA({ line: l = 832 }) {
  const i = Number(l),
    [r, c] = React.useState(() => oA(i)),
    [u, d] = React.useState(nA),
    [h, x] = React.useState(!1),
    [j, p] = React.useState(""),
    [y, g] = React.useState(""),
    [S, v] = React.useState("ready"),
    [k, A] = React.useState(""),
    [z, w] = React.useState(""),
    [N, T] = React.useState(!1),
    [D, Z] = React.useState(""),
    [H, U] = React.useState(""),
    [W, q] = React.useState(!1),
    [oe, J] = React.useState("all"),
    [se, X] = React.useState("all"),
    [F, de] = React.useState("all"),
    [B, Y] = React.useState(0),
    [Q, ee] = React.useState(999),
    [ce, O] = React.useState("unsupported_version"),
    [ne, ie] = React.useState(""),
    [E, L] = React.useState("전체"),
    [re, pe] = React.useState("전체"),
    [Be, Ke] = React.useState(() => (typeof window < "u" ? window.innerWidth >= 600 : !1)),
    [Xe, Ge] = React.useState(null),
    [De, Re] = React.useState(!1),
    Le = Ry(j),
    bt = S === "duplicate" ? Ry(k) : null,
    Pe = z.trim(),
    jt = Le !== null && Pe.length > 0 && (S !== "duplicate" || bt !== null);
  function He() {
    p(""), g(""), v("ready"), A(""), w(""), T(!1), Z("");
  }
  function Ee() {
    He(), U(""), x(!0);
  }
  function lt() {
    if (!jt || Le === null) return;
    if (u.some((et) => et.issueNumber === Le)) {
      Z(`이미 분류 기록이 있는 이슈 #${Le}입니다. 다른 번호를 입력해 주세요.`);
      return;
    }
    const le = S === "ready" && N ? "started" : "recorded",
      me = {
        id: `tr-${Date.now()}`,
        issueNumber: Le,
        title: y.trim(),
        decision: S,
        duplicateOf: S === "duplicate" ? bt : null,
        summary: Pe,
        allowStart: S === "ready" ? N : !1,
        status: le,
        recordedAt: "방금",
      };
    d((et) => [me, ...et]),
      x(!1),
      U(
        le === "started"
          ? `이슈 #${Le} 세션을 시작했습니다.`
          : `이슈 #${Le} 분류(${Ay[S]})가 기록되었습니다.`,
      ),
      He();
  }
  const Me = React.useMemo(() => {
      const le = lA.filter(
          (Ce) => !((oe !== "all" && Ce.surface !== oe) || (se !== "all" && Ce.range !== se)),
        ),
        me = le.length;
      if (me === 0) return { cardCount: 0, kinds: {}, codes: {} };
      const et = le.reduce((Ce, Je) => Ce + Je.grounded, 0),
        at = le.reduce((Ce, Je) => Ce + Je.total, 0),
        It = le.reduce((Ce, Je) => Ce + Je.unverified, 0),
        pt = le.filter((Ce) => Ce.matched).length,
        St = le.reduce((Ce, Je) => Ce + Je.cmd, 0),
        Et = le.reduce((Ce, Je) => Ce + Je.dropped, 0),
        Ze = {},
        Ie = {};
      for (const Ce of le) {
        for (const [Je, be] of Object.entries(Ce.kinds)) Ze[Je] = (Ze[Je] || 0) + be;
        for (const [Je, be] of Object.entries(Ce.codes)) Ie[Je] = (Ie[Je] || 0) + be;
      }
      return {
        cardCount: me,
        claimsGrounded: et,
        claimsTotal: at,
        unverifiedCount: It,
        unverifiedPerCard: (It / me).toFixed(2),
        recommendedMatchRate: `${Math.round((pt / me) * 100)}%`,
        commandOutputRatio: `${Math.round((St / Math.max(1, at)) * 100)}%`,
        evidenceDropped: Et,
        kinds: Ze,
        codes: Ie,
      };
    }, [oe, se]),
    tt = React.useMemo(() => {
      const le = {
          blockId: "kpi-search",
          presentation: "report.v1",
          role: "kpi",
          title: "핵심 수치",
          source: "agentflow-desk 검색 벤치마크",
          asOf: "2026. 12. 29. 13:04",
          items: [
            {
              label: "검색 중앙값",
              value: 86,
              unit: "ms",
              baseline: 420,
              delta: -334,
              deltaPct: -79.5,
            },
            {
              label: "상위 5% 지연",
              value: 154,
              unit: "ms",
              baseline: 810,
              delta: -656,
              deltaPct: -81,
            },
            {
              label: "신규 색인 오류",
              value: 0,
              unit: "건",
              baseline: B,
              delta: 0 - B,
              deltaPct: B > 0 ? -100 : void 0,
            },
            { label: "표본 대화 수", value: 1e4, unit: "건" },
          ],
        },
        me = {
          blockId: "cmp-search",
          presentation: "report.v1",
          role: "comparison",
          title: "항목 비교",
          unit: "ms",
          source: "agentflow-desk 검색 벤치마크",
          asOf: "2026. 12. 29. 13:04",
          items: iA,
        },
        et = pu(Q, 1e3),
        at = {
          blockId: "prg-search",
          presentation: "report.v1",
          role: "progress",
          title: "진행률",
          source: "agentflow-desk 검색 벤치마크",
          asOf: "2026. 12. 29. 13:04",
          items: [
            {
              label: "검색 테스트",
              current: 8,
              total: 8,
              barBps: pu(8, 8),
              display: `8/8 · ${fp(pu(8, 8))}`,
            },
            {
              label: "색인 마이그레이션",
              current: Q,
              total: 1e3,
              barBps: et,
              display: `${Q}/1000 · ${fp(et)}`,
            },
            {
              label: "모바일 화면 검증",
              current: 5,
              total: 8,
              barBps: pu(5, 8),
              display: `5/8 · ${fp(pu(5, 8))}`,
            },
          ],
        },
        It = {
          blockId: "tbl-search",
          presentation: "report.v1",
          role: "table",
          title: Ty.title,
          source: "agentflow-desk 검색 벤치마크",
          asOf: "2026. 12. 29. 13:04",
          table: Ty,
        },
        pt = zy[ce],
        St = {
          blockId: "fb-search",
          presentation: pt.presentation,
          role: pt.role,
          invalidData: ce === "invalid_payload",
          reasonLabel: pt.reasonLabel,
          source: "agentflow-desk 검색 벤치마크",
          asOf: "2026. 12. 29. 13:04",
          table: pt.table,
        };
      return [le, { ...le }, me, at, It, St];
    }, [B, Q, ce]),
    { parsed: it, duplicateCount: ft } = React.useMemo(() => cA(tt), [tt]),
    At = React.useMemo(
      () =>
        F === "all"
          ? it
          : F === "fallback"
            ? it.filter((le) => le.kind === "fallback_table")
            : it.filter((le) => le.kind === "report" && le.role === F),
      [it, F],
    ),
    Dt = React.useMemo(() => {
      const le = ne.trim().toLowerCase();
      return Dy.filter((me) =>
        (E !== "전체" && me.provider !== E) || (re !== "전체" && me.status !== re)
          ? !1
          : le
            ? `${me.title} ${me.project} ${me.provider} ${me.excerpt}`.toLowerCase().includes(le)
            : !0,
      );
    }, [ne, E, re]),
    Mt = Dy.find((le) => le.id === Xe) || null,
    ze = (E !== "전체" ? 1 : 0) + (re !== "전체" ? 1 : 0);
  function st() {
    q(!0);
  }
  function gt() {
    return e.jsxs("section", {
      className: "unit n4325-card",
      "aria-label": "결정 카드",
      "data-section": "session-inline-decision",
      children: [
        e.jsxs("div", {
          className: "bar",
          style: {
            display: "flex",
            flexWrap: "wrap",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 8,
          },
          children: [
            e.jsxs("div", {
              style: { minWidth: 0 },
              children: [
                e.jsx("h3", {
                  style: { margin: 0, fontSize: 15 },
                  children: "대화 검색 색인 방식 결정",
                }),
                e.jsx("small", { children: "호스트가 확인한 실행 기록과 테스트 결과 기준" }),
              ],
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "n4325-btn-outline",
              onClick: st,
              children: "통계",
            }),
          ],
        }),
        e.jsxs("div", {
          className: "n4325-tile",
          style: { marginTop: 8 },
          children: [
            e.jsxs("div", {
              className: "bar",
              style: {
                display: "flex",
                flexWrap: "wrap",
                alignItems: "center",
                gap: 6,
                marginBottom: 4,
              },
              children: [
                e.jsx("span", { className: "n4325-badge n4325-badge-ok", children: "추천" }),
                e.jsx("strong", { style: { fontSize: 14 }, children: "SQLite FTS5 색인" }),
              ],
            }),
            e.jsx("p", {
              style: { margin: 0, fontSize: 13, color: "var(--fg2)" },
              children:
                "별도 서버 없이 로컬 대화 1만 건 기준 중앙값을 420ms에서 86ms로 줄였습니다.",
            }),
          ],
        }),
        e.jsxs("div", {
          className: "pair",
          style: {
            display: "flex",
            justifyContent: "space-between",
            gap: 8,
            marginTop: 8,
            fontSize: 13,
          },
          children: [
            e.jsx("span", { className: "n4325-muted", children: "선택지 A" }),
            e.jsx("span", { children: "SQLite FTS5 색인 · 테스트 8개 통과" }),
          ],
        }),
        e.jsxs("div", {
          className: "pair",
          style: {
            display: "flex",
            justifyContent: "space-between",
            gap: 8,
            marginTop: 4,
            fontSize: 13,
          },
          children: [
            e.jsx("span", { className: "n4325-muted", children: "선택지 B" }),
            e.jsx("span", { children: "외부 검색 엔진 · 운영 부담 증가" }),
          ],
        }),
        W &&
          e.jsxs(NaraControls.DialogPanel, {
            role: "dialog",
            "aria-label": "결정 통계",
            className: "n4325-dialog-backdrop",
            style: { marginTop: 10 },
            children: [
              e.jsxs("div", {
                className: "bar",
                style: {
                  display: "flex",
                  flexWrap: "wrap",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 8,
                },
                children: [
                  e.jsx("h3", { style: { margin: 0, fontSize: 16 }, children: "결정 통계" }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "n4325-btn-outline",
                    onClick: () => q(!1),
                    children: "닫기",
                  }),
                ],
              }),
              e.jsxs("div", {
                className: "n4325-split",
                children: [
                  e.jsxs(NaraControls.Label, {
                    className: "n4325-field",
                    children: [
                      "범위",
                      e.jsx(NaraControls.Select, {
                        className: "n4325-input",
                        value: oe,
                        onChange: (le) => J(le.target.value),
                        children: eA.map(([le, me]) =>
                          e.jsx(NaraControls.Option, { value: le, children: me }, le),
                        ),
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    className: "n4325-field",
                    children: [
                      "기간",
                      e.jsx(NaraControls.Select, {
                        className: "n4325-input",
                        value: se,
                        onChange: (le) => X(le.target.value),
                        children: tA.map(([le, me]) =>
                          e.jsx(NaraControls.Option, { value: le, children: me }, le),
                        ),
                      }),
                    ],
                  }),
                ],
              }),
              Me.cardCount === 0
                ? e.jsx("p", {
                    className: "n4325-notice",
                    style: { margin: 0 },
                    children: "아직 기록된 결정 카드가 없습니다.",
                  })
                : e.jsxs(e.Fragment, {
                    children: [
                      e.jsxs("div", {
                        className: "n4325-metrics-grid",
                        children: [
                          e.jsxs("div", {
                            className: "n4325-tile",
                            children: [
                              e.jsx("small", { children: "결정 카드" }),
                              e.jsx("div", {
                                style: { fontWeight: 600, fontSize: 15 },
                                children: Me.cardCount,
                              }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "n4325-tile",
                            children: [
                              e.jsx("small", { children: "근거 있는 주장" }),
                              e.jsxs("div", {
                                style: { fontWeight: 600, fontSize: 15 },
                                children: [Me.claimsGrounded, " / ", Me.claimsTotal],
                              }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "n4325-tile",
                            children: [
                              e.jsx("small", { children: "미확인 주장" }),
                              e.jsx("div", {
                                style: { fontWeight: 600, fontSize: 15 },
                                children: Me.unverifiedCount,
                              }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "n4325-tile",
                            children: [
                              e.jsx("small", { children: "카드당 미확인" }),
                              e.jsx("div", {
                                style: { fontWeight: 600, fontSize: 15 },
                                children: Me.unverifiedPerCard,
                              }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "n4325-tile",
                            children: [
                              e.jsx("small", { children: "추천 선택 일치율" }),
                              e.jsx("div", {
                                style: { fontWeight: 600, fontSize: 15 },
                                children: Me.recommendedMatchRate,
                              }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "n4325-tile",
                            children: [
                              e.jsx("small", { children: "명령 출력 근거 비율" }),
                              e.jsx("div", {
                                style: { fontWeight: 600, fontSize: 15 },
                                children: Me.commandOutputRatio,
                              }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "n4325-tile",
                            children: [
                              e.jsx("small", { children: "제외된 근거" }),
                              e.jsx("div", {
                                style: { fontWeight: 600, fontSize: 15 },
                                children: Me.evidenceDropped,
                              }),
                            ],
                          }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "n4325-split",
                        children: [
                          e.jsxs("div", {
                            className: "n4325-tile",
                            children: [
                              e.jsx("small", {
                                style: { display: "block", marginBottom: 4 },
                                children: "근거 종류",
                              }),
                              Object.entries(Me.kinds).map(([le, me]) =>
                                e.jsxs(
                                  "div",
                                  {
                                    className: "pair",
                                    style: {
                                      display: "flex",
                                      justifyContent: "space-between",
                                      fontSize: 12.5,
                                    },
                                    children: [
                                      e.jsx("span", { children: le }),
                                      e.jsx("strong", { children: me }),
                                    ],
                                  },
                                  le,
                                ),
                              ),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "n4325-tile",
                            children: [
                              e.jsx("small", {
                                style: { display: "block", marginBottom: 4 },
                                children: "제외·미확인 사유",
                              }),
                              Object.keys(Me.codes).length === 0
                                ? e.jsx("small", { children: "측정값 없음" })
                                : Object.entries(Me.codes).map(([le, me]) =>
                                    e.jsxs(
                                      "div",
                                      {
                                        className: "pair",
                                        style: {
                                          display: "flex",
                                          justifyContent: "space-between",
                                          fontSize: 12.5,
                                        },
                                        children: [
                                          e.jsx("span", { children: le }),
                                          e.jsx("strong", { children: me }),
                                        ],
                                      },
                                      le,
                                    ),
                                  ),
                            ],
                          }),
                        ],
                      }),
                    ],
                  }),
              e.jsx("div", {
                className: "bar",
                style: { display: "flex", flexWrap: "wrap", justifyContent: "flex-end", gap: 8 },
                children: e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => q(!1),
                  children: "확인",
                }),
              }),
            ],
          }),
      ],
    });
  }
  return e.jsxs("div", {
    className: "n4325-root",
    children: [
      e.jsx("style", { children: uA }),
      e.jsx("nav", {
        className: "bar",
        "aria-label": "화면 이동",
        style: { display: "flex", flexWrap: "wrap", gap: 6 },
        children: [
          ["triage", "분류 신고"],
          ["metrics", "결정 카드"],
          ["report", "보고서"],
          ["search", "대화 검색"],
        ].map(([le, me]) =>
          e.jsx(
            NaraControls.Button,
            {
              type: "button",
              "aria-pressed": r === le,
              className: `n4325-btn-nav${r === le ? " on" : ""}`,
              onClick: () => c(le),
              children: me,
            },
            le,
          ),
        ),
      }),
      r === "triage" &&
        e.jsxs("section", {
          className: "unit n4325-card",
          "aria-label": "자동화 상세",
          children: [
            e.jsxs("div", {
              className: "bar",
              style: {
                display: "flex",
                flexWrap: "wrap",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 8,
              },
              children: [
                e.jsxs("div", {
                  style: { minWidth: 0 },
                  children: [
                    e.jsx("h3", { style: { margin: 0, fontSize: 16 }, children: "새 이슈 분류" }),
                    e.jsx("small", { children: "agentflow-desk · 매일 오후 6시 · 담당 봇 한결" }),
                  ],
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: Ee,
                  children: "이슈 분류 신고",
                }),
              ],
            }),
            e.jsxs("div", {
              className: "pair",
              style: {
                display: "flex",
                justifyContent: "space-between",
                gap: 8,
                marginTop: 10,
                fontSize: 13,
              },
              children: [
                e.jsx("span", { className: "n4325-muted", children: "실행 상태" }),
                e.jsx("span", { children: "켜짐 · 최근 실행 오늘 18:00" }),
              ],
            }),
            e.jsxs("div", {
              className: "pair",
              style: {
                display: "flex",
                justifyContent: "space-between",
                gap: 8,
                marginTop: 4,
                fontSize: 13,
              },
              children: [
                e.jsx("span", { className: "n4325-muted", children: "누적 분류" }),
                e.jsxs("span", { children: [u.length, "건"] }),
              ],
            }),
            H &&
              e.jsxs("div", {
                className: "n4325-notice",
                role: "status",
                style: {
                  marginTop: 10,
                  display: "flex",
                  flexWrap: "wrap",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 8,
                },
                children: [
                  e.jsx("span", { children: H }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "n4325-btn-outline",
                    onClick: () => c("report"),
                    children: "관련 보고서 보기",
                  }),
                ],
              }),
            h &&
              e.jsxs(NaraControls.DialogPanel, {
                role: "dialog",
                "aria-label": "이슈 분류 보고",
                className: "n4325-dialog-backdrop",
                style: { marginTop: 12 },
                children: [
                  e.jsxs("div", {
                    className: "bar",
                    style: {
                      display: "flex",
                      flexWrap: "wrap",
                      alignItems: "center",
                      justifyContent: "space-between",
                      gap: 8,
                    },
                    children: [
                      e.jsxs("div", {
                        children: [
                          e.jsx("h3", {
                            style: { margin: 0, fontSize: 16 },
                            children: "이슈 분류 보고",
                          }),
                          e.jsx("small", {
                            children: "이 프로젝트 이슈의 분류 판정을 기록합니다.",
                          }),
                        ],
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "n4325-btn-outline",
                        onClick: () => {
                          x(!1), He();
                        },
                        children: "닫기",
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    className: "n4325-field",
                    children: [
                      "이슈 번호",
                      e.jsx(NaraControls.Input, {
                        className: "n4325-input",
                        type: "number",
                        min: 1,
                        step: 1,
                        placeholder: "예: 482",
                        value: j,
                        onChange: (le) => {
                          p(le.target.value), Z("");
                        },
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    className: "n4325-field",
                    children: [
                      "이슈 제목 (선택)",
                      e.jsx(NaraControls.Input, {
                        className: "n4325-input",
                        type: "text",
                        placeholder: "예: 대화 검색 필터 줄바꿈 오류",
                        value: y,
                        onChange: (le) => g(le.target.value),
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    className: "n4325-field",
                    children: [
                      "결정",
                      e.jsx(NaraControls.Select, {
                        className: "n4325-input",
                        value: S,
                        onChange: (le) => {
                          const me = le.target.value;
                          v(me), me !== "ready" && T(!1), Z("");
                        },
                        children: AC.map(([le, me]) =>
                          e.jsx(NaraControls.Option, { value: le, children: me }, le),
                        ),
                      }),
                    ],
                  }),
                  S === "duplicate" &&
                    e.jsxs(NaraControls.Label, {
                      className: "n4325-field",
                      children: [
                        "중복 대상 번호",
                        e.jsx(NaraControls.Input, {
                          className: "n4325-input",
                          type: "number",
                          min: 1,
                          step: 1,
                          placeholder: "예: 465",
                          value: k,
                          onChange: (le) => {
                            A(le.target.value), Z("");
                          },
                        }),
                      ],
                    }),
                  e.jsxs(NaraControls.Label, {
                    className: "n4325-field",
                    children: [
                      "요약",
                      e.jsx(NaraControls.Multiline, {
                        className: "n4325-input",
                        rows: 3,
                        placeholder: "분류 근거를 짧게 적어 주세요.",
                        value: z,
                        onChange: (le) => {
                          w(le.target.value), Z("");
                        },
                      }),
                    ],
                  }),
                  S === "ready" &&
                    e.jsxs(NaraControls.Label, {
                      className: "n4325-check",
                      children: [
                        e.jsx(NaraControls.Input, {
                          type: "checkbox",
                          checked: N,
                          onChange: (le) => T(le.target.checked),
                        }),
                        e.jsxs("span", {
                          children: [
                            e.jsx("strong", {
                              style: { display: "block", color: "var(--fg)" },
                              children: "세션 즉시 시작 허용",
                            }),
                            e.jsx("small", {
                              children:
                                "프로젝트 자동 시작 정책을 충족할 때 바로 작업을 시작합니다.",
                            }),
                          ],
                        }),
                      ],
                    }),
                  !jt &&
                    e.jsx("small", {
                      style: { color: "var(--fg3)" },
                      children:
                        Le === null
                          ? "양의 정수 이슈 번호가 필요합니다."
                          : S === "duplicate" && bt === null
                            ? "중복 결정에는 양의 정수 중복 대상 번호가 필요합니다."
                            : "요약을 입력하면 제출할 수 있습니다.",
                    }),
                  D &&
                    e.jsx("p", {
                      role: "alert",
                      className: "n4325-error",
                      style: { margin: 0 },
                      children: D,
                    }),
                  e.jsxs("div", {
                    className: "bar",
                    style: {
                      display: "flex",
                      flexWrap: "wrap",
                      justifyContent: "flex-end",
                      gap: 8,
                    },
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "n4325-btn-outline",
                        onClick: () => {
                          x(!1), He();
                        },
                        children: "취소",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        disabled: !jt,
                        onClick: lt,
                        children: "보고 제출",
                      }),
                    ],
                  }),
                ],
              }),
            e.jsx("div", { className: "n4325-sep", style: { marginTop: 12 } }),
            e.jsx("h3", { style: { margin: "8px 0", fontSize: 14 }, children: "최근 분류 기록" }),
            e.jsx("div", {
              style: { display: "flex", flexDirection: "column", gap: 8 },
              children: u.map((le) =>
                e.jsxs(
                  "div",
                  {
                    className: "n4325-tile",
                    children: [
                      e.jsxs("div", {
                        className: "bar",
                        style: {
                          display: "flex",
                          flexWrap: "wrap",
                          alignItems: "center",
                          justifyContent: "space-between",
                          gap: 6,
                        },
                        children: [
                          e.jsxs("strong", {
                            style: { fontSize: 13.5 },
                            children: ["#", le.issueNumber, le.title ? ` ${le.title}` : ""],
                          }),
                          e.jsxs("span", {
                            className: "n4325-badge",
                            children: [
                              Ay[le.decision],
                              le.duplicateOf ? ` → #${le.duplicateOf}` : "",
                            ],
                          }),
                        ],
                      }),
                      e.jsx("p", {
                        style: { margin: "4px 0", fontSize: 13, color: "var(--fg2)" },
                        children: le.summary,
                      }),
                      e.jsxs("small", {
                        children: [
                          le.recordedAt,
                          " · ",
                          le.status === "started" ? "세션 시작됨" : "기록 완료",
                        ],
                      }),
                    ],
                  },
                  le.id,
                ),
              ),
            }),
          ],
        }),
      r === "metrics" &&
        e.jsxs("div", {
          className: "unit",
          style: { display: "flex", flexDirection: "column", gap: 10 },
          children: [
            gt(),
            e.jsxs("div", {
              className: "bar",
              style: { display: "flex", flexWrap: "wrap", gap: 8 },
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "n4325-btn-outline",
                  onClick: () => c("report"),
                  children: "인라인 보고서 보기",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "n4325-btn-outline",
                  onClick: () => c("triage"),
                  children: "자동화 분류 보기",
                }),
              ],
            }),
          ],
        }),
      r === "report" &&
        e.jsxs("div", {
          style: {
            display: "flex",
            flexDirection: "column",
            gap: 12,
            minWidth: 0,
            maxWidth: "100%",
          },
          children: [
            e.jsxs("section", {
              className: "unit n4325-card",
              "aria-label": "보고서 보기 옵션",
              children: [
                e.jsx("div", {
                  className: "bar",
                  style: { display: "flex", flexWrap: "wrap", gap: 6, marginBottom: 8 },
                  children: sA.map(([le, me]) =>
                    e.jsx(
                      NaraControls.Button,
                      {
                        type: "button",
                        "aria-pressed": F === le,
                        className: `n4325-btn-nav${F === le ? " on" : ""}`,
                        onClick: () => de(le),
                        children: me,
                      },
                      le,
                    ),
                  ),
                }),
                e.jsxs("div", {
                  className: "bar",
                  style: { display: "flex", flexWrap: "wrap", alignItems: "flex-end", gap: 8 },
                  children: [
                    e.jsxs(NaraControls.Label, {
                      className: "n4325-field",
                      style: { flex: "1 1 130px" },
                      children: [
                        "오류 기준",
                        e.jsxs(NaraControls.Select, {
                          className: "n4325-input",
                          value: String(B),
                          onChange: (le) => Y(Number(le.target.value)),
                          children: [
                            e.jsx(NaraControls.Option, { value: "0", children: "0건 (비교 없음)" }),
                            e.jsx(NaraControls.Option, { value: "4", children: "4건 (지난주)" }),
                          ],
                        }),
                      ],
                    }),
                    e.jsxs(NaraControls.Label, {
                      className: "n4325-field",
                      style: { flex: "1 1 130px" },
                      children: [
                        "색인 단계",
                        e.jsxs(NaraControls.Select, {
                          className: "n4325-input",
                          value: String(Q),
                          onChange: (le) => ee(Number(le.target.value)),
                          children: [
                            e.jsx(NaraControls.Option, { value: "999", children: "999/1000" }),
                            e.jsx(NaraControls.Option, { value: "1000", children: "1000/1000" }),
                          ],
                        }),
                      ],
                    }),
                    e.jsxs(NaraControls.Label, {
                      className: "n4325-field",
                      style: { flex: "1 1 140px" },
                      children: [
                        "기본 표 예시",
                        e.jsx(NaraControls.Select, {
                          className: "n4325-input",
                          value: ce,
                          onChange: (le) => O(le.target.value),
                          children: Object.entries(zy).map(([le, me]) =>
                            e.jsx(NaraControls.Option, { value: le, children: me.reasonLabel }, le),
                          ),
                        }),
                      ],
                    }),
                  ],
                }),
              ],
            }),
            e.jsxs("article", {
              className: "unit n4325-card",
              "aria-label": "어시스턴트 메시지",
              children: [
                e.jsxs("div", {
                  style: { display: "flex", alignItems: "center", gap: 8, marginBottom: 10 },
                  children: [
                    e.jsx(dA, { index: 0 }),
                    e.jsxs("div", {
                      style: { minWidth: 0 },
                      children: [
                        e.jsx("strong", { style: { fontSize: 13.5 }, children: "한결" }),
                        e.jsx("small", {
                          style: { display: "block" },
                          children: "오후 1:04 · 읽기 전용 보고서",
                        }),
                      ],
                    }),
                  ],
                }),
                e.jsxs("section", {
                  "aria-label": "인라인 보고서",
                  "data-report-count": At.length,
                  "data-duplicate-skipped": ft,
                  style: {
                    display: "flex",
                    flexDirection: "column",
                    gap: 10,
                    minWidth: 0,
                    maxWidth: "100%",
                    marginBottom: 12,
                  },
                  children: [
                    At.map((le) =>
                      le.kind === "fallback_table"
                        ? e.jsxs(
                            "section",
                            {
                              "data-report-block-id": le.blockId,
                              "data-report-role": "fallback_table",
                              "aria-label": le.title,
                              className: "n4325-card",
                              style: { background: "var(--s1)" },
                              children: [
                                e.jsxs("div", {
                                  className: "bar",
                                  style: {
                                    display: "flex",
                                    flexWrap: "wrap",
                                    alignItems: "baseline",
                                    justifyContent: "space-between",
                                    gap: 6,
                                    marginBottom: 8,
                                  },
                                  children: [
                                    e.jsx("h3", {
                                      style: { margin: 0, fontSize: 14 },
                                      children: le.title,
                                    }),
                                    e.jsx("span", {
                                      className: "n4325-badge n4325-badge-warn",
                                      children: "기본 표로 표시",
                                    }),
                                  ],
                                }),
                                e.jsx("small", {
                                  style: { display: "block", marginBottom: 6 },
                                  children: le.reasonLabel,
                                }),
                                e.jsx("div", {
                                  className: "n4325-table-wrap",
                                  children: e.jsxs("table", {
                                    className: "n4325-table",
                                    children: [
                                      e.jsx("thead", {
                                        children: e.jsx("tr", {
                                          children: le.columns.map((me) =>
                                            e.jsx("th", { scope: "col", children: me }, me),
                                          ),
                                        }),
                                      }),
                                      e.jsx("tbody", {
                                        children: le.rows.map((me, et) =>
                                          e.jsx(
                                            "tr",
                                            {
                                              children: me.map((at, It) =>
                                                e.jsx(
                                                  "td",
                                                  { children: at },
                                                  `${le.blockId}-r${et}-c${It}`,
                                                ),
                                              ),
                                            },
                                            `${le.blockId}-r${et}`,
                                          ),
                                        ),
                                      }),
                                    ],
                                  }),
                                }),
                              ],
                            },
                            le.blockId,
                          )
                        : le.role === "kpi"
                          ? e.jsxs(
                              "section",
                              {
                                "data-report-block-id": le.blockId,
                                "data-report-role": "kpi",
                                "aria-label": le.title,
                                className: "n4325-card",
                                style: { background: "var(--s1)" },
                                children: [
                                  e.jsx("h3", {
                                    style: { margin: "0 0 8px", fontSize: 14 },
                                    children: le.title,
                                  }),
                                  e.jsx("div", {
                                    className: "n4325-kpi-grid",
                                    children: le.items.map((me) => {
                                      const et = [];
                                      return (
                                        me.baseline !== void 0 &&
                                          et.push(`기준 ${ax(me.baseline)} ${me.unit}`),
                                        me.delta !== void 0 && et.push(aA(me.delta, me.unit)),
                                        me.deltaPct !== void 0 &&
                                          et.push(
                                            `${me.deltaPct > 0 ? "+" : me.deltaPct < 0 ? "−" : ""}${Math.abs(me.deltaPct)}%`,
                                          ),
                                        e.jsxs(
                                          "div",
                                          {
                                            className: "n4325-tile",
                                            "data-kpi-label": me.label,
                                            children: [
                                              e.jsx("small", {
                                                style: { display: "block" },
                                                children: me.label,
                                              }),
                                              e.jsxs("div", {
                                                style: {
                                                  fontSize: 18,
                                                  fontWeight: 650,
                                                  color: "var(--fg)",
                                                  marginTop: 2,
                                                  fontVariantNumeric: "tabular-nums",
                                                },
                                                children: [
                                                  ax(me.value),
                                                  " ",
                                                  e.jsx("span", {
                                                    style: {
                                                      fontSize: 12,
                                                      fontWeight: 400,
                                                      color: "var(--fg3)",
                                                    },
                                                    children: me.unit,
                                                  }),
                                                ],
                                              }),
                                              et.length > 0 &&
                                                e.jsx("small", {
                                                  style: { display: "block", marginTop: 4 },
                                                  children: et.join(" · "),
                                                }),
                                            ],
                                          },
                                          me.label,
                                        )
                                      );
                                    }),
                                  }),
                                ],
                              },
                              le.blockId,
                            )
                          : le.role === "comparison"
                            ? e.jsxs(
                                "section",
                                {
                                  "data-report-block-id": le.blockId,
                                  "data-report-role": "comparison",
                                  "aria-label": le.title,
                                  className: "n4325-card",
                                  style: { background: "var(--s1)" },
                                  children: [
                                    e.jsxs("div", {
                                      className: "bar",
                                      style: {
                                        display: "flex",
                                        flexWrap: "wrap",
                                        alignItems: "baseline",
                                        justifyContent: "space-between",
                                        gap: 6,
                                        marginBottom: 8,
                                      },
                                      children: [
                                        e.jsx("h3", {
                                          style: { margin: 0, fontSize: 14 },
                                          children: le.title,
                                        }),
                                        e.jsxs("small", { children: ["단위: ", le.unit] }),
                                      ],
                                    }),
                                    e.jsx("ul", {
                                      style: {
                                        listStyle: "none",
                                        margin: 0,
                                        padding: 0,
                                        display: "flex",
                                        flexDirection: "column",
                                        gap: 10,
                                      },
                                      children: le.items.map((me) =>
                                        e.jsxs(
                                          "li",
                                          {
                                            style: { minWidth: 0 },
                                            children: [
                                              e.jsxs("div", {
                                                className: "pair",
                                                style: {
                                                  display: "flex",
                                                  flexWrap: "wrap",
                                                  justifyContent: "space-between",
                                                  gap: 6,
                                                  fontSize: 13,
                                                  marginBottom: 4,
                                                },
                                                children: [
                                                  e.jsx("span", {
                                                    style: { color: "var(--fg2)" },
                                                    children: me.label,
                                                  }),
                                                  e.jsxs("strong", {
                                                    style: { fontVariantNumeric: "tabular-nums" },
                                                    children: [ax(me.value), " ", le.unit],
                                                  }),
                                                ],
                                              }),
                                              e.jsxs("div", {
                                                "aria-hidden": "true",
                                                className: "n4325-progress-track",
                                                children: [
                                                  [25, 50, 75].map((et) =>
                                                    e.jsx(
                                                      "span",
                                                      {
                                                        style: {
                                                          position: "absolute",
                                                          top: 0,
                                                          bottom: 0,
                                                          left: `${et}%`,
                                                          width: 1,
                                                          background: "var(--line)",
                                                          pointerEvents: "none",
                                                        },
                                                      },
                                                      et,
                                                    ),
                                                  ),
                                                  e.jsx("span", {
                                                    "data-report-target-marker": "true",
                                                    style: {
                                                      position: "absolute",
                                                      top: 0,
                                                      bottom: 0,
                                                      right: 0,
                                                      width: 2,
                                                      background: "var(--fg3)",
                                                      pointerEvents: "none",
                                                    },
                                                  }),
                                                  e.jsx("div", {
                                                    className: "n4325-progress-fill",
                                                    "data-bar-bps": me.barBps,
                                                    style: {
                                                      width: `${me.barBps / 100}%`,
                                                      position: "relative",
                                                    },
                                                  }),
                                                ],
                                              }),
                                            ],
                                          },
                                          me.label,
                                        ),
                                      ),
                                    }),
                                    e.jsxs("div", {
                                      className: "bar",
                                      style: {
                                        display: "flex",
                                        flexWrap: "wrap",
                                        justifyContent: "space-between",
                                        gap: 8,
                                        marginTop: 8,
                                        fontSize: 12,
                                        color: "var(--fg3)",
                                      },
                                      children: [
                                        e.jsxs("span", { children: ["0 ", le.unit] }),
                                        e.jsxs("span", {
                                          style: {
                                            display: "inline-flex",
                                            alignItems: "center",
                                            gap: 6,
                                          },
                                          children: [
                                            e.jsx("span", {
                                              "aria-hidden": "true",
                                              style: {
                                                display: "inline-block",
                                                width: 12,
                                                height: 8,
                                                borderRadius: 2,
                                                background: "var(--fg2)",
                                              },
                                            }),
                                            e.jsx("span", { children: "상대 크기" }),
                                            e.jsx("span", {
                                              "aria-hidden": "true",
                                              style: {
                                                display: "inline-block",
                                                width: 2,
                                                height: 10,
                                                background: "var(--fg3)",
                                              },
                                            }),
                                            e.jsx("span", { children: "최대값 기준선" }),
                                          ],
                                        }),
                                      ],
                                    }),
                                  ],
                                },
                                le.blockId,
                              )
                            : le.role === "progress"
                              ? e.jsxs(
                                  "section",
                                  {
                                    "data-report-block-id": le.blockId,
                                    "data-report-role": "progress",
                                    "aria-label": le.title,
                                    className: "n4325-card",
                                    style: { background: "var(--s1)" },
                                    children: [
                                      e.jsx("h3", {
                                        style: { margin: "0 0 8px", fontSize: 14 },
                                        children: le.title,
                                      }),
                                      e.jsx("ul", {
                                        style: {
                                          listStyle: "none",
                                          margin: 0,
                                          padding: 0,
                                          display: "flex",
                                          flexDirection: "column",
                                          gap: 10,
                                        },
                                        children: le.items.map((me) =>
                                          e.jsxs(
                                            "li",
                                            {
                                              style: { minWidth: 0 },
                                              children: [
                                                e.jsxs("div", {
                                                  className: "pair",
                                                  style: {
                                                    display: "flex",
                                                    flexWrap: "wrap",
                                                    justifyContent: "space-between",
                                                    gap: 6,
                                                    fontSize: 13,
                                                    marginBottom: 4,
                                                  },
                                                  children: [
                                                    e.jsx("span", {
                                                      style: { color: "var(--fg2)" },
                                                      children: me.label,
                                                    }),
                                                    e.jsx("strong", {
                                                      style: { fontVariantNumeric: "tabular-nums" },
                                                      children: me.display,
                                                    }),
                                                  ],
                                                }),
                                                e.jsx("div", {
                                                  role: "progressbar",
                                                  "aria-label": me.label,
                                                  "aria-valuemin": 0,
                                                  "aria-valuemax": 1e4,
                                                  "aria-valuenow": me.barBps,
                                                  "aria-valuetext": me.display,
                                                  className: "n4325-progress-track",
                                                  children: e.jsx("div", {
                                                    className: "n4325-progress-fill-accent",
                                                    "data-bar-bps": me.barBps,
                                                    style: { width: `${me.barBps / 100}%` },
                                                  }),
                                                }),
                                              ],
                                            },
                                            me.label,
                                          ),
                                        ),
                                      }),
                                    ],
                                  },
                                  le.blockId,
                                )
                              : le.role === "table"
                                ? e.jsxs(
                                    "section",
                                    {
                                      "data-report-block-id": le.blockId,
                                      "data-report-role": "table",
                                      "aria-label": le.table.title,
                                      className: "n4325-card",
                                      style: { background: "var(--s1)" },
                                      children: [
                                        e.jsx("h3", {
                                          style: { margin: "0 0 8px", fontSize: 14 },
                                          children: le.table.title,
                                        }),
                                        e.jsx("div", {
                                          className: "n4325-table-wrap",
                                          children: e.jsxs("table", {
                                            className: "n4325-table",
                                            children: [
                                              e.jsx("thead", {
                                                children: e.jsx("tr", {
                                                  children: le.table.columns.map((me) =>
                                                    e.jsx("th", { scope: "col", children: me }, me),
                                                  ),
                                                }),
                                              }),
                                              e.jsx("tbody", {
                                                children: le.table.rows.map((me, et) =>
                                                  e.jsx(
                                                    "tr",
                                                    {
                                                      children: me.map((at, It) =>
                                                        e.jsx(
                                                          "td",
                                                          {
                                                            style:
                                                              at.length > 20
                                                                ? {
                                                                    minWidth: 160,
                                                                    maxWidth: 220,
                                                                    whiteSpace: "normal",
                                                                  }
                                                                : { whiteSpace: "nowrap" },
                                                            children: at,
                                                          },
                                                          `${le.blockId}-r${et}-c${It}`,
                                                        ),
                                                      ),
                                                    },
                                                    `${le.blockId}-r${et}`,
                                                  ),
                                                ),
                                              }),
                                            ],
                                          }),
                                        }),
                                      ],
                                    },
                                    le.blockId,
                                  )
                                : null,
                    ),
                    e.jsxs("div", {
                      className: "pair",
                      style: {
                        display: "flex",
                        flexWrap: "wrap",
                        justifyContent: "space-between",
                        gap: 6,
                        borderTop: "1px solid var(--line)",
                        paddingTop: 8,
                        fontSize: 12,
                        color: "var(--fg3)",
                      },
                      children: [
                        e.jsx("span", { children: "출처: agentflow-desk 검색 벤치마크" }),
                        e.jsx("time", {
                          dateTime: "2026-12-29T13:04:00+09:00",
                          children: "기준 2026. 12. 29. 13:04",
                        }),
                      ],
                    }),
                  ],
                }),
                e.jsxs("div", {
                  "data-section": "assistant-markdown-body",
                  style: { borderTop: "1px solid var(--line)", paddingTop: 10 },
                  children: [
                    e.jsx("p", {
                      style: { margin: 0, fontSize: 14, color: "var(--fg)" },
                      children:
                        "검색할 때마다 대화 본문을 전부 읽고 있었어요. 검색용 색인을 만들어 같은 대화 1만 건으로 다시 측정했습니다.",
                    }),
                    e.jsx("p", {
                      style: { margin: "6px 0 0", fontSize: 13.5, color: "var(--fg2)" },
                      children:
                        "새 메시지와 수정한 메시지는 저장할 때 바로 색인에 반영되고, 삭제한 메시지는 결과에서 빠집니다.",
                    }),
                  ],
                }),
              ],
            }),
            gt(),
          ],
        }),
      r === "search" &&
        e.jsx("section", {
          className: "unit n4325-card",
          "aria-label": "대화 검색",
          children: De
            ? e.jsxs("div", {
                style: { display: "flex", flexDirection: "column", gap: 10 },
                children: [
                  e.jsx("h3", { style: { margin: 0, fontSize: 16 }, children: "대화 목록" }),
                  e.jsx("p", {
                    style: { margin: 0, fontSize: 13.5, color: "var(--fg2)" },
                    children: "이전 화면으로 돌아왔습니다. 검색어와 필터 조건은 유지됩니다.",
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    style: { display: "flex", justifyContent: "space-between", fontSize: 13 },
                    children: [
                      e.jsx("span", { className: "n4325-muted", children: "유지된 필터" }),
                      e.jsxs("span", {
                        children: [E, " · ", re, ne.trim() ? ` · "${ne.trim()}"` : ""],
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: { display: "flex", flexWrap: "wrap", gap: 8 },
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: () => Re(!1),
                        children: "검색 다시 열기",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "n4325-btn-outline",
                        onClick: () => c("report"),
                        children: "인라인 보고서 보기",
                      }),
                    ],
                  }),
                ],
              })
            : Mt
              ? e.jsxs("div", {
                  style: { display: "flex", flexDirection: "column", gap: 10 },
                  children: [
                    e.jsxs("div", {
                      className: "bar",
                      style: {
                        display: "flex",
                        flexWrap: "wrap",
                        alignItems: "center",
                        justifyContent: "space-between",
                        gap: 8,
                      },
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "n4325-btn-outline",
                          onClick: () => Ge(null),
                          children: "검색 결과로 돌아가기",
                        }),
                        e.jsx("span", { className: "n4325-badge", children: Mt.status }),
                      ],
                    }),
                    e.jsx("h3", { style: { margin: 0, fontSize: 16 }, children: Mt.title }),
                    e.jsxs("div", {
                      className: "pair",
                      style: { display: "flex", justifyContent: "space-between", fontSize: 13 },
                      children: [
                        e.jsx("span", {
                          className: "n4325-muted",
                          children: "프로젝트 · 프로바이더",
                        }),
                        e.jsxs("span", { children: [Mt.project, " · ", Mt.provider] }),
                      ],
                    }),
                    e.jsx("p", {
                      style: { margin: 0, fontSize: 13.5, color: "var(--fg2)" },
                      children: Mt.excerpt,
                    }),
                    e.jsxs("div", {
                      className: "bar",
                      style: { display: "flex", flexWrap: "wrap", gap: 8 },
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          onClick: () => c("report"),
                          children: "보고서 열기",
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "n4325-btn-outline",
                          onClick: () => c("metrics"),
                          children: "결정 카드 보기",
                        }),
                      ],
                    }),
                  ],
                })
              : e.jsxs("div", {
                  style: { display: "flex", flexDirection: "column", gap: 10 },
                  children: [
                    e.jsxs("div", {
                      className: "bar",
                      style: { display: "flex", flexWrap: "wrap", alignItems: "center", gap: 8 },
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "n4325-btn-outline",
                          onClick: () => Re(!0),
                          children: "이전 화면",
                        }),
                        e.jsx(NaraControls.Label, {
                          style: { flex: "1 1 160px", minWidth: 0 },
                          children: e.jsx(NaraControls.Input, {
                            className: "n4325-input",
                            type: "search",
                            "aria-label": "대화 검색어",
                            placeholder: "프로젝트와 대화 검색",
                            value: ne,
                            onChange: (le) => ie(le.target.value),
                          }),
                        }),
                        e.jsxs(NaraControls.Button, {
                          type: "button",
                          className: "n4325-btn-outline",
                          "aria-expanded": Be,
                          onClick: () => Ke((le) => !le),
                          children: ["필터", ze > 0 ? ` (${ze})` : ""],
                        }),
                      ],
                    }),
                    Be &&
                      e.jsxs("div", {
                        className: "n4325-tile",
                        "aria-label": "검색 필터",
                        style: { display: "flex", flexDirection: "column", gap: 8 },
                        children: [
                          e.jsxs("div", {
                            className: "n4325-split",
                            children: [
                              e.jsxs(NaraControls.Label, {
                                className: "n4325-field",
                                children: [
                                  "프로바이더",
                                  e.jsx(NaraControls.Select, {
                                    className: "n4325-input",
                                    value: E,
                                    onChange: (le) => L(le.target.value),
                                    children: $M.map((le) =>
                                      e.jsx(NaraControls.Option, { value: le, children: le }, le),
                                    ),
                                  }),
                                ],
                              }),
                              e.jsxs(NaraControls.Label, {
                                className: "n4325-field",
                                children: [
                                  "상태",
                                  e.jsx(NaraControls.Select, {
                                    className: "n4325-input",
                                    value: re,
                                    onChange: (le) => pe(le.target.value),
                                    children: _M.map((le) =>
                                      e.jsx(NaraControls.Option, { value: le, children: le }, le),
                                    ),
                                  }),
                                ],
                              }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "bar",
                            style: {
                              display: "flex",
                              flexWrap: "wrap",
                              justifyContent: "flex-end",
                              gap: 8,
                            },
                            children: [
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "n4325-btn-outline",
                                disabled: !ne && E === "전체" && re === "전체",
                                onClick: () => {
                                  ie(""), L("전체"), pe("전체");
                                },
                                children: "초기화",
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "primary",
                                onClick: () => Ke(!1),
                                children: "적용",
                              }),
                            ],
                          }),
                        ],
                      }),
                    e.jsxs("div", {
                      className: "pair",
                      style: { display: "flex", justifyContent: "space-between", fontSize: 12.5 },
                      children: [
                        e.jsx("span", { className: "n4325-muted", children: "검색 결과" }),
                        e.jsxs("span", { children: [Dt.length, "개"] }),
                      ],
                    }),
                    Dt.length === 0
                      ? e.jsxs("div", {
                          className: "n4325-notice",
                          children: [
                            e.jsx("p", {
                              style: { margin: "0 0 8px" },
                              children: "일치하는 대화가 없습니다.",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "n4325-btn-outline",
                              onClick: () => {
                                ie(""), L("전체"), pe("전체");
                              },
                              children: "전체 보기",
                            }),
                          ],
                        })
                      : e.jsx("div", {
                          style: { display: "flex", flexDirection: "column", gap: 8 },
                          children: Dt.map((le) =>
                            e.jsxs(
                              NaraControls.Button,
                              {
                                type: "button",
                                className: "n4325-row-btn",
                                onClick: () => Ge(le.id),
                                children: [
                                  e.jsxs("div", {
                                    className: "bar",
                                    style: {
                                      display: "flex",
                                      flexWrap: "wrap",
                                      alignItems: "center",
                                      justifyContent: "space-between",
                                      gap: 6,
                                      width: "100%",
                                    },
                                    children: [
                                      e.jsx("strong", {
                                        style: { fontSize: 13.5 },
                                        children: le.title,
                                      }),
                                      e.jsx("span", {
                                        className: "n4325-badge",
                                        children: le.status,
                                      }),
                                    ],
                                  }),
                                  e.jsxs("small", {
                                    children: [le.project, " · ", le.provider, " · ", le.time],
                                  }),
                                ],
                              },
                              le.id,
                            ),
                          ),
                        }),
                  ],
                }),
        }),
    ],
  });
}
const DC = "nara-step-4326-mcp-servers";
const Co = [
  { id: "claude-code", label: "Claude" },
  { id: "codex-cli", label: "Codex" },
  { id: "antigravity-local", label: "Antigravity" },
];
const yp = new Set(Co.map((l) => l.id));
const vp = [
  {
    id: "srv-docs",
    name: "문서 찾기",
    providerId: "claude-code",
    scope: "project",
    status: "connected",
    toolCount: 4,
  },
  {
    id: "srv-unknown",
    name: "구형 연동 도구",
    providerId: "legacy-unknown-mcp",
    scope: "project",
    status: "unknown",
    toolCount: 0,
  },
];
const xA = [
  {
    id: "tool-doc-search",
    installId: "inst-docs-01",
    name: "문서 검색",
    description: "프로젝트 설계 문서와 가이드를 찾습니다.",
  },
  {
    id: "tool-doc-read",
    installId: "inst-docs-01",
    name: "문서 읽기",
    description: "지정한 경로의 본문 내용을 요약합니다.",
  },
  {
    id: "tool-map-place",
    installId: "inst-map-02",
    name: "장소 찾기",
    description: "지도 좌표와 영업 시간을 조회합니다.",
  },
  {
    id: "tool-device-tap",
    installId: "inst-phone-03",
    name: "화면 확인",
    description: "연결된 시뮬레이터 상태를 읽습니다.",
  },
];
const nr = [
  {
    id: "stdio-docs",
    kind: "stdio",
    label: "문서 도구 (stdio)",
    name: "docs_helper",
    providerId: "claude-code",
    command: "demo-mcp-docs",
    args: "--mode read-only",
    url: "",
  },
  {
    id: "sse-search",
    kind: "sse",
    label: "검색 피드 (SSE)",
    name: "search_sse",
    providerId: "codex-cli",
    command: "",
    args: "",
    url: "https://mcp-demo.invalid/sse",
  },
  {
    id: "http-map",
    kind: "http",
    label: "지도 연동 (원격 HTTP)",
    name: "map_remote",
    providerId: "antigravity-local",
    command: "",
    args: "",
    url: "https://mcp-map.invalid/mcp",
  },
];
const jA = [
  { id: "bot-fridge", name: "냉장고", preset: 12 },
  { id: "bot-deposit", name: "입금", preset: 7 },
  { id: "bot-review", name: "리뷰", preset: 12 },
];
const pA = [
  {
    id: "hs-5173",
    port: 5173,
    name: "웹 개발 서버",
    source: "project",
    projectName: "운동 기록 앱",
    currentProject: !0,
    url: "http://localhost:5173",
  },
  {
    id: "hs-5174",
    port: 5174,
    name: "관리자 화면",
    source: "project",
    projectName: "운동 기록 앱",
    currentProject: !0,
    url: "http://localhost:5174",
  },
  {
    id: "hs-6006",
    port: 6006,
    name: "부품 갤러리",
    source: "other_project",
    projectName: "결제 서버",
    currentProject: !1,
    url: "http://localhost:6006",
  },
  {
    id: "hs-8081",
    port: 8081,
    name: "앱 묶음 서버",
    source: "other_project",
    projectName: "결제 서버",
    currentProject: !1,
    url: "http://localhost:8081",
  },
  {
    id: "hs-3000",
    port: 3e3,
    name: "로컬 API",
    source: "host",
    projectName: "이 Mac",
    currentProject: !1,
    url: "http://localhost:3000",
  },
];
const Ey = [
  { id: "proj-workout", name: "운동 기록 앱" },
  { id: "proj-billing", name: "결제 서버" },
];
const mA = [
  {
    id: "claude-1",
    providerId: "claude-code",
    providerLabel: "Claude",
    label: "개인 슬롯 1",
    email: "demo-claude-1@invalid",
    status: "verified",
  },
  {
    id: "claude-2",
    providerId: "claude-code",
    providerLabel: "Claude",
    label: "업무 슬롯 2",
    email: "demo-claude-2@invalid",
    status: "verified",
  },
  {
    id: "codex-1",
    providerId: "codex-cli",
    providerLabel: "Codex",
    label: "개발 슬롯 1",
    email: "demo-codex-1@invalid",
    status: "verified",
  },
  {
    id: "ag-1",
    providerId: "antigravity-local",
    providerLabel: "Antigravity",
    label: "실험 슬롯 1",
    email: "demo-ag-1@invalid",
    status: "needs_login",
  },
];
const bA = {
  "proj-workout": { "claude-code": "claude-1", "codex-cli": "codex-1" },
  "proj-billing": { "claude-code": "claude-1", "codex-cli": "codex-1" },
};
function gA() {
  try {
    const l = window.localStorage.getItem(DC);
    if (!l) return vp;
    const i = JSON.parse(l);
    return !Array.isArray(i) || i.length === 0 ? vp : i;
  } catch {
    return vp;
  }
}
function Ip(l) {
  try {
    window.localStorage.setItem(DC, JSON.stringify(l));
  } catch {
    return;
  }
}
function TC(l) {
  const i = l.trim();
  return !i || /\s/.test(i) || i.includes("://") || i.includes("/")
    ? !1
    : /^(?=.{1,253}$)(?:[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?\.)+[a-zA-Z]{2,63}$/.test(i);
}
function fA(l) {
  return /^[a-z][a-z0-9_-]{1,31}$/.test(l.trim());
}
function yA(l) {
  return /^https:\/\/[^\s/$.?#].[^\s]*$/i.test(l.trim());
}
function vA(l) {
  return [279, 280, 614, 615, 616, 617, 618, 619, 620, 928, 929].includes(l)
    ? "mcp"
    : [625, 626, 627, 633].includes(l)
      ? "network"
      : [794, 795, 796, 797, 798, 799, 800, 801, 803, 938].includes(l)
        ? "host"
        : [870, 871, 872, 873, 874, 875, 876].includes(l)
          ? "accounts"
          : "mcp";
}
const Vn = {
  display: "flex",
  flexDirection: "column",
  gap: 12,
  width: "100%",
  minWidth: 0,
  overflowWrap: "anywhere",
};
const va = {
  display: "flex",
  flexDirection: "column",
  gap: 4,
  fontSize: 13,
  color: "var(--fg2)",
  minWidth: 0,
};
const bi = {
  width: "100%",
  minWidth: 0,
  minHeight: 36,
  padding: "6px 10px",
  borderRadius: 9,
  border: "1px solid var(--line)",
  background: "var(--well)",
  color: "var(--fg)",
};
const Yl = (l) => ({
  border: "1px solid " + (l ? "var(--solid)" : "var(--line)"),
  background: l ? "var(--s3)" : "var(--s1)",
  color: l ? "var(--fg)" : "var(--fg2)",
  fontWeight: l ? 600 : 400,
  minHeight: 32,
  padding: "0 10px",
  borderRadius: 999,
  fontSize: 13,
});
const ko = (l) => ({
  display: "inline-flex",
  alignItems: "center",
  fontSize: 12,
  padding: "2px 8px",
  borderRadius: 999,
  border: "1px solid var(--line)",
  background: "var(--s2)",
  color:
    l === "ok"
      ? "var(--green)"
      : l === "err"
        ? "var(--red)"
        : l === "warn"
          ? "var(--amb)"
          : "var(--fg3)",
  whiteSpace: "nowrap",
});
const bl = (l) => ({
  padding: "9px 12px",
  borderRadius: 10,
  fontSize: 13,
  border: "1px solid var(--line)",
  background: l === "warn" ? "var(--ambs)" : "var(--s2)",
  color:
    l === "err"
      ? "var(--red)"
      : l === "ok"
        ? "var(--green)"
        : l === "warn"
          ? "var(--amb)"
          : "var(--fg2)",
});
function IA({ preset: l }) {
  return NaraBots.renderFace(React.createElement, { preset: l, size: 28 });
}
function CA({ line: l }) {
  const i =
      l === 280
        ? "registry"
        : l === 615
          ? "manual"
          : l === 619 || l === 620
            ? "catalog"
            : l === 928 || l === 929
              ? "connections"
              : "marketplace",
    [r, c] = React.useState("project"),
    [u, d] = React.useState(i),
    [h, x] = React.useState(gA),
    [j, p] = React.useState(l === 615),
    [y, g] = React.useState(null),
    [S, v] = React.useState("새 도구 서버"),
    [k, A] = React.useState(Co[0].id),
    [z, w] = React.useState(""),
    [N, T] = React.useState(""),
    [D, Z] = React.useState([279, 616, 617, 618].includes(l)),
    [H, U] = React.useState(l === 617 || l === 618 ? 2 : 1),
    [W, q] = React.useState(l === 616 ? "" : "claude-code"),
    [oe, J] = React.useState(l === 616 ? "" : "demo-token-4326"),
    [se, X] = React.useState("지도 연동"),
    [F, de] = React.useState(!1),
    [B, Y] = React.useState(""),
    [Q, ee] = React.useState(l === 618),
    [ce, O] = React.useState("tools"),
    [ne, ie] = React.useState("idle"),
    [E, L] = React.useState(""),
    [re, pe] = React.useState("success"),
    [Be, Ke] = React.useState(!1),
    [Xe, Ge] = React.useState(null),
    [De, Re] = React.useState(xA),
    [Le, bt] = React.useState(""),
    [Pe, jt] = React.useState(!0),
    [He, Ee] = React.useState(!0),
    [lt, Me] = React.useState(""),
    [tt, it] = React.useState(["registry-main.invalid"]),
    [ft, At] = React.useState(""),
    [Dt, Mt] = React.useState(nr[0].id),
    [ze, st] = React.useState(l === 619 || l === 620),
    [gt, le] = React.useState(nr[0].name),
    [me, et] = React.useState(nr[0].providerId),
    [at, It] = React.useState(nr[0].command),
    [pt, St] = React.useState(nr[0].args),
    [Et, Ze] = React.useState(nr[0].url),
    [Ie, Ce] = React.useState(!1),
    [Je, be] = React.useState(""),
    [kt, ye] = React.useState(""),
    [ot, dt] = React.useState([]),
    [ct, Jt] = React.useState("remote"),
    [cs, Bs] = React.useState("connected"),
    [Ds, Vs] = React.useState(!1),
    [ts, Os] = React.useState(!1),
    [yn, Ys] = React.useState(""),
    [Ft, _t] = React.useState("all"),
    [es, zs] = React.useState(["bot-deposit"]),
    [fs, wn] = React.useState("all"),
    [Ks, ys] = React.useState("all"),
    [Ls, jn] = React.useState(""),
    Qt = nr.find((ge) => ge.id === Dt) || nr[0],
    Ue = Qt.kind === "sse" ? Co.filter((ge) => ge.id === Qt.providerId) : Co,
    ht = De.filter((ge) => {
      const zt = Le.trim().toLowerCase();
      return zt
        ? ge.name.toLowerCase().includes(zt) ||
            ge.description.toLowerCase().includes(zt) ||
            ge.installId.toLowerCase().includes(zt)
        : !0;
    }),
    Gt = (ge) => {
      const zt = nr.find((Cs) => Cs.id === ge) || nr[0];
      Mt(zt.id),
        le(zt.name),
        et(zt.providerId),
        It(zt.command),
        St(zt.args),
        Ze(zt.url),
        be(""),
        ye(""),
        st(!0);
    },
    Ot = () => {
      if ((T(""), w(""), y)) {
        const Cs = h.find((an) => an.id === y);
        if (Cs && !yp.has(Cs.providerId)) {
          T("Unsupported MCP provider");
          return;
        }
        const js = h.map((an) =>
          an.id === y ? { ...an, name: S.trim() || an.name, providerId: k } : an,
        );
        x(js), Ip(js), g(null), p(!1), w(`수정됨 · ${k}`);
        return;
      }
      const ge = {
          id: `srv-${Date.now()}`,
          name: S.trim() || "새 도구 서버",
          providerId: k,
          scope: r,
          status: "saved",
          toolCount: 0,
        },
        zt = [...h, ge];
      x(zt), Ip(zt), p(!1), w(`저장됨 · ${k}`);
    },
    vs = (ge) => {
      if ((T(""), w(""), !yp.has(ge.providerId))) {
        T("Unsupported MCP provider");
        return;
      }
      const zt = h.filter((Cs) => Cs.id !== ge.id);
      x(zt), Ip(zt), w(`삭제됨 · ${ge.name}`);
    },
    Mn = (ge) => {
      if ((T(""), w(""), !yp.has(ge.providerId))) {
        T("No MCP server named");
        return;
      }
      w(`${ge.name} 연결 확인 완료 · 도구 ${ge.toolCount}개`);
    },
    _s = () => {
      if ((Y(""), !W)) {
        Y("에이전트를 먼저 선택해 주세요.");
        return;
      }
      if (!oe.trim()) {
        Y("필수 자격 증명(테스트 값)을 입력해 주세요.");
        return;
      }
      U(2), ie("idle"), L("");
    },
    xs = () => {
      J(""),
        ee(!1),
        Y(""),
        ie("idle"),
        L(""),
        U(1),
        Z(!1),
        Ge({ kind: "cancelled", message: "설치를 취소해 입력한 시크릿과 승인 상태를 비웠습니다." });
    },
    Yt = () => {
      ee(!1),
        ie("idle"),
        L(""),
        U(1),
        Y("승인 상태가 초기화되었습니다. 1단계 내용을 다시 확인해 주세요.");
    },
    en = () => {
      if (!Q) {
        ie("idle"), L("먼저 실행 내용 및 권한 확인 상자를 체크해 주세요.");
        return;
      }
      ce === "tools"
        ? (ie("passed"), L("연결 테스트 통과 · 도구 2개 확인됨"))
        : ce === "zero"
          ? (ie("zero"), L("연결 경고 · 사용 가능한 도구가 0개입니다."))
          : (ie("failed"), L("연결 실패 · 도구 목록 조회 단계에서 응답이 없습니다."));
    },
    Rs = () => {
      if (re === "conflict") {
        ee(!1), U(1), Y("요청이 만료되었거나 충돌했습니다. 다시 미리보기를 진행해 주세요.");
        return;
      }
      const ge = `inst-new-${De.length + 1}`,
        zt = { serverName: se, agent: W, syncNativeFiles: !1, installId: ge };
      Re((Cs) => [
        ...Cs,
        {
          id: `tool-new-${Cs.length + 1}`,
          installId: ge,
          name: `${se} 조회`,
          description: "방금 활성화한 모의 설치본 도구입니다.",
        },
      ]),
        Ge({ kind: "installed", payload: zt }),
        J(""),
        ee(!1),
        ie("idle"),
        Z(!1);
    },
    nn = () => {
      if ((At(""), !Pe || !He)) return;
      const ge = lt.trim().toLowerCase();
      if (!TC(ge)) {
        At("호스트명 형식이 올바르지 않습니다. (예: registry-demo.invalid)");
        return;
      }
      if (tt.includes(ge)) {
        At("이미 허용 목록에 있는 호스트입니다.");
        return;
      }
      it((zt) => [...zt, ge]), Me("");
    },
    tn = () => {
      if ((be(""), ye(""), !fA(gt))) {
        be("이름은 영문 소문자로 시작하고 2~32자(소문자·숫자·_·-)여야 합니다.");
        return;
      }
      if (Qt.kind === "stdio" && !at.trim()) {
        be("stdio 방식은 실행 명령이 필수입니다.");
        return;
      }
      if (Qt.kind !== "stdio" && !yA(Et)) {
        be("원격 주소는 https:// 형식이어야 합니다.");
        return;
      }
      dt((ge) => [...ge, { name: gt.trim(), providerId: me, kind: Qt.kind, scope: "user" }]),
        st(!1),
        ye("MCP 서버를 저장했습니다.");
    },
    Ws = (ge) => {
      zs((zt) => (zt.includes(ge) ? zt.filter((Cs) => Cs !== ge) : [...zt, ge]));
    },
    ln = () => {
      wn(Ft);
      const ge = Ft === "all" ? "전체 허용된 봇" : `선택한 봇 ${es.length}개`;
      jn(`저장됨 · ${ge} / 봇 기본값 ${Ks === "all" ? "전체" : "선택"}`);
    },
    je = !Q || ne === "testing" || ne === "failed" || Be || !oe.trim() || !W;
  return e.jsxs("div", {
    style: Vn,
    children: [
      e.jsxs("div", {
        className: "unit",
        style: Vn,
        children: [
          e.jsxs("div", {
            className: "between",
            style: { flexWrap: "wrap", gap: 8 },
            children: [
              e.jsx("h3", { children: "MCP 서버 · 도구 연결" }),
              e.jsxs(NaraControls.Label, {
                style: { display: "inline-flex", alignItems: "center", gap: 6, fontSize: 13 },
                children: [
                  e.jsx("span", { children: "범위" }),
                  e.jsxs(NaraControls.Select, {
                    "aria-label": "MCP 적용 범위",
                    value: r,
                    onChange: (ge) => c(ge.target.value),
                    style: { ...bi, width: "auto", minHeight: 32 },
                    children: [
                      e.jsx(NaraControls.Option, { value: "project", children: "이 프로젝트" }),
                      e.jsx(NaraControls.Option, { value: "user", children: "사용자 전체" }),
                    ],
                  }),
                ],
              }),
            ],
          }),
          e.jsx(SegmentControl, {
            label: "MCP 서버 · 도구 연결",
            variant: "pill",
            active: u,
            set: d,
            choices: [
              { value: "marketplace", text: "마켓플레이스" },
              { value: "manual", text: "설치됨 · 수동 설정", testId: "agents-mcp-subtab-manual" },
              { value: "registry", text: "원격 목록 호스트" },
              { value: "catalog", text: "커넥터 카탈로그" },
              { value: "connections", text: "연결 · 적용 범위" },
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "현재 범위" }),
              e.jsx("strong", { children: r === "project" ? "이 프로젝트" : "사용자 전체" }),
            ],
          }),
        ],
      }),
      u === "marketplace" &&
        e.jsxs("div", {
          className: "unit",
          style: Vn,
          children: [
            e.jsxs("div", {
              className: "between",
              style: { flexWrap: "wrap", gap: 8 },
              children: [
                e.jsx("h3", { children: "도구 설치 서랍 · 도구 검색" }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => {
                    U(1), Y(""), ee(!1), ie("idle"), L(""), Z(!0);
                  },
                  children: "설치 서랍 열기",
                }),
              ],
            }),
            (Xe == null ? void 0 : Xe.kind) === "installed" &&
              e.jsxs("div", {
                style: bl("ok"),
                children: [
                  "설치 확정됨 · ",
                  Xe.payload.serverName,
                  " (",
                  Xe.payload.installId,
                  ") · syncNativeFiles: ",
                  String(Xe.payload.syncNativeFiles),
                ],
              }),
            (Xe == null ? void 0 : Xe.kind) === "cancelled" &&
              e.jsx("div", { style: bl("warn"), children: Xe.message }),
            D &&
              e.jsxs("div", {
                className: "unit",
                style: {
                  ...Vn,
                  padding: 12,
                  borderRadius: 12,
                  background: "var(--card)",
                  border: "1px solid var(--line)",
                },
                children: [
                  e.jsxs("div", {
                    className: "between",
                    style: { flexWrap: "wrap", gap: 8 },
                    children: [
                      e.jsx("strong", {
                        children: H === 1 ? "1단계 · 설치 설정" : "실행 내용 및 권한 확인",
                      }),
                      e.jsx("span", {
                        style: ko("neutral"),
                        children: "syncNativeFiles: false 고정",
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "네이티브 파일 동기화" }),
                      e.jsx("strong", { children: "사용 안 함 (고정)" }),
                    ],
                  }),
                  H === 1 &&
                    e.jsxs(e.Fragment, {
                      children: [
                        e.jsxs(NaraControls.Label, {
                          style: va,
                          children: [
                            "서버 이름",
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              value: se,
                              onChange: (ge) => X(ge.target.value),
                              style: bi,
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: va,
                          children: [
                            "대상 에이전트",
                            e.jsxs(NaraControls.Select, {
                              "aria-label": "대상 에이전트",
                              value: W,
                              onChange: (ge) => q(ge.target.value),
                              style: bi,
                              children: [
                                e.jsx(NaraControls.Option, { value: "", children: "선택하세요" }),
                                Co.map((ge) =>
                                  e.jsx(NaraControls.Option, { value: ge.id, children: ge.label }, ge.id),
                                ),
                              ],
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: va,
                          children: [
                            "필수 자격 증명 (테스트 값)",
                            e.jsx(NaraControls.Input, {
                              type: "password",
                              placeholder: "가짜 테스트 값을 입력하세요",
                              value: oe,
                              onChange: (ge) => J(ge.target.value),
                              style: bi,
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: {
                            display: "inline-flex",
                            alignItems: "center",
                            gap: 6,
                            fontSize: 13,
                          },
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              checked: F,
                              onChange: (ge) => de(ge.target.checked),
                            }),
                            "미리보기 생성 중 상태 보기",
                          ],
                        }),
                        B && e.jsx("div", { role: "alert", style: bl("err"), children: B }),
                        e.jsxs("div", {
                          className: "bar",
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              "data-testid": "mcp-install-preview-btn",
                              disabled: F,
                              onClick: _s,
                              children: "1단계 · 실행 미리보기",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-testid": "mcp-install-cancel-btn",
                              onClick: xs,
                              children: "취소",
                            }),
                          ],
                        }),
                      ],
                    }),
                  H === 2 &&
                    e.jsxs(e.Fragment, {
                      children: [
                        e.jsxs("div", {
                          className: "pair",
                          children: [
                            e.jsx("span", { children: "실행 명령" }),
                            e.jsxs("code", {
                              children: ["demo-mcp --server ", se, " --sync false"],
                            }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "pair",
                          children: [
                            e.jsx("span", { children: "대상 에이전트" }),
                            e.jsx("strong", { children: W }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "pair",
                          children: [
                            e.jsx("span", { children: "자격 증명 길이" }),
                            e.jsxs("strong", { children: [oe.length, "자 (원문 숨김)"] }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: { display: "flex", alignItems: "center", gap: 8, fontSize: 13 },
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              "data-testid": "mcp-owner-confirm-checkbox",
                              checked: Q,
                              onChange: (ge) => {
                                ee(ge.target.checked),
                                  ge.target.checked && E.includes("체크해") && L("");
                              },
                            }),
                            "위 실행 내용과 권한 요청을 확인했습니다.",
                          ],
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          children: [
                            e.jsxs(NaraControls.Label, {
                              style: {
                                display: "inline-flex",
                                alignItems: "center",
                                gap: 6,
                                fontSize: 12,
                              },
                              children: [
                                "연결 시험 결과",
                                e.jsxs(NaraControls.Select, {
                                  "aria-label": "연결 시험 결과 선택",
                                  value: ce,
                                  onChange: (ge) => O(ge.target.value),
                                  style: { ...bi, width: "auto", minHeight: 30 },
                                  children: [
                                    e.jsx(NaraControls.Option, { value: "tools", children: "도구 2개 응답" }),
                                    e.jsx(NaraControls.Option, { value: "zero", children: "도구 0개 경고" }),
                                    e.jsx(NaraControls.Option, { value: "fail", children: "연결 실패" }),
                                  ],
                                }),
                              ],
                            }),
                            e.jsxs(NaraControls.Label, {
                              style: {
                                display: "inline-flex",
                                alignItems: "center",
                                gap: 6,
                                fontSize: 12,
                              },
                              children: [
                                "확정 응답",
                                e.jsxs(NaraControls.Select, {
                                  "aria-label": "설치 확정 응답 선택",
                                  value: re,
                                  onChange: (ge) => pe(ge.target.value),
                                  style: { ...bi, width: "auto", minHeight: 30 },
                                  children: [
                                    e.jsx(NaraControls.Option, { value: "success", children: "설치 성공" }),
                                    e.jsx(NaraControls.Option, { value: "conflict", children: "만료 · 충돌" }),
                                  ],
                                }),
                              ],
                            }),
                            e.jsxs(NaraControls.Label, {
                              style: {
                                display: "inline-flex",
                                alignItems: "center",
                                gap: 6,
                                fontSize: 12,
                              },
                              children: [
                                e.jsx(NaraControls.Input, {
                                  type: "checkbox",
                                  checked: Be,
                                  onChange: (ge) => Ke(ge.target.checked),
                                }),
                                "설치 중",
                              ],
                            }),
                          ],
                        }),
                        E &&
                          e.jsx("div", {
                            role: "status",
                            style: bl(ne === "passed" ? "ok" : ne === "zero" ? "warn" : "err"),
                            children: E,
                          }),
                        e.jsxs("div", {
                          className: "bar",
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-testid": "mcp-preview-test-btn",
                              onClick: en,
                              children: "연결 테스트",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              "data-testid": "mcp-install-confirm-btn",
                              disabled: je,
                              onClick: Rs,
                              children: "2단계 · 설치 확정",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-testid": "mcp-install-back-btn",
                              onClick: Yt,
                              children: "이전 단계",
                            }),
                          ],
                        }),
                      ],
                    }),
                ],
              }),
            e.jsxs("div", {
              className: "unit",
              style: Vn,
              children: [
                e.jsxs(NaraControls.Label, {
                  style: va,
                  children: [
                    "활성 도구 검색 (이름 · 설명 · 설치본 ID)",
                    e.jsx(NaraControls.Input, {
                      type: "search",
                      "data-testid": "mcp-tool-search-input",
                      placeholder: "예: 지도, 요약, inst-docs-01",
                      value: Le,
                      onChange: (ge) => bt(ge.target.value),
                      style: bi,
                    }),
                  ],
                }),
                e.jsxs("small", { children: [ht.length, "개 표시 중"] }),
                ht.length === 0
                  ? e.jsx("p", {
                      children: e.jsx("small", { children: "일치하는 도구가 없습니다." }),
                    })
                  : ht.map((ge) =>
                      e.jsxs(
                        "div",
                        {
                          className: "pair",
                          style: { flexWrap: "wrap", gap: 6 },
                          children: [
                            e.jsxs("div", {
                              children: [
                                e.jsx("strong", { children: ge.name }),
                                e.jsx("div", {
                                  children: e.jsx("small", { children: ge.description }),
                                }),
                              ],
                            }),
                            e.jsx("span", { style: ko("neutral"), children: ge.installId }),
                          ],
                        },
                        ge.id,
                      ),
                    ),
              ],
            }),
          ],
        }),
      u === "manual" &&
        e.jsxs("div", {
          className: "unit",
          style: Vn,
          children: [
            e.jsxs("div", {
              className: "between",
              style: { flexWrap: "wrap", gap: 8 },
              children: [
                e.jsxs("h3", {
                  children: [
                    "설치됨 · 수동 설정 (",
                    r === "project" ? "이 프로젝트" : "사용자 전체",
                    ")",
                  ],
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => {
                    g(null), v("새 도구 서버"), A(Co[0].id), T(""), p(!0);
                  },
                  children: "Add server",
                }),
              ],
            }),
            N && e.jsx("div", { role: "alert", style: bl("err"), children: N }),
            z && e.jsx("div", { role: "status", style: bl("ok"), children: z }),
            h.map((ge) =>
              e.jsxs(
                "div",
                {
                  style: {
                    display: "flex",
                    flexWrap: "wrap",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 8,
                    padding: "10px 12px",
                    borderRadius: 10,
                    border: "1px solid var(--line)",
                    background: "var(--card)",
                  },
                  children: [
                    e.jsxs("div", {
                      children: [
                        e.jsx("strong", { children: ge.name }),
                        e.jsx("div", {
                          children: e.jsxs("small", { children: ["프로바이더: ", ge.providerId] }),
                        }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "bar",
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => Mn(ge),
                          children: "시험",
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => {
                            g(ge.id), v(ge.name), A(ge.providerId), T(""), p(!0);
                          },
                          children: "수정",
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => vs(ge),
                          children: "삭제",
                        }),
                      ],
                    }),
                  ],
                },
                ge.id,
              ),
            ),
            j &&
              e.jsxs("div", {
                style: {
                  ...Vn,
                  padding: 12,
                  borderRadius: 12,
                  border: "1px solid var(--line)",
                  background: "var(--card)",
                },
                children: [
                  e.jsx("strong", { children: y ? "MCP 서버 수정" : "MCP 서버 추가" }),
                  e.jsxs(NaraControls.Label, {
                    style: va,
                    children: [
                      "서버 이름",
                      e.jsx(NaraControls.Input, {
                        type: "text",
                        value: S,
                        onChange: (ge) => v(ge.target.value),
                        style: bi,
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    children: [
                      e.jsx("small", { children: "프로바이더 선택 (서버 순서대로 표시)" }),
                      e.jsx("div", {
                        className: "bar",
                        style: { marginTop: 6 },
                        children: Co.map((ge) =>
                          e.jsxs(
                            NaraControls.Button,
                            {
                              type: "button",
                              "data-testid": "mcp-provider-choice",
                              "data-provider-id": ge.id,
                              "aria-pressed": k === ge.id,
                              style: Yl(k === ge.id),
                              onClick: () => A(ge.id),
                              children: [ge.label, " (", ge.id, ")"],
                            },
                            ge.id,
                          ),
                        ),
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: Ot,
                        children: y ? "Review & save" : "저장",
                      }),
                      e.jsx(NaraControls.Button, { type: "button", onClick: () => p(!1), children: "닫기" }),
                    ],
                  }),
                ],
              }),
          ],
        }),
      u === "registry" &&
        e.jsxs("div", {
          className: "unit",
          style: Vn,
          children: [
            e.jsx("h3", { children: "원격 MCP 레지스트리 허용 호스트" }),
            e.jsxs("div", {
              className: "bar",
              children: [
                e.jsxs(NaraControls.Label, {
                  style: { display: "inline-flex", alignItems: "center", gap: 6, fontSize: 13 },
                  children: [
                    e.jsx(NaraControls.Input, {
                      type: "checkbox",
                      checked: Pe,
                      onChange: (ge) => jt(ge.target.checked),
                    }),
                    "소유자 권한",
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: { display: "inline-flex", alignItems: "center", gap: 6, fontSize: 13 },
                  children: [
                    e.jsx(NaraControls.Input, {
                      type: "checkbox",
                      checked: He,
                      onChange: (ge) => Ee(ge.target.checked),
                    }),
                    "연결 유지",
                  ],
                }),
              ],
            }),
            e.jsxs(NaraControls.Label, {
              style: va,
              children: [
                "허용할 호스트명",
                e.jsx(NaraControls.Input, {
                  type: "text",
                  "data-testid": "mcp-remote-registry-host-input",
                  placeholder: "registry-demo.invalid",
                  value: lt,
                  disabled: !Pe || !He,
                  onChange: (ge) => {
                    Me(ge.target.value), ft && At("");
                  },
                  style: bi,
                }),
              ],
            }),
            ft && e.jsx("div", { role: "alert", style: bl("err"), children: ft }),
            e.jsx("div", {
              className: "bar",
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                "data-testid": "mcp-remote-registry-host-add",
                disabled: !Pe || !He,
                onClick: nn,
                children: "추가",
              }),
            }),
            e.jsx("div", {
              className: "bar",
              children: tt.map((ge) => e.jsx("span", { style: ko("ok"), children: ge }, ge)),
            }),
            (!Pe || !He) &&
              e.jsx("p", {
                children: e.jsx("small", {
                  children: "소유자 권한과 연결이 모두 유지될 때만 호스트를 추가할 수 있습니다.",
                }),
              }),
          ],
        }),
      u === "catalog" &&
        e.jsxs("div", {
          className: "unit",
          style: Vn,
          children: [
            e.jsx("h3", { children: "커넥터·MCP 카탈로그" }),
            e.jsx("div", {
              className: "bar",
              children: nr.map((ge) =>
                e.jsxs(
                  NaraControls.Button,
                  {
                    type: "button",
                    style: Yl(Dt === ge.id),
                    onClick: () => Gt(ge.id),
                    children: [ge.label, " · 슬롯 구성"],
                  },
                  ge.id,
                ),
              ),
            }),
            kt && e.jsx("div", { role: "status", style: bl("ok"), children: kt }),
            ze &&
              e.jsxs("div", {
                style: {
                  ...Vn,
                  padding: 12,
                  borderRadius: 12,
                  border: "1px solid var(--line)",
                  background: "var(--card)",
                },
                children: [
                  Je && e.jsx("div", { role: "alert", style: bl("err"), children: Je }),
                  e.jsxs(NaraControls.Label, {
                    style: va,
                    children: [
                      "커넥터 이름",
                      e.jsx(NaraControls.Input, {
                        type: "text",
                        "data-testid": "catalog-mcp-name-input",
                        value: gt,
                        onChange: (ge) => le(ge.target.value),
                        style: bi,
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: va,
                    children: [
                      "제공자",
                      e.jsx(NaraControls.Select, {
                        "data-testid": "catalog-mcp-provider-select",
                        value: me,
                        onChange: (ge) => et(ge.target.value),
                        style: bi,
                        children: Ue.map((ge) =>
                          e.jsx(NaraControls.Option, { value: ge.id, children: ge.label }, ge.id),
                        ),
                      }),
                    ],
                  }),
                  Qt.kind === "stdio"
                    ? e.jsxs(e.Fragment, {
                        children: [
                          e.jsxs(NaraControls.Label, {
                            style: va,
                            children: [
                              "실행 명령",
                              e.jsx(NaraControls.Input, {
                                type: "text",
                                "data-testid": "catalog-mcp-command-input",
                                value: at,
                                onChange: (ge) => It(ge.target.value),
                                style: bi,
                              }),
                            ],
                          }),
                          e.jsxs(NaraControls.Label, {
                            style: va,
                            children: [
                              "실행 인수",
                              e.jsx(NaraControls.Input, {
                                type: "text",
                                "data-testid": "catalog-mcp-args-input",
                                value: pt,
                                onChange: (ge) => St(ge.target.value),
                                style: bi,
                              }),
                            ],
                          }),
                        ],
                      })
                    : e.jsxs(NaraControls.Label, {
                        style: va,
                        children: [
                          "원격 주소 (https://)",
                          e.jsx(NaraControls.Input, {
                            type: "text",
                            "data-testid": "catalog-mcp-url-input",
                            value: Et,
                            onChange: (ge) => Ze(ge.target.value),
                            style: bi,
                          }),
                        ],
                      }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      e.jsxs(NaraControls.Label, {
                        style: {
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 6,
                          fontSize: 12,
                        },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            checked: Ie,
                            onChange: (ge) => Ce(ge.target.checked),
                          }),
                          "저장 중 상태",
                        ],
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        "data-testid": "catalog-mcp-save-btn",
                        disabled: Ie,
                        onClick: tn,
                        children: "MCP 서버 저장",
                      }),
                    ],
                  }),
                ],
              }),
            ot.length > 0 &&
              e.jsxs("div", {
                className: "unit",
                style: Vn,
                children: [
                  e.jsx("small", { children: "저장된 사용자 범위 커넥터" }),
                  ot.map((ge, zt) =>
                    e.jsxs(
                      "div",
                      {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: ge.name }),
                          e.jsxs("strong", {
                            children: [ge.kind, " · ", ge.providerId, " · ", ge.scope],
                          }),
                        ],
                      },
                      `${ge.name}-${zt}`,
                    ),
                  ),
                ],
              }),
          ],
        }),
      u === "connections" &&
        e.jsxs("div", {
          className: "unit",
          style: Vn,
          children: [
            e.jsx("h3", { children: "MCP 연결 방식 및 적용 범위" }),
            e.jsxs("div", {
              className: "pair",
              children: [
                e.jsx("span", { children: "연결 상태" }),
                e.jsx("strong", { children: cs === "connected" ? `연결됨 (${ct})` : "해제됨" }),
              ],
            }),
            e.jsxs("div", {
              className: "bar",
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  "data-testid": "connections-mcp-remote-btn",
                  style: Yl(ct === "remote"),
                  onClick: () => {
                    Jt("remote"), Bs("connected"), Ys("원격 연결 모드로 전환했습니다.");
                  },
                  children: "원격 연결",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  "data-testid": "connections-mcp-custom-btn",
                  style: Yl(ct === "custom"),
                  onClick: () => {
                    Jt("custom"), Bs("connected"), Ys("사용자 지정 연결 모드로 전환했습니다.");
                  },
                  children: "사용자 지정",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  "data-testid": "connections-mcp-test-btn",
                  onClick: () =>
                    Ys(`${ct === "remote" ? "원격" : "사용자 지정"} 연결 시험 통과 · 도구 3개`),
                  children: "연결 시험",
                }),
                e.jsxs(NaraControls.Button, {
                  type: "button",
                  "data-testid": "connections-mcp-agent-config-toggle",
                  "aria-expanded": Ds,
                  onClick: () => Vs((ge) => !ge),
                  children: ["에이전트 설정 ", Ds ? "접기" : "펼치기"],
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  "data-testid": "connections-mcp-disconnect-btn",
                  onClick: () => Os(!0),
                  children: "연결 해제",
                }),
              ],
            }),
            yn &&
              e.jsx("div", {
                role: "status",
                style: bl(cs === "connected" ? "ok" : "warn"),
                children: yn,
              }),
            Ds &&
              e.jsxs("div", {
                className: "pair",
                children: [
                  e.jsx("span", { children: "에이전트 노출" }),
                  e.jsx("strong", { children: "Claude · Codex · Antigravity 개별 분리" }),
                ],
              }),
            ts &&
              e.jsxs("div", {
                style: bl("warn"),
                children: [
                  e.jsx("p", { children: "이 MCP 연결을 해제할까요?" }),
                  e.jsxs("div", {
                    className: "bar",
                    style: { marginTop: 8 },
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "connections-mcp-disconnect-confirm",
                        onClick: () => {
                          Bs("disconnected"), Os(!1), Ys("MCP 연결이 해제되었습니다.");
                        },
                        children: "해제 확인",
                      }),
                      e.jsx(NaraControls.Button, { type: "button", onClick: () => Os(!1), children: "취소" }),
                    ],
                  }),
                ],
              }),
            e.jsxs("div", {
              className: "unit",
              style: { ...Vn, paddingTop: 10, borderTop: "1px solid var(--line)" },
              children: [
                e.jsx("strong", { children: "도구 적용 범위" }),
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "connections-mcp-scope-all",
                      "aria-pressed": Ft === "all",
                      style: Yl(Ft === "all"),
                      onClick: () => _t("all"),
                      children: "전체 봇",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "connections-mcp-scope-selected",
                      "aria-pressed": Ft === "selected",
                      style: Yl(Ft === "selected"),
                      onClick: () => _t("selected"),
                      children: "선택한 봇",
                    }),
                  ],
                }),
                Ft === "selected" &&
                  e.jsx("div", {
                    className: "bar",
                    children: jA.map((ge) =>
                      e.jsxs(
                        NaraControls.Label,
                        {
                          style: {
                            display: "inline-flex",
                            alignItems: "center",
                            gap: 6,
                            padding: "4px 8px",
                            borderRadius: 10,
                            border: "1px solid var(--line)",
                            background: "var(--card)",
                          },
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              checked: es.includes(ge.id),
                              onChange: () => Ws(ge.id),
                            }),
                            e.jsx(IA, { preset: ge.preset }),
                            e.jsx("span", { children: ge.name }),
                          ],
                        },
                        ge.id,
                      ),
                    ),
                  }),
                e.jsx("small", { children: "봇 등록 기본 범위" }),
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "mcp-bot-scope-all",
                      "aria-pressed": Ks === "all",
                      style: Yl(Ks === "all"),
                      onClick: () => ys("all"),
                      children: "봇 전체 허용",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "mcp-bot-scope-selected",
                      "aria-pressed": Ks === "selected",
                      style: Yl(Ks === "selected"),
                      onClick: () => ys("selected"),
                      children: "봇별 선택 허용",
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      "data-testid": "connections-mcp-scope-save-btn",
                      onClick: ln,
                      children: "적용 범위 저장",
                    }),
                    e.jsxs("span", {
                      style: ko("neutral"),
                      children: ["현재 저장: ", fs === "all" ? "전체" : `선택 ${es.length}개`],
                    }),
                  ],
                }),
                Ls && e.jsx("div", { role: "status", style: bl("ok"), children: Ls }),
              ],
            }),
          ],
        }),
    ],
  });
}
function SA() {
  const [l, i] = React.useState("local"),
    [r, c] = React.useState(!0),
    [u, d] = React.useState(!1),
    [h, x] = React.useState(!1),
    [j, p] = React.useState([]),
    [y, g] = React.useState(""),
    [S, v] = React.useState(["api-demo.invalid", "hook-demo.invalid"]),
    [k, A] = React.useState(""),
    [z, w] = React.useState(""),
    [N, T] = React.useState(!1),
    D = () => {
      if ((g(""), h)) {
        p((H) => [...H, "DELETE /api/network/password → 실패"]),
          g("비밀번호를 지우지 못했습니다. 다시 시도해 주세요.");
        return;
      }
      p((H) => [...H, "DELETE /api/network/password → 성공"]), c(!1), d(!1);
    },
    Z = () => {
      w("");
      const H = k.trim().toLowerCase();
      if (!TC(H)) {
        w("올바른 호스트명을 입력해 주세요. (예: stage-demo.invalid)");
        return;
      }
      if (S.includes(H)) {
        w("이미 등록된 호스트입니다.");
        return;
      }
      v((U) => [...U, H]), A("");
    };
  return e.jsxs("div", {
    style: Vn,
    children: [
      e.jsxs("div", {
        className: "unit",
        style: Vn,
        children: [
          e.jsxs("div", {
            className: "between",
            style: { flexWrap: "wrap", gap: 8 },
            children: [
              e.jsx("h3", { children: "네트워크 접근" }),
              e.jsxs("div", {
                className: "bar",
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    style: Yl(l === "local"),
                    onClick: () => i("local"),
                    children: "이 컴퓨터",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    style: Yl(l === "remote"),
                    onClick: () => i("remote"),
                    children: "원격 기기",
                  }),
                ],
              }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "직접 외부 개방" }),
              e.jsx(ToggleSwitch, { label: "직접 외부 개방", on: false, disabled: true, "data-testid": "network-toggle" }),
            ],
          }),
          e.jsx("p", {
            children: e.jsx("small", {
              children:
                "휴대폰은 Tailscale로 연결해 주세요. 비밀번호 접속과 직접 개방은 꺼져 있습니다.",
            }),
          }),
          l === "local"
            ? e.jsxs(e.Fragment, {
                children: [
                  e.jsxs(NaraControls.Label, {
                    style: va,
                    children: [
                      "접속 비밀번호 (비활성)",
                      e.jsx(NaraControls.Input, {
                        type: "password",
                        "data-testid": "network-password-input",
                        placeholder: "사용 중지됨",
                        disabled: !0,
                        style: bi,
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      e.jsx(NaraControls.Button, { type: "button", disabled: !0, children: "저장" }),
                      e.jsx(NaraControls.Button, { type: "button", disabled: !0, children: "자동 만들기" }),
                    ],
                  }),
                  r
                    ? e.jsxs("div", {
                        style: bl("warn"),
                        children: [
                          e.jsx("p", {
                            children: "저장된 비밀번호가 있지만 지금은 쓰이지 않습니다.",
                          }),
                          e.jsxs("div", {
                            className: "bar",
                            style: { marginTop: 8 },
                            children: [
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                "data-testid": "network-password-delete-btn",
                                onClick: () => {
                                  g(""), d(!0);
                                },
                                children: "저장된 비밀번호 삭제",
                              }),
                              e.jsxs(NaraControls.Label, {
                                style: {
                                  display: "inline-flex",
                                  alignItems: "center",
                                  gap: 6,
                                  fontSize: 12,
                                },
                                children: [
                                  e.jsx(NaraControls.Input, {
                                    type: "checkbox",
                                    checked: h,
                                    onChange: (H) => x(H.target.checked),
                                  }),
                                  "삭제 실패 상황 보기",
                                ],
                              }),
                            ],
                          }),
                        ],
                      })
                    : e.jsx("div", {
                        role: "status",
                        style: bl("ok"),
                        children: "저장된 비밀번호가 없습니다.",
                      }),
                  u &&
                    e.jsxs(NaraControls.DialogPanel, {
                      role: "dialog",
                      "aria-label": "비밀번호 삭제 확인",
                      style: {
                        ...Vn,
                        padding: 12,
                        borderRadius: 12,
                        border: "1px solid var(--line)",
                        background: "var(--card)",
                      },
                      children: [
                        e.jsx("strong", { children: "저장된 비밀번호를 삭제할까요?" }),
                        y && e.jsx("div", { role: "alert", style: bl("err"), children: y }),
                        e.jsxs("div", {
                          className: "bar",
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-testid": "network-password-delete-cancel",
                              onClick: () => {
                                g(""), d(!1);
                              },
                              children: "취소",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              "data-testid": "network-password-delete-confirm",
                              onClick: D,
                              children: "삭제 확인",
                            }),
                          ],
                        }),
                      ],
                    }),
                  j.length > 0 && e.jsxs("small", { children: ["최근 요청: ", j[j.length - 1]] }),
                ],
              })
            : e.jsx("p", {
                children: e.jsx("small", {
                  children: "원격 기기에서는 비밀번호 입력 칸과 삭제 버튼이 표시되지 않습니다.",
                }),
              }),
        ],
      }),
      e.jsxs("div", {
        className: "unit",
        style: Vn,
        children: [
          e.jsx("h3", { children: "HTTP 엔드포인트 허용 호스트" }),
          e.jsxs(NaraControls.Label, {
            style: va,
            children: [
              "추가할 호스트",
              e.jsx(NaraControls.Input, {
                type: "text",
                "data-testid": "http-endpoint-host-input",
                placeholder: "예: stage-demo.invalid",
                value: k,
                onChange: (H) => {
                  A(H.target.value), z && w("");
                },
                style: bi,
              }),
            ],
          }),
          z && e.jsx("div", { role: "alert", style: bl("err"), children: z }),
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                "data-testid": "http-endpoint-host-add",
                disabled: N,
                onClick: Z,
                children: "추가",
              }),
              e.jsxs(NaraControls.Label, {
                style: { display: "inline-flex", alignItems: "center", gap: 6, fontSize: 12 },
                children: [
                  e.jsx(NaraControls.Input, {
                    type: "checkbox",
                    checked: N,
                    onChange: (H) => T(H.target.checked),
                  }),
                  "저장 중",
                ],
              }),
            ],
          }),
          e.jsx("div", {
            className: "bar",
            children: S.map((H) => e.jsx("span", { style: ko("ok"), children: H }, H)),
          }),
        ],
      }),
    ],
  });
}
function kA({ line: l }) {
  const [i, r] = React.useState(l === 800 || l === 801 ? "ios" : l === 803 ? "android" : "web"),
    [c, u] = React.useState(l === 795 ? "mobile" : "wide"),
    [d, h] = React.useState("local-mac"),
    [x, j] = React.useState(l !== 795),
    [p, y] = React.useState(l === 794),
    [g, S] = React.useState(!1),
    [v, k] = React.useState("session"),
    [A, z] = React.useState(!1),
    [w, N] = React.useState(!0),
    [T, D] = React.useState(!1),
    [Z, H] = React.useState(""),
    [U, W] = React.useState(""),
    [q, oe] = React.useState(!1),
    [J, se] = React.useState(""),
    X =
      d === "local-mac"
        ? "로컬 · 이 Mac"
        : d === "local-pc"
          ? "로컬 · 이 컴퓨터"
          : "원격 · 작업용 미니PC",
    F = A ? [] : pA,
    de = c === "mobile" && !x,
    B = de ? F.filter((O) => O.source === "project") : F,
    Y = T ? B : B.slice(0, 3),
    Q = () => {
      c === "wide" && p
        ? (y(!1), W("옆 칸을 닫고 우측 스택 개요를 표시합니다."))
        : (S(!0), W("호스트 상태 시트를 열었습니다."));
    },
    ee = (O) => {
      O.currentProject
        ? W(`앱 안 패널에서 ${O.name} (${O.port})를 열었습니다.`)
        : c !== "mobile" && W(`새 창에서 ${O.projectName} · ${O.name} 열기(모의)`);
    },
    ce = (O, ne) =>
      B.length === 0
        ? e.jsxs("div", {
            className: "unit",
            "data-testid": "host-servers-section",
            children: [
              e.jsxs("div", {
                className: "between",
                children: [
                  e.jsx("span", { children: "실행 중인 서버" }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "host-servers-toggle",
                    disabled: !0,
                    children: "없음",
                  }),
                ],
              }),
              e.jsx("p", {
                "data-testid": "host-servers-empty",
                children: e.jsx("small", { children: "실행 중인 서버가 없습니다." }),
              }),
            ],
          })
        : e.jsxs("div", {
            className: "unit",
            "data-testid": "host-servers-section",
            style: Vn,
            children: [
              e.jsxs(NaraControls.Button, {
                type: "button",
                "data-testid": "host-servers-toggle",
                "aria-expanded": w,
                onClick: () => N((ie) => !ie),
                style: { justifyContent: "space-between", width: "100%" },
                children: [
                  e.jsxs("span", { children: ["실행 중인 서버 ", B.length] }),
                  e.jsx("span", { children: w ? "접기" : "펼치기" }),
                ],
              }),
              w &&
                e.jsxs(e.Fragment, {
                  children: [
                    Y.map((ie) => {
                      const E = ne ? `host-server-row-${ie.port}` : "host-server-row",
                        L = c === "mobile" && !ie.currentProject;
                      return e.jsxs(
                        "div",
                        {
                          style: {
                            display: "flex",
                            flexWrap: "wrap",
                            alignItems: "center",
                            justifyContent: "space-between",
                            gap: 8,
                            padding: "6px 8px",
                            borderRadius: 9,
                            border: "1px solid var(--line)",
                            background: "var(--card)",
                          },
                          children: [
                            L
                              ? e.jsxs("div", {
                                  "data-testid": E,
                                  children: [
                                    e.jsx("strong", { children: ie.name }),
                                    e.jsx("div", {
                                      children: e.jsxs("small", {
                                        children: [
                                          ie.projectName,
                                          " · :",
                                          ie.port,
                                          " (모바일 타 프로젝트 이동 비활성)",
                                        ],
                                      }),
                                    }),
                                  ],
                                })
                              : e.jsx(NaraControls.Button, {
                                  type: "button",
                                  "data-testid": E,
                                  onClick: () => ee(ie),
                                  style: { flex: 1, minWidth: 140 },
                                  children: e.jsxs("span", {
                                    children: [
                                      e.jsx("strong", { children: ie.name }),
                                      e.jsx("br", {}),
                                      e.jsxs("small", {
                                        children: [ie.projectName, " · :", ie.port],
                                      }),
                                    ],
                                  }),
                                }),
                            O &&
                              c !== "mobile" &&
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                "data-testid": "host-server-copy",
                                onClick: () => H(ie.url),
                                children: "주소 복사",
                              }),
                          ],
                        },
                        ie.id,
                      );
                    }),
                    B.length > 3 &&
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "host-servers-more",
                        onClick: () => D((ie) => !ie),
                        children: T ? "앞의 3개만 보기" : `나머지 ${B.length - 3}개 더 보기`,
                      }),
                  ],
                }),
            ],
          });
  return e.jsxs("div", {
    style: Vn,
    children: [
      e.jsxs("div", {
        className: "unit",
        style: Vn,
        children: [
          e.jsxs("div", {
            className: "between",
            style: { flexWrap: "wrap", gap: 8 },
            children: [
              e.jsx("h3", { children: "실행 컴퓨터 · 호스트 상태" }),
              e.jsxs("div", {
                className: "bar",
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    style: Yl(i === "web"),
                    onClick: () => r("web"),
                    children: "웹",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    style: Yl(i === "ios"),
                    onClick: () => r("ios"),
                    children: "iOS",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    style: Yl(i === "android"),
                    onClick: () => r("android"),
                    children: "Android",
                  }),
                ],
              }),
            ],
          }),
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsxs(NaraControls.Label, {
                style: { display: "inline-flex", alignItems: "center", gap: 6, fontSize: 12 },
                children: [
                  "화면 폭",
                  e.jsxs(NaraControls.Select, {
                    "aria-label": "화면 폭 선택",
                    value: c,
                    onChange: (O) => u(O.target.value),
                    style: { ...bi, width: "auto", minHeight: 30 },
                    children: [
                      e.jsx(NaraControls.Option, { value: "wide", children: "1181px 이상" }),
                      e.jsx(NaraControls.Option, { value: "narrow", children: "1180px 이하" }),
                      e.jsx(NaraControls.Option, { value: "mobile", children: "모바일 768px 미만" }),
                    ],
                  }),
                ],
              }),
              e.jsxs(NaraControls.Label, {
                style: { display: "inline-flex", alignItems: "center", gap: 6, fontSize: 12 },
                children: [
                  "호스트",
                  e.jsxs(NaraControls.Select, {
                    "aria-label": "호스트 종류 선택",
                    value: d,
                    onChange: (O) => h(O.target.value),
                    style: { ...bi, width: "auto", minHeight: 30 },
                    children: [
                      e.jsx(NaraControls.Option, { value: "local-mac", children: "로컬 · 이 Mac" }),
                      e.jsx(NaraControls.Option, { value: "local-pc", children: "로컬 · 이 컴퓨터" }),
                      e.jsx(NaraControls.Option, { value: "remote", children: "원격 · 작업용 미니PC" }),
                    ],
                  }),
                ],
              }),
              e.jsxs(NaraControls.Label, {
                style: { display: "inline-flex", alignItems: "center", gap: 6, fontSize: 12 },
                children: [
                  e.jsx(NaraControls.Input, {
                    type: "checkbox",
                    checked: x,
                    onChange: (O) => {
                      j(O.target.checked), se("");
                    },
                  }),
                  "자원 압박 알림",
                ],
              }),
              e.jsxs(NaraControls.Label, {
                style: { display: "inline-flex", alignItems: "center", gap: 6, fontSize: 12 },
                children: [
                  e.jsx(NaraControls.Input, {
                    type: "checkbox",
                    checked: A,
                    onChange: (O) => z(O.target.checked),
                  }),
                  "서버 0개",
                ],
              }),
            ],
          }),
        ],
      }),
      v === "channels" &&
        e.jsxs("div", {
          role: "status",
          style: bl("ok"),
          children: [
            e.jsxs("div", {
              className: "between",
              style: { flexWrap: "wrap", gap: 8 },
              children: [
                e.jsx("strong", { children: "호스트·연결 관리 화면 (/channels)" }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  onClick: () => k("session"),
                  children: "대화로 돌아가기",
                }),
              ],
            }),
            e.jsx("p", {
              children: e.jsxs("small", { children: ["현재 선택된 실행 컴퓨터: ", X] }),
            }),
          ],
        }),
      e.jsx("div", {
        className: "unit",
        style: Vn,
        children: e.jsxs("div", {
          className: "bar",
          children: [
            e.jsxs(NaraControls.Button, {
              type: "button",
              "data-testid": "host-switcher-current",
              style: Yl(!0),
              onClick: () => h((O) => (O === "remote" ? "local-mac" : "remote")),
              children: ["현재: ", X],
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              "data-testid": "host-switcher-manage",
              onClick: () => k("channels"),
              children: "컴퓨터 관리 열기",
            }),
          ],
        }),
      }),
      i === "web" &&
        e.jsxs(e.Fragment, {
          children: [
            x &&
              !J &&
              e.jsxs("div", {
                "data-testid": "host-resource-alert",
                style: bl("warn"),
                children: [
                  e.jsxs("div", {
                    className: "between",
                    style: { flexWrap: "wrap", gap: 8 },
                    children: [
                      e.jsx("span", { children: "메모리 사용률이 높습니다 (88%)" }),
                      e.jsxs("div", {
                        className: "bar",
                        children: [
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "host-resource-bar-view",
                            onClick: Q,
                            children: "보기",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "host-alert-more",
                            "aria-expanded": q,
                            onClick: () => oe((O) => !O),
                            children: "숨김 선택",
                          }),
                        ],
                      }),
                    ],
                  }),
                  q &&
                    e.jsxs("div", {
                      className: "bar",
                      style: { marginTop: 8 },
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-testid": "host-alert-mute-clear",
                          onClick: () => {
                            se("해제될 때까지 숨김됨"), oe(!1);
                          },
                          children: "해제될 때까지",
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-testid": "host-alert-mute-hour",
                          onClick: () => {
                            se("1시간 동안 숨김됨"), oe(!1);
                          },
                          children: "1시간",
                        }),
                      ],
                    }),
                ],
              }),
            J &&
              e.jsx("div", {
                style: bl("neutral"),
                children: e.jsxs("div", {
                  className: "between",
                  style: { flexWrap: "wrap", gap: 8 },
                  children: [
                    e.jsxs("span", { children: ["이 기기에서 알림을 숨겼습니다 · ", J] }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => se(""),
                      children: "숨김 해제",
                    }),
                  ],
                }),
              }),
            c === "mobile" &&
              !x &&
              !A &&
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                "data-testid": "host-resources-sheet-trigger",
                onClick: () => S(!0),
                children: "프로젝트 서버 보기",
              }),
            c === "wide" &&
              !p &&
              e.jsxs("div", {
                className: "unit",
                style: Vn,
                children: [
                  e.jsxs(NaraControls.Button, {
                    type: "button",
                    "data-testid": "host-location-row",
                    onClick: () => k("channels"),
                    style: { justifyContent: "space-between", width: "100%" },
                    children: [
                      e.jsx("span", { children: "실행 위치" }),
                      e.jsx("strong", { children: X }),
                    ],
                  }),
                  ce(!0, !1),
                ],
              }),
            c === "wide" &&
              p &&
              e.jsxs("div", {
                className: "pair",
                children: [
                  e.jsx("span", { children: "우측 인라인 옆 칸" }),
                  e.jsx("strong", { children: "열림 (알림 띠에서 보기를 누르면 닫힘)" }),
                ],
              }),
          ],
        }),
      i === "ios" &&
        e.jsxs("div", {
          className: "unit",
          style: Vn,
          children: [
            e.jsxs(NaraControls.Button, {
              type: "button",
              "data-testid": "session-header-host",
              onClick: () => S(!0),
              style: { justifyContent: "space-between", width: "100%" },
              children: [
                e.jsx("span", { children: "대화 제목" }),
                e.jsx("strong", { children: X }),
              ],
            }),
            e.jsxs(NaraControls.Button, {
              type: "button",
              "data-testid": x ? "host-resource-pressure-card" : "host-server-deck-card",
              onClick: () => S(!0),
              style: {
                width: "100%",
                justifyContent: "space-between",
                padding: 12,
                borderRadius: 12,
                background: x ? "var(--ambs)" : "var(--card)",
                border: "1px solid var(--line)",
              },
              children: [
                e.jsx("span", {
                  children: x
                    ? "호스트 자원 압박 알림 · 눌러서 상세 보기"
                    : "프로젝트 서버 상태 · 눌러서 목록 보기",
                }),
                e.jsx("strong", { children: "열기" }),
              ],
            }),
          ],
        }),
      i === "android" &&
        e.jsxs("div", {
          className: "unit",
          style: Vn,
          children: [
            e.jsxs("div", {
              className: "between",
              style: { flexWrap: "wrap", gap: 8 },
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  "data-testid": "home-status-pill",
                  onClick: () => S(!0),
                  children: "기기 상태",
                }),
                e.jsx(NaraControls.Button, { type: "button", onClick: () => S(!0), children: "호스트 상태" }),
              ],
            }),
            e.jsx("p", {
              children: e.jsx("small", {
                children: "입력창에는 호스트 줄을 두지 않고 상단 버튼으로 시트를 엽니다.",
              }),
            }),
          ],
        }),
      g &&
        e.jsxs("div", {
          "data-testid": "host-resources-sheet",
          style: {
            ...Vn,
            padding: 12,
            borderRadius: 12,
            border: "1px solid var(--edge)",
            background: "var(--card)",
          },
          children: [
            e.jsxs("div", {
              className: "between",
              children: [
                e.jsx("strong", { children: "호스트 상태 시트" }),
                e.jsx(NaraControls.Button, { type: "button", onClick: () => S(!1), children: "닫기" }),
              ],
            }),
            i === "web" &&
              e.jsx(NaraControls.Button, {
                type: "button",
                "data-testid": "host-location-row",
                onClick: () => k("channels"),
                children: X,
              }),
            i === "ios" &&
              e.jsxs(e.Fragment, {
                children: [
                  e.jsxs("div", {
                    className: "pair",
                    "data-testid": "host-identity-row",
                    children: [
                      e.jsx("span", { children: "실행 호스트" }),
                      e.jsx("strong", { children: X }),
                    ],
                  }),
                  x &&
                    e.jsx("div", {
                      "data-testid": "host-resource-detail-note",
                      style: bl("warn"),
                      children: "메모리 압박 88% · 불필요한 개발 서버를 확인해 주세요.",
                    }),
                ],
              }),
            i === "android" &&
              e.jsxs("div", {
                className: "pair",
                "data-testid": "host-execution-host",
                children: [
                  e.jsx("span", { children: "실행 호스트" }),
                  e.jsx("strong", { children: X }),
                ],
              }),
            ce(i === "web" && !de, i === "ios"),
          ],
        }),
      Z && e.jsxs("div", { role: "status", style: bl("ok"), children: ["주소 복사됨: ", Z] }),
      U && e.jsx("div", { role: "status", style: bl("neutral"), children: U }),
    ],
  });
}
function NA({ line: l }) {
  const [i, r] = React.useState(Ey[0].id),
    [c, u] = React.useState(mA),
    [d, h] = React.useState(bA),
    [x, j] = React.useState(l !== 870),
    [p, y] = React.useState(l === 875 ? "terms" : "session"),
    [g, S] = React.useState(1),
    [v, k] = React.useState("req-login-1"),
    [A, z] = React.useState([872, 873, 876].includes(l) ? "att-login-101" : ""),
    [w, N] = React.useState([872, 873, 876].includes(l) ? "awaiting_user" : "idle"),
    [T, D] = React.useState(!1),
    [Z, H] = React.useState(!1),
    [U, W] = React.useState(""),
    [q, oe] = React.useState(""),
    [J, se] = React.useState(""),
    [X, F] = React.useState("device_link"),
    [de, B] = React.useState(""),
    [Y, Q] = React.useState(""),
    [ee, ce] = React.useState(!1),
    [O, ne] = React.useState(""),
    [ie, E] = React.useState(""),
    [L, re] = React.useState(""),
    pe = d[i] || {},
    Be = (Pe) => {
      h((jt) => ({ ...jt, [i]: { ...(jt[i] || {}), [Pe.providerId]: Pe.id } }));
    },
    Ke = () => {
      const Pe = `att-${v}`;
      z(Pe), N("awaiting_user"), D(!1), re("");
    },
    Xe = () => {
      N("error"), re("세션 시작에 실패했습니다. 재시도하면 같은 requestId를 유지합니다.");
    },
    Ge = (Pe) => {
      const jt = g + 1;
      S(jt),
        k(`req-login-${jt}`),
        z(""),
        N("idle"),
        oe(""),
        B(""),
        Q(""),
        ce(!1),
        ne(""),
        E(""),
        re(""),
        y(Pe),
        j(!0);
    },
    De = () => {
      se(`cancel · attemptId=${A || "none"}`), N("cancelled"), D(!0), z("");
      const Pe = g + 1;
      S(Pe), k(`req-login-${Pe}`);
    },
    Re = () => {
      j(!1),
        W('probe(claude-2, { refresh: "manual" }) · 신원 확인 완료'),
        D(!1),
        u((Pe) => Pe.map((jt) => (jt.id === "claude-2" ? { ...jt, status: "verified" } : jt)));
    },
    Le = (Pe) => {
      F(Pe), B(""), Q(""), ce(!1), E("");
    },
    bt = () => {
      const Pe = O.trim();
      if (!Pe) {
        E("콜백 URL을 입력해 주세요.");
        return;
      }
      if (!/^https:\/\/[^\s/$.?#].[^\s]*$/i.test(Pe)) {
        E("https:// 형식의 콜백 URL을 입력해 주세요.");
        return;
      }
      E(""), N("verified"), re(`콜백 URL 전달 완료 · ${Pe}`);
    };
  return e.jsxs("div", {
    style: Vn,
    children: [
      e.jsxs("div", {
        className: "unit",
        style: Vn,
        children: [
          e.jsxs("div", {
            className: "between",
            style: { flexWrap: "wrap", gap: 8 },
            children: [
              e.jsx("h3", { children: "프로바이더 계정 (1..n 분리)" }),
              e.jsxs(NaraControls.Label, {
                style: { display: "inline-flex", alignItems: "center", gap: 6, fontSize: 13 },
                children: [
                  "활성 프로젝트",
                  e.jsx(NaraControls.Select, {
                    "aria-label": "활성 프로젝트",
                    value: i,
                    onChange: (Pe) => r(Pe.target.value),
                    style: { ...bi, width: "auto", minHeight: 32 },
                    children: Ey.map((Pe) =>
                      e.jsx(NaraControls.Option, { value: Pe.id, children: Pe.name }, Pe.id),
                    ),
                  }),
                ],
              }),
            ],
          }),
          c.map((Pe) => {
            const jt = pe[Pe.providerId] === Pe.id,
              He = Pe.status === "verified" && !jt;
            return e.jsxs(
              "div",
              {
                className: "pair",
                style: { flexWrap: "wrap", gap: 8 },
                children: [
                  e.jsxs("div", {
                    children: [
                      e.jsxs("strong", { children: [Pe.providerLabel, " · ", Pe.label] }),
                      e.jsx("div", {
                        children: e.jsxs("small", {
                          children: [Pe.id, " · ", Pe.email, " · ", Pe.status],
                        }),
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      jt && e.jsx("span", { style: ko("ok"), children: "현재 프로젝트 기본" }),
                      He &&
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-testid": `provider-account-set-default-btn-${Pe.id}`,
                          onClick: () => Be(Pe),
                          children: "기본으로 지정",
                        }),
                    ],
                  }),
                ],
              },
              Pe.id,
            );
          }),
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => Ge("session"),
                children: "로컬 로그인 창 열기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => Ge("terms"),
                children: "원격 로그인 약관 창 열기",
              }),
            ],
          }),
          U && e.jsx("div", { role: "status", style: bl("ok"), children: U }),
        ],
      }),
      x &&
        e.jsxs("div", {
          className: "unit",
          style: {
            ...Vn,
            padding: 12,
            borderRadius: 12,
            border: "1px solid var(--edge)",
            background: "var(--card)",
          },
          children: [
            e.jsxs("div", {
              className: "between",
              style: { flexWrap: "wrap", gap: 8 },
              children: [
                e.jsx("strong", {
                  children: p === "terms" ? "원격 로그인 약관 동의" : "공식 CLI 로그인",
                }),
                e.jsx(NaraControls.Button, { type: "button", onClick: () => j(!1), children: "닫기" }),
              ],
            }),
            e.jsxs("div", {
              className: "pair",
              children: [
                e.jsx("span", { children: "requestId" }),
                e.jsx("code", { "data-testid": "login-request-id", children: v }),
              ],
            }),
            e.jsxs("div", {
              className: "pair",
              children: [
                e.jsx("span", { children: "세션 상태" }),
                e.jsx("strong", { children: w }),
              ],
            }),
            p === "terms"
              ? e.jsxs(e.Fragment, {
                  children: [
                    e.jsx("p", {
                      children: e.jsx("small", {
                        children:
                          "원격 로그인은 사용자가 직접 동의한 경우에만 시작됩니다. 동의하지 않으면 세션이 열리지 않습니다.",
                      }),
                    }),
                    e.jsxs("div", {
                      className: "bar",
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          "data-testid": "login-terms-confirm-btn",
                          onClick: () => {
                            H(!0), y("session"), Ke();
                          },
                          children: "약관 동의 후 시작",
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-testid": "login-terms-cancel-btn",
                          onClick: () => {
                            H(!1), j(!1);
                          },
                          children: "취소",
                        }),
                      ],
                    }),
                  ],
                })
              : e.jsxs(e.Fragment, {
                  children: [
                    Z && e.jsx("span", { style: ko("ok"), children: "원격 로그인 약관 동의됨" }),
                    e.jsxs("div", {
                      className: "bar",
                      children: [
                        (w === "idle" || w === "error" || w === "cancelled") &&
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            "data-testid": "login-session-start-btn",
                            onClick: Ke,
                            children: w === "error" ? "재시도" : "로그인 시작",
                          }),
                        w === "idle" &&
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: Xe,
                            children: "시작 오류 상황",
                          }),
                        ["starting", "awaiting_user", "verifying"].includes(w) &&
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "login-session-cancel-btn",
                            onClick: De,
                            children: "시도 취소",
                          }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-testid": "login-session-recheck-btn",
                          onClick: Re,
                          children: "상태 재확인",
                        }),
                      ],
                    }),
                    T &&
                      e.jsxs("div", {
                        role: "status",
                        style: bl("warn"),
                        children: [
                          "recheckRequired · ",
                          J,
                          ". 실제 계정 신원을 다시 확인해 주세요.",
                        ],
                      }),
                    ["awaiting_user", "verifying"].includes(w) &&
                      e.jsxs("div", {
                        className: "unit",
                        style: Vn,
                        children: [
                          e.jsxs("div", {
                            className: "bar",
                            children: [
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                "aria-pressed": X === "device_code",
                                style: Yl(X === "device_code"),
                                onClick: () => Le("device_code"),
                                children: "기기 코드",
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                "aria-pressed": X === "device_link",
                                style: Yl(X === "device_link"),
                                onClick: () => Le("device_link"),
                                children: "기기 링크",
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                "aria-pressed": X === "authorize",
                                style: Yl(X === "authorize"),
                                onClick: () => Le("authorize"),
                                children: "브라우저 인증",
                              }),
                            ],
                          }),
                          (X === "device_code" || X === "device_link") &&
                            e.jsxs("div", {
                              className: "bar",
                              children: [
                                e.jsx("strong", { children: "DEMO-4326" }),
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  "data-testid": "login-session-copy-code-btn",
                                  onClick: () => B("DEMO-4326"),
                                  children: "코드 복사",
                                }),
                                X === "device_link" &&
                                  e.jsxs(e.Fragment, {
                                    children: [
                                      e.jsx(NaraControls.Button, {
                                        type: "button",
                                        "data-testid": "login-session-copy-open-btn",
                                        onClick: () => {
                                          B("https://auth-demo.invalid/device"),
                                            Q(
                                              "복사 후 인증 페이지 열림 · https://auth-demo.invalid/device",
                                            );
                                        },
                                        children: "복사하고 열기",
                                      }),
                                      e.jsx("a", {
                                        href: "#demo-device-auth",
                                        "data-testid": "login-session-device-link",
                                        onClick: (Pe) => {
                                          Pe.preventDefault(),
                                            Q(
                                              "인증 페이지 열림 · https://auth-demo.invalid/device",
                                            );
                                        },
                                        style: { color: "var(--blue)", fontSize: 13 },
                                        children: "인증 페이지 열기",
                                      }),
                                    ],
                                  }),
                              ],
                            }),
                          X === "authorize" &&
                            e.jsxs(e.Fragment, {
                              children: [
                                e.jsxs("div", {
                                  className: "bar",
                                  children: [
                                    e.jsx(NaraControls.Button, {
                                      type: "button",
                                      "data-testid": "login-session-open-browser-btn",
                                      onClick: () =>
                                        Q(
                                          "브라우저 인증 열림 · https://auth-demo.invalid/authorize",
                                        ),
                                      children: "브라우저 열기",
                                    }),
                                    e.jsx(NaraControls.Button, {
                                      type: "button",
                                      "data-testid": "login-session-paste-toggle",
                                      "aria-expanded": ee,
                                      onClick: () => {
                                        ce((Pe) => !Pe), E("");
                                      },
                                      children: "콜백 URL 붙여넣기",
                                    }),
                                  ],
                                }),
                                ee &&
                                  e.jsxs("div", {
                                    className: "unit",
                                    style: Vn,
                                    children: [
                                      e.jsxs(NaraControls.Label, {
                                        style: va,
                                        children: [
                                          "콜백 URL",
                                          e.jsx(NaraControls.Input, {
                                            type: "text",
                                            "data-testid": "login-session-callback-input",
                                            placeholder:
                                              "https://login-demo.invalid/callback?code=demo-4326",
                                            value: O,
                                            onChange: (Pe) => {
                                              ne(Pe.target.value), ie && E("");
                                            },
                                            style: bi,
                                          }),
                                        ],
                                      }),
                                      ie &&
                                        e.jsx("div", {
                                          role: "alert",
                                          style: bl("err"),
                                          children: ie,
                                        }),
                                      e.jsx("div", {
                                        className: "bar",
                                        children: e.jsx(NaraControls.Button, {
                                          type: "button",
                                          className: "primary",
                                          "data-testid": "login-session-send-url-btn",
                                          onClick: bt,
                                          children: "URL 전달",
                                        }),
                                      }),
                                    ],
                                  }),
                              ],
                            }),
                          de && e.jsxs("small", { role: "status", children: ["복사됨: ", de] }),
                          Y && e.jsx("small", { role: "status", children: Y }),
                          !q &&
                            e.jsx("div", {
                              className: "bar",
                              children: e.jsx(NaraControls.Button, {
                                type: "button",
                                "data-testid": "login-session-copy-fallback-btn",
                                onClick: () =>
                                  oe("env -u DEMO_TOKEN_VAR demo-cli login --slot claude-2"),
                                children: "명령 복사 폴백 보기",
                              }),
                            }),
                          q &&
                            e.jsx("code", {
                              "data-testid": "login-command-text",
                              style: {
                                display: "block",
                                padding: 8,
                                borderRadius: 8,
                                background: "var(--well)",
                                border: "1px solid var(--line)",
                                overflowWrap: "anywhere",
                              },
                              children: q,
                            }),
                        ],
                      }),
                    L &&
                      e.jsx("div", {
                        role: "status",
                        style: bl(w === "verified" ? "ok" : w === "error" ? "err" : "neutral"),
                        children: L,
                      }),
                  ],
                }),
          ],
        }),
    ],
  });
}
function wA({ line: l }) {
  const i = Number(l),
    r = vA(i);
  return r === "network"
    ? e.jsx(SA, { line: i })
    : r === "host"
      ? e.jsx(kA, { line: i })
      : r === "accounts"
        ? e.jsx(NA, { line: i })
        : e.jsx(CA, { line: i });
}
const Wc = [
  { id: "deposit", name: "입금 봇", role: "안 들어온 돈을 찾아 메일로 재촉해요.", preset: 7 },
  { id: "fridge", name: "냉장고 봇", role: "재고를 확인하고 모자라면 알려요.", preset: 12 },
  { id: "editor", name: "편집 봇", role: "영상 앞부분을 다듬고 자막을 맞춰요.", preset: 8 },
];
const MA = [
  { id: "pack-deposit", name: "입금 확인 팩", desc: "미납 조회 · 재촉 초안 · 주간 요약 포함" },
  { id: "pack-shop", name: "가게 운영 팩", desc: "재고 알림 · 영업 시간 안내 · 주문 확인 포함" },
  { id: "pack-media", name: "콘텐츠 편집 팩", desc: "받아적기 · 컷 편집 · 동의 확인 포함" },
];
const AA = ["Claude Sonnet", "GPT-5 Mini", "Gemini Pro", "Codex Fast"];
const mu = [
  { value: "default", label: "기본값 따름", provider: "", model: "" },
  {
    value: "claude-sonnet",
    label: "Claude Sonnet",
    provider: "anthropic",
    model: "claude-sonnet",
  },
  { value: "gpt-5-mini", label: "GPT-5 Mini", provider: "openai", model: "gpt-5-mini" },
  { value: "gemini-pro", label: "Gemini Pro", provider: "google", model: "gemini-pro" },
  { value: "codex-fast", label: "Codex Fast", provider: "openai", model: "codex-fast" },
];
const DA = ["작업 실행", "조건 확인", "알림 보내기", "파일 저장"];
const Py = [
  { id: "l1", title: "12월 미납 정리", botName: "입금 봇", meta: "표 · 오늘 09:40" },
  { id: "l2", title: "회원 주소록", botName: "동의 확인 봇", meta: "문서 · 어제" },
  { id: "l3", title: "가게 소식 사진", botName: "편집 봇", meta: "이미지 · 3일 전" },
];
const TA = [
  {
    id: "run-402",
    name: "입금 확인 자동화",
    status: "성공",
    startedAt: "오늘 10:00",
    duration: "14초",
    botName: "입금 봇",
    logs: ["입금 내역 28건을 읽었어요.", "미납 3건을 찾았어요.", "재촉 메일 초안을 작성했어요."],
  },
  {
    id: "run-401",
    name: "일일 요약 자동화",
    status: "완료",
    startedAt: "어제 18:30",
    duration: "9초",
    botName: "냉장고 봇",
    logs: ["부족 재고 2건을 추렸어요.", "요약 메모를 저장했어요."],
  },
];
const ut = { display: "grid", gap: "12px", width: "100%", minWidth: 0 };
const zA = {
  display: "grid",
  gridTemplateColumns: "repeat(auto-fit, minmax(180px, 1fr))",
  gap: "10px",
};
const Fn = { display: "grid", gap: "4px", width: "100%", minWidth: 0 };
const el = { width: "100%", minWidth: 0, boxSizing: "border-box" };
const RA = {
  border: "1px dashed var(--edge)",
  borderRadius: "10px",
  padding: "14px",
  display: "grid",
  gap: "6px",
};
function xm({ preset: l = 8, size: i = 32 }) {
  return NaraBots.renderFace(React.createElement, {
    preset: l,
    size: i,
    seed: true,
    display: "inline-block",
  });
}
function Ca({ bot: l, note: i }) {
  return e.jsxs("div", {
    style: { display: "flex", alignItems: "center", gap: "10px", minWidth: 0 },
    children: [
      e.jsx(xm, { preset: l.preset, size: 36 }),
      e.jsxs("div", {
        style: { minWidth: 0 },
        children: [
          e.jsx("h3", { style: { margin: 0 }, children: l.name }),
          e.jsx("small", { style: { display: "block" }, children: i || l.role }),
        ],
      }),
    ],
  });
}
function ZA({ line: l }) {
  const i = React.useRef(null),
    r = React.useRef(null),
    c = React.useRef(null),
    [u, d] = React.useState(!1),
    [h, x] = React.useState(!1),
    [j, p] = React.useState("안 들어온 돈을 찾아 메일로 재촉해요."),
    [y, g] = React.useState("먼저 표를 보고, 틀린 것 같으면 물어봐요."),
    [S, v] = React.useState(null),
    [k, A] = React.useState(""),
    [z, w] = React.useState("말투.md"),
    [N, T] = React.useState("정중하고 짧게 안내해요."),
    [D, Z] = React.useState({ name: "말투.md", content: "정중하고 짧게 안내해요." }),
    [H, U] = React.useState(""),
    [W, q] = React.useState(""),
    [oe, J] = React.useState([
      { id: "remind-mail", version: "v2", sha: "8a1c3f", source: "고정" },
      { id: "deposit-read", version: "v1", sha: "4d92b0", source: "고정" },
    ]),
    [se, X] = React.useState(0),
    [F, de] = React.useState(null),
    [B, Y] = React.useState(""),
    [Q, ee] = React.useState(!1),
    [ce, O] = React.useState(""),
    [ne, ie] = React.useState(""),
    [E, L] = React.useState(""),
    [re, pe] = React.useState(""),
    [Be, Ke] = React.useState(!0),
    [Xe, Ge] = React.useState(!0),
    [De, Re] = React.useState(!1),
    [Le, bt] = React.useState(!1),
    [Pe, jt] = React.useState(""),
    [He, Ee] = React.useState("auto"),
    [lt, Me] = React.useState(["Claude Sonnet"]),
    [tt, it] = React.useState("GPT-5 Mini"),
    [ft, At] = React.useState("2"),
    [Dt, Mt] = React.useState(2),
    [ze, st] = React.useState(!1),
    [gt, le] = React.useState("자동 모드가 적용돼 있어요."),
    [me, et] = React.useState(!1),
    [at, It] = React.useState([
      { id: "kf-1", path: "/공용/매출표", perm: "읽기" },
      { id: "kf-2", path: "/공용/옛자료", perm: "접근 없음" },
    ]),
    [pt, St] = React.useState([
      { id: "kf-1", path: "/공용/매출표", perm: "읽기" },
      { id: "kf-2", path: "/공용/옛자료", perm: "접근 없음" },
    ]),
    [Et, Ze] = React.useState(""),
    [Ie, Ce] = React.useState("읽기"),
    [Je, be] = React.useState(""),
    [kt, ye] = React.useState(0),
    [ot, dt] = React.useState(null),
    [ct, Jt] = React.useState(""),
    [cs, Bs] = React.useState([{ id: "m1", text: "지난달 미납 내역부터 살펴볼까요?" }]),
    [Ds, Vs] = React.useState(!1),
    [ts, Os] = React.useState(!1),
    [yn, Ys] = React.useState(!1),
    [Ft, _t] = React.useState(0),
    [es, zs] = React.useState("제안 2건 대기 중"),
    [fs, wn] = React.useState(l === 278),
    [Ks, ys] = React.useState(!1),
    [Ls, jn] = React.useState(0),
    Qt = Wc[0];
  if (l === 88)
    return u
      ? e.jsxs("div", {
          style: ut,
          children: [
            e.jsx("h3", { children: "공통 지침 설정 (/settings)" }),
            e.jsxs("div", {
              className: "unit",
              style: ut,
              children: [
                e.jsxs("div", {
                  className: "pair",
                  children: [
                    e.jsx("span", { children: "적용 범위" }),
                    e.jsx("strong", { children: "모든 봇 공통" }),
                  ],
                }),
                e.jsx("p", {
                  children: e.jsx("small", {
                    children: "봇별 지침과 분리되어 전역 응답 규칙만 여기서 관리해요.",
                  }),
                }),
                e.jsx("div", {
                  className: "bar",
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () => d(!1),
                    children: "봇 역할·지침으로 돌아가기",
                  }),
                }),
              ],
            }),
          ],
        })
      : e.jsxs("div", {
          style: ut,
          children: [
            e.jsx(Ca, { bot: Qt, note: "역할·지침·말투 설정" }),
            e.jsxs("div", {
              className: "unit",
              style: ut,
              children: [
                e.jsx("p", {
                  children: e.jsx("small", {
                    children: "사용자 공통 지침은 봇 설정과 분리돼 있어요.",
                  }),
                }),
                e.jsx("div", {
                  className: "bar",
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "bot-c10-global-settings-link",
                    onClick: () => d(!0),
                    children: "공통 지침 설정 (/settings)",
                  }),
                }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: ut,
              children: [
                e.jsx("h3", { children: "역할과 지침" }),
                e.jsxs(NaraControls.Label, {
                  style: Fn,
                  children: [
                    "역할",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      "data-testid": "bot-c10-role-input",
                      style: el,
                      value: j,
                      onChange: (Ue) => p(Ue.target.value),
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: Fn,
                  children: [
                    "지침",
                    e.jsx(NaraControls.Multiline, {
                      rows: 3,
                      "data-testid": "bot-c10-instructions-input",
                      style: el,
                      value: y,
                      onChange: (Ue) => g(Ue.target.value),
                    }),
                  ],
                }),
                k &&
                  e.jsx("p", {
                    role: "alert",
                    className: "negative",
                    children: e.jsx("small", { children: k }),
                  }),
                S &&
                  e.jsxs("div", {
                    className: "unit",
                    style: { gap: "4px", display: "grid" },
                    children: [
                      e.jsx("p", {
                        className: "positive",
                        children: e.jsx("small", {
                          children: "서버 응답 일치 검증 완료 · 다음 턴부터 적용돼요.",
                        }),
                      }),
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: "저장된 역할" }),
                          e.jsx("strong", { children: S.role }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: "저장된 지침" }),
                          e.jsx("strong", { children: S.instructions }),
                        ],
                      }),
                    ],
                  }),
                e.jsx("div", {
                  className: "bar",
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    "data-testid": "bot-c10-persona-save-btn",
                    onClick: () => {
                      if (!j.trim() || !y.trim()) {
                        A("역할과 지침을 모두 입력해 주세요.");
                        return;
                      }
                      A(""), v({ role: j.trim(), instructions: y.trim() });
                    },
                    children: "저장",
                  }),
                }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: ut,
              children: [
                e.jsx("h3", { children: "말투 파일" }),
                e.jsxs(NaraControls.Label, {
                  style: Fn,
                  children: [
                    "말투 파일 이름",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      "data-testid": "bot-c10-tone-filename",
                      style: el,
                      value: z,
                      onChange: (Ue) => w(Ue.target.value),
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: Fn,
                  children: [
                    "말투 본문",
                    e.jsx(NaraControls.Multiline, {
                      rows: 2,
                      "data-testid": "bot-c10-tone-content",
                      style: el,
                      value: N,
                      onChange: (Ue) => T(Ue.target.value),
                    }),
                  ],
                }),
                W &&
                  e.jsx("p", {
                    role: "alert",
                    className: "negative",
                    children: e.jsx("small", { children: W }),
                  }),
                H &&
                  e.jsx("p", { className: "positive", children: e.jsx("small", { children: H }) }),
                e.jsx("div", {
                  className: "bar",
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "bot-c10-tone-save-btn",
                    onClick: () => {
                      if (!N.trim()) {
                        q("말투 본문을 입력해 주세요."), U("");
                        return;
                      }
                      const Ue = z.trim() || "말투.md";
                      q(""), Z({ name: Ue, content: N.trim() }), U(`${Ue} 말투 파일을 저장했어요.`);
                    },
                    children: "말투 저장",
                  }),
                }),
                D
                  ? e.jsxs("div", {
                      className: "pair",
                      style: { flexWrap: "wrap", gap: "8px" },
                      children: [
                        e.jsxs("span", {
                          children: ["활성 말투: ", e.jsx("strong", { children: D.name })],
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-testid": "bot-c10-tone-delete-btn",
                          onClick: () => {
                            Z(null), U("활성 말투를 삭제했어요."), q("");
                          },
                          children: "말투 삭제",
                        }),
                      ],
                    })
                  : e.jsx("p", {
                      children: e.jsx("small", { children: "등록된 활성 말투가 없어요." }),
                    }),
              ],
            }),
          ],
        });
  if (l === 91) {
    const Ue = ce.trim() && ne.trim() && E.trim() && !Q;
    return e.jsxs("div", {
      style: ut,
      children: [
        e.jsx(Ca, { bot: Qt, note: "고정 스킬 관리" }),
        e.jsxs("div", {
          className: "unit",
          style: ut,
          children: [
            e.jsxs("div", {
              className: "bar",
              style: { justifyContent: "space-between" },
              children: [
                e.jsxs("h3", { style: { margin: 0 }, children: ["고정 스킬 (", oe.length, "개)"] }),
                e.jsx("div", {
                  className: "bar",
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "bot-skills-refresh-btn",
                    onClick: () => {
                      X((ht) => ht + 1), pe(`고정 스킬 목록을 다시 불러왔어요 (${se + 1}회).`);
                    },
                    children: "목록 새로고침",
                  }),
                }),
              ],
            }),
            e.jsxs(NaraControls.Label, {
              style: { display: "flex", alignItems: "center", gap: "8px" },
              children: [
                e.jsx(NaraControls.Input, {
                  type: "checkbox",
                  checked: Q,
                  onChange: (ht) => ee(ht.target.checked),
                }),
                "스킬 변경 잠금",
              ],
            }),
            oe.map((ht) =>
              e.jsxs(
                "div",
                {
                  className: "pair",
                  children: [
                    e.jsx("span", { children: ht.id }),
                    e.jsxs("small", { children: [ht.version, " · ", ht.sha, " · ", ht.source] }),
                  ],
                },
                ht.id,
              ),
            ),
            re && e.jsx("p", { className: "positive", children: e.jsx("small", { children: re }) }),
          ],
        }),
        e.jsxs("div", {
          className: "unit",
          style: ut,
          children: [
            e.jsx("h3", { children: ".zip 스킬 번들 등록·교체" }),
            e.jsxs(NaraControls.Label, {
              style: Fn,
              children: [
                "스킬 번들 (.zip)",
                e.jsx(NaraControls.Input, {
                  type: "file",
                  accept: ".zip",
                  "data-testid": "bot-skill-zip-input",
                  onChange: (ht) => {
                    var Gt;
                    return de(((Gt = ht.target.files) == null ? void 0 : Gt[0]) || null);
                  },
                }),
              ],
            }),
            e.jsxs(NaraControls.Label, {
              style: Fn,
              children: [
                "교체할 기존 스킬 ID (선택)",
                e.jsx(NaraControls.Input, {
                  type: "text",
                  "data-testid": "bot-skill-id-input",
                  style: el,
                  placeholder: "예: remind-mail",
                  value: B,
                  onChange: (ht) => Y(ht.target.value),
                }),
              ],
            }),
            e.jsx("div", {
              className: "bar",
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                "data-testid": "bot-skill-import-btn",
                disabled: !F || Q,
                onClick: () => {
                  const ht = B.trim() || F.name.replace(/\.zip$/i, "") || "custom-skill";
                  J((Gt) =>
                    Gt.some((vs) => vs.id === ht)
                      ? Gt.map((vs) =>
                          vs.id === ht ? { ...vs, version: "v3", source: "ZIP 교체" } : vs,
                        )
                      : [...Gt, { id: ht, version: "v1", sha: "newzip", source: "ZIP 등록" }],
                  ),
                    pe(`${ht} 스킬을 고정했어요. 이전 정책 승인 세대는 자동 무효화됐어요.`),
                    de(null),
                    Y("");
                },
                children: "등록·고정",
              }),
            }),
          ],
        }),
        e.jsxs("div", {
          className: "unit",
          style: ut,
          children: [
            e.jsx("h3", { children: "릴리즈 설치" }),
            e.jsxs("div", {
              style: zA,
              children: [
                e.jsxs(NaraControls.Label, {
                  style: Fn,
                  children: [
                    "스킬 ID",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      "data-testid": "bot-skill-release-id-input",
                      style: el,
                      value: ce,
                      onChange: (ht) => O(ht.target.value),
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: Fn,
                  children: [
                    "버전",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      "data-testid": "bot-skill-release-version-input",
                      style: el,
                      placeholder: "1.2.0",
                      value: ne,
                      onChange: (ht) => ie(ht.target.value),
                    }),
                  ],
                }),
              ],
            }),
            e.jsxs(NaraControls.Label, {
              style: Fn,
              children: [
                "SHA-256 해시",
                e.jsx(NaraControls.Input, {
                  type: "text",
                  "data-testid": "bot-skill-release-sha-input",
                  style: el,
                  placeholder: "abc123...",
                  value: E,
                  onChange: (ht) => L(ht.target.value),
                }),
              ],
            }),
            e.jsx("div", {
              className: "bar",
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                "data-testid": "bot-skill-release-install-btn",
                disabled: !Ue,
                onClick: () => {
                  const ht = {
                    id: ce.trim(),
                    version: ne.trim(),
                    sha: E.trim().slice(0, 8),
                    source: "릴리즈",
                  };
                  J((Gt) => [...Gt.filter((Ot) => Ot.id !== ht.id), ht]),
                    pe(
                      `${ht.id} (${ht.version}) 릴리즈를 설치했어요. 이전 정책 승인 세대는 무효화됐어요.`,
                    ),
                    O(""),
                    ie(""),
                    L("");
                },
                children: "릴리즈 설치",
              }),
            }),
          ],
        }),
      ],
    });
  }
  return l === 92
    ? h
      ? e.jsxs("div", {
          style: ut,
          children: [
            e.jsx("h3", { children: "외부 연결 (/channels)" }),
            e.jsxs("div", {
              className: "unit",
              style: ut,
              children: [
                e.jsx("p", {
                  children: e.jsx("small", {
                    children: "연결된 외부 채널이 없어서 채널 설정 화면으로 이동했어요.",
                  }),
                }),
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => {
                        Ge(!0), x(!1);
                      },
                      children: "채널 연결 완료로 돌아가기",
                    }),
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => x(!1), children: "돌아가기" }),
                  ],
                }),
              ],
            }),
          ],
        })
      : e.jsxs("div", {
          style: ut,
          children: [
            e.jsx(Ca, { bot: Qt, note: "온보딩과 인스펙터 이동" }),
            e.jsxs(NaraControls.Label, {
              style: { display: "flex", alignItems: "center", gap: "8px" },
              children: [
                e.jsx(NaraControls.Input, {
                  type: "checkbox",
                  checked: Xe,
                  onChange: (Ue) => Ge(Ue.target.checked),
                }),
                "외부 연결 있음 상태",
              ],
            }),
            Be
              ? e.jsx(BotGuidance.Notice, {
                  onStart:()=>i.current?.focus(), onDismiss:()=>Ke(false),
                  onConnect:()=>{
                    if (!Xe) { x(true); return; }
                    Re(true); jt("외부 연결 영역으로 이동했어요.");
                    requestAnimationFrame(()=>r.current?.scrollIntoView({ block:"nearest" }));
                  },
                  onRoutines:()=>{
                    Re(true); bt(true); jt("예약 영역을 펼치고 이동했어요.");
                    requestAnimationFrame(()=>c.current?.scrollIntoView({ block:"nearest" }));
                  },
                  onSettings:()=>{
                    Re(true);
                    requestAnimationFrame(()=>{
                      const pane=document.querySelector('[data-testid=inspector-panel-overview]');
                      if (pane) { pane.tabIndex=-1; pane.focus(); }
                    });
                  },
                })
              : e.jsxs("div", {
                  className: "unit",
                  style: ut,
                  children: [
                    e.jsx("p", {
                      children: e.jsx("small", { children: "다음 단계 안내 카드를 닫았어요." }),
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
            e.jsx("div", {
              className: "unit",
              style: ut,
              children: e.jsxs(NaraControls.Label, {
                style: Fn,
                children: [
                  "대화 입력창",
                  e.jsx(NaraControls.Multiline, {
                    ref: i,
                    rows: 2,
                    style: el,
                    placeholder: "입금 봇에게 할 일을 적어 주세요.",
                    value: ct,
                    onChange: (Ue) => Jt(Ue.target.value),
                  }),
                ],
              }),
            }),
            e.jsxs("section", {
              className: "unit",
              "data-testid": "inspector-panel-overview",
              style: ut,
              children: [
                e.jsxs("div", {
                  className: "pair",
                  children: [
                    e.jsx("h3", { children: "인스펙터 개요" }),
                    e.jsx("small", { children: De ? "열림" : "기본 보기" }),
                  ],
                }),
                Pe &&
                  e.jsx("p", { className: "positive", children: e.jsx("small", { children: Pe }) }),
                e.jsx("div", {
                  className: "unit",
                  "data-testid": "bot-connector-bindings",
                  ref: r,
                  style: ut,
                  children: e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "외부 연결" }),
                      e.jsx("strong", { children: Xe ? "은행, 메일" : "연결 없음" }),
                    ],
                  }),
                }),
                e.jsxs("div", {
                  className: "unit",
                  "data-testid": "inspector-panel-routines",
                  ref: c,
                  style: ut,
                  children: [
                    e.jsxs("div", {
                      className: "pair",
                      children: [
                        e.jsx("span", { children: "예약" }),
                        e.jsx("strong", { children: Le ? "평일 10:00 (펼쳐짐)" : "접혀 있음" }),
                      ],
                    }),
                    Le &&
                      e.jsx("p", {
                        children: e.jsx("small", {
                          children: "평일 오전 10시에 미납 내역을 확인해요.",
                        }),
                      }),
                  ],
                }),
              ],
            }),
          ],
        })
    : l === 93
      ? e.jsxs("div", {
          style: ut,
          children: [
            e.jsx(Ca, { bot: Qt, note: "도우미 모델 설정" }),
            e.jsxs(NaraControls.Label, {
              style: { display: "flex", alignItems: "center", gap: "8px" },
              children: [
                e.jsx(NaraControls.Input, {
                  type: "checkbox",
                  checked: ze,
                  onChange: (Ue) => st(Ue.target.checked),
                }),
                "손상된 설정 보기",
              ],
            }),
            ze
              ? e.jsxs("div", {
                  className: "unit",
                  style: ut,
                  children: [
                    e.jsx("h3", { children: "도우미 설정이 손상됐어요" }),
                    e.jsx("p", {
                      role: "alert",
                      children: e.jsx("small", {
                        children: "현재 값을 읽을 수 없어요. 처음 값으로 되돌려 주세요.",
                      }),
                    }),
                    e.jsx("div", {
                      className: "bar",
                      children: e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: () => {
                          st(!1),
                            Ee("auto"),
                            Me(["Claude Sonnet"]),
                            At("2"),
                            le("처음 값으로 되돌렸어요.");
                        },
                        children: "처음 값으로 되돌리기",
                      }),
                    }),
                  ],
                })
              : e.jsxs("div", {
                  className: "unit",
                  style: ut,
                  children: [
                    e.jsxs(NaraControls.Label, {
                      style: Fn,
                      children: [
                        "도우미 모드",
                        e.jsxs(NaraControls.Select, {
                          "data-testid": "bot-helpers-mode",
                          style: el,
                          value: He,
                          onChange: (Ue) => {
                            const ht = Ue.target.value;
                            Ee(ht),
                              le(
                                `${ht === "auto" ? "자동" : ht === "manual" ? "직접 고르기" : "끄기"} 모드로 바로 저장됐어요.`,
                              );
                          },
                          children: [
                            e.jsx(NaraControls.Option, { value: "auto", children: "자동" }),
                            e.jsx(NaraControls.Option, { value: "manual", children: "직접 고르기" }),
                            e.jsx(NaraControls.Option, { value: "off", children: "끄기" }),
                          ],
                        }),
                      ],
                    }),
                    He === "auto" &&
                      e.jsxs("div", {
                        className: "unit",
                        style: ut,
                        children: [
                          e.jsx("p", {
                            "data-testid": "bot-helpers-auto-note",
                            children: e.jsx("small", {
                              children:
                                Dt > 1
                                  ? `나눌 수 있는 계정이 ${Dt}개 있어 작업을 자동으로 나눠요.`
                                  : "나눌 수 있는 계정이 부족해 한 계정으로 차례대로 처리해요.",
                            }),
                          }),
                          e.jsxs(NaraControls.Label, {
                            style: Fn,
                            children: [
                              "연결된 계정 수",
                              e.jsxs(NaraControls.Select, {
                                style: el,
                                value: String(Dt),
                                onChange: (Ue) => Mt(Number(Ue.target.value)),
                                children: [
                                  e.jsx(NaraControls.Option, { value: "1", children: "1개" }),
                                  e.jsx(NaraControls.Option, { value: "2", children: "2개" }),
                                  e.jsx(NaraControls.Option, { value: "3", children: "3개" }),
                                ],
                              }),
                            ],
                          }),
                        ],
                      }),
                    He === "manual" &&
                      e.jsxs("div", {
                        className: "unit",
                        style: ut,
                        children: [
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: "선택한 도우미" }),
                              e.jsxs("strong", { children: [lt.length, " / 3"] }),
                            ],
                          }),
                          lt.map((Ue) =>
                            e.jsxs(
                              "div",
                              {
                                className: "pair",
                                children: [
                                  e.jsx("span", { children: Ue }),
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    onClick: () => Me((ht) => ht.filter((Gt) => Gt !== Ue)),
                                    children: "빼기",
                                  }),
                                ],
                              },
                              Ue,
                            ),
                          ),
                          e.jsxs("div", {
                            className: "bar",
                            style: { alignItems: "flex-end", flexWrap: "nowrap", gap: "8px" },
                            children: [
                              e.jsxs("div", {
                                style: { ...Fn, flex: "1 1 auto" },
                                children: [
                                  e.jsx(NaraControls.Label, {
                                    htmlFor: "bot-helper-model-select",
                                    style: { whiteSpace: "nowrap" },
                                    children: "모델",
                                  }),
                                  e.jsx(NaraControls.Select, {
                                    id: "bot-helper-model-select",
                                    style: el,
                                    value: tt,
                                    onChange: (Ue) => it(Ue.target.value),
                                    children: AA.map((Ue) =>
                                      e.jsx(NaraControls.Option, { value: Ue, children: Ue }, Ue),
                                    ),
                                  }),
                                ],
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                "data-testid": "bot-helpers-add",
                                style: { flex: "none", whiteSpace: "nowrap" },
                                disabled: lt.length >= 3 || lt.includes(tt),
                                onClick: () => {
                                  lt.length >= 3 ||
                                    (Me((Ue) => [...Ue, tt]), le(`${tt} 모델을 추가했어요.`));
                                },
                                children: "추가",
                              }),
                            ],
                          }),
                        ],
                      }),
                    e.jsxs(NaraControls.Label, {
                      style: Fn,
                      children: [
                        "동시에 쓸 개수",
                        e.jsxs(NaraControls.Select, {
                          "data-testid": "bot-helpers-max",
                          style: el,
                          value: ft,
                          onChange: (Ue) => {
                            At(Ue.target.value),
                              le(`동시 사용 개수를 ${Ue.target.value}개로 저장했어요.`);
                          },
                          children: [
                            e.jsx(NaraControls.Option, { value: "1", children: "1개" }),
                            e.jsx(NaraControls.Option, { value: "2", children: "2개" }),
                            e.jsx(NaraControls.Option, { value: "3", children: "3개" }),
                          ],
                        }),
                      ],
                    }),
                    e.jsx("p", {
                      className: "positive",
                      children: e.jsx("small", { children: gt }),
                    }),
                  ],
                }),
          ],
        })
      : l === 95
        ? e.jsxs("div", {
            style: ut,
            children: [
              e.jsx(Ca, { bot: Qt, note: "공용 지식 폴더 권한" }),
              e.jsxs("div", {
                className: "unit",
                style: ut,
                children: [
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "서버 반영 상태" }),
                      e.jsxs("strong", { children: [kt, "회 반영됨"] }),
                    ],
                  }),
                  at.map((Ue) =>
                    e.jsxs(
                      "div",
                      {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: Ue.path }),
                          e.jsx("small", { children: Ue.perm }),
                        ],
                      },
                      Ue.id,
                    ),
                  ),
                ],
              }),
              e.jsxs("div", {
                className: "unit",
                style: ut,
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "inspector-disclosure-knowledge",
                    "aria-expanded": me,
                    onClick: () => et((Ue) => !Ue),
                    children: me ? "공용 지식 폴더 접기" : "공용 지식 폴더 펼치기",
                  }),
                  me &&
                    e.jsxs("div", {
                      style: ut,
                      children: [
                        pt.map((Ue) =>
                          e.jsxs(
                            "div",
                            {
                              className: "pair",
                              style: { flexWrap: "wrap", gap: "8px" },
                              children: [
                                e.jsx("span", { children: Ue.path }),
                                e.jsxs(NaraControls.Label, {
                                  style: { display: "flex", alignItems: "center", gap: "6px" },
                                  children: [
                                    "권한",
                                    e.jsxs(NaraControls.Select, {
                                      "aria-label": `${Ue.path} 권한`,
                                      value: Ue.perm,
                                      onChange: (ht) => {
                                        const Gt = ht.target.value;
                                        St((Ot) =>
                                          Ot.map((vs) =>
                                            vs.id === Ue.id ? { ...vs, perm: Gt } : vs,
                                          ),
                                        ),
                                          be(`${Ue.path} 권한을 "${Gt}"(으)로 바꾸려 해요.`);
                                      },
                                      children: [
                                        e.jsx(NaraControls.Option, {
                                          value: "접근 없음",
                                          children: "접근 없음",
                                        }),
                                        e.jsx(NaraControls.Option, { value: "읽기", children: "읽기" }),
                                        e.jsx(NaraControls.Option, {
                                          value: "읽기·쓰기",
                                          children: "읽기·쓰기",
                                        }),
                                      ],
                                    }),
                                  ],
                                }),
                              ],
                            },
                            Ue.id,
                          ),
                        ),
                        e.jsxs("div", {
                          className: "unit",
                          style: ut,
                          children: [
                            e.jsxs(NaraControls.Label, {
                              style: Fn,
                              children: [
                                "새 폴더 경로",
                                e.jsx(NaraControls.Input, {
                                  type: "text",
                                  style: el,
                                  placeholder: "/공용/계약서",
                                  value: Et,
                                  onChange: (Ue) => Ze(Ue.target.value),
                                }),
                              ],
                            }),
                            e.jsxs(NaraControls.Label, {
                              style: Fn,
                              children: [
                                "초기 권한",
                                e.jsxs(NaraControls.Select, {
                                  style: el,
                                  value: Ie,
                                  onChange: (Ue) => Ce(Ue.target.value),
                                  children: [
                                    e.jsx(NaraControls.Option, { value: "접근 없음", children: "접근 없음" }),
                                    e.jsx(NaraControls.Option, { value: "읽기", children: "읽기" }),
                                    e.jsx(NaraControls.Option, { value: "읽기·쓰기", children: "읽기·쓰기" }),
                                  ],
                                }),
                              ],
                            }),
                            e.jsx("div", {
                              className: "bar",
                              children: e.jsx(NaraControls.Button, {
                                type: "button",
                                disabled: !Et.trim(),
                                onClick: () => {
                                  const Ue = Et.trim();
                                  St((ht) => [
                                    ...ht,
                                    { id: `kf-${ht.length + 1}`, path: Ue, perm: Ie },
                                  ]),
                                    be(`${Ue} 폴더를 "${Ie}" 권한으로 등록하려 해요.`),
                                    Ze("");
                                },
                                children: "폴더 추가 준비",
                              }),
                            }),
                          ],
                        }),
                        Je &&
                          e.jsxs("div", {
                            className: "unit",
                            style: ut,
                            children: [
                              e.jsx("p", {
                                children: e.jsxs("small", {
                                  children: [Je, " 확인을 누르기 전에는 서버를 바꾸지 않아요."],
                                }),
                              }),
                              e.jsxs("div", {
                                className: "bar",
                                children: [
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    className: "primary",
                                    "data-testid": "bot-knowledge-confirm-ok",
                                    onClick: () => {
                                      It(pt.map((Ue) => ({ ...Ue }))), ye((Ue) => Ue + 1), be("");
                                    },
                                    children: "확인",
                                  }),
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    onClick: () => {
                                      St(at.map((Ue) => ({ ...Ue }))), be("");
                                    },
                                    children: "취소",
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
          })
        : l === 173
          ? e.jsxs("div", {
              style: ut,
              children: [
                e.jsx(Ca, { bot: Qt, note: "봇 대화 첨부" }),
                e.jsx("div", {
                  className: "unit",
                  style: ut,
                  children: cs.map((Ue) =>
                    e.jsxs(
                      "div",
                      {
                        className: "pair",
                        style: { flexWrap: "wrap" },
                        children: [
                          e.jsx("span", { children: Ue.text }),
                          Ue.fileName && e.jsxs("small", { children: ["첨부: ", Ue.fileName] }),
                        ],
                      },
                      Ue.id,
                    ),
                  ),
                }),
                e.jsxs("div", {
                  className: "unit",
                  style: ut,
                  children: [
                    e.jsxs(NaraControls.Label, {
                      style: Fn,
                      children: [
                        "시험 파일 첨부",
                        e.jsx(NaraControls.Input, {
                          type: "file",
                          onChange: (Ue) => {
                            var ht;
                            return dt(((ht = Ue.target.files) == null ? void 0 : ht[0]) || null);
                          },
                        }),
                      ],
                    }),
                    ot &&
                      e.jsxs("div", {
                        className: "unit",
                        style: ut,
                        children: [
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: ot.name }),
                              e.jsxs("small", { children: ["전송 전 대기 · ", ot.size, "바이트"] }),
                            ],
                          }),
                          e.jsx("div", {
                            className: "bar",
                            children: e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => dt(null),
                              children: "첨부 빼기",
                            }),
                          }),
                        ],
                      }),
                    e.jsxs(NaraControls.Label, {
                      style: Fn,
                      children: [
                        "메시지",
                        e.jsx(NaraControls.Input, {
                          type: "text",
                          style: el,
                          placeholder: "파일과 함께 보낼 말",
                          value: ct,
                          onChange: (Ue) => Jt(Ue.target.value),
                        }),
                      ],
                    }),
                    e.jsx("div", {
                      className: "bar",
                      children: e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        disabled: !ot && !ct.trim(),
                        onClick: () => {
                          Bs((Ue) => [
                            ...Ue,
                            {
                              id: `m-${Ue.length + 1}`,
                              text: ct.trim() || "첨부 파일을 보냈어요.",
                              fileName: (ot == null ? void 0 : ot.name) || "",
                            },
                          ]),
                            Jt(""),
                            dt(null);
                        },
                        children: "전송",
                      }),
                    }),
                  ],
                }),
              ],
            })
          : l === 277
            ? e.jsxs("div", {
                style: ut,
                children: [
                  e.jsx("h3", { children: "스킬 동기화" }),
                  e.jsxs("div", {
                    className: "unit",
                    style: ut,
                    children: [
                      e.jsxs("div", {
                        className: "bar",
                        children: [
                          e.jsxs(NaraControls.Label, {
                            style: { display: "flex", alignItems: "center", gap: "6px" },
                            children: [
                              e.jsx(NaraControls.Input, {
                                type: "checkbox",
                                checked: Ds,
                                onChange: (Ue) => Vs(Ue.target.checked),
                              }),
                              "feature_disabled 상태",
                            ],
                          }),
                          e.jsxs(NaraControls.Label, {
                            style: { display: "flex", alignItems: "center", gap: "6px" },
                            children: [
                              e.jsx(NaraControls.Input, {
                                type: "checkbox",
                                checked: ts,
                                onChange: (Ue) => Os(Ue.target.checked),
                              }),
                              "거절 사유 응답",
                            ],
                          }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: "동기화 상태" }),
                          e.jsx("strong", {
                            children: Ds ? "feature_disabled" : yn ? "실행 중" : "준비됨",
                          }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: "최근 조회" }),
                          e.jsxs("small", { children: [Ft, "회"] }),
                        ],
                      }),
                      e.jsx("p", { children: e.jsx("small", { children: es }) }),
                      e.jsxs("div", {
                        className: "bar",
                        children: [
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "skills-sync-refresh-btn",
                            onClick: () => {
                              _t((Ue) => Ue + 1),
                                zs(`상태와 제안 2건을 다시 불러왔어요 (${Ft + 1}회).`);
                            },
                            children: "상태 다시 불러오기",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            "data-testid": "skills-sync-run-btn",
                            disabled: Ds || yn,
                            onClick: () => {
                              Ys(!0),
                                setTimeout(() => {
                                  Ys(!1),
                                    zs(
                                      ts
                                        ? "거절 사유: 서명 해시가 일치하지 않아 반영하지 않았어요."
                                        : "동기화 완료 · 적용 2건 · 제거 1건",
                                    );
                                }, 40);
                            },
                            children: yn ? "동기화 중..." : "수동 동기화 실행",
                          }),
                        ],
                      }),
                    ],
                  }),
                ],
              })
            : e.jsxs("div", {
                style: ut,
                children: [
                  e.jsx("h3", { children: "봇 역할 팩" }),
                  fs
                    ? e.jsxs("div", {
                        className: "unit",
                        "data-testid": "bot-role-packs-error",
                        style: ut,
                        children: [
                          e.jsx("p", {
                            role: "alert",
                            className: "negative",
                            children: "역할 팩 목록을 불러오지 못했어요.",
                          }),
                          e.jsx("div", {
                            className: "bar",
                            children: e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              "data-testid": "bot-role-packs-retry-btn",
                              disabled: Ks,
                              onClick: () => {
                                ys(!0),
                                  jn((Ue) => Ue + 1),
                                  setTimeout(() => {
                                    ys(!1), wn(!1);
                                  }, 40);
                              },
                              children: Ks ? "불러오는 중..." : "다시 시도",
                            }),
                          }),
                        ],
                      })
                    : e.jsxs("div", {
                        className: "unit",
                        style: ut,
                        children: [
                          e.jsx("p", {
                            className: "positive",
                            children: e.jsxs("small", {
                              children: ["역할 팩 목록을 다시 불러왔어요 (재시도 ", Ls, "회)."],
                            }),
                          }),
                          MA.map((Ue) =>
                            e.jsxs(
                              "div",
                              {
                                className: "pair",
                                style: { flexWrap: "wrap" },
                                children: [
                                  e.jsx("strong", { children: Ue.name }),
                                  e.jsx("small", { children: Ue.desc }),
                                ],
                              },
                              Ue.id,
                            ),
                          ),
                          e.jsx("div", {
                            className: "bar",
                            children: e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => wn(!0),
                              children: "오류 상태 다시 보기",
                            }),
                          }),
                        ],
                      }),
                ],
              });
}
function EA({ line: l }) {
  const [i, r] = React.useState(l === 443 ? "" : "invoice-followup"),
    [c, u] = React.useState([
      { key: "invoice-followup", value: "claude-sonnet" },
      { key: "daily-digest", value: "default" },
      { key: "draft-review", value: "default" },
    ]),
    [d, h] = React.useState("claude-sonnet"),
    [x, j] = React.useState(!1),
    [p, y] = React.useState(0),
    [g, S] = React.useState(0),
    [v, k] = React.useState(""),
    A = !i || /^[a-z0-9-]+$/.test(i),
    z = i.trim() || "invoice-followup",
    w = mu.find((N) => N.value === d) || mu[0];
  return e.jsxs("div", {
    style: ut,
    children: [
      e.jsx("h3", { children: "흐름 편집" }),
      e.jsxs("div", {
        className: "unit",
        style: ut,
        children: [
          e.jsxs(NaraControls.Label, {
            style: Fn,
            children: [
              "새 흐름 이름",
              e.jsx(NaraControls.Input, {
                type: "text",
                style: el,
                placeholder: "예: weekly-report",
                value: i,
                onChange: (N) => r(N.target.value),
              }),
            ],
          }),
          !A &&
            e.jsx("p", {
              role: "alert",
              className: "negative",
              children: e.jsx("small", {
                children: "영문 소문자, 숫자, 하이픈(-)만 사용할 수 있어요.",
              }),
            }),
        ],
      }),
      e.jsxs("div", {
        className: "unit",
        style: ut,
        children: [
          e.jsxs("h3", { style: { margin: 0 }, children: [z, " 기본 모델"] }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "기본 모델 요청 수" }),
              e.jsxs("strong", { children: [p, "회"] }),
            ],
          }),
          e.jsxs(NaraControls.Label, {
            style: Fn,
            children: [
              "모델 선택",
              e.jsx(NaraControls.Select, {
                style: el,
                value: d,
                onChange: (N) => {
                  h(N.target.value), k("");
                },
                children: mu.map((N) =>
                  e.jsx(NaraControls.Option, { value: N.value, children: N.label }, N.value),
                ),
              }),
            ],
          }),
          e.jsxs(NaraControls.Label, {
            style: { display: "flex", alignItems: "center", gap: "8px" },
            children: [
              e.jsx(NaraControls.Input, {
                type: "checkbox",
                checked: x,
                onChange: (N) => j(N.target.checked),
              }),
              "다음 저장 실패 미리보기",
            ],
          }),
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  if ((y((N) => N + 1), x)) {
                    k("기본 모델 저장 실패");
                    return;
                  }
                  u((N) =>
                    N.some((D) => D.key === z)
                      ? N.map((D) => (D.key === z ? { ...D, value: d } : D))
                      : [...N, { key: z, value: d }],
                  ),
                    k(
                      d === "default"
                        ? "기본 모델 설정을 초기화했어요."
                        : `${z} 흐름 기본 모델을 저장했어요.`,
                    );
                },
                children: "이 흐름만 저장",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => {
                  h("default"),
                    u((N) => N.map((T) => (T.key === z ? { ...T, value: "default" } : T))),
                    k("이 흐름 기본 모델을 초기화했어요.");
                },
                children: "초기화",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => {
                  y((N) => N + 1),
                    u((N) => N.map((T) => ({ ...T, value: d }))),
                    k(`모든 흐름에 ${w.label} 값을 적용했어요.`);
                },
                children: "모든 흐름에 적용",
              }),
            ],
          }),
          v &&
            e.jsx("p", {
              role: "status",
              className: v.includes("실패") ? "negative" : "positive",
              children: e.jsx("small", { children: v }),
            }),
        ],
      }),
      e.jsxs("div", {
        className: "unit",
        style: ut,
        children: [
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "저장된 흐름 목록" }),
              e.jsxs("small", { children: ["바닥 저장 ", g, "회"] }),
            ],
          }),
          c.map((N) => {
            const T = mu.find((D) => D.value === N.value) || mu[0];
            return e.jsxs(
              "div",
              {
                className: "pair",
                children: [
                  e.jsx("span", { children: N.key }),
                  e.jsx("strong", { children: T.label }),
                ],
              },
              N.key,
            );
          }),
          e.jsx("div", {
            className: "bar",
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              disabled: !A,
              onClick: () => {
                S((N) => N + 1), k("흐름 본문을 별도로 저장했어요.");
              },
              children: "저장",
            }),
          }),
        ],
      }),
    ],
  });
}
function PA({ line: l }) {
  const [i, r] = React.useState(!1),
    [v, k] = React.useState(l === 585),
    [A, z] = React.useState(l === 585),
    [w, N] = React.useState(""),
    [T, D] = React.useState("조건 확인"),
    [Z, H] = React.useState([
      { id: "s1", kind: "작업 실행", expr: "미납 목록 조회" },
      { id: "s2", kind: "알림 보내기", expr: "요약 보고" },
    ]),
    [U, W] = React.useState(""),
    [q, oe] = React.useState({}),
    [J, se] = React.useState(!1),
    [X, F] = React.useState([
      { id: "wf-1", name: "아침 미납 점검", status: "꺼짐", stepsCount: 2 },
    ]),
    de = Wc[0];
  return e.jsxs("div", {
        style: ut,
        children: [
          e.jsx(Ca, { bot: de, note: "워크플로우 편집" }),
          e.jsx("div", {
            className: "bar",
            children: e.jsxs(NaraControls.Label, {
              style: { display: "flex", alignItems: "center", gap: "6px" },
              children: [
                e.jsx(NaraControls.Input, {
                  type: "checkbox",
                  checked: i,
                  onChange: (B) => r(B.target.checked),
                }),
                "보기 전용 연결",
              ],
            }),
          }),
          e.jsxs("div", {
            className: "unit",
            style: ut,
            children: [
              e.jsxs("div", {
                className: "bar",
                style: { justifyContent: "space-between" },
                children: [
                  e.jsxs(NaraControls.Button, {
                    type: "button",
                    "aria-expanded": v,
                    onClick: () => k((B) => !B),
                    children: ["워크플로우 ", v ? "접기" : "펼치기"],
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () => {
                      k(!0),
                        z(!0),
                        N(""),
                        H([
                          { id: "s1", kind: "작업 실행", expr: "미납 목록 조회" },
                          { id: "s2", kind: "알림 보내기", expr: "요약 보고" },
                        ]),
                        W(""),
                        oe({});
                    },
                    children: "+ 새 워크플로우",
                  }),
                ],
              }),
              v &&
                X.map((B) =>
                  e.jsxs(
                    "div",
                    {
                      className: "pair",
                      children: [
                        e.jsxs("span", { children: [B.name, " (", B.stepsCount, "단계)"] }),
                        e.jsx("strong", { children: B.status }),
                      ],
                    },
                    B.id,
                  ),
                ),
            ],
          }),
          A &&
            e.jsxs("div", {
              className: "unit",
              style: ut,
              children: [
                e.jsx("h3", { children: "워크플로우 편집기" }),
                e.jsxs(NaraControls.Label, {
                  style: Fn,
                  children: [
                    "워크플로우 이름",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      style: el,
                      placeholder: "예: 월간 정산",
                      value: w,
                      onChange: (B) => N(B.target.value),
                    }),
                  ],
                }),
                U &&
                  e.jsx("p", {
                    role: "alert",
                    className: "negative",
                    children: e.jsx("small", { children: U }),
                  }),
                Z.map((B, Y) =>
                  e.jsxs(
                    "div",
                    {
                      className: "unit",
                      style: ut,
                      children: [
                        e.jsxs("div", {
                          className: "pair",
                          children: [
                            e.jsxs("strong", { children: [Y + 1, ". ", B.kind] }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => H((Q) => Q.filter((ee) => ee.id !== B.id)),
                              children: "삭제",
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: Fn,
                          children: [
                            "단계 값",
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              style: el,
                              placeholder: B.kind === "조건 확인" ? "예: amount > 0" : "단계 설명",
                              value: B.expr,
                              onChange: (Q) => {
                                const ee = Q.target.value;
                                H((ce) => ce.map((O) => (O.id === B.id ? { ...O, expr: ee } : O)));
                              },
                            }),
                          ],
                        }),
                        q[B.id] &&
                          e.jsx("p", {
                            role: "alert",
                            className: "negative",
                            children: e.jsx("small", { children: q[B.id] }),
                          }),
                      ],
                    },
                    B.id,
                  ),
                ),
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsxs(NaraControls.Label, {
                      style: {
                        display: "flex",
                        alignItems: "center",
                        gap: "6px",
                        flex: "1 1 160px",
                      },
                      children: [
                        "단계 종류",
                        e.jsx(NaraControls.Select, {
                          style: el,
                          value: T,
                          onChange: (B) => D(B.target.value),
                          children: DA.map((B) => e.jsx(NaraControls.Option, { value: B, children: B }, B)),
                        }),
                      ],
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => {
                        H((B) => [...B, { id: `s-${Date.now()}-${B.length}`, kind: T, expr: "" }]);
                      },
                      children: "단계 추가",
                    }),
                  ],
                }),
                e.jsx("div", {
                  className: "bar",
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    disabled: J,
                    onClick: () => {
                      if (!w.trim()) {
                        W("워크플로우 이름을 입력해 주세요.");
                        return;
                      }
                      if (Z.length === 0) {
                        W("단계를 하나 이상 추가해 주세요.");
                        return;
                      }
                      const B = {};
                      for (const Y of Z)
                        Y.kind === "조건 확인" &&
                          !Y.expr.trim() &&
                          (B[Y.id] = "조건 값을 입력해 주세요.");
                      if (Object.keys(B).length > 0) {
                        oe(B), W("");
                        return;
                      }
                      W(""),
                        oe({}),
                        se(!0),
                        setTimeout(() => {
                          F((Y) => [
                            ...Y,
                            {
                              id: `wf-${Y.length + 1}`,
                              name: w.trim(),
                              status: "꺼짐",
                              stepsCount: Z.length,
                            },
                          ]),
                            se(!1),
                            z(!1);
                        }, 40);
                    },
                    children: J ? "저장 중..." : "저장",
                  }),
                }),
              ],
            }),
        ],
      });
}
function BA({ line: l }) {
  const [i, r] = React.useState(l === 624 ? "link" : "files"),
    [c, u] = React.useState([]),
    [d, h] = React.useState(""),
    [x, j] = React.useState("입금 봇"),
    [p, y] = React.useState(0),
    [g, S] = React.useState(""),
    [v, k] = React.useState(!1),
    [A, z] = React.useState(null),
    [w, N] = React.useState(null);
  if (l === 684)
    return w
      ? e.jsxs("div", {
          style: ut,
          children: [
            e.jsxs("h3", { children: ["실행 세션: ", w.id] }),
            e.jsxs("div", {
              className: "unit",
              style: ut,
              children: [
                e.jsxs("div", {
                  className: "pair",
                  children: [
                    e.jsx("span", { children: "자동화" }),
                    e.jsx("strong", { children: w.name }),
                  ],
                }),
                e.jsxs("div", {
                  className: "pair",
                  children: [
                    e.jsx("span", { children: "담당 봇" }),
                    e.jsx("span", { children: w.botName }),
                  ],
                }),
                e.jsxs("div", {
                  className: "pair",
                  children: [
                    e.jsx("span", { children: "소요 시간" }),
                    e.jsx("span", { children: w.duration }),
                  ],
                }),
                w.logs.map((D, Z) =>
                  e.jsx("p", { children: e.jsxs("small", { children: ["• ", D] }) }, Z),
                ),
                e.jsx("div", {
                  className: "bar",
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () => N(null),
                    children: "실행 목록으로 돌아가기",
                  }),
                }),
              ],
            }),
          ],
        })
      : e.jsxs("div", {
          style: ut,
          children: [
            e.jsx("h3", { children: "자동화 실행 기록" }),
            TA.map((D) =>
              e.jsxs(
                "div",
                {
                  className: "unit",
                  style: ut,
                  children: [
                    e.jsxs("div", {
                      className: "pair",
                      children: [
                        e.jsx("strong", { children: D.name }),
                        e.jsxs("small", { children: [D.status, " · ", D.startedAt] }),
                      ],
                    }),
                    e.jsx("div", {
                      className: "bar",
                      children: e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => N(D),
                        children: "Session",
                      }),
                    }),
                  ],
                },
                D.id,
              ),
            ),
          ],
        });
  const T = () => {
    const D = g.trim();
    if (!D || v) return;
    const Z = /^https?:\/\//i.test(D) ? D : `https://${D}`;
    k(!0),
      h(""),
      setTimeout(() => {
        k(!1), z({ url: Z, files: ["flow-pack.md", "schedule.yaml"] });
      }, 40);
  };
  return e.jsxs("div", {
    style: ut,
    children: [
      e.jsx("h3", { children: "자동화 가져오기" }),
      e.jsxs("div", {
        className: "bar",
        role: "tablist",
        "aria-label": "가져오기 방식",
        children: [
          e.jsx(NaraControls.Button, {
            type: "button",
            role: "tab",
            "aria-selected": i === "files",
            className: i === "files" ? "primary" : "",
            onClick: () => {
              r("files"), h("");
            },
            children: "Files",
          }),
          e.jsx(NaraControls.Button, {
            type: "button",
            role: "tab",
            "aria-selected": i === "link",
            className: i === "link" ? "primary" : "",
            onClick: () => {
              r("link"), h("");
            },
            children: "Link",
          }),
        ],
      }),
      i === "files" &&
        e.jsxs("div", {
          className: "unit",
          style: ut,
          children: [
            e.jsxs("div", {
              style: RA,
              children: [
                e.jsxs(NaraControls.Label, {
                  style: Fn,
                  children: [
                    ".md 또는 .zip 파일 선택",
                    e.jsx(NaraControls.Input, {
                      type: "file",
                      accept: ".md,.zip",
                      onChange: (D) => {
                        var H;
                        const Z = (H = D.target.files) == null ? void 0 : H[0];
                        if (Z) {
                          if (!/\.(md|zip)$/i.test(Z.name)) {
                            u([]), h("지원하지 않는 파일이에요. .md 또는 .zip 파일을 올려 주세요.");
                            return;
                          }
                          h(""),
                            u([
                              {
                                name: Z.name,
                                summary: Z.name.endsWith(".zip")
                                  ? "자동화 묶음 2개"
                                  : "자동화 문서 1개",
                              },
                            ]);
                        }
                      },
                    }),
                  ],
                }),
                e.jsx("small", {
                  children: "파일을 고르면 미리보기만 실행하며 바로 가져오지 않아요.",
                }),
              ],
            }),
            d &&
              e.jsx("p", {
                role: "alert",
                className: "negative",
                children: e.jsx("small", { children: d }),
              }),
            c.length > 0 &&
              e.jsxs("div", {
                className: "unit",
                style: ut,
                children: [
                  c.map((D) =>
                    e.jsxs(
                      "div",
                      {
                        className: "pair",
                        children: [
                          e.jsx("strong", { children: D.name }),
                          e.jsx("small", { children: D.summary }),
                        ],
                      },
                      D.name,
                    ),
                  ),
                  e.jsxs(NaraControls.Label, {
                    style: Fn,
                    children: [
                      "Import into",
                      e.jsxs(NaraControls.Select, {
                        style: el,
                        value: x,
                        onChange: (D) => j(D.target.value),
                        children: [
                          e.jsx(NaraControls.Option, { value: "입금 봇", children: "입금 봇" }),
                          e.jsx(NaraControls.Option, { value: "냉장고 봇", children: "냉장고 봇" }),
                          e.jsx(NaraControls.Option, { value: "공용 자동화", children: "공용 자동화" }),
                        ],
                      }),
                    ],
                  }),
                  e.jsx("div", {
                    className: "bar",
                    children: e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => y((D) => D + c.length),
                      children: "가져오기 확정",
                    }),
                  }),
                ],
              }),
            e.jsxs("div", {
              className: "pair",
              children: [
                e.jsx("span", { children: "가져온 항목 수" }),
                e.jsxs("strong", { children: [p, "건"] }),
              ],
            }),
          ],
        }),
      i === "link" &&
        e.jsxs("div", {
          className: "unit",
          style: ut,
          children: [
            e.jsxs(NaraControls.Label, {
              style: Fn,
              children: [
                "링크 주소",
                e.jsx(NaraControls.Input, {
                  type: "text",
                  style: el,
                  placeholder: "example.com/flow.zip",
                  value: g,
                  onChange: (D) => S(D.target.value),
                  onKeyDown: (D) => {
                    D.key === "Enter" && (D.preventDefault(), T());
                  },
                }),
              ],
            }),
            e.jsx("div", {
              className: "bar",
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                disabled: !g.trim() || v,
                onClick: T,
                children: v ? "받는 중..." : "Preview",
              }),
            }),
            A &&
              e.jsxs("div", {
                className: "unit",
                style: ut,
                children: [
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "미리본 주소" }),
                      e.jsx("strong", { children: A.url }),
                    ],
                  }),
                  A.files.map((D) =>
                    e.jsxs(
                      "div",
                      {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: D }),
                          e.jsx("small", { children: "미리보기 준비됨" }),
                        ],
                      },
                      D,
                    ),
                  ),
                ],
              }),
          ],
        }),
    ],
  });
}
function OA({ line: l }) {
  const [i, r] = React.useState(!1),
    [c, u] = React.useState(""),
    [d, h] = React.useState(null),
    [x, j] = React.useState(!1),
    [p, y] = React.useState(!0),
    A = Wc[0];
  return l === 696
    ? e.jsxs("div", {
        style: ut,
        children: [
          e.jsx(Ca, { bot: A, note: "첫 대화 제안" }),
          e.jsxs("div", {
            className: "unit",
            style: ut,
            children: [
              e.jsxs("p", {
                children: [
                  e.jsx("strong", { children: "제안 예약:" }),
                  " 평일 10:00 미납 내역 확인",
                ],
              }),
              e.jsxs(NaraControls.Label, {
                style: { display: "flex", alignItems: "center", gap: "8px" },
                children: [
                  e.jsx(NaraControls.Input, {
                    type: "checkbox",
                    checked: i,
                    onChange: (z) => r(z.target.checked),
                  }),
                  "추가 실패 미리보기",
                ],
              }),
              e.jsx("div", {
                className: "bar",
                children: e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => {
                    if (i) {
                      u("예약을 추가하지 못했어요. 잠시 후 다시 시도해 주세요.");
                      return;
                    }
                    u(""), h("평일 10:00 미납 내역 확인 · 멈춤 상태");
                  },
                  children: "멈춤 상태로 예약 추가",
                }),
              }),
              c &&
                e.jsx("p", {
                  role: "alert",
                  className: "negative",
                  children: e.jsx("small", { children: c }),
                }),
              d &&
                e.jsx("p", {
                  className: "positive",
                  children: e.jsxs("small", { children: [d, "로 추가했어요."] }),
                }),
            ],
          }),
        ],
      })
    : l === 697
      ? e.jsxs("div", {
          style: ut,
          children: [
            e.jsx(Ca, { bot: A, note: "실시간 화면 보기" }),
            e.jsxs("div", {
              className: "unit",
              style: ut,
              children: [
                e.jsx("div", {
                  className: "bar",
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    "aria-expanded": x,
                    onClick: () => j((z) => !z),
                    children: x ? "실시간 화면 닫기" : "실시간 화면",
                  }),
                }),
                x &&
                  e.jsxs("div", {
                    className: "unit",
                    style: ut,
                    children: [
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: "현재 화면" }),
                          e.jsx("strong", { children: "미납 목록 표 확인 중" }),
                        ],
                      }),
                      e.jsx("p", {
                        children: e.jsx("small", {
                          children: "봇이 열려 있는 작업 창을 실시간으로 보여 줘요.",
                        }),
                      }),
                    ],
                  }),
              ],
            }),
          ],
        })
      : l === 698
        ? e.jsxs("div", {
            style: ut,
            children: [
              e.jsx(Ca, { bot: A, note: "페이지 미리보기" }),
              p
                ? e.jsxs("div", {
                    className: "unit",
                    style: ut,
                    children: [
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("strong", { children: "영업 시간 안내 페이지" }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "aria-label": "닫기",
                            onClick: () => y(!1),
                            children: "닫기",
                          }),
                        ],
                      }),
                      e.jsx("p", {
                        children: e.jsx("small", {
                          children: "링크로 공개된 미리보기 안내예요. 닫기를 누르면 사라져요.",
                        }),
                      }),
                    ],
                  })
                : e.jsxs("div", {
                    className: "unit",
                    style: ut,
                    children: [
                      e.jsx("p", {
                        children: e.jsx("small", { children: "미리보기가 닫혀 있어요." }),
                      }),
                      e.jsx("div", {
                        className: "bar",
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => y(!0),
                          children: "미리보기 다시 열기",
                        }),
                      }),
                    ],
                  }),
            ],
          })
        : e.jsx(NaraFlows.Example,{flow:AgentSkills,initial:"auto"});
}
function LA({ line: l }) {
  const [i, r] = React.useState(""),
    [c, u] = React.useState(""),
    [d, h] = React.useState(l === 717 ? "sha256:9f2a4c" : ""),
    [x, j] = React.useState(0),
    [p, y] = React.useState(["remind-mail", "legacy-ocr-check"]),
    g = ["remind-mail", "deposit-read"],
    S = ["legacy-ocr-check"],
    v = [...g, ...S],
    k = p.filter((re) => !g.includes(re)),
    [A, z] = React.useState(!1),
    [w, N] = React.useState(!1),
    [T, D] = React.useState(""),
    [Z, H] = React.useState(""),
    [U, W] = React.useState(""),
    [q, oe] = React.useState([]),
    [J, se] = React.useState(""),
    [X, F] = React.useState(""),
    [de, B] = React.useState([]),
    [Y, Q] = React.useState(!1),
    [ee, ce] = React.useState(""),
    [O, ne] = React.useState("active"),
    [ie, E] = React.useState(!1),
    L = Wc[0];
  return l === 715
    ? e.jsxs("div", {
        style: ut,
        children: [
          e.jsx(Ca, { bot: L, note: "워크플로우 스킬 선택" }),
          e.jsxs("div", {
            className: "unit",
            style: ut,
            children: [
              e.jsx("h3", { children: "스킬 연결" }),
              e.jsx("div", {
                className: "bar",
                children: v.map((re) => {
                  const pe = p.includes(re);
                  return e.jsx(
                    NaraControls.Button,
                    {
                      type: "button",
                      "aria-pressed": pe,
                      className: pe ? "primary" : "",
                      onClick: () => {
                        y((Be) => (Be.includes(re) ? Be.filter((Ke) => Ke !== re) : [...Be, re]));
                      },
                      children: re,
                    },
                    re,
                  );
                }),
              }),
              k.length > 0 &&
                e.jsx("p", {
                  "data-testid": "workflow-unpinned-skills-note",
                  className: "warning",
                  children: e.jsxs("small", {
                    children: ["고정 목록에 없는 스킬이 선택돼 있어요: ", k.join(", ")],
                  }),
                }),
            ],
          }),
        ],
      })
    : e.jsxs("div", {
        style: ut,
        children: [
          e.jsx(Ca, { bot: L, note: l === 721 ? "시험용 봇 대시보드" : "인스펙터 대시보드" }),
          l === 714 &&
            e.jsxs("div", {
              className: "unit",
              style: ut,
              children: [
                e.jsx("h3", { children: "대시보드 미리보기" }),
                e.jsxs(NaraControls.Label, {
                  style: Fn,
                  children: [
                    "목표",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      style: el,
                      value: i,
                      onChange: (re) => r(re.target.value),
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: Fn,
                  children: [
                    "마일스톤",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      style: el,
                      value: c,
                      onChange: (re) => u(re.target.value),
                    }),
                  ],
                }),
                i.trim() &&
                  !c.trim() &&
                  e.jsx("p", {
                    "data-testid": "bot-dashboard-milestone-hint",
                    className: "warning",
                    children: e.jsx("small", {
                      children: "마일스톤을 입력해야 미리보기를 만들 수 있어요.",
                    }),
                  }),
                e.jsx("div", {
                  className: "bar",
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    disabled: !i.trim() || !c.trim(),
                    onClick: () => {
                      h(`sha256:p${x + 1}a9c`),
                        j((re) => re + 1),
                        D(`미리보기를 요청하고 대시보드를 다시 불러왔어요 (${x + 1}회).`);
                    },
                    children: "미리보기",
                  }),
                }),
                d &&
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "미리보기 해시" }),
                      e.jsx("strong", { children: d }),
                    ],
                  }),
                T &&
                  e.jsx("p", { className: "positive", children: e.jsx("small", { children: T }) }),
              ],
            }),
          l === 717 &&
            e.jsxs("div", {
              className: "unit",
              style: ut,
              children: [
                e.jsxs("div", {
                  className: "pair",
                  children: [
                    e.jsx("span", { children: "미리보기 해시" }),
                    e.jsx("strong", { children: d }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: { display: "flex", alignItems: "center", gap: "8px" },
                  children: [
                    e.jsx(NaraControls.Input, {
                      type: "checkbox",
                      checked: A,
                      onChange: (re) => z(re.target.checked),
                    }),
                    "확정 실패 미리보기",
                  ],
                }),
                e.jsx("div", {
                  className: "bar",
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    disabled: w || !d,
                    onClick: () => {
                      N(!0),
                        setTimeout(() => {
                          N(!1),
                            D(A ? "확정 실패: 미리보기 해시가 만료됐어요." : `확정 완료 (${d})`);
                        }, 40);
                    },
                    children: w ? "확정 중..." : "확정",
                  }),
                }),
                T &&
                  e.jsx("p", {
                    role: "status",
                    className: T.includes("실패") ? "negative" : "positive",
                    children: e.jsx("small", { children: T }),
                  }),
              ],
            }),
          l === 718 &&
            e.jsxs("div", {
              className: "unit",
              style: ut,
              children: [
                e.jsx("h3", { children: "지표 추가" }),
                e.jsxs(NaraControls.Label, {
                  style: Fn,
                  children: [
                    "지표 ID",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      style: el,
                      value: Z,
                      onChange: (re) => H(re.target.value),
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: Fn,
                  children: [
                    "지표 값",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      style: el,
                      placeholder: "숫자 또는 비워두면 null",
                      value: U,
                      onChange: (re) => W(re.target.value),
                    }),
                  ],
                }),
                e.jsx("div", {
                  className: "bar",
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    disabled: !Z.trim(),
                    onClick: () => {
                      const re = U.trim();
                      if (re !== "" && Number.isNaN(Number(re))) {
                        D("지표 값은 숫자여야 해요.");
                        return;
                      }
                      const pe = re === "" ? null : Number(re);
                      oe((Be) => [...Be, { id: Z.trim(), value: pe }]),
                        H(""),
                        W(""),
                        D(`지표를 추가했어요 (값: ${pe === null ? "null" : pe}).`);
                    },
                    children: "지표 추가",
                  }),
                }),
                T &&
                  e.jsx("p", {
                    role: "status",
                    className: T.includes("숫자") ? "negative" : "positive",
                    children: e.jsx("small", { children: T }),
                  }),
                q.map((re) =>
                  e.jsxs(
                    "div",
                    {
                      className: "pair",
                      children: [
                        e.jsx("span", { children: re.id }),
                        e.jsx("strong", { children: re.value === null ? "null" : re.value }),
                      ],
                    },
                    re.id,
                  ),
                ),
              ],
            }),
          l === 719 &&
            e.jsxs("div", {
              className: "unit",
              style: ut,
              children: [
                e.jsx("h3", { children: "결정 추가" }),
                e.jsxs(NaraControls.Label, {
                  style: Fn,
                  children: [
                    "결정 제목",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      style: el,
                      value: J,
                      onChange: (re) => se(re.target.value),
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: Fn,
                  children: [
                    "이유 (선택)",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      style: el,
                      value: X,
                      onChange: (re) => F(re.target.value),
                    }),
                  ],
                }),
                e.jsx("div", {
                  className: "bar",
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    disabled: !J.trim(),
                    onClick: () => {
                      B((re) => [
                        ...re,
                        {
                          id: `d-${re.length + 1}`,
                          title: J.trim(),
                          reason: X.trim(),
                          status: "open",
                        },
                      ]),
                        se(""),
                        F(""),
                        D("open 상태로 결정을 추가했어요.");
                    },
                    children: "결정 추가",
                  }),
                }),
                T &&
                  e.jsx("p", { className: "positive", children: e.jsx("small", { children: T }) }),
                de.map((re) =>
                  e.jsxs(
                    "div",
                    {
                      className: "pair",
                      children: [
                        e.jsxs("span", {
                          children: [re.title, re.reason ? ` · ${re.reason}` : ""],
                        }),
                        e.jsx("strong", { children: re.status }),
                      ],
                    },
                    re.id,
                  ),
                ),
              ],
            }),
          l === 720 &&
            e.jsxs("div", {
              className: "unit",
              style: ut,
              children: [
                e.jsx("h3", { children: "대시보드 진단" }),
                e.jsx("div", {
                  className: "bar",
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    disabled: Y,
                    onClick: () => {
                      Q(!0),
                        setTimeout(() => {
                          Q(!1), ce("state=active · 버전=v3 · freshness=fresh · redacted=false");
                        }, 40);
                    },
                    children: Y ? "진단 중..." : "진단",
                  }),
                }),
                ee && e.jsx("p", { role: "status", children: e.jsx("strong", { children: ee }) }),
              ],
            }),
          l === 721 &&
            e.jsxs("div", {
              className: "unit",
              style: ut,
              children: [
                e.jsxs("div", {
                  className: "pair",
                  children: [
                    e.jsx("span", { children: "대시보드 상태" }),
                    e.jsx("strong", { children: O }),
                  ],
                }),
                O === "deleted"
                  ? e.jsxs(e.Fragment, {
                      children: [
                        e.jsx("p", {
                          children: e.jsx("small", {
                            children: "대시보드가 삭제됐어요. 필요하면 다시 복원할 수 있어요.",
                          }),
                        }),
                        e.jsx("div", {
                          className: "bar",
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            onClick: () => {
                              ne("active"), j((re) => re + 1);
                            },
                            children: "복원",
                          }),
                        }),
                      ],
                    })
                  : e.jsx("div", {
                      className: "bar",
                      children: e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => {
                          ne("deleted"), j((re) => re + 1);
                        },
                        children: "삭제",
                      }),
                    }),
                e.jsxs("small", { children: ["다시 불러옴: ", x, "회"] }),
              ],
            }),
          l === 722 &&
            e.jsx("div", {
              className: "unit",
              style: ut,
              children:
                O === "withdrawn"
                  ? e.jsx("p", { role: "status", children: "철회된 대시보드예요." })
                  : e.jsxs(e.Fragment, {
                      children: [
                        e.jsxs("div", {
                          className: "pair",
                          children: [
                            e.jsx("span", { children: "대시보드" }),
                            e.jsx("strong", { children: "못 받은 돈 132만 원" }),
                          ],
                        }),
                        e.jsx("div", {
                          className: "bar",
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => E(!0),
                            children: "철회",
                          }),
                        }),
                        ie &&
                          e.jsxs(NaraControls.DialogPanel, {
                            className: "unit",
                            role: "dialog",
                            "aria-label": "철회 확인",
                            style: ut,
                            children: [
                              e.jsx("p", {
                                children: e.jsx("small", {
                                  children: "대시보드를 철회할까요? 철회하면 조작 버튼이 사라져요.",
                                }),
                              }),
                              e.jsxs("div", {
                                className: "bar",
                                children: [
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    onClick: () => E(!1),
                                    children: "취소",
                                  }),
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    className: "primary",
                                    onClick: () => {
                                      E(!1), ne("withdrawn");
                                    },
                                    children: "철회 확인",
                                  }),
                                ],
                              }),
                            ],
                          }),
                      ],
                    }),
            }),
        ],
      });
}
function HA({ line: l }) {
  const [i, r] = React.useState(l === 821 || l === 822 ? "bot" : l === 826 ? "board" : "overview"),
    [c, u] = React.useState(l === 820),
    [d, h] = React.useState(!1),
    [x, j] = React.useState(!1),
    [p, y] = React.useState(l === 825),
    [g, S] = React.useState(!1),
    [v, k] = React.useState(!1),
    [ro822, setRo822] = React.useState(
      () => new URLSearchParams(window.naraParams || location.search).get("readOnly") === "1",
    ),
    [p822, setP822] = React.useState(
      () => new URLSearchParams(window.naraParams || location.search).get("botPaused") === "1",
    ),
    [ap822, setAp822] = React.useState(() => {
      const W = new URLSearchParams(window.naraParams || location.search).get("botApproval");
      return W === "risky" || W === "direct" ? W : "always";
    }),
    [a822, setA822] = React.useState(!1),
    [confirm822, setConfirm822] = React.useState(null),
    [nt822, setNt822] = React.useState(""),
    focus822 = () => {
      requestAnimationFrame(() =>
        document.querySelector("[data-testid=action822-more-btn]")?.focus({ preventScroll: !0 }),
      );
    };
  React.useEffect(() => {
    if (!confirm822) return;
    const sel =
      confirm822 === "archive"
        ? "[data-testid=action822-archive-cancel]"
        : "[data-testid=action822-pause-cancel]";
    const raf = requestAnimationFrame(() =>
      document.querySelector(sel)?.focus({ preventScroll: !0 }),
    );
    return () => cancelAnimationFrame(raf);
  }, [confirm822]);
  const T = c ? Wc.slice(0, 1) : Wc,
    D = Wc[0],
    Z = BotWorkspace.rows.filter(item => item.bucket === "running").length,
    H = BotWorkspace.rows.filter(item => item.bucket === "waiting").length;
  return l === 825
    ? e.jsxs("div", {
        style: ut,
        children: [
          e.jsx("h3", { children: "봇 목록" }),
          e.jsxs(NaraControls.Label, {
            style: { display: "flex", alignItems: "center", gap: "8px" },
            children: [
              e.jsx(NaraControls.Input, {
                type: "checkbox",
                checked: v,
                onChange: (W) => k(W.target.checked),
              }),
              "다시 실패 미리보기",
            ],
          }),
          g
            ? e.jsx("div", {
                className: "unit",
                "data-testid": "bots-loading-state",
                children: e.jsx("p", {
                  children: e.jsx("small", { children: "봇 목록을 다시 불러오는 중..." }),
                }),
              })
            : p
              ? e.jsxs("div", {
                  className: "unit",
                  style: ut,
                  children: [
                    e.jsx("p", {
                      role: "alert",
                      className: "negative",
                      children: "봇 목록을 불러오지 못했어요.",
                    }),
                    e.jsx("div", {
                      className: "bar",
                      children: e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: () => {
                          y(!1),
                            S(!0),
                            setTimeout(() => {
                              S(!1), v && y(!0);
                            }, 50);
                        },
                        children: "다시 시도",
                      }),
                    }),
                  ],
                })
              : e.jsx("div", {
                  className: "unit",
                  style: ut,
                  children: Wc.map((W) =>
                    e.jsxs(
                      "div",
                      {
                        className: "pair",
                        style: { justifyContent: "flex-start", gap: "10px" },
                        children: [
                          e.jsx(xm, { preset: W.preset, size: 28 }),
                          e.jsxs("span", {
                            children: [
                              e.jsx("strong", { children: W.name }),
                              " · ",
                              e.jsx("small", { children: W.role }),
                            ],
                          }),
                        ],
                      },
                      W.id,
                    ),
                  ),
                }),
        ],
      })
    : e.jsxs("div", {
        style: ut,
        children: [
          e.jsxs("div", {
            className: "unit",
            style: {
              display: "flex",
              flexWrap: "wrap",
              alignItems: "center",
              justifyContent: "space-between",
              gap: "8px",
            },
            children: [
              e.jsxs("div", {
                className: "bar",
                children: [
                  i !== "overview" &&
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => r("overview"),
                      children: "봇 목록",
                    }),
                  e.jsx("strong", {
                    style: { paddingInline: "4px" },
                    children:
                      i === "overview"
                        ? "봇 개요"
                        : i === "board"
                          ? "봇 작업판"
                          : i === "library"
                            ? "봇이 만든 자료"
                            : D.name,
                  }),
                ],
              }),
              e.jsxs("div", {
                className: "bar",
                children: [
                  l === 820 &&
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => h(!0),
                      children: "새 그룹 대화",
                    }),
                  l === 822 &&
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "action822-more-btn",
                      "aria-label": D.name + " 메뉴",
                      title: D.name + " 메뉴",
                      "aria-expanded": x,
                      "aria-haspopup": "menu",
                      onClick: (W) => {
                        if (window.naraOpenBotMenu) {
                          window.naraOpenBotMenu(W.currentTarget, {
                            name: D.name, id:D.id, preset:D.preset,
                            paused: p822,
                            approval: ap822,
                            readOnly: ro822,
                            archived: a822,
                            onSettings: () => {
                              r("bot"), setNt822(D.name + " 설정을 열었어요.");
                            },
                            onApproval: (V) => {
                              if (ro822 || a822) return;
                              setAp822(V);
                            },
                            onTogglePause: () => {
                              if (ro822 || a822) return;
                              if (p822) {
                                setP822(!1), setNt822(D.name + "을 재개했어요.");
                                return;
                              }
                              setConfirm822("pause");
                            },
                            onDelete: () => {
                              if (ro822 || a822) return;
                              setConfirm822("archive");
                            },
                            extraItems: [
                              {
                                id: "bot-clone",
                                label: "복제",
                                disabled: ro822 || a822,
                                onClick: () => {
                                  if (ro822 || a822) return;
                                  setNt822(D.name + "을 복제했어요.");
                                },
                              },
                              {
                                id: "bot-workdirs",
                                label: "작업 폴더 관리",
                                disabled: ro822 || a822,
                                onClick: () => {
                                  if (ro822 || a822) return;
                                  setNt822(D.name + " 작업 폴더 관리를 열었어요.");
                                },
                              },
                            ],
                          });
                          return;
                        }
                        j((P) => !P);
                      },
                      children: "⋯",
                    }),
                ],
              }),
            ],
          }),
          l === 822 &&
            e.jsxs("div", {
              className: "bar",
              style: {
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: "8px",
                flexWrap: "wrap",
              },
              children: [
                e.jsxs(NaraControls.Label, {
                  style: {
                    display: "flex",
                    alignItems: "center",
                    gap: "6px",
                    fontSize: "12px",
                    color: "var(--fg3)",
                  },
                  children: [
                    e.jsx(NaraControls.Input, {
                      type: "checkbox",
                      checked: ro822,
                      onChange: (W) => {
                        setRo822(W.target.checked);
                        if (W.target.checked) {
                          setConfirm822(null);
                        }
                      },
                    }),
                    "보기 전용 연결",
                  ],
                }),
                e.jsx("small", {
                  "data-testid": "action822-bot-state",
                  children: a822
                    ? D.name + " · 보관됨"
                    : p822
                      ? D.name + " · 일시 정지"
                      : D.name + " · 실행 중",
                }),
              ],
            }),
          l === 822 &&
            nt822 &&
            e.jsx("p", {
              role: "status",
              "data-testid": "action822-status",
              children: e.jsx("small", { children: nt822 }),
            }),
          l === 822 &&
            confirm822 === "pause" &&
            e.jsxs(NaraControls.DialogPanel, {
              className: "unit",
              role: "dialog",
              "aria-label": "봇 일시 정지 확인",
              "data-testid": "action822-pause-confirm",
              style: ut,
              onKeyDown: (W) => {
                if (W.key === "Escape") {
                  W.preventDefault();
                  W.stopPropagation();
                  setConfirm822(null);
                  focus822();
                }
              },
              children: [
                e.jsx("p", {
                  style: { marginBottom: 8 },
                  children: D.name + "을 일시 정지할까요?",
                }),
                e.jsxs("div", {
                  className: "bar",
                  style: { display: "flex", gap: "8px" },
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      autoFocus: !0,
                      "data-testid": "action822-pause-cancel",
                      onClick: () => {
                        setConfirm822(null);
                        focus822();
                      },
                      children: "취소",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      disabled: ro822,
                      "data-testid": "action822-pause-submit",
                      onClick: () => {
                        if (ro822 || a822) return;
                        setP822(!0), setConfirm822(null), setNt822(D.name + "을 일시 정지했어요.");
                        focus822();
                      },
                      children: "봇 일시 정지",
                    }),
                  ],
                }),
              ],
            }),
          l === 822 &&
            confirm822 === "archive" &&
            e.jsxs(NaraControls.DialogPanel, {
              className: "unit",
              role: "dialog",
              "aria-label": "봇 삭제 확인",
              "data-testid": "action822-archive-confirm",
              style: ut,
              onKeyDown: (W) => {
                if (W.key === "Escape") {
                  W.preventDefault();
                  W.stopPropagation();
                  setConfirm822(null);
                  focus822();
                }
              },
              children: [
                e.jsx("p", { style: { marginBottom: 4 }, children: D.name + "을 삭제할까요?" }),
                e.jsx("p", {
                  style: { marginBottom: 8 },
                  children: e.jsx("small", {
                    children:
                      "목록에서 사라지지만 대화와 기억은 남아요. 이 봇이 답하고 있는 그룹 대화가 멈추고, 대기 중인 요청은 거절돼요.",
                  }),
                }),
                e.jsxs("div", {
                  className: "bar",
                  style: { display: "flex", gap: "8px" },
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      autoFocus: !0,
                      "data-testid": "action822-archive-cancel",
                      onClick: () => {
                        setConfirm822(null);
                        focus822();
                      },
                      children: "취소",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      style: { background: "var(--red)" },
                      disabled: ro822,
                      "data-testid": "action822-archive-submit",
                      onClick: () => {
                        if (ro822 || a822) return;
                        setA822(!0),
                          setConfirm822(null),
                          setNt822(D.name + "을 보관하고 목록에서 제외했습니다.");
                        focus822();
                      },
                      children: "봇 삭제",
                    }),
                  ],
                }),
              ],
            }),
          l === 820 &&
            e.jsxs(NaraControls.Label, {
              style: { display: "flex", alignItems: "center", gap: "8px" },
              children: [
                e.jsx(NaraControls.Input, {
                  type: "checkbox",
                  checked: c,
                  onChange: (W) => u(W.target.checked),
                }),
                "봇 1개만 있는 상태 미리보기",
              ],
            }),
          d &&
            e.jsxs(NaraControls.DialogPanel, {
              className: "unit",
              role: "dialog",
              "aria-label": "새 그룹 대화 만들기",
              style: ut,
              children: [
                e.jsx("h3", { children: "새 그룹 대화 만들기" }),
                T.length < 2
                  ? e.jsx("p", {
                      role: "status",
                      className: "warning",
                      children: "봇이 2개 이상 있어야 그룹 대화를 만들 수 있어요",
                    })
                  : e.jsx("p", {
                      children: e.jsxs("small", {
                        children: ["함께할 봇 ", T.length, "개를 고를 수 있어요."],
                      }),
                    }),
                e.jsx("div", {
                  className: "bar",
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () => h(!1),
                    children: "닫기",
                  }),
                }),
              ],
            }),
          l !== 822 &&
            x &&
            e.jsx("div", {
              className: "unit",
              role: "menu",
              "aria-label": "봇 메뉴",
              style: ut,
              children: ["복제", "작업 폴더 관리", "보관", "봇 삭제"].map((W) =>
                e.jsx(
                  NaraControls.Button,
                  { type: "button", role: "menuitem", onClick: () => j(!1), children: W },
                  W,
                ),
              ),
            }),
          i === "overview" &&
            e.jsxs("div", {
              style: ut,
              children: [
                e.jsxs(NaraControls.Button, {
                  type: "button",
                  className: "unit",
                  style: {
                    width: "100%",
                    textAlign: "left",
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    gap: "8px",
                  },
                  onClick: () => r("board"),
                  children: [
                    e.jsx("strong", { children: "작업판" }),
                    e.jsxs("span", { children: ["하는 중 ", Z, " · 확인 필요 ", H] }),
                  ],
                }),
                e.jsxs(NaraControls.Button, {
                  type: "button",
                  className: "unit",
                  style: {
                    width: "100%",
                    textAlign: "left",
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    gap: "8px",
                  },
                  onClick: () => r("library"),
                  children: [
                    e.jsx("strong", { children: "자료" }),
                    e.jsxs("span", { children: [Py.length, "개"] }),
                  ],
                }),
                e.jsx("div", {
                  className: "unit",
                  style: ut,
                  children: T.map((W) =>
                    e.jsxs(
                      "div",
                      {
                        className: "pair",
                        style: { justifyContent: "flex-start", gap: "10px" },
                        children: [
                          e.jsx(xm, { preset: W.preset, size: 30 }),
                          e.jsxs("span", {
                            children: [
                              e.jsx("strong", { children: W.name }),
                              " · ",
                              e.jsx("small", { children: W.role }),
                            ],
                          }),
                        ],
                      },
                      W.id,
                    ),
                  ),
                }),
              ],
            }),
          i === "bot" &&
            e.jsxs("div", {
              className: "unit",
              style: ut,
              children: [
                e.jsx(Ca, { bot: D }),
                e.jsx("p", {
                  children: e.jsx("small", { children: "세 번째 재촉을 보내기 전이에요." }),
                }),
              ],
            }),
          i === "library" &&
            e.jsxs("div", {
              className: "unit",
              style: ut,
              children: [
                e.jsx("h3", { children: "봇이 만든 자료" }),
                Py.map((W) =>
                  e.jsxs(
                    "div",
                    {
                      className: "pair",
                      children: [
                        e.jsxs("span", {
                          children: [
                            e.jsx("strong", { children: W.title }),
                            " · ",
                            e.jsx("small", { children: W.botName }),
                          ],
                        }),
                        e.jsx("small", { children: W.meta }),
                      ],
                    },
                    W.id,
                  ),
                ),
              ],
            }),
          i === "board" && e.jsx(BotWorkspace.Board, { byBot:l===826, initial:"open" }),
        ],
      });
}
function GA({ line: l }) {
  return [88, 91, 92, 93, 95, 173, 277, 278].includes(l)
    ? e.jsx(ZA, { line: l })
    : [443, 454, 455, 456].includes(l)
      ? e.jsx(EA, { line: l })
      : [565,566,567].includes(l)
        ? e.jsx(BotGuidance.Example,{})
      : [584, 585].includes(l)
        ? e.jsx(PA, { line: l })
        : [623, 624, 684].includes(l)
          ? e.jsx(BA, { line: l })
          : [696, 697, 698, 702].includes(l)
            ? e.jsx(OA, { line: l })
            : [714, 715, 717, 718, 719, 720, 721, 722].includes(l)
              ? e.jsx(LA, { line: l })
              : e.jsx(HA, { line: l });
}
const YA = `
.n4328-root {
  display: grid;
  gap: 12px;
  min-width: 0;
  color: var(--fg);
  font-size: 14px;
  line-height: 1.5;
  overflow-wrap: anywhere;
}
.n4328-root * {
  box-sizing: border-box;
  min-width: 0;
}
.n4328-root .unit {
  background: var(--card);
  border: 1px solid var(--line);
  border-radius: 14px;
  padding: 12px;
  display: grid;
  gap: 10px;
}
.n4328-root .bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}
.n4328-root .pair {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  justify-content: space-between;
  gap: 6px 12px;
  padding: 4px 0;
  border-top: 1px solid var(--line);
  font-size: 13px;
}
.n4328-root .pair:first-child {
  border-top: none;
  padding-top: 0;
}
.n4328-root .pair > span:first-child {
  color: var(--fg3);
}
.n4328-root .pair > strong,
.n4328-root .pair > span:last-child {
  color: var(--fg);
  font-weight: 500;
}
.n4328-root label {
  display: grid;
  gap: 5px;
  font-size: 12.5px;
  color: var(--fg2);
  width: 100%;
}
.n4328-root label.n4328-inline {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  width: auto;
  cursor: pointer;
}
.n4328-root input[type="text"],
.n4328-root input[type="search"],
.n4328-root input:not([type]),
.n4328-root select,
.n4328-root textarea:not(:where(.replyDock, .compose, [data-part="input"]) *) {
  width: 100%;
  background: var(--well);
  color: var(--fg);
  border: 1px solid var(--line);
  border-radius: 10px;
  padding: 8px 10px;
  font-size: 13.5px;
}
.n4328-root textarea:not(:where(.replyDock, .compose, [data-part="input"]) *) {
  resize: vertical;
  min-height: 70px;
}
.n4328-root input:focus-visible,
.n4328-root select:focus-visible,
.n4328-root textarea:not(:where(.replyDock, .compose, [data-part="input"]) *):focus-visible {
  outline: 1.5px solid var(--blue);
  outline-offset: -1px;
}
.n4328-root button:not(:where(.replyDock, .compose, [data-part="input"]) *) {
  border: 1px solid var(--line);
  background: var(--s1);
  color: var(--fg2);
  border-radius: 9px;
  padding: 6px 10px;
  min-height: 32px;
  font-size: 13px;
  line-height: 1.2;
  white-space: normal;
  text-align: left;
  justify-content: center;
}
.n4328-root button:not(:where(.replyDock, .compose, [data-part="input"]) *):hover:not(:disabled) {
  background: var(--hov);
  color: var(--fg);
}
.n4328-root button.primary {
  background: var(--solid);
  color: var(--ink);
  border-color: transparent;
  font-weight: 600;
}
.n4328-root button.primary:hover:not(:disabled) {
  background: var(--fg2);
  color: var(--ink);
}
.n4328-root button.on:not(:where(.replyDock, .compose, [data-part="input"]) *),
.n4328-root button[aria-pressed="true"]:not(:where(.replyDock, .compose, [data-part="input"]) *) {
  background: var(--sel);
  color: var(--fg);
  border-color: var(--edge);
  font-weight: 600;
}
.n4328-root button.n4328-danger {
  color: var(--red);
  border-color: var(--line);
}
.n4328-root button.n4328-quiet {
  background: transparent;
  border-color: transparent;
  color: var(--fg3);
  padding: 4px 8px;
}
.n4328-root button.n4328-dim {
  opacity: 0.52;
  color: var(--fg4);
}
.n4328-root .n4328-badge {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 2px 8px;
  border-radius: 999px;
  background: var(--s2);
  color: var(--fg2);
  font-size: 12px;
  font-weight: 500;
}
.n4328-root .n4328-badge.ok {
  color: var(--green);
}
.n4328-root .n4328-badge.warn {
  color: var(--amb);
  background: var(--ambs);
}
.n4328-root .n4328-badge.err {
  color: var(--red);
}
.n4328-root .n4328-badge.blue {
  color: var(--blue);
}
.n4328-root .n4328-notice {
  border-radius: 10px;
  padding: 8px 10px;
  background: var(--s2);
  color: var(--fg2);
  font-size: 12.5px;
  display: grid;
  gap: 4px;
}
.n4328-root .n4328-notice.err {
  color: var(--red);
  border: 1px solid var(--red);
}
.n4328-root .n4328-notice.ok {
  color: var(--green);
  border: 1px solid var(--green);
}
.n4328-root .n4328-notice.warn {
  color: var(--amb);
  background: var(--ambs);
}
.n4328-root .n4328-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
  gap: 8px;
}
.n4328-root .replyDock,
.n4328-root .replyDock:has(.replyScroll) {
  container-type: inline-size;
  flex: none;
  width: 100%;
  max-height: none;
  padding-top: 0;
}
.n4328-root .replyDock:has(.replyScroll) .replyCard {
  margin-top: 0;
  max-height: none;
}
.n4328-root .compose {
  padding: 0;
}
.n4328-root .compose > div {
  width: 100%;
}
.n4328-root .phonewrite {
  margin: 0;
}
.n4328-root .n4328-code {
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 12px;
  background: var(--well);
  color: var(--fg2);
  border: 1px solid var(--line);
  border-radius: 10px;
  padding: 8px 10px;
  white-space: pre-wrap;
  word-break: break-all;
}
.n4328-root .n4328-yaml-box {
  display: grid;
  grid-template-columns: 32px minmax(0, 1fr);
  background: var(--well);
  border: 1px solid var(--line);
  border-radius: 10px;
  overflow: hidden;
}
.n4328-root .n4328-yaml-nums {
  padding: 8px 4px;
  text-align: right;
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 12px;
  line-height: 1.5;
  color: var(--fg4);
  background: var(--s1);
  border-right: 1px solid var(--line);
  user-select: none;
}
.n4328-root .n4328-yaml-box textarea {
  border: none;
  border-radius: 0;
  background: transparent;
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 12px;
  line-height: 1.5;
  min-height: 132px;
}
.n4328-root .n4328-canvas {
  position: relative;
  width: 100%;
  min-height: 180px;
  border-radius: 12px;
  background: var(--well);
  border: 1px solid var(--line);
  padding: 12px;
  display: grid;
  align-content: space-between;
  gap: 8px;
  cursor: crosshair;
  touch-action: none;
  user-select: none;
}
.n4328-root .n4328-card-item {
  border: 1px solid var(--line);
  background: var(--s1);
  border-radius: 10px;
  padding: 9px 10px;
  display: grid;
  gap: 6px;
}
.n4328-root .n4328-card-item.active {
  border-color: var(--blue);
  background: var(--sel);
}
.n4328-root .n4328-spin {
  display: inline-block;
  width: 12px;
  height: 12px;
  border-radius: 50%;
  border: 2px solid var(--fg4);
  border-top-color: var(--blue);
  animation: n4328-rot 0.8s linear infinite;
}
@keyframes n4328-rot {
  to { transform: rotate(360deg); }
}
.n4328-root .n4328-popover {
  border: 1px solid var(--edge);
  background: var(--lift);
  border-radius: 12px;
  padding: 10px;
  display: grid;
  gap: 8px;
  box-shadow: var(--sh2);
}
.n4328-root .n4328-row-inline {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}
.n4328-root .n4328-row-between {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.n4328-root .n4328-list {
  display: grid;
  gap: 6px;
}
.n4328-root .n4328-scroll-x {
  overflow-x: auto;
  max-width: 100%;
}
.n4328-root .n4328-chip-row {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
@media (max-width: 420px) {
  .n4328-root .unit {
    padding: 10px;
  }
}
`;
function WA({ index: l = 0, size: i = 30 }) {
  return NaraBots.renderFace(React.createElement, {
    preset: l,
    wrap: true,
    size: i,
    ariaLabel: true,
    ariaHidden: false,
  });
}
const zC = [
  { id: "composer", label: "대화·질문", lines: [35, 58, 811, 814, 916] },
  { id: "thread", label: "스레드·일상", lines: [178, 181, 685, 686, 687, 688, 689, 812, 813, 931] },
  { id: "swarm", label: "병렬 계획", lines: [97] },
  { id: "work", label: "작업·GitHub", lines: [416, 417, 430, 431, 441, 442, 477, 638, 683] },
  { id: "bots", label: "봇·스킬·MCP", lines: [264, 265, 276, 484, 568, 569, 761] },
  { id: "channels", label: "채널·확인", lines: [213, 646, 652, 749, 750, 751, 752] },
  { id: "factory", label: "팩토리·모바일", lines: [292, 293, 661, 662, 663, 664, 665] },
  { id: "devices", label: "미러·기기·백업", lines: [629, 635, 766, 767, 893, 894, 895, 942] },
];
function By(l) {
  const i = zC.find((r) => r.lines.includes(l));
  return i ? i.id : "composer";
}
const Oy = [
  {
    id: "crash",
    title: "저장할 때 앱이 죽는 원인 찾기",
    body: "새 OS에서 운동 기록 저장 시 종료되는 경로를 점검하고 재현 조건을 정리해 주세요.",
  },
  {
    id: "billing",
    title: "이번 주 미납 정리하기",
    body: "결제 서버의 실패 건을 묶어 재시도 대상과 수동 확인 건을 나눠 주세요.",
  },
  {
    id: "summary",
    title: "릴리즈 노트 초안 만들기",
    body: "이번 주 머지된 변경을 사용자 눈높이로 세 줄 요약해 주세요.",
  },
  {
    id: "qa",
    title: "모바일 회귀 체크 작성",
    body: "Android와 iOS에서 확인할 핵심 화면 시나리오를 목록으로 뽑아 주세요.",
  },
];
const Ly = [
  {
    id: "q1",
    title: "수정 범위를 어디까지 잡을까요?",
    multi: !1,
    options: ["저장 함수만 최소 수정", "마이그레이션 검사까지 포함", "관련 테스트도 함께 보강"],
  },
  {
    id: "q2",
    title: "함께 확인할 플랫폼을 골라 주세요",
    multi: !0,
    options: ["Web 데스크톱", "iOS 시뮬레이터", "Android 에뮬레이터"],
  },
  {
    id: "q3",
    title: "작업이 끝나면 어떤 산출물을 남길까요?",
    multi: !1,
    options: ["변경 요약과 확인 명령", "재현 스크립트 포함"],
  },
];
const Io = [
  "방금 고친 부분의 회귀 테스트를 추가해 줘",
  "320px 좁은 화면에서 넘치는 곳이 없는지 확인해 줘",
  "변경 내용을 한국어 릴리즈 노트로 정리해 줘",
];
function FA({ line: l, network: nw, mobile: mb = !1 }) {
  const sample=urlParams.get("composerCase")||"normal";
  const [i, r] = React.useState(!1),
    [c, u] = React.useState(!1),
    [d, h] = React.useState(!1),
    [x, j] = React.useState(l === 35 ? "운동 기록 저장 버그 분석" : ""),
    [p, y] = React.useState(null),
    [g, S] = React.useState(null),
    v = sample==="compose",
    A = sample==="mention",
    w = sample==="immediate",
    [T, D] = React.useState(0),
    [Z, H] = React.useState(!1),
    [U, W] = React.useState([]),
    q = sample==="single"?"single":"multi",
    [qa, rawQa] = React.useState(() => ({
      at: 0,
      current: 0,
      fold: !1,
      submitted: null,
      picks: Ly.map(() => []),
      texts: Ly.map(() => ""),
    })),
    [de, B] = React.useState(({settled:"다른 창에서 이미 답했어요.",ended:"작업이 끝나 질문이 닫혔어요."})[sample]||""),
    Y = sample!=="touch",
    [ee, ce] = React.useState(() =>
      typeof window < "u" && typeof window.matchMedia == "function"
        ? window.matchMedia("(min-width: 600px) and (pointer: fine)").matches
        : !0,
    ),
    [L, re] = React.useState(null),
    [pe, Be] = React.useState([
      { id: "qm-1", text: "테스트 결과에 실패 로그도 붙여 줘", mode: "after", running: !1 },
      { id: "qm-2", text: "마지막에 한 줄 요약 남겨 줘", mode: "after", running: !1 },
    ]),
    [Ke, Xe] = React.useState(!1),
    [Ge, De] = React.useState(""),
    [Re,Le] = React.useState(sample!=="idle"),
    setQa = (ze) => rawQa((st) => ({ ...st, ...ze })),
    bt = q === "single" ? [Ly[0]] : Ly,
    vData = {
      L: bt.map((ze) => ({
        id: ze.id,
        q: ze.title,
        multi: ze.multi,
        free: !0,
        o: ze.options.map((st, gt) => ({ id: ze.id + "_o" + gt, t: st, r: !1 })),
      })),
    },
    He = d ? Oy : Oy.slice(0, 2),
    Ee = Y && ee && !mb,
    th = document.documentElement.classList.contains("light") ? "light" : "dark",
    resetQa = () => {
      re(null),
        rawQa({
          at: 0,
          current: 0,
          fold: !1,
          submitted: null,
          picks: Ly.map(() => []),
          texts: Ly.map(() => ""),
        });
    };
  React.useEffect(() => {
    if (typeof window > "u" || typeof window.matchMedia != "function") return;
    const ze = window.matchMedia("(min-width: 600px) and (pointer: fine)"),
      st = () => ce(ze.matches);
    if ((st(), typeof ze.addEventListener == "function"))
      return (ze.addEventListener("change", st), () => ze.removeEventListener("change", st));
  }, []);
  function lt(ze) {
    if (x.trim().length > 0) {
      S(ze);
      return;
    }
    j(ze.body), H(!0);
  }
  function Me(ze) {
    g &&
      (ze === "append"
        ? j(
            (st) => `${st}
${g.body}`,
          )
        : ze === "replace" && (y(x), j(g.body)),
      S(null));
  }
  function tt() {
    p !== null && (j(p), y(null));
  }
  function Dt(ze) {
    const st = Io[T];
    if (ze === "click" && w) {
      W((gt) => [`즉시 전송: ${st}`, ...gt]), j(""), H(!0);
      return;
    }
    j(st), H(!0);
  }
  function Mt(ze) {
    var st;
    if (!(Z || x.trim().length > 0)) {
      if (ze.key === "ArrowDown") ze.preventDefault(), D((gt) => (gt + 1) % Io.length);
      else if (ze.key === "ArrowUp")
        ze.preventDefault(), D((gt) => (gt - 1 + Io.length) % Io.length);
      else if (ze.key === "Escape") ze.preventDefault(), H(!0);
      else if (ze.key === "Tab") {
        if (v || A || ((st = ze.nativeEvent) != null && st.isComposing)) return;
        ze.preventDefault(), Dt("tab");
      }
    }
  }
  return e.jsxs("div", {
    className: "n4328-list",
    "data-testid": "new-session",
    children: [
      l === 35 &&
        e.jsxs("section", {
          className: "unit",
          children: [
            e.jsxs("div", {
              className: "n4328-row-between",
              children: [
                e.jsx("h3", { children: "새 대화 시작 카드" }),
                e.jsx("div", {
                  className: "bar",
                  children:
                    !i &&
                    e.jsxs(e.Fragment, {
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-testid": "starter-card-guide",
                          onClick: () => u((ze) => !ze),
                          children: "빠른 가이드",
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-testid": "starter-hide",
                          onClick: () => r(!0),
                          children: "패널 숨기기",
                        }),
                      ],
                    }),
                }),
              ],
            }),
            i
              ? e.jsxs("div", {
                  className: "n4328-notice",
                  children: [
                    e.jsx("span", { children: "시작 카드 패널이 숨겨져 있습니다." }),
                    e.jsxs("div", {
                      className: "bar",
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-testid": "starter-collapsed-guide",
                          onClick: () => u(!0),
                          children: "빠른 가이드 보기",
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          "data-testid": "starter-reopen",
                          onClick: () => r(!1),
                          children: "시작 카드 다시 열기",
                        }),
                      ],
                    }),
                  ],
                })
              : e.jsxs(e.Fragment, {
                  children: [
                    e.jsx("div", {
                      className: "n4328-grid",
                      children: He.map((ze) =>
                        e.jsxs(
                          NaraControls.Button,
                          {
                            type: "button",
                            className: "n4328-card-item",
                            onClick: () => lt(ze),
                            children: [
                              e.jsx("strong", { children: ze.title }),
                              e.jsx("small", { children: ze.body }),
                            ],
                          },
                          ze.id,
                        ),
                      ),
                    }),
                    e.jsxs("div", {
                      className: "bar",
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-testid": "starter-expand-mobile",
                          "aria-expanded": d,
                          onClick: () => h((ze) => !ze),
                          children: d ? "추가 카드 접기" : "추가 시작 카드 펼치기 (2개 더)",
                        }),
                        p !== null &&
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "starter-undo-replace",
                            onClick: tt,
                            children: "직전 초안 복구",
                          }),
                      ],
                    }),
                  ],
                }),
            c &&
              e.jsxs(NaraControls.DialogPanel, {
                className: "n4328-popover",
                role: "dialog",
                "aria-label": "빠른 가이드",
                children: [
                  e.jsxs("div", {
                    className: "n4328-row-between",
                    children: [
                      e.jsx("strong", { children: "빠른 시작 가이드" }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "starter-guide-close",
                        onClick: () => u(!1),
                        children: "닫기",
                      }),
                    ],
                  }),
                  e.jsx("p", {
                    children: e.jsx("small", {
                      children:
                        "카드를 고르면 입력창에 프롬프트 초안이 채워지며, 기존 글이 있으면 덮어쓰기 방식을 먼저 고릅니다.",
                    }),
                  }),
                ],
              }),
            g &&
              e.jsxs(NaraControls.DialogPanel, {
                className: "n4328-popover",
                role: "dialog",
                "aria-label": "초안 덮어쓰기 선택",
                children: [
                  e.jsx("strong", { children: "기존 초안이 있습니다" }),
                  e.jsx("p", {
                    children: e.jsxs("small", {
                      children: ['"', g.title, '" 카드를 적용하는 방법을 선택하세요.'],
                    }),
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "starter-overwrite-append",
                        onClick: () => Me("append"),
                        children: "뒤에 붙이기",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        "data-testid": "starter-overwrite-replace",
                        onClick: () => Me("replace"),
                        children: "교체하기",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "starter-overwrite-keep",
                        onClick: () => Me("keep"),
                        children: "기존 초안 유지",
                      }),
                    ],
                  }),
                ],
              }),
          ],
        }),
      (l===58||l===916||sample==="multi") &&
        e.jsxs("section", {
          className: "unit",
          "data-testid": "nara-question-dock",
          "data-gpui-id": "qdock-slot",
          children: [
            e.jsxs("div", {
              className: "n4328-row-between",
              "data-testid": "question-dock-header",
              children: [
                e.jsx("h3", { children: "질문에 답하기" }),
              !de &&
                  !L &&
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "question-dock-cancel",
                    onClick: () => B("질문 응답을 취소했습니다."),
                    children: "취소",
                  }),
                de &&
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () => {
                      B(""), re(null);
                    },
                    children: "질문 다시 열기",
                  }),
              ],
            }),
            de
              ? e.jsx("div", {
                  className: "n4328-notice warn",
                  "data-testid": "question-dock-closed",
                  "data-gpui-id": "qdock-closed-notice-slot",
                  children: e.jsx("span", { children: de }),
                })
              : L
                ? e.jsxs("div", {
                    className: "n4328-notice ok",
                    children: [
                      e.jsx("strong", { children: "질문 응답 전송 완료" }),
                      e.jsx("span", {
                        children: Object.entries(L)
                          .map(([ze, st]) => `${ze}: ${st.join(", ") || "미선택"}`)
                          .join(" · "),
                      }),
                      e.jsx("div", {
                        className: "bar",
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: resetQa,
                          children: "다시 응답",
                        }),
                      }),
                    ],
                  })
                : e.jsx(VC, {
                    network: nw,
                    phone: mb,
                    blocked: !1,
                    count: 0,
                    answers: [qa, setQa],
                    data: vData,
                    keycaps: Ee,
                    onSubmit: (ze) => re(ze),
                    cardId: "nara-question-card",
                    inputId: "question-dock-input",
                  }),
          ],
        }),
      e.jsxs("section", {
        className: "unit",
        children: [
          l === 814 && !Z &&
            x.trim().length === 0 &&
            e.jsxs("div", {
              className: "n4328-row-between",
              "data-testid": "composer-followup-suggestion",
              children: [
                e.jsxs(NaraControls.Button, {
                  type: "button",
                  className: "n4328-quiet",
                  "data-testid": "composer-followup-apply",
                  onClick: () => Dt("click"),
                  children: ["추천 ", T + 1, "/", Io.length, ": ", Io[T]],
                }),
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => D((ze) => (ze + 1) % Io.length),
                      children: "다음 추천",
                    }),
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => H(!0), children: "치우기" }),
                  ],
                }),
              ],
            }),
          e.jsx(ConversationInputExample, {
            network: nw,
            theme: th,
            phone: mb,
            draft: x,
            write: (ze) => {
              j(ze), ze.length > 0 && H(!0);
            },
            onSent: () => { j(""); H(false); },
            label: "메시지 보내기",
            placeholder: mb ? "메시지 입력" : "질문하거나 Tab으로 추천 문구를 넣어 보세요",
            onKeyDown: Mt,
          }),
          e.jsx("div", {
            className: "bar",
            children: e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => {
                j(""), H(!1);
              },
              children: "초안 비우기",
            }),
          }),
          U.length > 0 &&
            e.jsx("div", {
              className: "n4328-notice ok",
              children: U.slice(0, 3).map((ze, st) => e.jsx("span", { children: ze }, st)),
            }),
        ],
      }),
      l===811 && e.jsxs("section", {
        className: "unit",
        children: [
          e.jsxs("div", {
            className: "n4328-row-between",
            children: [
              e.jsxs("h3", { children: ["입력창 대기 말 (", pe.length, ")"] }),
              e.jsx("span", {
                className: `n4328-badge ${Re ? "blue" : "ok"}`,
                children: Re ? "현재 턴 실행 중" : "턴 대기 중",
              }),
            ],
          }),
          pe.length === 0
            ? e.jsx("p", { children: e.jsx("small", { children: "대기 중인 말이 없습니다." }) })
            : e.jsxs("div", {
                className: "n4328-list",
                children: [
                  (Ke ? pe : pe.slice(0, 1)).map((ze) =>
                    e.jsxs(
                      "div",
                      {
                        className: "n4328-card-item",
                        children: [
                          e.jsx("strong", { children: ze.text }),
                          e.jsxs("div", {
                            className: "bar",
                            children: [
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "primary",
                                "data-testid": "queued-send-now-btn",
                                onClick: () => {
                                  Le(!1),
                                    Be((st) => st.filter((gt) => gt.id !== ze.id)),
                                    De(`도는 턴을 멈추고 "${ze.text}"을(를) 즉시 보냈습니다.`);
                                },
                                children: "즉시 보내기",
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                "data-testid": "queued-after-turn-btn",
                                "aria-pressed": ze.mode === "after",
                                onClick: () => {
                                  Be((st) =>
                                    st.map((gt) =>
                                      gt.id === ze.id
                                        ? { ...gt, mode: gt.mode === "after" ? "hold" : "after" }
                                        : gt,
                                    ),
                                  );
                                },
                                children:
                                  ze.mode === "after"
                                    ? "턴 끝나고 보내기 켜짐"
                                    : "턴 끝나고 보내기 꺼짐",
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                "data-testid": "queued-cancel-btn",
                                onClick: () => {
                                  Be((st) => st.filter((gt) => gt.id !== ze.id)),
                                    j(ze.text),
                                    De("대기열에서 삭제하고 입력창에 초안을 복원했습니다.");
                                },
                                children: "취소",
                              }),
                            ],
                          }),
                        ],
                      },
                      ze.id,
                    ),
                  ),
                  pe.length > 1 &&
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "queued-waiting-toggle",
                      "aria-expanded": Ke,
                      onClick: () => Xe((ze) => !ze),
                      children: Ke ? "이전 대기 말 접기" : `이전 대기 말 ${pe.length - 1}개 펼치기`,
                    }),
                ],
              }),
          Ge && e.jsx("div", { className: "n4328-notice", children: Ge }),
        ],
      }),
    ],
  });
}
const Hy = [
  {
    id: "r1",
    speaker: "사용자",
    text: "운동 저장할 때 권한 오류 로그 먼저 붙여 줘",
    time: "오전 10:12",
  },
  {
    id: "r2",
    speaker: "에이전트",
    text: "저장 함수에서 FileMode 값을 점검하고 수정했습니다.",
    time: "오전 10:14",
  },
  { id: "r3", speaker: "사용자", text: "iOS와 Android 모두 30회 재시도해 줘", time: "오전 10:19" },
];
function UA({ line: l }) {
  const [i, r] = React.useState(!1),
    [c, u] = React.useState({ id: "sess-fork-4328", originId: "sess-origin-1024", isFork: !0 }),
    [d, h] = React.useState(!1),
    [x, j] = React.useState(null),
    [p, y] = React.useState(null),
    [g, S] = React.useState(!1),
    [v, k] = React.useState(!1),
    [A, z] = React.useState(""),
    [w, N] = React.useState(!1),
    [T, D] = React.useState(!1),
    [Z, H] = React.useState(""),
    [U, W] = React.useState("compose"),
    [q, oe] = React.useState(!1),
    [J, se] = React.useState(!1),
    [X, F] = React.useState(""),
    [de, B] = React.useState(""),
    [Y, Q] = React.useState(!1),
    [ee, ce] = React.useState(!1),
    [O, ne] = React.useState(""),
    [ie, E] = React.useState("ok"),
    [L, re] = React.useState(""),
    pe = i ? Hy.filter((De) => De.speaker === "사용자") : Hy;
  function Be() {
    !A.trim() ||
      w ||
      (N(!0),
      setTimeout(() => {
        if ((N(!1), T)) {
          H("연결이 끊겨 시작하지 못했습니다. 입력 내용은 그대로 유지됩니다.");
          return;
        }
        H(`새 일상 세션(sess-daily-882)으로 이동했습니다: "${A.trim()}"`), z(""), W("session");
      }, 120));
  }
  function Ke(De) {
    if ((oe(!1), B(""), J)) {
      F("Promote failed");
      return;
    }
    De === "note" && F("Saved note: 2026-12-29-workout-fix.md"),
      De === "prd" && F("Saved PRD: workout-save-stability-prd.md"),
      De === "draft" && F("Project draft ready: 운동 기록 저장 안정화");
  }
  async function Xe() {
    const De = JSON.stringify({ session: c.id, redacted: !0 }, null, 2);
    if (ee) {
      E("err"), ne("Failed to copy JSON"), re(De);
      return;
    }
    try {
      if (navigator.clipboard && typeof navigator.clipboard.writeText == "function") {
        await navigator.clipboard.writeText(De), E("ok"), ne("Copied as JSON"), re("");
        return;
      }
    } catch {
      E("warn"), ne("클립보드 권한이 없어 아래 JSON을 직접 복사하세요."), re(De);
      return;
    }
    E("warn"), ne("클립보드 권한이 없어 아래 JSON을 직접 복사하세요."), re(De);
  }
  function Ge() {
    if (ee) {
      E("err"), ne("Couldn't export the session"), re("");
      return;
    }
    E("ok"), ne(`Downloaded ${c.id}.json`), re("");
  }
  return e.jsxs("div", {
    className: "n4328-list",
    children: [
      e.jsxs("section", {
        className: "unit",
        children: [
          e.jsxs("div", {
            className: "n4328-row-between",
            children: [
              e.jsx("h3", { children: c.isFork ? "분기 세션" : "원본 세션" }),
              e.jsxs("div", {
                className: "bar",
                children: [
                  c.isFork
                    ? e.jsxs(NaraControls.Button, {
                        type: "button",
                        "data-testid": "thread-header-fork-chip",
                        onClick: () => u({ id: c.originId, originId: c.originId, isFork: !1 }),
                        children: ["원본에서 분기됨 · ", c.originId],
                      })
                    : e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () =>
                          u({ id: "sess-fork-4328", originId: "sess-origin-1024", isFork: !0 }),
                        children: "분기 세션으로 돌아가기",
                      }),
                  e.jsx(NaraControls.Button, { type: "button", onClick: () => Q((De) => !De), children: "…" }),
                ],
              }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "현재 세션 ID" }),
              e.jsx("strong", { "data-testid": "current-session-id", children: c.id }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "원본 세션 ID" }),
              e.jsx("strong", { children: c.originId }),
            ],
          }),
          Y &&
            e.jsxs("div", {
              className: "n4328-popover",
              role: "menu",
              children: [
                e.jsx("small", { children: "Secrets redacted (민감값 자동 가림)" }),
                e.jsxs(NaraControls.Label, {
                  className: "n4328-inline",
                  children: [
                    e.jsx(NaraControls.Input, {
                      type: "checkbox",
                      checked: ee,
                      onChange: (De) => ce(De.target.checked),
                    }),
                    "내보내기·복사 실패 재현",
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "thread-copy-json",
                      onClick: Xe,
                      children: "JSON으로 복사",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "thread-download-json",
                      onClick: Ge,
                      children: "JSON으로 다운로드",
                    }),
                  ],
                }),
              ],
            }),
          O &&
            e.jsxs("div", {
              className: `n4328-notice ${ie}`,
              role: "status",
              children: [
                e.jsx("span", { children: O }),
                L &&
                  e.jsxs(NaraControls.Label, {
                    children: [
                      "복사할 JSON",
                      e.jsx(NaraControls.Multiline, {
                        readOnly: !0,
                        value: L,
                        onFocus: (De) => De.target.select(),
                        style: { minHeight: 80 },
                      }),
                    ],
                  }),
              ],
            }),
        ],
      }),
      e.jsxs("section", {
        className: "unit",
        children: [
          e.jsxs("div", {
            className: "n4328-row-between",
            children: [
              e.jsx("h3", { children: "이전 지시 검색" }),
              e.jsx(NaraControls.Button, {
                type: "button",
                "data-testid": "recall-owner-toggle",
                "aria-pressed": i,
                onClick: () => r((De) => !De),
                children: i ? "사용자만 보기 켜짐" : "사용자만 보기",
              }),
            ],
          }),
          e.jsx("div", {
            className: "n4328-list",
            children: pe.map((De) =>
              e.jsxs(
                "div",
                {
                  className: "pair",
                  children: [
                    e.jsxs("span", { children: [De.speaker, " · ", De.time] }),
                    e.jsx("span", { children: De.text }),
                  ],
                },
                De.id,
              ),
            ),
          }),
        ],
      }),
      e.jsxs("section", {
        className: "unit",
        children: [
          e.jsxs(NaraControls.Button, {
            type: "button",
            className: "n4328-row-between",
            "data-testid": "turn-summary-row",
            "aria-expanded": d,
            onClick: () => h((De) => !De),
            children: [
              e.jsx("strong", { children: "턴 완료 · 3단계 · 총 12.4초" }),
              e.jsx("span", { children: d ? "접기" : "단계별 시간 보기" }),
            ],
          }),
          d &&
            e.jsxs("div", {
              className: "n4328-list",
              children: [
                e.jsxs("div", {
                  className: "pair",
                  children: [
                    e.jsx("span", { children: "로그 분석" }),
                    e.jsx("strong", { children: "3.1초" }),
                  ],
                }),
                e.jsxs("div", {
                  className: "pair",
                  children: [
                    e.jsx("span", { children: "저장 함수 패치" }),
                    e.jsx("strong", { children: "6.2초" }),
                  ],
                }),
                e.jsxs("div", {
                  className: "pair",
                  children: [
                    e.jsx("span", { children: "테스트 실행" }),
                    e.jsx("strong", { children: "3.1초" }),
                  ],
                }),
              ],
            }),
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                "data-testid": "turn-bundle-file",
                onClick: () => j("storage-fix.diff (+42 -17)"),
                children: "storage-fix.diff (일반 파일)",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                "data-testid": "turn-bundle-file",
                onClick: () =>
                  y({ name: "cleanup.sh", reason: "실행 가능 파일(.sh)은 바로 열지 않습니다." }),
                children: "cleanup.sh (실행 파일)",
              }),
            ],
          }),
          x && e.jsxs("div", { className: "n4328-notice ok", children: ["파일 패널 열림: ", x] }),
          e.jsxs("div", {
            className: "n4328-card-item",
            "data-testid": "shared-artifact",
            children: [
              e.jsxs("div", {
                className: "n4328-row-between",
                children: [
                  e.jsx("strong", { children: "공유 아티팩트: migrate-runner.sh" }),
                  e.jsx("span", { className: "n4328-badge warn", children: "실행 가드" }),
                ],
              }),
              e.jsxs("div", {
                className: "bar",
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () =>
                      y({
                        name: "migrate-runner.sh",
                        reason: "내려받기나 실행 전에 내용 보기로 확인하세요.",
                      }),
                    children: "아티팩트 열기",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "exec-view-source-btn",
                    onClick: () => k((De) => !De),
                    children: "출처 보기",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "exec-cancel-btn",
                    disabled: g,
                    onClick: () => S(!0),
                    children: g ? "실행 취소됨" : "실행 취소",
                  }),
                ],
              }),
              v &&
                e.jsx("div", {
                  className: "n4328-notice",
                  children: "출처: 세션 sess-fork-4328 · 턴 #42 · 체크섬 sha256:9f2a…",
                }),
              g &&
                e.jsx("div", {
                  className: "n4328-notice warn",
                  children: "산출물 실행이 취소되었습니다.",
                }),
            ],
          }),
          p &&
            e.jsxs(NaraControls.DialogPanel, {
              className: "n4328-popover",
              role: "alertdialog",
              "aria-label": "실행 파일 안전 안내",
              children: [
                e.jsxs("strong", { children: ["안전 안내 · ", p.name] }),
                e.jsx("p", { children: e.jsx("small", { children: p.reason }) }),
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => {
                        j(`${p.name} (읽기 전용 내용 보기)`), y(null);
                      },
                      children: "내용 보기",
                    }),
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => y(null), children: "닫기" }),
                  ],
                }),
              ],
            }),
        ],
      }),
      e.jsxs("section", {
        className: "unit",
        children: [
          e.jsxs("div", {
            className: "n4328-row-between",
            children: [
              e.jsx("h3", {
                children: U === "compose" ? "생각 화면 (일상 대화)" : "일상 대화 세션",
              }),
              e.jsxs("div", {
                className: "bar",
                children: [
                  e.jsxs(NaraControls.Label, {
                    className: "n4328-inline",
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        checked: T,
                        onChange: (De) => D(De.target.checked),
                      }),
                      "실패 재현",
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    className: "n4328-inline",
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        checked: J,
                        onChange: (De) => se(De.target.checked),
                      }),
                      "Promote 실패",
                    ],
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "everyday-promote-trigger",
                    onClick: () => oe((De) => !De),
                    children: "Promote",
                  }),
                ],
              }),
            ],
          }),
          e.jsxs(NaraControls.Label, {
            children: [
              "저장소 없이 시작할 내용",
              e.jsx(NaraControls.Multiline, {
                "data-testid": "everyday-prompt-input",
                value: A,
                placeholder: "떠오른 생각이나 정리할 메모를 적으세요",
                onChange: (De) => z(De.target.value),
                onKeyDown: (De) => {
                  (De.metaKey || De.ctrlKey) && De.key === "Enter" && (De.preventDefault(), Be());
                },
              }),
            ],
          }),
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                "data-testid": "everyday-start-button",
                disabled: !A.trim() || w,
                onClick: Be,
                children: w ? "시작 중…" : "시작하기",
              }),
              U === "session" &&
                e.jsx(NaraControls.Button, {
                  type: "button",
                  onClick: () => W("compose"),
                  children: "생각 화면으로",
                }),
            ],
          }),
          Z && e.jsx("div", { className: `n4328-notice ${T ? "err" : "ok"}`, children: Z }),
          q &&
            e.jsxs("div", {
              className: "n4328-popover",
              role: "menu",
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  "data-testid": "promote-to-note",
                  onClick: () => Ke("note"),
                  children: "Promote to Note",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  "data-testid": "promote-to-prd",
                  onClick: () => Ke("prd"),
                  children: "Promote to PRD",
                }),
                e.jsx("div", { style: { borderTop: "1px solid var(--line)", margin: "2px 0" } }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  "data-testid": "promote-to-project-draft",
                  onClick: () => Ke("draft"),
                  children: "Create Project PRD Draft",
                }),
              ],
            }),
          X &&
            e.jsxs("div", {
              className: `n4328-notice ${X.includes("failed") ? "err" : "ok"}`,
              children: [
                e.jsxs("div", {
                  className: "n4328-row-between",
                  children: [
                    e.jsx("span", { children: X }),
                    X.startsWith("Project draft ready:") &&
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => B("PRD 초안을 복사했습니다."),
                        children: "Copy PRD",
                      }),
                  ],
                }),
                de && e.jsx("small", { children: de }),
              ],
            }),
        ],
      }),
      l === 685 &&
        e.jsx("p", {
          children: e.jsx("small", { children: "Cmd/Ctrl+Enter로도 바로 시작할 수 있습니다." }),
        }),
    ],
  });
}
function QA() {
  const [l, i] = React.useState({
      task: "운동 저장 모듈 에러 코드 분리",
      files: "src/storage/save.ts, tests/save.test.ts",
      verifyCmd: "npm test -- save",
    }),
    [r, c] = React.useState(l),
    [u, d] = React.useState(!1),
    [h, x] = React.useState(0),
    [j, p] = React.useState(null),
    [y, g] = React.useState("");
  function S() {
    if (!r.task.trim() || !r.files.trim() || !r.verifyCmd.trim()) {
      g("할 일, 파일, 확인 명령을 모두 입력하세요.");
      return;
    }
    g(""),
      i({ task: r.task.trim(), files: r.files.trim(), verifyCmd: r.verifyCmd.trim() }),
      x((v) => v + 1),
      p(null),
      d(!1);
  }
  return e.jsx("div", {
    className: "n4328-list",
    children: e.jsxs("section", {
      className: "unit",
      children: [
        e.jsxs("div", {
          className: "n4328-row-between",
          children: [
            e.jsxs("h3", { children: ["병렬 실행 계획 ", h > 0 ? `(수정 v${h + 1})` : "(초안)"] }),
            e.jsx("span", {
              className: `n4328-badge ${j ? "ok" : "warn"}`,
              children: j ? "승인 완료" : "승인 전",
            }),
          ],
        }),
        e.jsxs("div", {
          className: "pair",
          children: [e.jsx("span", { children: "할 일" }), e.jsx("strong", { children: l.task })],
        }),
        e.jsxs("div", {
          className: "pair",
          children: [
            e.jsx("span", { children: "대상 파일" }),
            e.jsx("strong", { children: l.files }),
          ],
        }),
        e.jsxs("div", {
          className: "pair",
          children: [
            e.jsx("span", { children: "확인 명령" }),
            e.jsx("strong", { children: l.verifyCmd }),
          ],
        }),
        e.jsxs("div", {
          className: "bar",
          children: [
            e.jsx(NaraControls.Button, {
              type: "button",
              "data-testid": "swarm-batch-revise",
              onClick: () => {
                c(l), d(!0), g("");
              },
              children: "계획 수정",
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => p({ ...l, rev: h + 1 }),
              children: "현재 계획으로 승인",
            }),
          ],
        }),
        u &&
          e.jsxs("div", {
            className: "n4328-popover",
            "data-testid": "swarm-batch-revise-form",
            children: [
              e.jsx("strong", { children: "병렬 계획 수정" }),
              e.jsxs(NaraControls.Label, {
                children: [
                  "할 일",
                  e.jsx(NaraControls.Input, {
                    type: "text",
                    value: r.task,
                    onChange: (v) => c((k) => ({ ...k, task: v.target.value })),
                  }),
                ],
              }),
              e.jsxs(NaraControls.Label, {
                children: [
                  "파일",
                  e.jsx(NaraControls.Input, {
                    type: "text",
                    value: r.files,
                    onChange: (v) => c((k) => ({ ...k, files: v.target.value })),
                  }),
                ],
              }),
              e.jsxs(NaraControls.Label, {
                children: [
                  "확인 명령",
                  e.jsx(NaraControls.Input, {
                    type: "text",
                    value: r.verifyCmd,
                    onChange: (v) => c((k) => ({ ...k, verifyCmd: v.target.value })),
                  }),
                ],
              }),
              y && e.jsx("div", { className: "n4328-notice err", children: y }),
              e.jsxs("div", {
                className: "bar",
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    "data-testid": "swarm-batch-revise-save",
                    onClick: S,
                    children: "수정 저장",
                  }),
                  e.jsx(NaraControls.Button, { type: "button", onClick: () => d(!1), children: "취소" }),
                ],
              }),
            ],
          }),
        j &&
          e.jsxs("div", {
            className: "n4328-notice ok",
            children: [
              e.jsxs("strong", { children: ["승인된 계획 (v", j.rev, ")"] }),
              e.jsxs("span", { children: [j.task, " · ", j.files, " · ", j.verifyCmd] }),
            ],
          }),
      ],
    }),
  });
}
const VA = [
  {
    key: "AF-101",
    title: "저장 충돌 복구",
    state: "running",
    run: "run-410",
    sessionId: "sess-w1",
  },
  {
    key: "AF-102",
    title: "저장 충돌 복구",
    state: "waiting",
    run: "run-412",
    sessionId: "sess-w2",
  },
  {
    key: "AF-103",
    title: "실행 이력 없는 초안 카드",
    state: "queued",
    run: null,
    sessionId: null,
  },
  { key: "AF-104", title: "리뷰 코멘트 요약", state: "done", run: "run-398", sessionId: null },
];
const KA = Array.from({ length: 112 }, (l, i) => {
  const r = 500 + i;
  return {
    number: r,
    title: i === 0 ? "설정 화면 회색 글자 대비 개선" : `동기화 항목 #${r}`,
    state: i % 3 === 0 ? "closed" : "open",
    label: i % 2 === 0 ? "bug" : "ui",
    review: i % 2 === 0 ? "approved" : "needs-review",
    assignee: i % 4 === 0 ? "minsu" : "jisoo",
    kind: i % 2 === 0 ? "issue" : "pr",
  };
});
const Gy = `name: coding-flow
version: 1
stages:
  - id: plan
  - id: implement
  - id: verify`;
function JA({ line: l }) {
  const [i, r] = React.useState(l === 417 ? "issues" : "tasks"),
    [c, u] = React.useState(""),
    [d, h] = React.useState("all"),
    [x, j] = React.useState(0),
    [p, y] = React.useState(null),
    [g, S] = React.useState(!1),
    [v, k] = React.useState(0),
    [A, z] = React.useState(!1),
    w = React.useRef(null),
    N = React.useRef(0),
    [T, D] = React.useState("open"),
    [Z, H] = React.useState(""),
    [U, W] = React.useState("all"),
    [q, oe] = React.useState("all"),
    [J, se] = React.useState(!1),
    [X, F] = React.useState(1),
    [de, B] = React.useState(!1),
    [Y, Q] = React.useState(1),
    [ee, ce] = React.useState(null),
    [O, ne] = React.useState(!1),
    [ie, E] = React.useState(null),
    [L, re] = React.useState(!1),
    [pe, Be] = React.useState(!1),
    [Ke, Xe] = React.useState(!1),
    [Ge, De] = React.useState(l === 431 || l === 441 || l === 442),
    [Re, Le] = React.useState(l === 441 || l === 442 ? "yaml" : "stages"),
    [bt, Pe] = React.useState(!1),
    [jt, He] = React.useState(
      l === 441 || l === 442
        ? `name: coding-flow
stages: [`
        : Gy,
    ),
    [Ee, lt] = React.useState(""),
    [Me, tt] = React.useState("idle"),
    [it, ft] = React.useState(!1),
    [At, Dt] = React.useState(!1),
    [Mt, ze] = React.useState(!1),
    [st, gt] = React.useState("로컬 전용 프로젝트입니다."),
    [le, me] = React.useState(""),
    et = React.useMemo(() => {
      const be = (jt.match(/\[/g) || []).length,
        kt = (jt.match(/\]/g) || []).length;
      return be !== kt || !jt.includes("name:");
    }, [jt]);
  React.useEffect(() => {
    et || lt("");
  }, [et]),
    React.useEffect(() => {
      const be = (kt) => {
        kt.key === "Escape" && p && It();
      };
      return (
        window.addEventListener("keydown", be), () => window.removeEventListener("keydown", be)
      );
    }, [p]);
  function at(be) {
    be.run && ((N.current = w.current ? w.current.scrollTop : 0), y(be), k((kt) => kt + 1));
  }
  function It() {
    y(null), w.current && (w.current.scrollTop = N.current);
  }
  const pt = VA.filter(
      (be) =>
        !(
          (d !== "all" && be.state !== d) ||
          (c.trim() && !be.title.includes(c.trim()) && !be.key.includes(c.trim()))
        ),
    ),
    St = KA.filter(
      (be) =>
        !(
          (i === "issues" && be.kind !== "issue") ||
          (i === "prs" && be.kind !== "pr") ||
          (T !== "all" && be.state !== T) ||
          (i === "issues" && U !== "all" && be.label !== U) ||
          (i === "prs" && q !== "all" && be.review !== q) ||
          (J && be.assignee !== "minsu") ||
          (Z.trim() && !be.title.includes(Z.trim()) && !String(be.number).includes(Z.trim()))
        ),
    ),
    Et = Math.max(1, Math.ceil(St.length / 50)),
    Ze = Math.min(X, Et),
    Ie = St.slice((Ze - 1) * 50, Ze * 50);
  function Ce() {
    At ||
      (Dt(!0),
      setTimeout(() => {
        Dt(!1),
          gt(
            Mt ? "Couldn't check" : "원격 저장소가 연결되었습니다 (github.com/nara-demo/workout).",
          );
      }, 150));
  }
  const Je = jt.split(`
`);
  return e.jsxs("div", {
    className: "n4328-list",
    children: [
      e.jsxs("section", {
        className: "unit",
        children: [
          e.jsxs("div", {
            className: "n4328-row-between",
            children: [
              e.jsx("h3", { children: "미등록 저장소 · 원격 안내" }),
              e.jsxs("div", {
                className: "bar",
                children: [
                  e.jsxs(NaraControls.Label, {
                    className: "n4328-inline",
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        checked: it,
                        onChange: (be) => ft(be.target.checked),
                      }),
                      "등록 실패 재현",
                    ],
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "af-unregistered-scope-register",
                    disabled: Me === "loading",
                    onClick: () => {
                      tt("loading"), setTimeout(() => tt(it ? "error" : "ok"), 100);
                    },
                    children: Me === "loading" ? "등록 중…" : "등록",
                  }),
                ],
              }),
            ],
          }),
          Me === "ok" &&
            e.jsx("div", { className: "n4328-notice ok", children: "저장소가 등록되었습니다." }),
          Me === "error" &&
            e.jsx("div", { className: "n4328-notice err", children: "저장소 등록 실패" }),
          e.jsxs("div", {
            className: "n4328-row-between",
            children: [
              e.jsxs("div", {
                className: "bar",
                children: [
                  e.jsxs(NaraControls.Label, {
                    className: "n4328-inline",
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        checked: Mt,
                        onChange: (be) => ze(be.target.checked),
                      }),
                      "확인 실패",
                    ],
                  }),
                  e.jsxs(NaraControls.Button, {
                    type: "button",
                    "data-testid": "check-remote",
                    disabled: At,
                    onClick: Ce,
                    children: [
                      At && e.jsx("span", { className: "n4328-spin", "aria-hidden": "true" }),
                      e.jsx("span", { children: "Check again" }),
                    ],
                  }),
                ],
              }),
              e.jsx("span", { className: st === "Couldn't check" ? "negative" : "", children: st }),
            ],
          }),
        ],
      }),
      e.jsxs("section", {
        className: "unit",
        children: [
          e.jsxs("div", {
            className: "n4328-row-between",
            children: [
              e.jsx("h3", { children: "프로젝트 Now 카드" }),
              le && e.jsxs("span", { className: "n4328-badge ok", children: ["이동됨: ", le] }),
            ],
          }),
          e.jsxs("div", {
            className: "n4328-grid",
            children: [
              e.jsxs(NaraControls.Button, {
                type: "button",
                className: "n4328-card-item",
                "data-testid": "now-card",
                onClick: () => me("세션 sess-now-1"),
                children: [
                  e.jsx("strong", { children: "운동 저장 오류 수정" }),
                  e.jsx("small", { children: "진행 중 · 세션 열기" }),
                ],
              }),
              e.jsxs("div", {
                className: "n4328-card-item",
                "data-testid": "now-card",
                "aria-readonly": "true",
                children: [
                  e.jsx("strong", { children: "대기열 문서 정리" }),
                  e.jsx("small", { children: "세션 없음 · 표시 전용" }),
                ],
              }),
            ],
          }),
        ],
      }),
      e.jsxs("section", {
        className: "unit",
        children: [
          e.jsxs("div", {
            className: "n4328-row-between",
            children: [
              e.jsxs("div", {
                className: "bar",
                "data-testid": "project-work-section-tabs",
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "work-section-tab-tasks",
                    "aria-pressed": i === "tasks",
                    onClick: () => r("tasks"),
                    children: "작업",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "github-tab-issues",
                    "aria-pressed": i === "issues",
                    onClick: () => {
                      r("issues"), F(1);
                    },
                    children: "이슈",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "github-tab-prs",
                    "aria-pressed": i === "prs",
                    onClick: () => {
                      r("prs"), F(1);
                    },
                    children: "PR",
                  }),
                ],
              }),
              e.jsxs("div", {
                className: "bar",
                children: [
                  e.jsxs(NaraControls.Label, {
                    className: "n4328-inline",
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        checked: pe,
                        onChange: (be) => Be(be.target.checked),
                      }),
                      "읽기 전용",
                    ],
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    "data-testid": "af-action-new-task",
                    disabled: pe,
                    onClick: () => Xe(!0),
                    children: "새 작업 시작",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "af-action-edit-workflows",
                    onClick: () => De(!0),
                    children: "작업 흐름 편집",
                  }),
                ],
              }),
            ],
          }),
          i === "tasks" &&
            e.jsxs("div", {
              className: "n4328-list",
              ref: w,
              "data-testid": "project-work-scroll",
              children: [
                e.jsxs("div", {
                  className: "n4328-grid",
                  children: [
                    e.jsxs(NaraControls.Label, {
                      children: [
                        "작업 검색",
                        e.jsx(NaraControls.Input, {
                          type: "search",
                          "data-testid": "af-task-search-input",
                          value: c,
                          placeholder: "제목 또는 키 검색",
                          onChange: (be) => {
                            u(be.target.value), j(0);
                          },
                          onKeyDown: (be) => {
                            var kt;
                            ((kt = be.nativeEvent) != null && kt.isComposing) ||
                              (be.key === "Enter" && pt.length > 0
                                ? (be.preventDefault(), at(pt[x % pt.length]))
                                : be.key === "ArrowDown" &&
                                  pt.length > 0 &&
                                  (be.preventDefault(), j((ye) => (ye + 1) % pt.length)));
                          },
                        }),
                      ],
                    }),
                    e.jsxs(NaraControls.Label, {
                      children: [
                        "상태 필터",
                        e.jsxs(NaraControls.Select, {
                          "data-testid": "af-task-state-filter",
                          value: d,
                          onChange: (be) => h(be.target.value),
                          children: [
                            e.jsx(NaraControls.Option, { value: "all", children: "전체" }),
                            e.jsx(NaraControls.Option, { value: "running", children: "실행 중" }),
                            e.jsx(NaraControls.Option, { value: "waiting", children: "대기" }),
                            e.jsx(NaraControls.Option, { value: "done", children: "완료" }),
                          ],
                        }),
                      ],
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsxs("span", {
                      className: "n4328-badge",
                      "data-testid": "af-task-count",
                      children: [pt.length, "건"],
                    }),
                    c &&
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "af-task-search-clear",
                        onClick: () => u(""),
                        children: "검색 지우기",
                      }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "af-task-search-reset",
                      onClick: () => {
                        u(""), h("all");
                      },
                      children: "필터 초기화",
                    }),
                    e.jsxs(NaraControls.Label, {
                      className: "n4328-inline",
                      children: [
                        e.jsx(NaraControls.Input, {
                          type: "checkbox",
                          checked: A,
                          onChange: (be) => z(be.target.checked),
                        }),
                        "좁은 모달 닫기",
                      ],
                    }),
                  ],
                }),
                pt.length === 0
                  ? e.jsx("div", {
                      className: "n4328-notice",
                      "data-testid": "af-cards-search-empty",
                      children: "일치하는 작업이 없습니다.",
                    })
                  : e.jsx("div", {
                      className: "n4328-list",
                      children: pt.map((be, kt) =>
                        e.jsxs(
                          "div",
                          {
                            className: `n4328-card-item ${kt === x && c ? "active" : ""}`,
                            children: [
                              e.jsxs("div", {
                                className: "n4328-row-between",
                                children: [
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    className: "n4328-quiet",
                                    "data-testid": `af-card-title-${be.key}`,
                                    onClick: () => at(be),
                                    children: e.jsxs("strong", {
                                      children: [be.key, " · ", be.title],
                                    }),
                                  }),
                                  e.jsx("span", { className: "n4328-badge", children: be.state }),
                                ],
                              }),
                              e.jsx("div", {
                                className: "bar",
                                children: be.run
                                  ? e.jsxs(NaraControls.Button, {
                                      type: "button",
                                      "data-testid": `af-card-select-run-${be.run}`,
                                      onClick: () => at(be),
                                      children: ["실행 ", be.run],
                                    })
                                  : e.jsx("small", { children: "실행 없음 (상세 열기 비활성)" }),
                              }),
                            ],
                          },
                          be.key,
                        ),
                      ),
                    }),
                p &&
                  e.jsxs("div", {
                    className: "n4328-popover",
                    "data-testid": "project-work-drawer",
                    role: "dialog",
                    "aria-label": "작업 상세",
                    children: [
                      e.jsxs("div", {
                        className: "n4328-row-between",
                        children: [
                          e.jsxs("strong", { children: [p.key, " · ", p.run] }),
                          e.jsxs("div", {
                            className: "bar",
                            children: [
                              A
                                ? e.jsx(NaraControls.Button, {
                                    type: "button",
                                    "data-testid": "project-work-drawer-topbar-close",
                                    onClick: It,
                                    children: "닫기",
                                  })
                                : e.jsx(NaraControls.Button, {
                                    type: "button",
                                    "data-testid": "project-work-drawer-toggle",
                                    onClick: It,
                                    children: "드로어 닫기",
                                  }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                "data-testid": "af-run-panel-close",
                                onClick: It,
                                children: "패널 닫기",
                              }),
                            ],
                          }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "bar",
                        children: [
                          e.jsxs(NaraControls.Label, {
                            className: "n4328-inline",
                            children: [
                              e.jsx(NaraControls.Input, {
                                type: "checkbox",
                                checked: g,
                                onChange: (be) => S(be.target.checked),
                              }),
                              "누락 오류",
                            ],
                          }),
                          e.jsxs(NaraControls.Button, {
                            type: "button",
                            "data-testid": "af-run-detail-refresh",
                            onClick: () => k((be) => be + 1),
                            children: ["새로고침 (GET ", v, ")"],
                          }),
                        ],
                      }),
                      g
                        ? e.jsxs("div", {
                            className: "n4328-notice err",
                            "data-testid": "af-run-detail-missing",
                            children: [
                              e.jsx("span", { children: "실행 상세를 불러오지 못했습니다." }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                "data-testid": "af-run-detail-retry",
                                onClick: () => {
                                  S(!1), k((be) => be + 1);
                                },
                                children: "다시 시도",
                              }),
                            ],
                          })
                        : e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: "읽기 전용 조회 횟수" }),
                              e.jsxs("strong", { children: [v, "회"] }),
                            ],
                          }),
                    ],
                  }),
              ],
            }),
          (i === "issues" || i === "prs") &&
            e.jsxs("div", {
              className: "n4328-list",
              "data-testid": "project-github",
              children: [
                e.jsxs("div", {
                  className: "n4328-row-between",
                  children: [
                    e.jsx("div", {
                      className: "bar",
                      children: ["open", "closed", "all"].map((be) =>
                        e.jsx(
                          NaraControls.Button,
                          {
                            type: "button",
                            "data-testid": `github-state-${be}`,
                            "aria-pressed": T === be,
                            onClick: () => {
                              D(be), F(1);
                            },
                            children: be === "open" ? "열림" : be === "closed" ? "닫힘" : "전체",
                          },
                          be,
                        ),
                      ),
                    }),
                    e.jsxs("div", {
                      className: "bar",
                      children: [
                        e.jsxs(NaraControls.Button, {
                          type: "button",
                          "data-testid": "github-sync-btn",
                          onClick: () => Q((be) => be + 1),
                          children: ["동기화 (", Y, ")"],
                        }),
                        e.jsxs(NaraControls.Label, {
                          className: "n4328-inline",
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              checked: de,
                              onChange: (be) => B(be.target.checked),
                            }),
                            "목록 실패",
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          className: "n4328-inline",
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              checked: L,
                              onChange: (be) => re(be.target.checked),
                            }),
                            "상세 실패",
                          ],
                        }),
                      ],
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "n4328-grid",
                  children: [
                    e.jsxs(NaraControls.Label, {
                      children: [
                        "GitHub 검색",
                        e.jsx(NaraControls.Input, {
                          type: "search",
                          "data-testid": "github-search-input",
                          value: Z,
                          onChange: (be) => {
                            H(be.target.value), F(1);
                          },
                        }),
                      ],
                    }),
                    i === "issues"
                      ? e.jsxs(NaraControls.Label, {
                          children: [
                            "라벨 필터",
                            e.jsxs(NaraControls.Select, {
                              "data-testid": "github-issue-label-filter",
                              value: U,
                              onChange: (be) => {
                                W(be.target.value), F(1);
                              },
                              children: [
                                e.jsx(NaraControls.Option, { value: "all", children: "모든 라벨" }),
                                e.jsx(NaraControls.Option, { value: "bug", children: "bug" }),
                                e.jsx(NaraControls.Option, { value: "ui", children: "ui" }),
                              ],
                            }),
                          ],
                        })
                      : e.jsxs(NaraControls.Label, {
                          children: [
                            "리뷰 필터",
                            e.jsxs(NaraControls.Select, {
                              "data-testid": "github-pr-review-filter",
                              value: q,
                              onChange: (be) => {
                                oe(be.target.value), F(1);
                              },
                              children: [
                                e.jsx(NaraControls.Option, { value: "all", children: "모든 리뷰" }),
                                e.jsx(NaraControls.Option, { value: "approved", children: "approved" }),
                                e.jsx(NaraControls.Option, {
                                  value: "needs-review",
                                  children: "needs-review",
                                }),
                              ],
                            }),
                          ],
                        }),
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "github-assignee-chip",
                      "aria-pressed": J,
                      onClick: () => {
                        se((be) => !be), F(1);
                      },
                      children: "내 담당만",
                    }),
                    Z &&
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "github-search-clear",
                        onClick: () => H(""),
                        children: "검색 지우기",
                      }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "github-reset-filters",
                      onClick: () => {
                        H(""), W("all"), oe("all"), se(!1), D("open"), F(1);
                      },
                      children: "필터 초기화",
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "n4328-notice",
                  "data-testid": "github-scope-notice",
                  children: ["동기화 범위: 최근 500건 기준 (현재 조건 일치 ", St.length, "건)"],
                }),
                de
                  ? e.jsxs("div", {
                      className: "n4328-notice err",
                      children: [
                        e.jsx("span", { children: "목록을 불러오지 못했습니다." }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-testid": "github-list-retry",
                          onClick: () => B(!1),
                          children: "다시 시도",
                        }),
                      ],
                    })
                  : e.jsxs(e.Fragment, {
                      children: [
                        e.jsxs("div", {
                          className: "n4328-list",
                          children: [
                            Ie.slice(0, 6).map((be) =>
                              e.jsxs(
                                "div",
                                {
                                  className: "n4328-card-item",
                                  "data-testid":
                                    i === "issues" ? "github-issue-row" : "github-pr-row",
                                  children: [
                                    e.jsxs("div", {
                                      className: "n4328-row-between",
                                      children: [
                                        e.jsxs("strong", {
                                          children: ["#", be.number, " ", be.title],
                                        }),
                                        e.jsx(NaraControls.Button, {
                                          type: "button",
                                          "data-testid":
                                            i === "issues"
                                              ? `issue-detail-open-${be.number}`
                                              : void 0,
                                          onClick: () => (i === "issues" ? ce(be) : E(be)),
                                          children: "상세",
                                        }),
                                      ],
                                    }),
                                    e.jsxs("small", {
                                      children: [
                                        be.state,
                                        " · ",
                                        i === "issues" ? be.label : be.review,
                                        " · ",
                                        be.assignee,
                                      ],
                                    }),
                                  ],
                                },
                                be.number,
                              ),
                            ),
                            Ie.length > 6 &&
                              e.jsxs("small", {
                                children: ["현재 페이지에 총 ", Ie.length, "건이 있습니다."],
                              }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          "data-testid": "github-pagination",
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-testid": "github-page-prev",
                              disabled: Ze <= 1,
                              onClick: () => F((be) => Math.max(1, be - 1)),
                              children: "이전",
                            }),
                            Array.from({ length: Et }, (be, kt) => kt + 1).map((be) =>
                              e.jsx(
                                NaraControls.Button,
                                {
                                  type: "button",
                                  "data-testid": `github-page-${be}`,
                                  "aria-pressed": Ze === be,
                                  onClick: () => F(be),
                                  children: be,
                                },
                                be,
                              ),
                            ),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-testid": "github-page-next",
                              disabled: Ze >= Et,
                              onClick: () => F((be) => Math.min(Et, be + 1)),
                              children: "다음",
                            }),
                          ],
                        }),
                      ],
                    }),
                ee &&
                  e.jsxs("div", {
                    className: "n4328-popover",
                    "data-testid": "issue-detail-dialog",
                    role: "dialog",
                    "aria-label": "이슈 상세",
                    children: [
                      e.jsxs("div", {
                        className: "n4328-row-between",
                        children: [
                          e.jsxs("strong", { children: ["이슈 #", ee.number, " · ", ee.title] }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => {
                              ce(null), ne(!1);
                            },
                            children: "닫기",
                          }),
                        ],
                      }),
                      L
                        ? e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "issue-detail-retry",
                            onClick: () => re(!1),
                            children: "다시 시도 (GET)",
                          })
                        : e.jsxs(e.Fragment, {
                            children: [
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "primary",
                                "data-testid": "issue-detail-start",
                                onClick: () => ne(!0),
                                children: "작업 시작 사전 확인",
                              }),
                              O &&
                                e.jsx("div", {
                                  className: "n4328-notice warn",
                                  children:
                                    "사전 확인 모달이 열렸습니다. (실제 작업은 생성하지 않음)",
                                }),
                            ],
                          }),
                    ],
                  }),
                ie &&
                  e.jsxs("div", {
                    className: "n4328-popover",
                    "data-testid": "pr-detail-dialog",
                    role: "dialog",
                    "aria-label": "PR 상세",
                    children: [
                      e.jsxs("div", {
                        className: "n4328-row-between",
                        children: [
                          e.jsxs("strong", { children: ["PR #", ie.number, " · ", ie.title] }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => E(null),
                            children: "닫기",
                          }),
                        ],
                      }),
                      L
                        ? e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "pr-detail-retry",
                            onClick: () => re(!1),
                            children: "다시 시도 (GET)",
                          })
                        : e.jsxs("small", { children: ["리뷰 상태: ", ie.review] }),
                    ],
                  }),
              ],
            }),
        ],
      }),
      Ke &&
        e.jsxs(NaraControls.Sheet, {
          className: "unit",
          role: "dialog",
          "aria-label": "새 AgentFlow 작업 시작",
          children: [
            e.jsxs("div", {
              className: "n4328-row-between",
              children: [
                e.jsx("h3", { children: "새 AgentFlow 작업 시작" }),
                e.jsx(NaraControls.Button, { type: "button", onClick: () => Xe(!1), children: "닫기" }),
              ],
            }),
            e.jsx("p", {
              children: e.jsx("small", {
                children: "이전 거부 안내 없이 새 작업을 구성할 수 있습니다.",
              }),
            }),
          ],
        }),
      Ge &&
        e.jsxs(NaraControls.Sheet, {
          className: "unit",
          role: "dialog",
          "aria-label": "코딩 작업 흐름 편집",
          children: [
            e.jsxs("div", {
              className: "n4328-row-between",
              children: [
                e.jsx("h3", { children: "코딩 작업 흐름 편집" }),
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsxs(NaraControls.Label, {
                      className: "n4328-inline",
                      children: [
                        e.jsx(NaraControls.Input, {
                          type: "checkbox",
                          checked: bt,
                          onChange: (be) => Pe(be.target.checked),
                        }),
                        "내장(읽기 전용)",
                      ],
                    }),
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => De(!1), children: "닫기" }),
                  ],
                }),
              ],
            }),
            e.jsxs("div", {
              className: "bar",
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  "data-testid": "af-workflow-tab-yaml",
                  "aria-pressed": Re === "yaml",
                  onClick: () => Le("yaml"),
                  children: "YAML 원문",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  "data-testid": "af-workflow-tab-stages",
                  "aria-pressed": Re === "stages",
                  className: et ? "n4328-dim" : "",
                  onClick: () => {
                    if (et) {
                      lt("YAML 문법 오류를 먼저 수정해야 단계 구성 탭을 열 수 있습니다");
                      return;
                    }
                    lt(""), Le("stages");
                  },
                  children: "단계 구성",
                }),
              ],
            }),
            Ee && e.jsx("div", { className: "n4328-notice err", role: "alert", children: Ee }),
            Re === "yaml"
              ? e.jsxs("div", {
                  className: "n4328-yaml-box",
                  children: [
                    e.jsx("div", {
                      className: "n4328-yaml-nums",
                      children: Je.map((be, kt) => e.jsx("div", { children: kt + 1 }, kt)),
                    }),
                    e.jsx(NaraControls.Multiline, {
                      "data-testid": "af-workflow-yaml-textarea",
                      "aria-label": "YAML 원문",
                      readOnly: bt,
                      value: jt,
                      onChange: (be) => He(be.target.value),
                    }),
                  ],
                })
              : e.jsxs("div", {
                  className: "n4328-list",
                  children: [
                    e.jsxs("div", {
                      className: "pair",
                      children: [
                        e.jsx("span", { children: "1단계" }),
                        e.jsx("strong", { children: "plan" }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "pair",
                      children: [
                        e.jsx("span", { children: "2단계" }),
                        e.jsx("strong", { children: "implement" }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "pair",
                      children: [
                        e.jsx("span", { children: "3단계" }),
                        e.jsx("strong", { children: "verify" }),
                      ],
                    }),
                  ],
                }),
            e.jsx("div", {
              className: "bar",
              children: e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => He(Gy),
                children: "정상 YAML로 복구",
              }),
            }),
          ],
        }),
    ],
  });
}
const $A = [
  { id: "pack-qa", name: "모바일 QA 도우미 팩", desc: "기기 화면 점검과 회귀 체크리스트 자동화" },
  { id: "pack-ops", name: "운영 리포트 팩", desc: "배포 상태 요약과 오류 집계" },
];
const _A = [
  { id: "m1", name: "github-readonly", desc: "이슈·PR 조회 전용 커넥터" },
  { id: "m2", name: "sqlite-inspector", desc: "로컬 DB 스키마 검사" },
  { id: "m3", name: "design-token-reader", desc: "CSS 토큰 문서 검색" },
];
function eD({ line: l }) {
  const [A, z] = React.useState("냉장고"),
    [w, N] = React.useState(["오늘 아침 냉장고 온도가 정상 범위입니다."]),
    [T, D] = React.useState(!1),
    [Z, H] = React.useState(l === 569 ? "우유 재고 확인해 줘" : ""),
    [U, W] = React.useState(!1),
    [q, oe] = React.useState(null),
    [J, se] = React.useState(l === 264 || l === 265),
    [X, F] = React.useState(""),
    [de, B] = React.useState("사용 가능 · 3개"),
    [Y, Q] = React.useState([]),
    [ee, ce] = React.useState(`name: nara-bot
timeout: 30`),
    [O, ne] = React.useState(`name: nara-bot
timeout: 60
retries: 2`),
    [ie, E] = React.useState(l === 276),
    [L, re] = React.useState(""),
    [pe, Be] = React.useState([
      { tool: "Claude", file: "CLAUDE.md", status: "다름" },
      { tool: "Codex", file: "AGENTS.md", status: "같음" },
      { tool: "Gemini", file: "GEMINI.md", status: "파일 없음" },
      { tool: "Local CLI", file: "local.md", status: "확인 못 함" },
    ]),
    [Ke, Xe] = React.useState(!1),
    [Ge, De] = React.useState(!1),
    Le = _A.filter((He) => !X.trim() || He.name.includes(X.trim()) || He.desc.includes(X.trim()));
  function bt() {
    T ||
      (D(!0),
      setTimeout(() => {
        N((He) => ["어제 저녁 우유 1팩 입고 기록", ...He]), D(!1);
      }, 180));
  }
  function jt() {
    De(!0),
      setTimeout(() => {
        De(!1), Xe(!1), Be((He) => He.map((Ee) => ({ ...Ee, status: "같음" })));
      }, 150);
  }
  return e.jsxs("div", {
    className: "n4328-list",
    children: [
      e.jsx(BotWorkspace.Board, {
        initial: l === 484 ? "open" : "closed",
        onBot: name => z(name),
      }),
      e.jsxs("section", {
        className: "unit",
        children: [
          e.jsxs("div", {
            className: "n4328-row-between",
            children: [
              e.jsxs("div", {
                className: "n4328-row-inline",
                children: [
                  e.jsx(WA, { index: A === "냉장고" ? 12 : 7, size: 32 }),
                  e.jsxs("h3", { children: [A, " 봇 대화"] }),
                ],
              }),
              e.jsxs(NaraControls.Label, {
                className: "n4328-inline",
                children: [
                  e.jsx(NaraControls.Input, {
                    type: "checkbox",
                    checked: U,
                    onChange: (He) => W(He.target.checked),
                  }),
                  "보기 전용·멈춤",
                ],
              }),
            ],
          }),
          e.jsx(NaraControls.Button, {
            type: "button",
            "data-testid": "bot-chat-load-older-btn",
            disabled: T,
            onClick: bt,
            children: T ? "이전 대화 불러오는 중..." : "이전 대화 더 보기",
          }),
          e.jsx("div", {
            className: "n4328-list",
            children: w.map((He, Ee) =>
              e.jsx("div", { className: "n4328-notice", children: He }, Ee),
            ),
          }),
          e.jsxs("div", {
            className: "n4328-row-inline",
            children: [
              e.jsx("div", {
                style: { flex: 1, minWidth: 160 },
                children: e.jsxs(NaraControls.Label, {
                  children: [
                    "봇에게 말하기",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      value: Z,
                      onChange: (He) => H(He.target.value),
                      placeholder: "지시를 입력하세요",
                    }),
                  ],
                }),
              }),
              Z.length > 0 &&
                e.jsx(NaraControls.Button, {
                  type: "button",
                  "data-testid": "bot-run-clear-btn",
                  disabled: U,
                  onClick: () => H(""),
                  children: "입력 지우기",
                }),
            ],
          }),
        ],
      }),
      e.jsxs("section", {
        className: "unit",
        "data-testid": "bot-pack-gallery",
        "data-gpui-id": "add-bot-curated-packs-btn",
        children: [
          e.jsxs("div", {
            className: "n4328-row-between",
            children: [
              e.jsx("h3", { children: "추천 봇 팩 · 스킬 · MCP" }),
              e.jsx(NaraControls.Button, {
                type: "button",
                "data-testid": "agents-mcp-subtab-marketplace",
                "data-gpui-id": "bots-open-mcp-marketplace",
                onClick: () => se((He) => !He),
                children: "MCP 마켓 열기",
              }),
            ],
          }),
          e.jsx("div", {
            className: "n4328-grid",
            children: $A.map((He) =>
              e.jsxs(
                "div",
                {
                  className: "n4328-card-item",
                  children: [
                    e.jsx("strong", { children: He.name }),
                    e.jsx("small", { children: He.desc }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => oe(He),
                      children: "설치 모달 열기",
                    }),
                  ],
                },
                He.id,
              ),
            ),
          }),
          q &&
            e.jsxs("div", {
              className: "n4328-popover",
              "data-testid": "bot-pack-installer-modal",
              role: "dialog",
              "aria-label": "팩 설치",
              children: [
                e.jsxs("strong", { children: [q.name, " 설치"] }),
                e.jsx("p", {
                  children: e.jsx("small", {
                    children: "이 팩은 읽기 전용 스킬 2개를 봇 목록에 추가합니다.",
                  }),
                }),
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => oe(null),
                      children: "확인 (로컬 미리보기)",
                    }),
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => oe(null), children: "닫기" }),
                  ],
                }),
              ],
            }),
          e.jsxs("div", {
            "data-testid": "bot-skills-panel",
            children: [
              e.jsxs("div", {
                className: "n4328-row-between",
                children: [
                  e.jsx("strong", { children: "스킬 목록 (읽기 전용)" }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-gpui-id": "loaded-session-fetch-btn",
                    onClick: () => Q(["qa-smoke", "log-triage"]),
                    children: "로드된 스킬 확인",
                  }),
                ],
              }),
              e.jsx("small", {
                children:
                  Y.length > 0
                    ? `로드됨: ${Y.join(", ")}`
                    : "기본 스킬: code-review, write-for-work",
              }),
            ],
          }),
          J &&
            e.jsxs("div", {
              className: "n4328-popover",
              "data-testid": "mcp-marketplace-view",
              "data-gpui-id": "mcp-marketplace-pane",
              children: [
                e.jsxs("div", {
                  className: "n4328-row-between",
                  children: [
                    e.jsx("strong", { children: "MCP 마켓플레이스" }),
                    e.jsxs("div", {
                      className: "bar",
                      children: [
                        e.jsx("span", {
                          "data-testid": "mcp-marketplace-status",
                          className: "n4328-badge",
                          children: de,
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-gpui-id": "mcp-marketplace-refresh",
                          onClick: () => B(`새로고침됨 · ${Le.length}개`),
                          children: "새로고침",
                        }),
                      ],
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  children: [
                    "MCP 검색",
                    e.jsx(NaraControls.Input, {
                      type: "search",
                      "data-testid": "mcp-marketplace-search",
                      "data-gpui-id": "mcp-search-box",
                      value: X,
                      onChange: (He) => F(He.target.value),
                      placeholder: "커넥터 이름 검색",
                    }),
                  ],
                }),
                e.jsx("div", {
                  className: "n4328-list",
                  children: Le.map((He) =>
                    e.jsxs(
                      "div",
                      {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: He.name }),
                          e.jsx("span", { children: He.desc }),
                        ],
                      },
                      He.id,
                    ),
                  ),
                }),
              ],
            }),
        ],
      }),
      e.jsxs("section", {
        className: "unit",
        "data-testid": "agents-page",
        "data-gpui-id": "agent-config-pane-root",
        children: [
          e.jsxs("div", {
            className: "n4328-row-between",
            children: [
              e.jsx("h3", { children: "에이전트 설정 파일 편집기" }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => E(!0),
                children: "디스크 갱신 재현",
              }),
            ],
          }),
          ie &&
            e.jsxs("div", {
              className: "n4328-notice warn",
              "data-testid": "config-file-disk-updated",
              children: [
                e.jsx("span", {
                  children: "디스크 본문이 갱신되었습니다. 미저장 초안은 보존되어 있습니다.",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  "data-testid": "config-file-reload-latest-btn",
                  onClick: () => {
                    ce(O), E(!1), re("최신 디스크 본문을 반영했습니다.");
                  },
                  children: "최신 본문 불러오기",
                }),
              ],
            }),
          e.jsxs(NaraControls.Label, {
            children: [
              "config.yaml",
              e.jsx(NaraControls.Multiline, {
                "data-testid": "config-file-editor",
                value: ee,
                onChange: (He) => ce(He.target.value),
              }),
            ],
          }),
          e.jsx("div", {
            className: "bar",
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              "data-gpui-id": "agent-file-save",
              onClick: () => {
                ne(ee), re("로컬 초안을 저장했습니다.");
              },
              children: "저장",
            }),
          }),
          L && e.jsx("div", { className: "n4328-notice ok", children: L }),
        ],
      }),
      e.jsxs("section", {
        className: "unit",
        "data-testid": "cli-guides",
        children: [
          e.jsxs("div", {
            className: "n4328-row-between",
            children: [
              e.jsx("h3", { children: "에이전트 메모리 · CLI 지침" }),
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                "data-testid": "agent-config-sync-cli-btn",
                onClick: () => Xe(!0),
                children: "지침 맞추기",
              }),
            ],
          }),
          e.jsx(ProviderSetup.Entry, {}),
          e.jsx("div", {
            className: "n4328-list",
            "data-testid": "cli-guides-idle",
            children: pe.map((He) =>
              e.jsxs(
                "div",
                {
                  className: "pair",
                  children: [
                    e.jsxs("span", { children: [He.tool, " (", He.file, ")"] }),
                    e.jsx("span", {
                      className: `n4328-badge ${He.status === "같음" ? "ok" : He.status === "다름" ? "warn" : ""}`,
                      children: He.status,
                    }),
                  ],
                },
                He.tool,
              ),
            ),
          }),
          Ke &&
            e.jsxs("div", {
              className: "n4328-popover",
              "data-testid": "cli-guides-dialog",
              role: "dialog",
              "aria-label": "지침 맞추기 확인",
              children: [
                e.jsx("strong", { children: "도구별 변경 예정 내용" }),
                e.jsx("p", {
                  children: e.jsx("small", {
                    children:
                      "Claude(CLAUDE.md), Gemini(GEMINI.md), Local CLI(local.md)를 기준 지침과 맞춥니다.",
                  }),
                }),
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => Xe(!1), children: "취소" }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      "data-testid": "agent-config-sync-cli-confirm-btn",
                      disabled: Ge,
                      onClick: jt,
                      children: Ge ? "바꾸는 중…" : "바꾸기",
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
function tD({ line: l }) {
  const [i, r] = React.useState(l === 652 ? 2 : 3),
    [c, u] = React.useState(!1),
    [d, h] = React.useState("email"),
    [x, j] = React.useState(""),
    [p, y] = React.useState(""),
    [g, S] = React.useState(!1),
    [v, k] = React.useState("list"),
    [A, z] = React.useState(!1),
    [w, N] = React.useState(""),
    [T, D] = React.useState(""),
    [Z, H] = React.useState(!1),
    [U, W] = React.useState(""),
    [q, oe] = React.useState(!1),
    [J, se] = React.useState(!1);
  function X() {
    S(!0),
      setTimeout(() => {
        S(!1), k("list");
      }, 140);
  }
  function F() {
    if (A) {
      N("승인 변경 감지: 최신 승인 정보와 어긋나 실행하지 않았습니다.");
      return;
    }
    N("상태: executed · 결과 코드: OK_200");
  }
  function de() {
    H(!0),
      setTimeout(() => {
        H(!1), W(`상태: reconciled · 결과 코드: MATCH_${T.trim() || "AUTO"}`), D("");
      }, 140);
  }
  return e.jsxs("div", {
    className: "n4328-list",
    children: [
      e.jsxs("section", {
        className: "unit",
        children: [
          e.jsxs("div", {
            className: "n4328-row-between",
            children: [
              e.jsx("h3", { children: "상단·상태 바 확인 필요" }),
              e.jsx("div", {
                className: "bar",
                children: e.jsx(NaraControls.Button, {
                  type: "button",
                  onClick: () => r((B) => (B === 0 ? 3 : 0)),
                  children: i === 0 ? "확인 항목 3건 만들기" : "0건으로 전환",
                }),
              }),
            ],
          }),
          e.jsxs("div", {
            className: "bar",
            children: [
              i > 0 &&
                e.jsxs(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  "data-testid": "ambient-needs-you",
                  onClick: () => u(!0),
                  children: ["확인 필요 · ", i],
                }),
              e.jsxs(NaraControls.Button, {
                type: "button",
                className: i === 0 ? "n4328-dim" : "",
                "data-testid": "statusbar-needs-you",
                onClick: () => u(!0),
                children: ["확인 ", i],
              }),
            ],
          }),
          c &&
            e.jsxs("div", {
              className: "n4328-notice ok",
              children: [
                e.jsx("strong", { children: "받은편지함 열림" }),
                e.jsxs("span", { children: ["열린 확인 요청 ", i, "건이 표시됩니다."] }),
              ],
            }),
        ],
      }),
      e.jsxs("section", {
        className: "unit",
        children: [
          e.jsx("h3", { children: "수신 미리보기" }),
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                "aria-pressed": d === "email",
                onClick: () => h("email"),
                children: "이메일",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                "aria-pressed": d === "webhook",
                onClick: () => h("webhook"),
                children: "다른 채널(메시지)",
              }),
            ],
          }),
          d === "email"
            ? e.jsx("div", {
                className: "bar",
                children: e.jsx(NaraControls.Button, {
                  type: "button",
                  "data-testid": "inbound-open-email",
                  onClick: () => y("이메일 카탈로그 미리보기: [결제 알림] 인보이스 #2026-12"),
                  children: "이메일 카탈로그 미리보기",
                }),
              })
            : e.jsxs(e.Fragment, {
                children: [
                  e.jsxs(NaraControls.Label, {
                    children: [
                      "수신 본문",
                      e.jsx(NaraControls.Multiline, {
                        value: x,
                        onChange: (B) => j(B.target.value),
                        placeholder: "미리 볼 메시지 본문을 입력하세요",
                      }),
                    ],
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    "data-testid": "inbound-preview",
                    disabled: !x.trim(),
                    onClick: () => y(`본문 미리보기: ${x.trim()}`),
                    children: "미리보기",
                  }),
                ],
              }),
          p && e.jsx("div", { className: "n4328-notice ok", children: p }),
        ],
      }),
      e.jsxs("section", {
        className: "unit",
        children: [
          e.jsxs("div", {
            className: "n4328-row-between",
            children: [
              e.jsx("h3", { children: "채널 연결 탭 · 개인 작업" }),
              e.jsx(NaraControls.Button, {
                type: "button",
                "data-testid": "personal-actions-refresh-btn",
                disabled: g,
                onClick: X,
                children: g ? "조회 중…" : "새로고침",
              }),
            ],
          }),
          v === "list" &&
            e.jsxs("div", {
              className: "n4328-list",
              children: [
                e.jsxs("div", {
                  className: "n4328-card-item",
                  children: [
                    e.jsxs("div", {
                      className: "n4328-row-between",
                      children: [
                        e.jsx("strong", { children: "일정 답장 발송" }),
                        e.jsx("span", {
                          className: "n4328-badge warn",
                          children: "pending_approval",
                        }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "bar",
                      children: [
                        e.jsxs(NaraControls.Label, {
                          className: "n4328-inline",
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              checked: A,
                              onChange: (B) => z(B.target.checked),
                            }),
                            "승인 변경 재현",
                          ],
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          "data-testid": "personal-action-execute-btn",
                          onClick: F,
                          children: "실행",
                        }),
                      ],
                    }),
                    w &&
                      e.jsx("div", { className: `n4328-notice ${A ? "warn" : "ok"}`, children: w }),
                  ],
                }),
                e.jsxs("div", {
                  className: "n4328-card-item",
                  "data-testid": "personal-action-reconcile-form",
                  children: [
                    e.jsxs("div", {
                      className: "n4328-row-between",
                      children: [
                        e.jsx("strong", { children: "결제 알림 대조" }),
                        e.jsx("span", {
                          className: "n4328-badge err",
                          children: "outcome_uncertain",
                        }),
                      ],
                    }),
                    e.jsxs(NaraControls.Label, {
                      children: [
                        "결과 ID (선택)",
                        e.jsx(NaraControls.Input, {
                          type: "text",
                          "data-testid": "personal-action-provider-result-input",
                          disabled: Z,
                          value: T,
                          onChange: (B) => D(B.target.value),
                          placeholder: "예: prov-991",
                        }),
                      ],
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "personal-action-reconcile-btn",
                      disabled: Z,
                      onClick: de,
                      children: Z ? "대조 중…" : "대조",
                    }),
                    U && e.jsx("div", { className: "n4328-notice ok", children: U }),
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsxs(NaraControls.Label, {
                      className: "n4328-inline",
                      children: [
                        e.jsx(NaraControls.Input, {
                          type: "checkbox",
                          checked: J,
                          onChange: (B) => se(B.target.checked),
                        }),
                        "감사 실패 재현",
                      ],
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "personal-action-audit-btn",
                      onClick: () => oe(!0),
                      children: "감사 기록",
                    }),
                  ],
                }),
                q &&
                  e.jsx("div", {
                    className: `n4328-notice ${J ? "err" : ""}`,
                    children: J
                      ? "감사 기록 조회 실패 (503)"
                      : "10:21 승인 검증 통과 · 10:22 대조 대기 기록",
                  }),
              ],
            }),
        ],
      }),
    ],
  });
}
function sD({ line: l }) {
  const [i, r] = React.useState(""),
    [c, u] = React.useState([
      { id: "f1", title: "에러 코드 문서 누락 보강" },
      { id: "f2", title: "빈 목록 안내 문구 통일" },
    ]),
    [d, h] = React.useState(!1),
    [x, j] = React.useState(""),
    [p, y] = React.useState(!0),
    [g, S] = React.useState(2),
    [v, k] = React.useState(!1),
    [A, z] = React.useState("data"),
    [w, N] = React.useState(!1);
  function T() {
    const D = !v;
    k(D), D && (N(!0), setTimeout(() => N(!1), 120));
  }
  return e.jsxs("div", {
    className: "n4328-list",
    children: [
      e.jsxs("section", {
        className: "unit",
        children: [
          e.jsx("h3", { children: "파이프라인 칩 · 최근 병합 항목" }),
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                "data-testid": "pipeline-chip",
                onClick: () => r("세션 화면 · sess-fac-12"),
                children: "검증 중 · #412 (세션 있음)",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                "data-testid": "pipeline-chip",
                onClick: () => r("항목 상세 · item-413"),
                children: "대기 · #413 (세션 없음)",
              }),
            ],
          }),
          e.jsxs("div", {
            className: "n4328-row-between",
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "n4328-quiet",
                "data-testid": "factory-item-link",
                onClick: () => r("항목 상세 · merge-884"),
                children: "Recent merge #884 · 저장 경로 정리",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => r("재시도 요청됨 · merge-884"),
                children: "재시도",
              }),
            ],
          }),
          i && e.jsxs("div", { className: "n4328-notice ok", children: ["이동 대상: ", i] }),
        ],
      }),
      e.jsxs("section", {
        className: "unit",
        children: [
          e.jsxs("div", {
            className: "n4328-row-between",
            children: [
              e.jsx("h3", { children: "보류 후속 · 스팟 체크 · 스코어카드" }),
              c.length > 0 &&
                e.jsxs(NaraControls.Button, {
                  type: "button",
                  "data-testid": "held-follow-ups",
                  onClick: () => h((D) => !D),
                  children: [c.length, " held follow-ups"],
                }),
            ],
          }),
          d &&
            e.jsxs(NaraControls.DialogPanel, {
              className: "n4328-popover",
              role: "dialog",
              "aria-label": "Held review follow-ups",
              children: [
                e.jsx("strong", { children: "Held review follow-ups" }),
                c.map((D) =>
                  e.jsxs(
                    "div",
                    {
                      className: "n4328-row-between",
                      children: [
                        e.jsx("span", { children: D.title }),
                        e.jsxs("div", {
                          className: "bar",
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              onClick: () => {
                                u((Z) => Z.filter((H) => H.id !== D.id)),
                                  j(`이슈 생성 요청: ${D.title}`);
                              },
                              children: "File now",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => {
                                u((Z) => Z.filter((H) => H.id !== D.id)),
                                  j(`항목 버림: ${D.title}`);
                              },
                              children: "Dismiss",
                            }),
                          ],
                        }),
                      ],
                    },
                    D.id,
                  ),
                ),
              ],
            }),
          x && e.jsx("div", { className: "n4328-notice", children: x }),
          e.jsxs("div", {
            className: "n4328-card-item",
            "data-testid": "factory-spot-checks",
            children: [
              e.jsxs(NaraControls.Button, {
                type: "button",
                className: "n4328-row-between",
                "aria-expanded": p,
                onClick: () => y((D) => !D),
                children: [
                  e.jsx("strong", { children: "Spot-checks" }),
                  e.jsxs("span", {
                    className: `n4328-badge ${g > 0 ? "warn" : ""}`,
                    children: [g, " to check"],
                  }),
                ],
              }),
              p &&
                e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsx("small", { children: "최근 병합 2건을 샘플 확인하세요." }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => S((D) => Math.max(0, D - 1)),
                      children: "1건 확인 완료",
                    }),
                  ],
                }),
            ],
          }),
          e.jsxs("div", {
            className: "n4328-card-item",
            "data-testid": "factory-scorecard",
            children: [
              e.jsxs("div", {
                className: "n4328-row-between",
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "aria-expanded": v,
                    onClick: T,
                    children: e.jsx("strong", { children: "Scorecard" }),
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "aria-pressed": A === "data",
                        onClick: () => z("data"),
                        children: "정상",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "aria-pressed": A === "empty",
                        onClick: () => z("empty"),
                        children: "빈 데이터",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "aria-pressed": A === "error",
                        onClick: () => z("error"),
                        children: "오류",
                      }),
                    ],
                  }),
                ],
              }),
              v &&
                (w
                  ? e.jsx("p", {
                      children: e.jsx("small", { children: "스코어카드를 불러오는 중…" }),
                    })
                  : A === "empty"
                    ? e.jsx("p", {
                        children: e.jsx("small", {
                          children: "No finished factory work in the last 7 days.",
                        }),
                      })
                    : A === "error"
                      ? e.jsx("div", {
                          className: "n4328-notice err",
                          children: "Couldn't load the scorecard: 네트워크 응답 없음",
                        })
                      : e.jsxs("div", {
                          className: "pair",
                          children: [
                            e.jsx("span", { children: "7일 평균 리드타임" }),
                            e.jsx("strong", { children: "42분" }),
                          ],
                        })),
            ],
          }),
        ],
      }),
      e.jsxs("section", {
        className: "unit",
        children: [
          e.jsx("h3", { children: l === 293 ? "Android 실행 상태 조회" : "iOS 실행 상태 조회" }),
          e.jsxs("div", {
            className: "n4328-grid",
            children: [
              e.jsxs("div", {
                className: "n4328-card-item",
                "aria-label": "iOS 실행 요약",
                children: [
                  e.jsxs("div", {
                    className: "n4328-row-between",
                    children: [
                      e.jsx("strong", { children: "iOS · run-410" }),
                      e.jsx("span", { className: "n4328-badge ok", children: "원장: 실행 중" }),
                    ],
                  }),
                  e.jsx("small", { children: "리뷰 슬롯 구성은 데스크톱(GPUI/Web) 전용입니다." }),
                ],
              }),
              e.jsxs("div", {
                className: "n4328-card-item",
                "aria-label": "Android 실행 요약",
                children: [
                  e.jsxs("div", {
                    className: "n4328-row-between",
                    children: [
                      e.jsx("strong", { children: "Android · run-412" }),
                      e.jsx("span", { className: "n4328-badge warn", children: "원장: 대기" }),
                    ],
                  }),
                  e.jsx("small", { children: "모바일에서는 실행 상태 배지만 조회합니다." }),
                ],
              }),
            ],
          }),
        ],
      }),
    ],
  });
}
function lD({ line: l, network: nw, mobile: mb }) {
  const i = Number(l), c=By(i);
  if (c==="devices") return e.jsx(NaraDeviceSettings.Section,{line:i});
  return (
    e.jsxs("div", {
      className: "n4328-root",
      children: [
        e.jsx("style", { children: YA }),
        c === "composer" && e.jsx(FA, { line: i, network: nw, mobile: mb }),
        c === "thread" && e.jsx(UA, { line: i }),
        c === "swarm" && e.jsx(QA, { line: i }),
        c === "work" && e.jsx(JA, { line: i }),
        c === "bots" && e.jsx(eD, { line: i }),
        c === "channels" && e.jsx(tD, { line: i }),
        c === "factory" && e.jsx(sD, { line: i }),
      ],
    })
  );
}
