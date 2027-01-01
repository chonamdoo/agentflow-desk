const bu = [
  {
    id: "general",
    path: "/settings/general",
    title: "일반",
    desc: "압축, 업데이트 방식, 응답 스타일",
    keywords: "일반 압축 자동 업데이트 응답 말투 제안 에이전트 세션",
  },
  {
    id: "usage",
    path: "/settings/usage",
    title: "사용량·예산",
    desc: "계정 한도, 일일 예산, 사용 내역",
    keywords: "사용량 예산 한도 비용 잔여 토큰",
  },
  {
    id: "autonomy",
    path: "/settings/autonomy",
    title: "권한 상한",
    desc: "기본 권한 카드와 열린 대화 일괄 변경",
    keywords: "권한 상한 자동 적용 먼저 묻기 읽기 전용 전체 허용 코딩 작업",
  },
  {
    id: "shortcuts",
    path: "/settings/shortcuts",
    title: "단축키",
    desc: "OS별 단축키 미리보기와 단축키 창",
    keywords: "단축키 키보드 mac windows linux 모달",
  },
  {
    id: "accounts",
    path: "/settings/accounts",
    title: "모델·계정 진단",
    desc: "연결 계정 점검, 활성 환경, 계약 카드",
    keywords: "모델 계정 진단 환경 계약 프로바이더 연결",
  },
  {
    id: "updates",
    path: "/settings/updates",
    title: "서버와 기기",
    desc: "상태 뿌리, 실행기·실시간 점검",
    keywords: "서버 상태 뿌리 실행기",
  },
  {
    id: "workflows",
    path: "/settings/workflows",
    title: "코딩 작업 흐름",
    desc: "프로젝트별 작업 흐름 편집과 엔진 업데이트",
    keywords: "코딩 작업 흐름 워크플로 엔진 업데이트 시작 창",
  },
  {
    id: "schedules",
    path: "/schedules",
    title: "예약·봇 설정",
    desc: "예약 실행, 봇 루틴, 봇 상태·보관",
    keywords: "예약 스케줄 루틴 봇 설정 보관 크론",
  },
  {
    id: "mobile",
    path: "/settings/mobile",
    title: "모바일 설정",
    desc: "iOS·Android 등록한 컴퓨터와 기기 옵션",
    keywords: "모바일 ios android 방해 금지 음성 읽기 등록한 컴퓨터",
  },
];
const ud = [
  {
    id: "readonly",
    label: "읽기 전용",
    rank: 0,
    arg: "--permission readonly",
    desc: "파일과 상태를 읽기만 합니다.",
  },
  {
    id: "ask",
    label: "먼저 묻기",
    rank: 1,
    arg: "--permission ask",
    desc: "변경 전 매번 사용자에게 확인합니다.",
  },
  {
    id: "auto",
    label: "자동 적용",
    rank: 2,
    arg: "--permission auto",
    desc: "일반 편집은 자동으로 진행합니다.",
  },
  {
    id: "full",
    label: "전체 허용",
    rank: 3,
    arg: "--permission full",
    desc: "모든 도구 실행을 확인 없이 허용합니다.",
  },
];
const Wy = [
  { id: "palette", label: "빠른 명령 열기", mac: "⌘ K", other: "Ctrl + K" },
  { id: "settings", label: "설정 열기", mac: "⌘ ,", other: "Ctrl + ," },
  { id: "search", label: "대화 검색", mac: "⌘ F", other: "Ctrl + F" },
  { id: "new-chat", label: "새 대화 시작", mac: "⌘ N", other: "Ctrl + N" },
  { id: "sidebar", label: "사이드바 접기·펴기", mac: "⌘ B", other: "Ctrl + B" },
];
const jm = [
  { id: "proj-desk", name: "agentflow-desk" },
  { id: "proj-core", name: "agentflow-core" },
];
const iD = [
  {
    id: "wf-builtin-std",
    name: "표준 개발 흐름",
    builtin: !0,
    steps: ["계획 수립", "구현", "리뷰", "완료"],
    reportNote: "기본 검증 보고서 포함",
  },
  {
    id: "wf-custom-review",
    name: "review-guard",
    builtin: !1,
    steps: ["구현", "보안 점검", "이중 리뷰"],
    reportNote: "afdesk/12 사용자 정의 보고서",
  },
];
const aD = {
  ios: [
    {
      id: "host-mbp",
      name: "MacBook Pro",
      status: "연결됨",
      projects: ["agentflow-desk", "nara-web"],
    },
    {
      id: "host-studio",
      name: "Home Studio",
      status: "연결됨",
      projects: ["agentflow-core", "mobile-qa"],
    },
  ],
  android: [
    {
      id: "host-mbp",
      name: "MacBook Pro",
      status: "연결됨",
      projects: ["agentflow-desk", "nara-web"],
    },
    {
      id: "host-studio",
      name: "Home Studio",
      status: "연결됨",
      projects: ["agentflow-core", "mobile-qa"],
    },
  ],
};
const rD = [
  {
    id: "rt-1",
    botName: "한결",
    title: "아침 이슈 요약",
    mode: "daily",
    time: "09:00",
    dayOfMonth: 1,
    intervalValue: 1,
    intervalUnit: "hours",
    cron: "0 9 * * *",
    timezone: "Asia/Seoul",
    timezoneRule: "legacy",
    prompt: "열린 이슈 중 우선순위가 높은 항목을 3줄로 정리하세요.",
    status: "paused",
  },
];
const RC = [
  {
    id: "up-1",
    title: "아침 이슈 요약",
    next: "내일 오전 9:00 · 한국 시간(서울) (Asia/Seoul)",
    owner: "한결",
  },
  {
    id: "up-2",
    title: "주간 테스트 점검",
    next: "금요일 오후 5:30 · 한국 시간(서울) (Asia/Seoul)",
    owner: "누리",
  },
];
const ZC = [
  { id: "br-1", title: "PR 상태 알림", cadence: "평일 10:00", status: "활성" },
  { id: "br-2", title: "대기 중인 승인 정리", cadence: "매일 18:00", status: "멈춤" },
];
const rx = {
  claude: {
    masked: "ANTHROPIC_API_KEY=sk-ant-****8f2a",
    model: "claude-sonnet-4",
    source: "호스트 키체인",
  },
  codex: {
    masked: "OPENAI_API_KEY=sk-proj-****41c9",
    model: "codex-5.4-mini",
    source: "환경 변수",
  },
  gemini: { masked: "GEMINI_API_KEY=AIza****9e7b", model: "gemini-2.5-pro", source: "로컬 설정" },
};
const EC = [
  { id: "rn-1", name: "mac-arm64-local", status: "정상", version: "v2.4.1" },
  { id: "rn-2", name: "studio-builder", status: "유휴", version: "v2.4.1" },
];
const PC = [
  { id: "ct-stream", title: "대화 스트리밍", version: "v3", state: "일치" },
  { id: "ct-tools", title: "도구 실행 승인", version: "v2", state: "일치" },
  { id: "ct-compact", title: "문맥 압축 정책", version: "v1", state: "일치" },
];
const cD = ["Asia/Seoul", "UTC", "America/New_York", "Europe/London", "Asia/Kolkata"];
const Zl = {
  background: "var(--lift)",
  border: "1px solid var(--line)",
  borderRadius: 14,
  padding: 14,
  display: "flex",
  flexDirection: "column",
  gap: 10,
  minWidth: 0,
};
const Cl = {
  background: "var(--card)",
  border: "1px solid var(--line)",
  borderRadius: 10,
  padding: 10,
  display: "flex",
  flexDirection: "column",
  gap: 6,
  minWidth: 0,
};
const Kl = {
  background: "var(--well)",
  border: "1px solid var(--line)",
  color: "var(--fg)",
  borderRadius: 9,
  padding: "7px 10px",
  width: "100%",
  minHeight: 36,
  minWidth: 0,
};
const Jl = {
  display: "flex",
  flexDirection: "column",
  gap: 5,
  fontSize: 13,
  color: "var(--fg2)",
  minWidth: 0,
};
const gn = { display: "flex", flexWrap: "wrap", alignItems: "center", gap: 8, minWidth: 0 };
const ns = {
  display: "flex",
  flexWrap: "wrap",
  alignItems: "center",
  justifyContent: "space-between",
  gap: 8,
  minWidth: 0,
};
const fa = (l = "neutral") => ({
  display: "inline-flex",
  alignItems: "center",
  fontSize: 12,
  padding: "2px 8px",
  borderRadius: 999,
  background:
    l === "bad"
      ? "color-mix(in srgb, var(--red) 14%, transparent)"
      : l === "warn"
        ? "var(--ambs)"
        : l === "good"
          ? "color-mix(in srgb, var(--green) 14%, transparent)"
          : "var(--s2)",
  color:
    l === "bad"
      ? "var(--red)"
      : l === "warn"
        ? "var(--amb)"
        : l === "good"
          ? "var(--green)"
          : "var(--fg2)",
  whiteSpace: "nowrap",
});
const ql = (l = "neutral") => ({
  background:
    l === "bad"
      ? "color-mix(in srgb, var(--red) 12%, transparent)"
      : l === "warn"
        ? "var(--ambs)"
        : l === "good"
          ? "color-mix(in srgb, var(--green) 12%, transparent)"
          : "var(--s2)",
  border: "1px solid var(--line)",
  color:
    l === "bad"
      ? "var(--red)"
      : l === "warn"
        ? "var(--amb)"
        : l === "good"
          ? "var(--green)"
          : "var(--fg2)",
  borderRadius: 10,
  padding: "9px 11px",
  fontSize: 13,
  overflowWrap: "anywhere",
});
const rs = {
  border: "1px solid var(--line)",
  background: "var(--s2)",
  color: "var(--fg)",
  minHeight: 34,
  padding: "0 12px",
  borderRadius: 9,
  fontSize: 13,
  justifyContent: "center",
};
const Mi = { minHeight: 34, padding: "0 13px", borderRadius: 9, justifyContent: "center" };
const Pi = { fontSize: 12, color: "var(--fg3)", lineHeight: 1.45, overflowWrap: "anywhere" };
function oD({ preset: l = 8, size: i = 34 }) {
  return NaraBots.renderFace(React.createElement, { preset: l, size: i, seed: true });
}
function Fy(l, i, r) {
  const c = String(l).trim();
  if (!/^\d+$/.test(c)) return !1;
  const u = Number(c);
  return Number.isInteger(u) && u >= i && u <= r;
}
function gu(l, i, r) {
  const c = l.split(","),
    u = new Set();
  for (const d of c)
    if (d === "*") for (let h = i; h <= r; h += 1) u.add(h);
    else if (/^\*\/\d+$/.test(d)) {
      const h = Number(d.slice(2));
      if (!h || h < 1) return null;
      for (let x = i; x <= r; x += h) u.add(x);
    } else if (/^\d+-\d+$/.test(d)) {
      const [h, x] = d.split("-").map(Number);
      if (h < i || x > r || h > x) return null;
      for (let j = h; j <= x; j += 1) u.add(j);
    } else if (/^\d+$/.test(d)) {
      const h = Number(d);
      if (h < i || h > r) return null;
      u.add(h);
    } else return null;
  return u.size > 0 ? u : null;
}
const naraZones = ["Asia/Seoul", "UTC", "America/New_York", "Europe/London", "Asia/Kolkata"];
const naraZoneLabels = {
  "Asia/Seoul": "한국 시간(서울)",
  UTC: "UTC",
  "America/New_York": "미국 동부(뉴욕)",
  "Europe/London": "영국(런던)",
  "Asia/Kolkata": "인도(콜카타)",
};
const naraZoneAliases = {
  "Asia/Calcutta": "Asia/Kolkata",
  "Asia/Saigon": "Asia/Ho_Chi_Minh",
  "Asia/Katmandu": "Asia/Kathmandu",
  "Europe/Kiev": "Europe/Kyiv",
};
const naraCanonicalZone = (z) => {
  const s = String(z || "").trim();
  return naraZoneAliases[s] || s;
};
const naraDtfCache = new Map();
const naraDtf = (z, k, opts) => {
  const id = z + "|" + k;
  let f = naraDtfCache.get(id);
  if (!f) {
    f = new Intl.DateTimeFormat(k === "ko" ? "ko-KR" : "en-US", { ...opts, timeZone: z });
    naraDtfCache.set(id, f);
  }
  return f;
};
const naraZoneValid = (z) => {
  const s = naraCanonicalZone(z);
  if (!s || !/^(UTC|[A-Za-z_]+\/[A-Za-z0-9_+\-]+(?:\/[A-Za-z0-9_+\-]+)?)$/.test(s)) return !1;
  try {
    naraDtf(s, "en", { year: "numeric" });
    return !0;
  } catch {
    return !1;
  }
};
const naraZoneLabel = (z) => {
  const s = naraCanonicalZone(z);
  return naraZoneLabels[s] || s;
};
const naraDeviceZone = () => {
  try {
    const z = naraCanonicalZone(Intl.DateTimeFormat().resolvedOptions().timeZone);
    if (naraZoneValid(z)) return z;
  } catch {}
  return "UTC";
};
const naraZonesFor = (z) => {
  const cz = naraCanonicalZone(z),
    dz = naraDeviceZone(),
    list = [...naraZones];
  for (const x of [cz, dz]) if (naraZoneValid(x) && !list.includes(x)) list.push(x);
  return list;
};
const naraZoneOpts = (z) => naraZonesFor(z).map((v) => ({ value: v, label: naraZoneLabel(v) }));
const naraPartsAt = (z, ms) => {
  const cz = naraCanonicalZone(z),
    ps = naraDtf(cz, "parts", {
      year: "numeric",
      month: "numeric",
      day: "numeric",
      hour: "numeric",
      minute: "numeric",
      weekday: "short",
      hour12: !1,
    }).formatToParts(new Date(ms)),
    o = {};
  for (const p of ps) o[p.type] = p.value;
  const h = Number(o.hour) === 24 ? 0 : Number(o.hour),
    y = Number(o.year),
    m = Number(o.month),
    d = Number(o.day),
    mi = Number(o.minute),
    w = { Sun: 0, Mon: 1, Tue: 2, Wed: 3, Thu: 4, Fri: 5, Sat: 6 };
  return { y, m, d, h, mi, dow: w[o.weekday] ?? 0, u: Date.UTC(y, m - 1, d, h, mi) };
};
const naraOffsetAt = (z, ms) => naraPartsAt(z, ms).u - ms;
const naraZoneHasDst = (z) =>
  naraZoneValid(z) &&
  naraOffsetAt(z, Date.UTC(2026, 0, 15)) !== naraOffsetAt(z, Date.UTC(2026, 6, 15));
const naraUtcTime = (ms) => {
  const d = new Date(ms);
  return `${String(d.getUTCHours()).padStart(2, "0")}:${String(d.getUTCMinutes()).padStart(2, "0")} UTC`;
};
const naraZoneAbbr = (z, ms) => {
  try {
    const p = naraDtf(naraCanonicalZone(z), "abbr", { timeZoneName: "short" })
      .formatToParts(new Date(ms))
      .find((x) => x.type === "timeZoneName");
    return p ? p.value : "";
  } catch {
    return "";
  }
};
const naraResolveLocal = (z, y, m, d, h, mi) => {
  const cz = naraCanonicalZone(z),
    t = Date.UTC(y, m - 1, d, h, mi),
    c = [t - naraOffsetAt(cz, t - 864e5), t - naraOffsetAt(cz, t + 864e5)]
      .sort((a, b) => a - b)
      .filter((v, i, arr) => i === 0 || v !== arr[i - 1]),
    hits = c.filter((ms) => naraPartsAt(cz, ms).u === t);
  if (hits.length > 0) return { ts: hits[0], adjusted: !1, repeated: hits.length > 1 };
  let lo = Math.floor((Math.min(...c) - 36e5) / 6e4) * 6e4,
    hi = Math.ceil((Math.max(...c) + 36e5) / 6e4) * 6e4;
  while (lo < hi) {
    const mid = lo + Math.floor((hi - lo) / 12e4) * 6e4;
    naraPartsAt(cz, mid).u >= t ? (hi = mid) : (lo = mid + 6e4);
  }
  return { ts: lo, adjusted: !0, repeated: !1 };
};
const naraRuleLabel = (r) => (r === "legacy" ? "기존 규칙" : "지역 시간대");
const naraZoneDstNote = (z) =>
  naraZoneHasDst(z)
    ? naraCanonicalZone(z) === "America/New_York"
      ? "서머타임 예외: 사라진 시각은 전환 직후 첫 유효 시각으로 조정해요(예: 뉴욕 2026-03-08 02:30 → 03:00 · 07:00 UTC). 반복되는 시각은 첫 1회만 실행해요(예: 뉴욕 2026-11-01 01:30 EDT · 05:30 UTC)."
      : "서머타임 예외: 사라진 시각은 전환 직후 첫 유효 시각으로 조정하고, 반복되는 시각은 첫 1회만 실행해요."
    : "";
const naraFormatRun = (ms, z, adj, rep) => {
  const cz = naraCanonicalZone(z),
    ab = naraZoneAbbr(cz, ms),
    tag =
      cz === "Asia/Seoul"
        ? "한국 시간(서울) · Asia/Seoul"
        : `${naraZoneLabel(cz)} · ${ab ? ab + " · " : ""}${naraUtcTime(ms)}`;
  const suffix = adj ? " · 전환 직후 조정" : rep ? " · 반복 시각 첫 1회" : "";
  return `${Sp(new Date(ms), cz)} (${tag}${suffix})`;
};
const naraNextRunsV2 = (o, baseMs = Date.now()) => {
  const rawZ = String(o.timezone || o.zone || "Asia/Seoul").trim(),
    z = naraCanonicalZone(rawZ),
    rule = o.timezoneRule === "legacy" ? "legacy" : "local";
  if (!naraZoneValid(z))
    return { error: "알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요.", runs: [] };
  const runs = [],
    mode = o.mode || "daily";
  if (mode === "interval") {
    const p = Math.max(1, Number(o.intervalValue) || 1),
      step = o.intervalUnit === "minutes" ? p * 6e4 : p * 36e5;
    for (let k = 1; k <= 3; k += 1) runs.push(naraFormatRun(baseMs + step * k, z, !1, !1));
    return { error: "", runs };
  }
  if (mode === "monthly") {
    const rawDom = String(o.dayOfMonth ?? "").trim(),
      dom = Number(rawDom);
    if (!/^\d+$/.test(rawDom) || !Number.isInteger(dom) || dom < 1 || dom > 31)
      return { error: "표현식을 확인해 주세요", runs: [] };
    const tm = String(o.time || "09:00")
      .trim()
      .match(/^([01]?\d|2[0-3]):([0-5]\d)$/);
    if (!tm) return { error: "표현식을 확인해 주세요", runs: [] };
    const hh = Number(tm[1]),
      mm = Number(tm[2]),
      bp = naraPartsAt(z, baseMs);
    for (let k = 0; k <= 18 && runs.length < 3; k += 1) {
      const yy = bp.y + Math.floor((bp.m - 1 + k) / 12),
        mo = ((bp.m - 1 + k) % 12) + 1,
        mx = new Date(Date.UTC(yy, mo, 0)).getUTCDate();
      if (dom > mx) continue;
      if (rule === "legacy") {
        const ts = naraMonthTs(z, yy, mo, dom, hh, mm);
        ts !== null && ts > baseMs && runs.push(naraFormatRun(ts, z, !1, !1));
      } else {
        const res = naraResolveLocal(z, yy, mo, dom, hh, mm);
        res.ts > baseMs && runs.push(naraFormatRun(res.ts, z, res.adjusted, res.repeated));
      }
    }
    return runs.length ? { error: "", runs } : { error: "표현식을 확인해 주세요", runs: [] };
  }
  if (mode === "cron") {
    const parts = String(o.cron || "")
      .trim()
      .split(/\s+/);
    if (parts.length !== 5) return { error: "표현식을 확인해 주세요", runs: [] };
    const mins = gu(parts[0], 0, 59),
      hrs = gu(parts[1], 0, 23),
      doms = gu(parts[2], 1, 31),
      mons = gu(parts[3], 1, 12),
      dows = gu(parts[4], 0, 6);
    if (!mins || !hrs || !doms || !mons || !dows)
      return { error: "표현식을 확인해 주세요", runs: [] };
    const hrsL = [...hrs].sort((a, b) => a - b),
      minsL = [...mins].sort((a, b) => a - b),
      bp = naraPartsAt(z, baseMs),
      seen = new Set();
    for (let d = 0; d <= 400 && runs.length < 3; d += 1) {
      const cal = new Date(Date.UTC(bp.y, bp.m - 1, bp.d + d)),
        yy = cal.getUTCFullYear(),
        mo = cal.getUTCMonth() + 1,
        dd = cal.getUTCDate(),
        dw = cal.getUTCDay();
      if (!mons.has(mo) || !doms.has(dd) || !dows.has(dw)) continue;
      for (const hh of hrsL) {
        for (const mi of minsL) {
          if (runs.length >= 3) break;
          if (rule === "legacy") {
            const ts = naraMonthTs(z, yy, mo, dd, hh, mi);
            if (ts !== null && ts > baseMs && !seen.has(ts)) {
              seen.add(ts);
              runs.push(naraFormatRun(ts, z, !1, !1));
            }
          } else {
            const res = naraResolveLocal(z, yy, mo, dd, hh, mi);
            if (res.ts > baseMs && !seen.has(res.ts)) {
              seen.add(res.ts);
              runs.push(naraFormatRun(res.ts, z, res.adjusted, res.repeated));
            }
          }
        }
      }
    }
    return runs.length ? { error: "", runs } : { error: "표현식을 확인해 주세요", runs: [] };
  }
  const tm = String(o.time || "09:00")
    .trim()
    .match(/^([01]?\d|2[0-3]):([0-5]\d)$/);
  if (!tm) return { error: "표현식을 확인해 주세요", runs: [] };
  const hh = Number(tm[1]),
    mm = Number(tm[2]),
    bp = naraPartsAt(z, baseMs);
  for (let d = 0; d < 40 && runs.length < 3; d += 1) {
    const cal = new Date(Date.UTC(bp.y, bp.m - 1, bp.d + d)),
      yy = cal.getUTCFullYear(),
      mo = cal.getUTCMonth() + 1,
      dd = cal.getUTCDate(),
      dw = cal.getUTCDay();
    if (mode === "weekday" && (dw === 0 || dw === 6)) continue;
    if (mode === "weeklyMon" && dw !== 1) continue;
    if (rule === "legacy") {
      const ts = naraMonthTs(z, yy, mo, dd, hh, mm);
      ts !== null && ts > baseMs && runs.push(naraFormatRun(ts, z, !1, !1));
    } else {
      const res = naraResolveLocal(z, yy, mo, dd, hh, mm);
      res.ts > baseMs && runs.push(naraFormatRun(res.ts, z, res.adjusted, res.repeated));
    }
  }
  return runs.length ? { error: "", runs } : { error: "표현식을 확인해 주세요", runs: [] };
};
function Sp(l, i) {
  try {
    return new Intl.DateTimeFormat("ko-KR", {
      timeZone: i,
      month: "numeric",
      day: "numeric",
      weekday: "short",
      hour: "2-digit",
      minute: "2-digit",
      hour12: !1,
    }).format(l);
  } catch {
    return l.toISOString();
  }
}
function Uy(l, i) {
  const r = new Intl.DateTimeFormat("en-US", {
      timeZone: i,
      year: "numeric",
      month: "numeric",
      day: "numeric",
      hour: "numeric",
      minute: "numeric",
      weekday: "short",
      hour12: !1,
    }).formatToParts(l),
    c = {};
  for (const h of r) c[h.type] = h.value;
  const u = { Sun: 0, Mon: 1, Tue: 2, Wed: 3, Thu: 4, Fri: 5, Sat: 6 },
    d = Number(c.hour) === 24 ? 0 : Number(c.hour);
  return {
    month: Number(c.month),
    day: Number(c.day),
    hour: d,
    minute: Number(c.minute),
    dow: u[c.weekday] ?? 0,
  };
}
function naraMonthTs(l, i, r, c, u, d) {
  const h = Date.UTC(i, r - 1, c, u, d),
    x = (y) => {
      const g = new Intl.DateTimeFormat("en-US", {
          timeZone: l,
          year: "numeric",
          month: "numeric",
          day: "numeric",
          hour: "numeric",
          minute: "numeric",
          hour12: !1,
        }).formatToParts(new Date(y)),
        S = {};
      for (const v of g) S[v.type] = v.value;
      const k = Number(S.hour) === 24 ? 0 : Number(S.hour);
      return {
        y: Number(S.year),
        m: Number(S.month),
        d: Number(S.day),
        h: k,
        mi: Number(S.minute),
        u: Date.UTC(Number(S.year), Number(S.month) - 1, Number(S.day), k, Number(S.minute)),
      };
    };
  let j = h - (x(h).u - h);
  const p = x(j);
  p.u !== h && (j += h - p.u);
  const f = x(j);
  return f.y === i && f.m === r && f.d === c && f.h === u && f.mi === d ? j : null;
}
function naraMonthRuns(l, i, r, c, u, d) {
  const h = new Date(i.getTime()),
    rawDom = String(u ?? "").trim(),
    x = Number(rawDom);
  if (!/^\d+$/.test(rawDom) || !Number.isInteger(x) || x < 1 || x > 31)
    return { error: "표현식을 확인해 주세요", runs: [] };
  const j = String(c || "09:00")
    .trim()
    .match(/^([01]?\d|2[0-3]):([0-5]\d)$/);
  if (!j) return { error: "표현식을 확인해 주세요", runs: [] };
  const p = Number(j[1]),
    y = Number(j[2]),
    g = new Intl.DateTimeFormat("en-US", {
      timeZone: r,
      year: "numeric",
      month: "numeric",
    }).formatToParts(h),
    S = {};
  for (const A of g) S[A.type] = A.value;
  const v = Number(S.year),
    k = Number(S.month),
    w = [];
  for (let A = 0; A <= 18 && w.length < 3; A += 1) {
    const z = v + Math.floor((k - 1 + A) / 12),
      N = ((k - 1 + A) % 12) + 1,
      T = new Date(Date.UTC(z, N, 0)).getUTCDate();
    if (x > T) continue;
    const D = naraMonthTs(r, z, N, x, p, y);
    D !== null && D > h.getTime() && w.push(l(new Date(D), r));
  }
  return w.length > 0 ? { error: "", runs: w } : { error: "표현식을 확인해 주세요", runs: [] };
}
function dD(l) {
  return naraNextRunsV2(l);
}
function naraParseTime(l) {
  if (/(오전|오후|저녁|밤|새벽|아침)\s*(오전|오후|저녁|밤|새벽|아침)\s*\d/.test(l)) return null;
  const pmSet = new Set(["오후", "저녁", "밤"]);
  const amb12 = new Set(["저녁", "밤", "새벽", "아침"]);
  const norm = (mer, h, m) => {
    if (mer && (h < 1 || h > 12)) return null;
    if (mer && h === 12 && amb12.has(mer)) return "AMBIG";
    if (
      (mer && pmSet.has(mer) && h < 12 && (h += 12),
      mer === "오전" && h === 12 && (h = 0),
      h > 23 || m > 59)
    )
      return null;
    return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}`;
  };
  const finish = (orig, idx, lead, trail, h, min) => {
    if (lead && trail && /^\s*에?\s*$/.test(l.slice(idx + orig.length))) return null;
    const mer = lead || trail,
      tm = norm(mer, Number(h), Number(min || 0));
    if (!tm) return null;
    const raw = lead && trail ? orig.slice(0, orig.lastIndexOf(trail)).trimEnd() : orig;
    if (tm === "AMBIG") return { ambiguous: !0, time: "", raw, hasTime: !0 };
    return { time: tm, raw, hasTime: !0 };
  };
  const u = l.match(
    /(?:(오전|오후|저녁|밤|새벽|아침)\s*)?(?<!\d)(\d{1,2}):(\d{2})(?!\d)(?:\s*(오전|오후|저녁|밤|새벽|아침)(?=\s*에(?:\s|$)|\s|$))?/,
  );
  if (u) return finish(u[0], u.index, u[1], u[4], u[2], u[3]);
  const i = l.match(
    /(?:(오전|오후|저녁|밤|새벽|아침)\s*)?(\d{1,2})\s*시(?:\s*(반(?=\s*에(?:\s|$)|\s|$|(?:오전|오후|저녁|밤|새벽|아침))))?(?:\s*(\d{1,2})\s*분)?(?:\s*(오전|오후|저녁|밤|새벽|아침)(?=\s*에(?:\s|$)|\s|$))?/,
  );
  if (i) {
    if (i[3] && i[4]) return null;
    return finish(i[0], i.index, i[1], i[5], i[2], i[3] ? 30 : i[4]);
  }
  const z = l.match(/(?:^|(?<=[\s,]))(정오|자정)(?=\s*에(?:\s|$)|\s|$)/);
  if (z) return { time: z[1] === "정오" ? "12:00" : "00:00", raw: z[1], hasTime: !0 };
  return { time: "09:00", raw: "", hasTime: !1 };
}
function uD(l) {
  const i = l.trim();
  if (!i) return null;
  const r = i.match(/매\s*(\d+)\s*(분|시간)/);
  if (r)
    return {
      title: i.replace(/매\s*\d+\s*(분|시간)/, "").trim() || "주기 점검",
      mode: "interval",
      intervalValue: Math.max(1, Number(r[1])),
      intervalUnit: r[2] === "분" ? "minutes" : "hours",
      prompt: i,
    };
  const strip = (s, t) =>
    t
      ? s.replace(new RegExp(t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&") + "(?:\\s*에(?=\\s|$))?"), "")
      : s;
  const clean = (s, tok, t) => strip(strip(s, tok), t).replace(/\s+/g, " ").trim();
  const mo = i.match(/매월\s*(\d{1,2})\s*일/);
  if (mo) {
    const dm = Number(mo[1]);
    if (dm < 1 || dm > 31) return null;
    const tp = naraParseTime(i);
    if (!tp) return null;
    if (tp.ambiguous) return { ambiguous: !0, time: "", raw: tp.raw };
    const rawTl = clean(i, mo[0], tp.raw);
    return {
      title: rawTl || "월간 점검",
      hasTitle: Boolean(rawTl),
      hasTime: tp.hasTime,
      mode: "monthly",
      repeat: "매월",
      dayOfMonth: String(dm),
      time: tp.time,
      prompt: `${i} 결과를 짧게 요약하세요.`,
    };
  }
  const wk = i.match(/매주\s*월요일/);
  if (wk) {
    const tp = naraParseTime(i);
    if (!tp) return null;
    if (tp.ambiguous) return { ambiguous: !0, time: "", raw: tp.raw };
    const [hh, mm] = tp.time.split(":").map(Number);
    const rawTl = clean(i, wk[0], tp.raw);
    return {
      title: rawTl || "주간 점검",
      hasTitle: Boolean(rawTl),
      hasTime: tp.hasTime,
      mode: "cron",
      repeat: "매주 월요일",
      cron: `${mm} ${hh} * * 1`,
      time: tp.time,
      prompt: `${i} 결과를 짧게 요약하세요.`,
    };
  }
  let c = null,
    rp = null;
  if (
    (i.includes("평일")
      ? ((c = "weekday"), (rp = "평일"))
      : i.includes("매일") && ((c = "daily"), (rp = "매일")),
    !c)
  )
    return null;
  const tp = naraParseTime(i);
  if (!tp) return null;
  if (tp.ambiguous) return { ambiguous: !0, time: "", raw: tp.raw };
  const rawTl = clean(i, rp, tp.raw);
  return {
    title: rawTl || "예약 점검",
    hasTitle: Boolean(rawTl),
    hasTime: tp.hasTime,
    mode: c,
    repeat: rp,
    time: tp.time,
    prompt: `${i} 결과를 짧게 요약하세요.`,
  };
}
function hD(l) {
  return l === 68 || l === 706
    ? "shortcuts"
    : l === 191 || l === 192
      ? "mobile"
      : l === 202
        ? "general"
        : l === 205 || l === 579 || l === 580 || l === 581 || l === 582 || l === 583 || l === 695
          ? "schedules"
          : l === 221 || l === 485 || l === 740 || l === 741
            ? "updates"
            : l === 432 ||
                l === 436 ||
                l === 437 ||
                l === 439 ||
                l === 440 ||
                l === 451 ||
                l === 452 ||
                l === 453
              ? "workflows"
              : l === 480
                ? "autonomy"
                : l === 737 || l === 738 || l === 739
                  ? "accounts"
                  : "general";
}
function BC() {
  return {
    id: null,
    botName: "한결",
    title: "",
    mode: "daily",
    time: "09:00",
    dayOfMonth: "1",
    intervalValue: "1",
    intervalUnit: "hours",
    cron: "0 9 * * *",
    timezone: naraDeviceZone(),
    timezoneRule: "local",
    prompt: "",
  };
}
function Qy(l) {
  const _bp = new URLSearchParams(window.naraParams || location.search),
    _ro = _bp.get("readOnly") === "1",
    _apRaw = _bp.get("botApproval"),
    _ap = _apRaw === "risky" || _apRaw === "direct" ? _apRaw : "always";
  return {
    section: hD(l),
    searchQuery: "",
    mobileListOpen: !1,
    routeView: null,
    hasHistory: !1,
    hasQuotaInfo: !1,
    globalCompactThreshold: l === 203 ? 80 : 75,
    globalCompactInput: l === 203 ? "80" : "75",
    idleCompactEnabled: !0,
    idleCompactOn: !1,
    idleCompactMin: 60,
    idleCompactMinInput: "60",
    sessionCompactOpen: l === 691 || l === 692,
    sessionCompactBlocked: !1,
    sessionCompactConfirm: !1,
    sessionCompactStatus: "",
    sessionCompactBusy: !1,
    sessionOverrideOpen: !1,
    sessionOverrideValue: "70",
    updateMode: "notify",
    responsePreset: l === 705 ? "custom" : "concise",
    savedCustomStyle: "핵심 결론부터 3문장 안쪽으로 답하세요.",
    customStyleDraft: "핵심 결론부터 3문장 안쪽으로 답하세요.",
    customStyleSaving: !1,
    customStyleMsg: "",
    suggestionOptOut: l === 754,
    suggestionCardVisible: l === 755,
    suggestionBusy: !1,
    suggestionFailSim: !1,
    suggestionExpiredSim: !1,
    suggestionMsg: "",
    naraFormName: "한결 작업실",
    naraFormLang: "한국어",
    naraFormOffline: !1,
    naraFormSaving: !1,
    naraFormSavedCount: 0,
    naraFormMsg: "",
    shortcutsDialogOpen: l === 68,
    shortcutFontSize: 16,
    detectedOs: "mac",
    previewOs: "mac",
    ownerCap: "full",
    openSessions: [
      { id: "s-1", title: "검색 속도 개선", permission: "full" },
      { id: "s-2", title: "배포 체크리스트", permission: "auto" },
      { id: "s-3", title: "문서 다듬기", permission: "ask" },
    ],
    bulkConfirmOpen: !1,
    ownerCapMsg: "",
    stateRootMode: "primary",
    runnersMode: "normal",
    runnersBusy: !1,
    runners: EC,
    runnersMsg: "",
    sshCookieAuth: !1,
    wsProbeBusy: !1,
    wsError: !1,
    wsProbeMsg: "",
    probeAllBusy: !1,
    probeAllMode: "normal",
    probeAllMsg: "",
    activeEnvProvider: "claude",
    activeEnvBusy: !1,
    activeEnvMode: "normal",
    activeEnvSummary: rx.claude.masked,
    activeEnvMsg: "",
    contractsBusy: !1,
    contractsMode: "normal",
    contracts: PC,
    contractsMsg: "",
    projects: jm,
    selectedProjectId: jm[0].id,
    workflows: iD,
    editingWorkflowId: "wf-custom-review",
    wfNameDraft: "review-guard",
    wfStepsDraft: "구현, 보안 점검, 이중 리뷰",
    wfEditorOpen: l === 440 || l === 451 || l === 452 || l === 453,
    wfConflictBanner: l === 453,
    wfTabError: l === 453 ? "단계 이름을 확인하세요." : "",
    wfEngineOutdated: l === 439 || l === 440,
    wfEngineRunningJob: !1,
    wfEngineUpgradeFail: !1,
    wfEngineBusy: !1,
    wfSaveMode: "normal",
    wfBusy: !1,
    wfNotice: "",
    startDialogOpen: l === 436 || l === 437 || l === 439,
    startRefusalVisible: l === 437,
    startSelectedWorkflowId: "wf-custom-review",
    upcomingError: l === 205,
    upcomingBusy: !1,
    upcomingRuns: l === 205 ? [] : RC,
    botRoutinesError: l === 205,
    botRoutinesBusy: !1,
    botRoutines: l === 205 ? [] : ZC,
    inspectorOpen:
      _bp.get("botOpen") === "settings" ||
      (!_ro && (_bp.get("botConfirm") === "delete" || _bp.get("botConfirm") === "pause")) ||
      l === 579 ||
      l === 580 ||
      l === 581 ||
      l === 582 ||
      l === 583,
    botName: _bp.get("botName") || "한결 봇",
    botId:_bp.get("botId") || "nara-bot-1",
    botPreset:_bp.has("botPreset")?NaraBots.clampPreset(_bp.get("botPreset")):NaraBots.resolvePreset(null,0),
    botReadOnly: _ro,
    botPaused: _bp.get("botPaused") === "1",
    botApproval: _ap,
    botPauseConfirmOpen: !_ro && _bp.get("botConfirm") === "pause",
    botArchiveConfirmOpen: !_ro && _bp.get("botConfirm") === "delete",
    botArchived: !1,
    botArchiveFailSim: !1,
    botStatusMsg: "",
    routinesDisclosureOpen: l === 581 || l === 582 || l === 583,
    routinePanelOpen: l === 581 || l === 582 || l === 583,
    routineDraft: BC(),
    routineSayText: "",
    routineSayBusy: !1,
    routineSayMsg: "",
    routineSayError: "",
    routineFormError: "",
    routineSaving: !1,
    routineQueryCount: 1,
    selectedRoutineId: null,
    routines: rD,
    mobilePlatform: l === 192 ? "android" : "ios",
    quietHoursOn: !0,
    readAloudOn: !1,
    hosts: aD,
    activeHostId: { ios: "host-mbp", android: "host-mbp" },
    deleteHostTargetId: null,
    mobileDetailOpen: l === 192,
    mobileMsg: "",
  };
}
function xD({ line: l, network: nw }) {
  const [i, r] = React.useState(() => Qy(l)),
    c = React.useRef([]),
    botOpenerRef = React.useRef(null),
    restoreBotFocus = () => {
      const sel = botOpenerRef.current || "[data-testid=toggle-inspector-btn]";
      botOpenerRef.current = null;
      requestAnimationFrame(() =>
        (
          document.querySelector(sel) ||
          document.querySelector("[data-testid=toggle-inspector-btn]")
        )?.focus({ preventScroll: !0 }),
      );
    },
    _confirmOpen = i.botArchiveConfirmOpen || i.botPauseConfirmOpen;
  const u = (E, L = 180) => {
    const re = setTimeout(() => {
      E();
    }, L);
    c.current.push(re);
  };
  React.useEffect(
    () => (
      c.current.forEach(clearTimeout),
      (c.current = []),
      r(Qy(l)),
      () => {
        c.current.forEach(clearTimeout), (c.current = []);
      }
    ),
    [l],
  );
  React.useEffect(() => {
    if (!_confirmOpen) return;
    const tid = i.botArchiveConfirmOpen
      ? "[data-testid=action579-archive-cancel]"
      : "[data-testid=action579-pause-cancel]";
    const raf = requestAnimationFrame(() =>
      document.querySelector(tid)?.focus({ preventScroll: !0 }),
    );
    const onKey = (E) => {
      if (E.key === "Escape") {
        E.preventDefault();
        E.stopImmediatePropagation();
        d({ botArchiveConfirmOpen: !1, botPauseConfirmOpen: !1 });
        restoreBotFocus();
      }
    };
    window.addEventListener("keydown", onKey, !0);
    return () => {
      cancelAnimationFrame(raf);
      window.removeEventListener("keydown", onKey, !0);
    };
  }, [_confirmOpen, i.botArchiveConfirmOpen]);
  const d = (E) => r((L) => ({ ...L, ...(typeof E == "function" ? E(L) : E) })),
    h = React.useMemo(() => {
      const E = i.searchQuery.trim().toLowerCase();
      return E
        ? bu.filter((L) => `${L.title} ${L.desc} ${L.keywords}`.toLowerCase().includes(E))
        : bu;
    }, [i.searchQuery]),
    x = bu.find((E) => E.id === i.section) || bu[0],
    j = ud.find((E) => E.id === i.ownerCap) || ud[3],
    p = i.openSessions.filter((E) => E.permission !== i.ownerCap),
    y = p.filter((E) => {
      var re;
      const L = ((re = ud.find((pe) => pe.id === E.permission)) == null ? void 0 : re.rank) ?? 0;
      return j.rank > L;
    }),
    g = i.workflows.find((E) => E.id === i.editingWorkflowId) || i.workflows[0],
    S = React.useMemo(() => dD(i.routineDraft), [i.routineDraft]),
    v = i.hosts[i.mobilePlatform] || [],
    k = v.find((E) => E.id === i.activeHostId[i.mobilePlatform]) || v[0],
    A = 120,
    z = i.customStyleDraft.length,
    w = z > A,
    N =
      i.customStyleSaving ||
      !i.customStyleDraft.trim() ||
      w ||
      (i.customStyleDraft === i.savedCustomStyle && i.responsePreset === "custom"),
    T = Fy(i.globalCompactInput, 1, 100),
    D = Fy(i.idleCompactMinInput, 40, 90),
    Z = (E) => {
      d((L) => ({
        section: E,
        routeView: null,
        mobileListOpen: !1,
        hasHistory: L.section !== E || L.hasHistory,
      }));
    },
    H = (E) => {
      const L = i.workflows.find((re) => re.id === E) || i.workflows[0];
      L &&
        d({
          editingWorkflowId: L.id,
          wfNameDraft: L.name,
          wfStepsDraft: L.steps.join(", "),
          wfEditorOpen: !0,
          wfConflictBanner: !1,
          wfTabError: "",
          wfNotice: "",
        });
    },
    U = (E) => {
      i.wfEngineBusy ||
        (d({ wfEngineBusy: !0, wfNotice: "" }),
        u(() => {
          i.wfEngineUpgradeFail
            ? d({ wfEngineBusy: !1, wfNotice: "프로젝트 엔진 업데이트 실패" })
            : d({
                wfEngineBusy: !1,
                wfEngineOutdated: !1,
                startRefusalVisible: E === "start" ? !1 : i.startRefusalVisible,
                wfNotice: "프로젝트 엔진 업데이트가 완료되었습니다.",
              });
        }, 200));
    },
    W = () => {
      if (!g || g.builtin || i.wfBusy) return;
      const E = i.wfNameDraft.trim();
      if (!E || !/^[a-z0-9가-힣-]+$/i.test(E)) {
        d({
          wfNotice: "작업 흐름 저장 실패",
          wfTabError: "이름은 한글·영문·숫자·하이픈만 사용할 수 있습니다.",
        });
        return;
      }
      d({ wfBusy: !0, wfNotice: "", wfTabError: "" }),
        u(() => {
          if (i.wfSaveMode === "conflict") {
            d({
              wfBusy: !1,
              wfConflictBanner: !0,
              wfNotice: "다른 창에서 먼저 저장되어 409 충돌이 발생했습니다.",
            });
            return;
          }
          const L = i.wfStepsDraft
            .split(",")
            .map((re) => re.trim())
            .filter(Boolean);
          d((re) => ({
            wfBusy: !1,
            wfConflictBanner: !1,
            wfTabError: "",
            wfNotice: "작업 흐름을 저장했습니다.",
            workflows: re.workflows.map((pe) =>
              pe.id === g.id ? { ...pe, name: E, steps: L.length > 0 ? L : ["작업", "완료"] } : pe,
            ),
          }));
        }, 180);
    },
    q = () => {
      !g ||
        g.builtin ||
        i.wfBusy ||
        (d({ wfBusy: !0, wfNotice: "" }),
        u(() => {
          d((E) => {
            const L = E.workflows.filter((pe) => pe.id !== g.id),
              re = L.find((pe) => pe.builtin) || L[0];
            return {
              wfBusy: !1,
              workflows: L,
              editingWorkflowId: re ? re.id : "",
              wfNameDraft: re ? re.name : "",
              wfStepsDraft: re ? re.steps.join(", ") : "",
              wfConflictBanner: !1,
              wfTabError: "",
              wfNotice: "작업 흐름을 삭제하고 첫 내장 흐름을 열었습니다.",
            };
          });
        }, 180));
    },
    oe = () => {
      !g ||
        i.wfBusy ||
        d({
          wfNameDraft: g.name,
          wfStepsDraft: g.steps.join(", "),
          wfConflictBanner: !1,
          wfTabError: "",
          wfNotice: "저장된 흐름 내용을 다시 불러왔습니다.",
        });
    },
    rtLock = i.botReadOnly || Boolean(nw && nw.blocked),
    rtFmt = (E) =>
      E.mode === "daily"
        ? `매일 ${E.time}`
        : E.mode === "weekday"
          ? `평일 ${E.time}`
          : E.mode === "monthly"
            ? `매월 ${E.dayOfMonth || 1}일 ${E.time}`
            : E.mode === "interval"
              ? `매 ${E.intervalValue}${E.intervalUnit === "minutes" ? "분" : "시간"}`
              : E.cron,
    J = () => {
      !i.routineSayText.trim() ||
        i.routineSayBusy ||
        rtLock ||
        (d({ routineSayBusy: !0, routineSayMsg: "", routineSayError: "" }),
        u(() => {
          const E = uD(i.routineSayText);
          if (!E) {
            d({
              routineSayBusy: !1,
              routineSayError:
                "문장에서 반복 주기를 읽지 못했어요. 예: 매일 오전 9시 30분 점검, 매월 15일 오전 9시 정산",
            });
            return;
          }
          if (E.ambiguous) {
            d((L) => ({
              routineSayBusy: !1,
              routineSayMsg: "",
              routineSayError:
                "시각 표현이 모호해요. ‘자정’, ‘정오’ 또는 ‘00:00’처럼 정확히 적어 주세요.",
              routineDraft: { ...L.routineDraft, time: "" },
            }));
            return;
          }
          d((L) => ({
            routineSayBusy: !1,
            routineSayError: "",
            routineSayMsg: "아래 칸을 채웠어요. 확인한 뒤 추가하세요.",
            routineDraft: {
              ...L.routineDraft,
              title: E.title,
              mode: E.mode,
              time: E.time || L.routineDraft.time,
              dayOfMonth: E.dayOfMonth || L.routineDraft.dayOfMonth || "1",
              cron: E.cron || L.routineDraft.cron,
              intervalValue: E.intervalValue
                ? String(E.intervalValue)
                : L.routineDraft.intervalValue,
              intervalUnit: E.intervalUnit || L.routineDraft.intervalUnit,
              prompt: E.prompt,
            },
          }));
        }, 160));
    },
    se = () => {
      if (rtLock || i.routineSaving) return;
      const E = i.routineDraft.title.trim();
      if (!E) {
        d({ routineFormError: "스케줄 이름을 입력해 주세요." });
        return;
      }
      if (
        (i.routineDraft.mode === "daily" ||
          i.routineDraft.mode === "weekday" ||
          i.routineDraft.mode === "monthly") &&
        !/^([01]?\d|2[0-3]):([0-5]\d)$/.test(String(i.routineDraft.time || "").trim())
      ) {
        d({ routineFormError: "실행 시각을 HH:MM 형식(00:00~23:59)으로 입력해 주세요." });
        return;
      }
      if (i.routineDraft.mode === "monthly") {
        const rawDm = String(i.routineDraft.dayOfMonth ?? "").trim(),
          dm = Number(rawDm);
        if (!/^\d+$/.test(rawDm) || !Number.isInteger(dm) || dm < 1 || dm > 31) {
          d({ routineFormError: "매월 일자는 1~31 사이로 입력해 주세요." });
          return;
        }
      }
      if (!naraZoneValid(i.routineDraft.timezone)) {
        d({ routineFormError: "알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요." });
        return;
      }
      if (i.routineDraft.mode === "cron" && S.error) {
        d({ routineFormError: "표현식을 확인해 주세요" });
        return;
      }
      d({ routineSaving: !0, routineFormError: "" }),
        u(() => {
          var pe;
          const L = i.routineDraft,
            re = {
              id: L.id || `rt-${Date.now()}`,
              botName: L.botName || defaultBots[0][0],
              title: E,
              mode: L.mode,
              time: L.time,
              dayOfMonth: Math.min(31, Math.max(1, Math.floor(Number(L.dayOfMonth) || 1))),
              intervalValue: Math.max(1, Number(L.intervalValue) || 1),
              intervalUnit: L.intervalUnit,
              cron: L.cron,
              timezone: L.timezone,
              timezoneRule: L.id ? (L.timezoneRule === "local" ? "local" : "legacy") : "local",
              prompt: L.prompt.trim(),
              status:
                (L.id &&
                  ((pe = i.routines.find((Be) => Be.id === L.id)) == null ? void 0 : pe.status)) ||
                "paused",
            };
          d((Be) => ({
            routineSaving: !1,
            routinePanelOpen: !1,
            routineSayText: "",
            routineSayMsg: "",
            routineSayError: "",
            routineQueryCount: Be.routineQueryCount + 1,
            selectedRoutineId: L.id ? Be.selectedRoutineId : null,
            routines: L.id
              ? Be.routines.map((Ke) => (Ke.id === L.id ? re : Ke))
              : [...Be.routines, re],
            botStatusMsg: L.id
              ? `"${E}" 스케줄을 저장했습니다.`
              : `"${E}" 스케줄을 멈춤 상태로 추가했습니다. 목록을 다시 조회한 뒤 상세에서 켤 수 있어요.`,
          }));
        }, 160);
    },
    X = () =>
      i.routeView === "agents"
        ? e.jsxs("div", {
            className: "unit",
            style: Zl,
            children: [
              e.jsxs("div", {
                style: ns,
                children: [
                  e.jsx("h3", { children: "프로바이더별 개발 설정" }),
                  e.jsx("span", { style: fa("good"), children: "/agents" }),
                ],
              }),
              e.jsx("p", {
                children: e.jsx("small", {
                  children: "연결된 모델 프로바이더의 작업 공간 기본값을 관리합니다.",
                }),
              }),
              e.jsxs("div", {
                style: Cl,
                children: [
                  e.jsxs("div", {
                    style: ns,
                    children: [
                      e.jsx("span", { children: "Claude" }),
                      e.jsx("span", { children: "기본 · 병렬 리뷰" }),
                    ],
                  }),
                  e.jsxs("div", {
                    style: ns,
                    children: [
                      e.jsx("span", { children: "Codex" }),
                      e.jsx("span", { children: "빠른 패치 · 테스트 검증" }),
                    ],
                  }),
                  e.jsxs("div", {
                    style: ns,
                    children: [
                      e.jsx("span", { children: "Gemini" }),
                      e.jsx("span", { children: "설계 분석 · 요약" }),
                    ],
                  }),
                ],
              }),
              e.jsx("div", {
                className: "bar",
                style: gn,
                children: e.jsx(NaraControls.Button, {
                  type: "button",
                  style: rs,
                  onClick: () => d({ routeView: null }),
                  children: "설정으로 돌아가기",
                }),
              }),
            ],
          })
        : i.routeView === "returned"
          ? e.jsxs("div", {
              className: "unit",
              style: Zl,
              children: [
                e.jsxs("div", {
                  style: ns,
                  children: [
                    e.jsx("h3", {
                      children: i.hasHistory ? "직전 화면으로 복귀됨" : "대화 화면 (/)",
                    }),
                    e.jsx("span", {
                      style: fa("neutral"),
                      children: i.hasHistory ? "이전 이력" : "/",
                    }),
                  ],
                }),
                e.jsx("p", {
                  children: e.jsx("small", { children: "설정을 닫고 돌아온 화면입니다." }),
                }),
                e.jsx("div", {
                  className: "bar",
                  style: gn,
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    style: Mi,
                    onClick: () => d({ routeView: null }),
                    children: "설정 다시 열기",
                  }),
                }),
              ],
            })
          : null,
    F = () =>
      e.jsxs("div", {
        style: { display: "flex", flexDirection: "column", gap: 14, minWidth: 0 },
        children: [
          e.jsxs("div", {
            className: "unit",
            style: Zl,
            id: "compaction-settings",
            children: [
              e.jsxs("div", {
                style: ns,
                children: [
                  e.jsx("h3", { children: "에이전트 세션 · 압축" }),
                  e.jsx("span", {
                    style: fa(i.globalCompactThreshold === null ? "neutral" : "good"),
                    children:
                      i.globalCompactThreshold === null
                        ? "프로바이더 기본값"
                        : `${i.globalCompactThreshold}%`,
                  }),
                ],
              }),
              e.jsx("p", {
                children: e.jsx("small", {
                  children:
                    "전역 자동 압축 임계값(1–100%)을 정하거나 비워서 프로바이더 기본 정책에 맡깁니다.",
                }),
              }),
              e.jsxs("div", {
                className: "bar",
                style: { ...gn, alignItems: "flex-end" },
                children: [
                  e.jsxs(NaraControls.Label, {
                    style: { ...Jl, flex: "1 1 130px" },
                    children: [
                      "전역 자동 압축 임계값 (%)",
                      e.jsx(NaraControls.Input, {
                        type: "text",
                        inputMode: "numeric",
                        "data-testid": "global-compaction-input",
                        style: Kl,
                        value: i.globalCompactInput,
                        onChange: (E) => d({ globalCompactInput: E.target.value }),
                        placeholder: "1–100",
                      }),
                    ],
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    style: Mi,
                    "data-testid": "global-compaction-apply",
                    disabled: !T,
                    onClick: () =>
                      d({ globalCompactThreshold: Number(i.globalCompactInput.trim()) }),
                    children: "저장",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    style: rs,
                    "data-testid": "global-compaction-clear",
                    disabled: i.globalCompactThreshold === null,
                    onClick: () => d({ globalCompactThreshold: null, globalCompactInput: "" }),
                    children: "비우기",
                  }),
                ],
              }),
              e.jsxs("div", {
                style: Cl,
                children: [
                  e.jsxs("div", {
                    style: ns,
                    children: [
                      e.jsx("span", { children: "쉬는 대화 미리 압축" }),
                      e.jsx(ToggleSwitch, { label: "쉬는 대화 미리 압축", on: i.idleCompactOn, "data-testid": "idle-compaction-switch", update: on => d(() => ({ idleCompactOn: on })) }),
                    ],
                  }),
                  e.jsx("p", {
                    children: e.jsx("small", {
                      children: i.idleCompactOn
                        ? "켜짐 · 설정 즉시 저장됨"
                        : "꺼짐 · 설정 즉시 저장됨",
                    }),
                  }),
                  i.idleCompactOn &&
                    e.jsxs("div", {
                      className: "bar",
                      style: { ...gn, alignItems: "flex-end" },
                      children: [
                        e.jsxs(NaraControls.Label, {
                          style: { ...Jl, flex: "1 1 140px" },
                          children: [
                            "최소 사용량 (%)",
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              inputMode: "numeric",
                              "data-testid": "idle-compaction-min-input",
                              style: Kl,
                              value: i.idleCompactMinInput,
                              onChange: (E) => d({ idleCompactMinInput: E.target.value }),
                              placeholder: "40–90",
                            }),
                          ],
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          style: Mi,
                          "data-testid": "idle-compaction-min-apply",
                          disabled: !D,
                          onClick: () =>
                            d({ idleCompactMin: Number(i.idleCompactMinInput.trim()) }),
                          children: "저장",
                        }),
                        e.jsxs("span", {
                          style: Pi,
                          children: ["저장된 값: ", i.idleCompactMin, "%"],
                        }),
                      ],
                    }),
                ],
              }),
              e.jsxs("div", {
                style: Cl,
                children: [
                  e.jsxs("div", {
                    style: ns,
                    children: [
                      e.jsx("strong", { children: "이 대화의 문맥" }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        style: rs,
                        "data-testid": "open-compaction-settings",
                        onClick: () => {
                          Z("general"),
                            d({
                              sessionCompactStatus: "에이전트 세션의 압축 칸으로 이동했습니다.",
                            });
                        },
                        children: "압축 설정 열기",
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    style: ns,
                    children: [
                      e.jsx("span", { style: Pi, children: "적용 압축 기준" }),
                      e.jsx("span", {
                        children:
                          i.globalCompactThreshold === null
                            ? "프로바이더 기본값"
                            : `${i.globalCompactThreshold}%`,
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: gn,
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        style: rs,
                        onClick: () => d((E) => ({ sessionOverrideOpen: !E.sessionOverrideOpen })),
                        children: "이 대화만 다르게",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        style: Mi,
                        "data-testid": "compact-now",
                        disabled: i.sessionCompactBlocked || i.sessionCompactBusy,
                        onClick: () => d({ sessionCompactConfirm: !0, sessionCompactStatus: "" }),
                        children: i.sessionCompactBusy ? "압축 요청 중…" : "지금 압축",
                      }),
                    ],
                  }),
                  i.sessionCompactBlocked &&
                    e.jsx("p", {
                      children: e.jsx("small", {
                        style: { color: "var(--amb)" },
                        children: "실행 중인 도구가 있어 지금은 압축할 수 없습니다.",
                      }),
                    }),
                  i.sessionOverrideOpen &&
                    e.jsxs(NaraControls.Label, {
                      style: Jl,
                      children: [
                        "이 대화 전용 기준 (%)",
                        e.jsx(NaraControls.Input, {
                          type: "text",
                          style: Kl,
                          value: i.sessionOverrideValue,
                          onChange: (E) => d({ sessionOverrideValue: E.target.value }),
                        }),
                      ],
                    }),
                  i.sessionCompactConfirm &&
                    e.jsxs(NaraControls.DialogPanel, {
                      role: "dialog",
                      "aria-label": "압축 확인",
                      style: ql("warn"),
                      children: [
                        e.jsx("p", {
                          style: { marginBottom: 8 },
                          children: "이 대화의 문맥을 압축할까요?",
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          style: gn,
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              style: rs,
                              onClick: () => d({ sessionCompactConfirm: !1 }),
                              children: "취소",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              style: Mi,
                              onClick: () => {
                                d({
                                  sessionCompactConfirm: !1,
                                  sessionCompactBusy: !0,
                                  sessionCompactStatus: "",
                                }),
                                  u(() => {
                                    d({
                                      sessionCompactBusy: !1,
                                      sessionCompactStatus: "문맥 압축 요청을 보냈습니다.",
                                    });
                                  }, 350);
                              },
                              children: "지금 압축",
                            }),
                          ],
                        }),
                      ],
                    }),
                  i.sessionCompactStatus &&
                    e.jsx("p", { children: e.jsx("small", { children: i.sessionCompactStatus }) }),
                ],
              }),
            ],
          }),
          e.jsxs("div", {
            className: "unit",
            style: Zl,
            children: [
              e.jsx("h3", { children: "백그라운드 · 업데이트" }),
              !i.updateEditHere
                ? e.jsxs(e.Fragment, {
                    children: [
                      e.jsxs("div", {
                        className: "pair",
                        style: ns,
                        children: [
                          e.jsx("span", { children: "업데이트 확인 방식" }),
                          e.jsx("b", {
                            children:
                              i.updateMode === "off"
                                ? "끄기"
                                : i.updateMode === "notify"
                                  ? "알림 받기"
                                  : "버전 확인",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            style: rs,
                            onClick: () => d({ updateEditHere: !0 }),
                            children: "업데이트 화면에서 변경",
                          }),
                        ],
                      }),
                      e.jsx("p", {
                        children: e.jsx("small", {
                          children: "업데이트 화면 한 곳에서만 바꿀 수 있어요.",
                        }),
                      }),
                    ],
                  })
                : e.jsxs(e.Fragment, {
                    children: [
                      e.jsxs("div", {
                        className: "pair",
                        style: ns,
                        children: [
                          e.jsxs(NaraControls.Label, {
                            style: { ...Jl, flex: "1 1 180px" },
                            children: [
                              "업데이트 확인 방식",
                              e.jsxs(NaraControls.Select, {
                                "data-testid": "update-mode",
                                style: Kl,
                                value: i.updateMode === "check" ? "auto" : i.updateMode,
                                onChange: (E) => d({ updateMode: E.target.value }),
                                children: [
                                  e.jsx(NaraControls.Option, { value: "off", children: "끄기" }),
                                  e.jsx(NaraControls.Option, { value: "notify", children: "알림 받기" }),
                                  e.jsx(NaraControls.Option, { value: "auto", children: "버전 확인" }),
                                ],
                              }),
                            ],
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            style: rs,
                            onClick: () => d({ updateEditHere: !1 }),
                            children: "돌아가기",
                          }),
                        ],
                      }),
                      e.jsx("p", {
                        children: e.jsx("small", {
                          children:
                            i.updateMode === "off"
                              ? "새 버전을 자동으로 확인하지 않아요. 위 버튼으로 직접 확인할 수 있어요."
                              : i.updateMode === "notify"
                                ? "새 버전이 확인되면 설정 옆에 점 하나로 알려요. 자동으로 설치하지 않아요."
                                : "주기적으로 새 버전을 확인해요. 설치는 직접 시작해요.",
                        }),
                      }),
                    ],
                  }),
            ],
          }),
          e.jsxs("div", {
            className: "unit",
            style: Zl,
            children: [
              e.jsx("h3", { children: "응답 스타일" }),
              e.jsx(SegmentControl, {
                label: "응답 스타일",
                variant: "solid",
                active: i.responsePreset,
                set: responsePreset => d({ responsePreset, customStyleMsg: "" }),
                choices: [
                  { value: "concise", text: "간결" },
                  { value: "friendly", text: "친근" },
                  { value: "custom", text: "직접 입력" },
                ],
              }),
              i.responsePreset === "custom" &&
                e.jsxs("div", {
                  style: Cl,
                  children: [
                    e.jsxs(NaraControls.Label, {
                      style: Jl,
                      children: [
                        "직접 입력 말투",
                        e.jsx(NaraControls.Multiline, {
                          rows: 3,
                          "data-testid": "response-style-custom-textarea",
                          style: { ...Kl, resize: "vertical" },
                          value: i.customStyleDraft,
                          onChange: (E) =>
                            d({ customStyleDraft: E.target.value, customStyleMsg: "" }),
                          placeholder: "원하는 응답 말투를 입력하세요.",
                        }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "pair",
                      style: ns,
                      children: [
                        e.jsx("span", {
                          style: { fontSize: 12, color: w ? "var(--red)" : "var(--fg3)" },
                          children: w ? `초과 ${z}/${A}자` : `${z}/${A}자`,
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          style: Mi,
                          "data-testid": "response-style-save-button",
                          disabled: N,
                          onClick: () => {
                            d({ customStyleSaving: !0, customStyleMsg: "" }),
                              u(() => {
                                d({
                                  customStyleSaving: !1,
                                  savedCustomStyle: i.customStyleDraft,
                                  customStyleMsg: "직접 입력 말투를 적용했습니다.",
                                });
                              }, 260);
                          },
                          children: i.customStyleSaving ? "저장 중..." : "말투 적용",
                        }),
                      ],
                    }),
                    i.customStyleMsg &&
                      e.jsx("p", { children: e.jsx("small", { children: i.customStyleMsg }) }),
                  ],
                }),
              e.jsxs("div", {
                style: Cl,
                children: [
                  e.jsxs("div", {
                    style: ns,
                    children: [
                      e.jsx("strong", { children: "개인 말투 제안" }),
                      e.jsx("span", {
                        style: fa(i.suggestionOptOut ? "neutral" : "good"),
                        children: i.suggestionOptOut ? "수신 거부" : "수신 중",
                      }),
                    ],
                  }),
                  i.suggestionOptOut
                    ? e.jsxs("div", {
                        style: { display: "flex", flexDirection: "column", gap: 8 },
                        children: [
                          e.jsx("p", {
                            children: e.jsx("small", {
                              children:
                                "제안 알림이 꺼져 있습니다. 다시 켜면 새 초안 기준 제안을 받습니다.",
                            }),
                          }),
                          e.jsx("div", {
                            className: "bar",
                            style: gn,
                            children: e.jsx(NaraControls.Button, {
                              type: "button",
                              style: rs,
                              "data-testid": "personal-suggestions-opt-in",
                              disabled: i.suggestionBusy,
                              onClick: () => {
                                d({ suggestionBusy: !0, suggestionMsg: "" }),
                                  u(() => {
                                    i.suggestionFailSim
                                      ? d({
                                          suggestionBusy: !1,
                                          suggestionMsg:
                                            "제안 다시 받기 실패: 잠시 후 다시 시도하세요.",
                                        })
                                      : d({
                                          suggestionBusy: !1,
                                          suggestionOptOut: !1,
                                          suggestionMsg:
                                            "서버 설정이 제안 수신 중으로 바뀌었습니다.",
                                        });
                                  }, 220);
                              },
                              children: i.suggestionBusy ? "처리 중..." : "다시 받기",
                            }),
                          }),
                        ],
                      })
                    : i.suggestionCardVisible
                      ? e.jsxs("div", {
                          style: ql("neutral"),
                          children: [
                            e.jsx("p", {
                              style: { marginBottom: 8 },
                              children: "최근 초안에서 “결론 먼저, 짧은 문장” 패턴을 찾았습니다.",
                            }),
                            e.jsxs("div", {
                              className: "bar",
                              style: gn,
                              children: [
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  style: rs,
                                  "data-testid": "personal-suggestion-dismiss",
                                  disabled: i.suggestionBusy,
                                  onClick: () => {
                                    d({ suggestionBusy: !0, suggestionMsg: "" }),
                                      u(() => {
                                        d({
                                          suggestionBusy: !1,
                                          suggestionCardVisible: !1,
                                          suggestionMsg: i.suggestionExpiredSim
                                            ? "이 제안은 기한이 지났습니다."
                                            : "제안 카드를 닫았습니다.",
                                        });
                                      }, 220);
                                  },
                                  children: "닫기",
                                }),
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  style: rs,
                                  "data-testid": "personal-suggestion-opt-out",
                                  disabled: i.suggestionBusy,
                                  onClick: () => {
                                    d({ suggestionBusy: !0, suggestionMsg: "" }),
                                      u(() => {
                                        d({
                                          suggestionBusy: !1,
                                          suggestionCardVisible: !1,
                                          suggestionOptOut: !0,
                                          suggestionMsg: i.suggestionExpiredSim
                                            ? "이 제안은 기한이 지났습니다."
                                            : "말투 제안을 그만 받도록 설정했습니다.",
                                        });
                                      }, 220);
                                  },
                                  children: "그만 받기",
                                }),
                              ],
                            }),
                          ],
                        })
                      : e.jsxs("div", {
                          className: "bar",
                          style: gn,
                          children: [
                            e.jsx("p", {
                              children: e.jsx("small", {
                                children: "현재 표시할 제안 카드가 없습니다.",
                              }),
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              style: rs,
                              onClick: () => d({ suggestionCardVisible: !0, suggestionMsg: "" }),
                              children: "제안 카드 보기",
                            }),
                          ],
                        }),
                  i.suggestionMsg &&
                    e.jsx("p", {
                      role: "status",
                      children: e.jsx("small", { children: i.suggestionMsg }),
                    }),
                ],
              }),
            ],
          }),
          e.jsxs(NaraControls.Form, {
            className: "unit",
            style: Zl,
            onSubmit: (E) => {
              E.preventDefault(),
                !(i.naraFormOffline || i.naraFormSaving) &&
                  (d({ naraFormSaving: !0, naraFormMsg: "" }),
                  u(() => {
                    d((L) => ({
                      naraFormSaving: !1,
                      naraFormSavedCount: L.naraFormSavedCount + 1,
                      naraFormMsg: `저장 완료 (${L.naraFormSavedCount + 1}회)`,
                    }));
                  }, 280));
            },
            children: [
              e.jsxs("div", {
                style: ns,
                children: [
                  e.jsx("h3", { children: "Nara 설정 양식 (단독)" }),
                  e.jsx("span", {
                    style: fa(i.naraFormOffline ? "warn" : "neutral"),
                    children: i.naraFormOffline ? "오프라인" : "저장 가능",
                  }),
                ],
              }),
              e.jsxs("div", {
                className: "bar",
                style: gn,
                children: [
                  e.jsxs(NaraControls.Label, {
                    style: { ...Jl, flex: "1 1 160px" },
                    children: [
                      "작업실 이름",
                      e.jsx(NaraControls.Input, {
                        type: "text",
                        style: Kl,
                        value: i.naraFormName,
                        onChange: (E) => d({ naraFormName: E.target.value }),
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: { ...Jl, flex: "1 1 120px" },
                    children: [
                      "기본 언어",
                      e.jsxs(NaraControls.Select, {
                        style: Kl,
                        value: i.naraFormLang,
                        onChange: (E) => d({ naraFormLang: E.target.value }),
                        children: [
                          e.jsx(NaraControls.Option, { value: "한국어", children: "한국어" }),
                          e.jsx(NaraControls.Option, { value: "English", children: "English" }),
                        ],
                      }),
                    ],
                  }),
                ],
              }),
              e.jsxs("div", {
                className: "bar",
                style: gn,
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "submit",
                    className: "primary",
                    style: Mi,
                    "data-testid": "nara-form-save",
                    disabled: i.naraFormOffline || i.naraFormSaving,
                    children: i.naraFormSaving ? "저장 중..." : "저장",
                  }),
                  i.naraFormMsg && e.jsx("span", { style: Pi, children: i.naraFormMsg }),
                ],
              }),
            ],
          }),
        ],
      }),
    de = () =>
      e.jsxs("div", {
        className: "unit",
        style: Zl,
        children: [
          e.jsxs("div", {
            style: ns,
            children: [
              e.jsx("h3", { children: "사용량·예산" }),
              e.jsx("span", { style: fa("neutral"), children: "/settings/usage" }),
            ],
          }),
          i.hasQuotaInfo
            ? e.jsxs("div", {
                style: Cl,
                children: [
                  e.jsxs("div", {
                    className: "pair",
                    style: ns,
                    children: [
                      e.jsx("span", { children: "이번 달 잔여 한도" }),
                      e.jsx("strong", { children: "68%" }),
                    ],
                  }),
                  e.jsx("div", {
                    role: "progressbar",
                    "aria-valuenow": 68,
                    "aria-valuemin": 0,
                    "aria-valuemax": 100,
                    style: {
                      height: 6,
                      borderRadius: 4,
                      background: "var(--s3)",
                      overflow: "hidden",
                    },
                    children: e.jsx("div", {
                      style: { width: "68%", height: "100%", background: "var(--blue)" },
                    }),
                  }),
                ],
              })
            : e.jsx("div", {
                style: ql("neutral"),
                children: e.jsxs("div", {
                  className: "pair",
                  style: ns,
                  children: [
                    e.jsx("strong", { children: "한도 정보 미제공" }),
                    e.jsx("span", {
                      style: Pi,
                      children: "현재 계정은 잔여 한도를 제공하지 않습니다.",
                    }),
                  ],
                }),
              }),
        ],
      }),
    B = () =>
      e.jsxs("div", {
        style: { display: "flex", flexDirection: "column", gap: 14, minWidth: 0 },
        children: [
          e.jsxs("div", {
            className: "unit",
            style: Zl,
            children: [
              e.jsxs("div", {
                style: ns,
                children: [
                  e.jsx("h3", { children: "단축키 OS 미리보기" }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    style: rs,
                    onClick: () => d({ shortcutsDialogOpen: !0 }),
                    children: "단축키 창 열기",
                  }),
                ],
              }),
              e.jsxs("div", {
                className: "bar",
                style: gn,
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "shortcuts-os-mac",
                    "aria-pressed": i.previewOs === "mac",
                    style: {
                      ...rs,
                      background: i.previewOs === "mac" ? "var(--solid)" : "var(--s2)",
                      color: i.previewOs === "mac" ? "var(--ink)" : "var(--fg)",
                    },
                    onClick: () => d({ previewOs: "mac" }),
                    children: "Mac",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "shortcuts-os-other",
                    "aria-pressed": i.previewOs === "other",
                    style: {
                      ...rs,
                      background: i.previewOs === "other" ? "var(--solid)" : "var(--s2)",
                      color: i.previewOs === "other" ? "var(--ink)" : "var(--fg)",
                    },
                    onClick: () => d({ previewOs: "other" }),
                    children: "다른 OS",
                  }),
                  e.jsxs(NaraControls.Button, {
                    type: "button",
                    style: rs,
                    onClick: () =>
                      d((E) => ({ shortcutFontSize: E.shortcutFontSize === 16 ? 20 : 16 })),
                    children: ["글자 ", i.shortcutFontSize, "px"],
                  }),
                ],
              }),
              i.previewOs !== i.detectedOs &&
                e.jsx("div", {
                  style: ql("warn"),
                  children:
                    "미리보기 안내: 현재 기기(Mac)와 다른 OS 키 표시를 보고 있습니다. 실제 단축키는 바뀌지 않습니다.",
                }),
              e.jsx("div", {
                style: Cl,
                children: Wy.map((E) =>
                  e.jsxs(
                    "div",
                    {
                      className: "pair",
                      style: { ...ns, fontSize: i.shortcutFontSize },
                      children: [
                        e.jsx("span", { children: E.label }),
                        e.jsx("kbd", {
                          style: {
                            background: "var(--s2)",
                            padding: "2px 8px",
                            borderRadius: 6,
                            fontSize: i.shortcutFontSize - 2,
                          },
                          children: i.previewOs === "mac" ? E.mac : E.other,
                        }),
                      ],
                    },
                    E.id,
                  ),
                ),
              }),
            ],
          }),
          i.shortcutsDialogOpen &&
            e.jsxs(NaraControls.DialogPanel, {
              className: "unit",
              role: "dialog",
              "aria-modal": "true",
              "aria-label": "키보드 단축키",
              style: { ...Zl, border: "1px solid var(--edge)", fontSize: i.shortcutFontSize },
              children: [
                e.jsxs("div", {
                  style: ns,
                  children: [
                    e.jsx("h3", { children: "키보드 단축키" }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "shortcuts-dialog-close-btn",
                      "aria-label": "단축키 모달 닫기",
                      style: {
                        width: "var(--control-hit, var(--sz-touch-ios))",
                        height: "var(--control-hit, var(--sz-touch-ios))",
                        minWidth: "var(--control-hit, var(--sz-touch-ios))",
                        minHeight: "var(--control-hit, var(--sz-touch-ios))",
                        padding: 0,
                        display: "grid",
                        placeItems: "center",
                        borderRadius: 10,
                        fontSize: i.shortcutFontSize,
                      },
                      onClick: () => d({ shortcutsDialogOpen: !1 }),
                      children: "×",
                    }),
                  ],
                }),
                Wy.map((E) =>
                  e.jsxs(
                    "div",
                    {
                      className: "pair",
                      style: ns,
                      children: [
                        e.jsx("span", { children: E.label }),
                        e.jsx("kbd", {
                          style: { background: "var(--s2)", padding: "2px 8px", borderRadius: 6 },
                          children: i.previewOs === "mac" ? E.mac : E.other,
                        }),
                      ],
                    },
                    E.id,
                  ),
                ),
              ],
            }),
        ],
      }),
    Y = () =>
      e.jsx("div", {
        style: { display: "flex", flexDirection: "column", gap: 14, minWidth: 0 },
        children: e.jsxs("div", {
          className: "unit",
          style: Zl,
          children: [
            e.jsxs("div", {
              style: ns,
              children: [
                e.jsx("h3", { children: "권한 상한" }),
                e.jsxs("span", {
                  style: fa(i.ownerCap === "full" ? "warn" : "good"),
                  children: ["상한: ", j.label],
                }),
              ],
            }),
            e.jsx("div", {
              className: "bar",
              style: gn,
              "data-testid": "owner-cap-cards",
              children: ud.map((E) =>
                e.jsx(
                  NaraControls.Button,
                  {
                    type: "button",
                    "aria-pressed": i.ownerCap === E.id,
                    style: {
                      ...rs,
                      background: i.ownerCap === E.id ? "var(--solid)" : "var(--s2)",
                      color: i.ownerCap === E.id ? "var(--ink)" : "var(--fg)",
                    },
                    onClick: () => d({ ownerCap: E.id, bulkConfirmOpen: !1, ownerCapMsg: "" }),
                    children: E.label,
                  },
                  E.id,
                ),
              ),
            }),
            i.ownerCap === "full" &&
              e.jsx("div", {
                "data-testid": "owner-cap-warning",
                style: ql("warn"),
                children:
                  "주의: 상한이 “전체 허용”으로 열려 있습니다. 모든 도구 실행이 확인 없이 진행될 수 있습니다.",
              }),
            e.jsxs("div", {
              style: Cl,
              children: [
                e.jsxs("div", {
                  className: "pair",
                  style: ns,
                  children: [
                    e.jsx("span", { style: Pi, children: "다음 답변의 프로바이더 실행 인자" }),
                    e.jsx("code", { style: { fontSize: 12, color: "var(--fg)" }, children: j.arg }),
                  ],
                }),
                e.jsx("p", {
                  children: e.jsx("small", {
                    children:
                      "코딩 작업도 상한을 넘겨 시작하지 않습니다. 읽기 전용은 코딩 작업에서 먼저 묻기와 같습니다.",
                  }),
                }),
              ],
            }),
            e.jsx("div", {
              "data-testid": "autonomy-cards",
              style: {
                display: "grid",
                gridTemplateColumns: "repeat(auto-fit, minmax(150px, 1fr))",
                gap: 8,
              },
              children: ud.map((E) => {
                const L = E.rank > j.rank;
                return e.jsxs(
                  "div",
                  {
                    style: Cl,
                    children: [
                      e.jsxs("div", {
                        style: ns,
                        children: [
                          e.jsx("strong", { children: E.label }),
                          L && e.jsx("span", { style: fa("warn"), children: "제한됨" }),
                        ],
                      }),
                      e.jsx("p", { children: e.jsx("small", { children: E.desc }) }),
                      L &&
                        e.jsxs("p", {
                          style: { fontSize: 12, color: "var(--amb)" },
                          children: ["실행할 때 ", j.label, " 권한으로 낮춰요."],
                        }),
                    ],
                  },
                  E.id,
                );
              }),
            }),
            p.length > 0 &&
              e.jsxs("div", {
                "data-testid": "settings-open-sessions",
                style: Cl,
                children: [
                  e.jsxs("div", {
                    style: ns,
                    children: [
                      e.jsxs("strong", { children: ["상한과 다른 열린 대화 ", p.length, "개"] }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        style: rs,
                        onClick: () => d({ bulkConfirmOpen: !0 }),
                        children: "모두 바꾸기",
                      }),
                    ],
                  }),
                  p.map((E) => {
                    var L;
                    return e.jsxs(
                      "div",
                      {
                        className: "pair",
                        style: ns,
                        children: [
                          e.jsx("span", { children: E.title }),
                          e.jsx("span", {
                            style: Pi,
                            children:
                              (L = ud.find((re) => re.id === E.permission)) == null
                                ? void 0
                                : L.label,
                          }),
                        ],
                      },
                      E.id,
                    );
                  }),
                  i.bulkConfirmOpen &&
                    e.jsxs("div", {
                      style: ql("warn"),
                      children: [
                        e.jsxs("p", {
                          style: { marginBottom: 8 },
                          children: [
                            "바뀔 대화 ",
                            p.length,
                            "개 · 권한이 높아지는 대화 ",
                            y.length,
                            "개",
                          ],
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          style: gn,
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              style: rs,
                              onClick: () => d({ bulkConfirmOpen: !1 }),
                              children: "취소",
                            }),
                            e.jsxs(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              style: Mi,
                              onClick: () =>
                                d((E) => ({
                                  openSessions: E.openSessions.map((L) => ({
                                    ...L,
                                    permission: E.ownerCap,
                                  })),
                                  bulkConfirmOpen: !1,
                                  ownerCapMsg: `${p.length}개 대화 권한을 ${j.label}${j.id === "ask" ? "로" : "으로"} 바꿨습니다.`,
                                })),
                              children: [p.length, "개 모두 바꾸기"],
                            }),
                          ],
                        }),
                      ],
                    }),
                ],
              }),
            i.ownerCapMsg &&
              e.jsx("p", { role: "status", children: e.jsx("small", { children: i.ownerCapMsg }) }),
          ],
        }),
      }),
    Q = () =>
      e.jsxs("div", {
        style: { display: "flex", flexDirection: "column", gap: 14, minWidth: 0 },
        children: [
          e.jsxs("div", {
            className: "unit",
            style: Zl,
            children: [
              e.jsxs("div", {
                style: ns,
                children: [
                  e.jsx("h3", { children: "연결 계정 점검" }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    style: Mi,
                    "data-testid": "probe-all-provider-accounts-btn",
                    disabled: i.probeAllBusy,
                    onClick: () => {
                      d({ probeAllBusy: !0, probeAllMsg: "" }),
                        u(() => {
                          d({
                            probeAllBusy: !1,
                            probeAllMsg:
                              i.probeAllMode === "error"
                                ? "계정 연결 점검 중 오류가 발생했습니다."
                                : "점검 완료: 성공 2개 · 실패 1개",
                          });
                        }, 240);
                    },
                    children: i.probeAllBusy ? "계정 확인 중…" : "모든 계정 확인",
                  }),
                ],
              }),
              i.probeAllMsg &&
                e.jsx("div", {
                  style: ql(i.probeAllMode === "error" ? "bad" : "good"),
                  children: i.probeAllMsg,
                }),
            ],
          }),
          e.jsxs("div", {
            className: "unit",
            style: Zl,
            children: [
              e.jsx("h3", { children: "활성 환경 진단" }),
              e.jsxs("div", {
                className: "bar",
                style: { ...gn, alignItems: "flex-end" },
                children: [
                  e.jsxs(NaraControls.Label, {
                    style: { ...Jl, flex: "1 1 160px" },
                    children: [
                      "제공자",
                      e.jsxs(NaraControls.Select, {
                        "data-testid": "diagnostics-active-env-provider",
                        style: Kl,
                        value: i.activeEnvProvider,
                        disabled: i.activeEnvBusy,
                        onChange: (E) => {
                          const L = E.target.value;
                          d({ activeEnvProvider: L, activeEnvBusy: !0, activeEnvMsg: "" }),
                            u(() => {
                              d({
                                activeEnvBusy: !1,
                                activeEnvSummary: i.activeEnvMode === "error" ? "" : rx[L].masked,
                                activeEnvMsg:
                                  i.activeEnvMode === "error"
                                    ? "활성 환경 정보를 읽지 못했습니다."
                                    : "",
                              });
                            }, 180);
                        },
                        children: [
                          e.jsx(NaraControls.Option, { value: "claude", children: "Claude" }),
                          e.jsx(NaraControls.Option, { value: "codex", children: "Codex" }),
                          e.jsx(NaraControls.Option, { value: "gemini", children: "Gemini" }),
                        ],
                      }),
                    ],
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    style: rs,
                    "data-testid": "diagnostics-active-env-refresh",
                    disabled: i.activeEnvBusy,
                    onClick: () => {
                      d({ activeEnvBusy: !0, activeEnvMsg: "" }),
                        u(() => {
                          d({
                            activeEnvBusy: !1,
                            activeEnvSummary:
                              i.activeEnvMode === "error" ? "" : rx[i.activeEnvProvider].masked,
                            activeEnvMsg:
                              i.activeEnvMode === "error"
                                ? "활성 환경 정보를 읽지 못했습니다."
                                : "활성 환경 요약을 갱신했습니다.",
                          });
                        }, 200);
                    },
                    children: i.activeEnvBusy ? "조회 중…" : "새로고침",
                  }),
                ],
              }),
              e.jsx("div", {
                style: Cl,
                children: i.activeEnvSummary
                  ? e.jsxs(e.Fragment, {
                      children: [
                        e.jsxs("div", {
                          className: "pair",
                          style: ns,
                          children: [
                            e.jsx("span", { style: Pi, children: "가려진 요약" }),
                            e.jsx("code", {
                              style: { fontSize: 12 },
                              children: i.activeEnvSummary,
                            }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "pair",
                          style: ns,
                          children: [
                            e.jsx("span", { style: Pi, children: "출처" }),
                            e.jsx("span", { children: rx[i.activeEnvProvider].source }),
                          ],
                        }),
                      ],
                    })
                  : e.jsx("p", {
                      children: e.jsx("small", {
                        style: { color: "var(--red)" },
                        children: i.activeEnvMsg || "오류",
                      }),
                    }),
              }),
              i.activeEnvMsg &&
                i.activeEnvSummary &&
                e.jsx("p", {
                  role: "status",
                  children: e.jsx("small", { children: i.activeEnvMsg }),
                }),
            ],
          }),
          e.jsxs("div", {
            className: "unit",
            style: Zl,
            children: [
              e.jsxs("div", {
                style: ns,
                children: [
                  e.jsx("h3", { children: "계약 카드 진단" }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    style: rs,
                    "data-testid": "diagnostics-contracts-refresh",
                    disabled: i.contractsBusy,
                    onClick: () => {
                      d({ contractsBusy: !0, contractsMsg: "" }),
                        u(() => {
                          d({
                            contractsBusy: !1,
                            contracts: i.contractsMode === "error" ? [] : PC,
                            contractsMsg:
                              i.contractsMode === "error"
                                ? "계약 카드를 불러오지 못했습니다."
                                : "계약 카드 3건을 새로 확인했습니다.",
                          });
                        }, 200);
                    },
                    children: i.contractsBusy ? "조회 중…" : "새로고침",
                  }),
                ],
              }),
              i.contracts.length > 0
                ? e.jsx("div", {
                    style: {
                      display: "grid",
                      gridTemplateColumns: "repeat(auto-fit, minmax(140px, 1fr))",
                      gap: 8,
                    },
                    children: i.contracts.map((E) =>
                      e.jsxs(
                        "div",
                        {
                          style: Cl,
                          children: [
                            e.jsx("strong", { children: E.title }),
                            e.jsxs("div", {
                              className: "pair",
                              style: ns,
                              children: [
                                e.jsx("span", { style: Pi, children: E.version }),
                                e.jsx("span", { style: fa("good"), children: E.state }),
                              ],
                            }),
                          ],
                        },
                        E.id,
                      ),
                    ),
                  })
                : e.jsx("div", { style: ql("bad"), children: i.contractsMsg }),
              i.contractsMsg &&
                i.contracts.length > 0 &&
                e.jsx("p", { children: e.jsx("small", { children: i.contractsMsg }) }),
            ],
          }),
        ],
      }),
    ee = () => {
      const E =
        i.stateRootMode === "primary"
          ? "/Users/demo/.agentflow/state"
          : i.stateRootMode === "host"
            ? "/var/lib/agentflow/host-state"
            : "설정되지 않음";
      return e.jsxs("div", {
        style: { display: "flex", flexDirection: "column", gap: 14, minWidth: 0 },
        children: [
          e.jsxs("div", {
            className: "unit",
            style: Zl,
            children: [
              e.jsxs("div", {
                style: ns,
                children: [
                  e.jsx("h3", { children: "AgentFlow 상태 뿌리" }),
                  e.jsx("span", {
                    style: fa(i.stateRootMode === "none" ? "neutral" : "good"),
                    children: "읽기 전용",
                  }),
                ],
              }),
              e.jsx("div", {
                "data-testid": "af-state-root",
                style: Cl,
                children: e.jsx("code", {
                  style: { fontSize: 12, overflowWrap: "anywhere" },
                  children: E,
                }),
              }),
              e.jsx("div", {
                className: "bar",
                style: gn,
                children: [
                  ["primary", "상태 뿌리"],
                  ["host", "호스트 상태 뿌리"],
                  ["none", "둘 다 없음"],
                ].map(([L, re]) =>
                  e.jsx(
                    NaraControls.Button,
                    {
                      type: "button",
                      style: rs,
                      onClick: () => d({ stateRootMode: L }),
                      children: re,
                    },
                    L,
                  ),
                ),
              }),
            ],
          }),
          e.jsxs("div", {
            className: "unit",
            style: Zl,
            children: [
              e.jsxs("div", {
                style: ns,
                children: [
                  e.jsx("h3", { children: "실행기 진단" }),
                  e.jsxs(NaraControls.Select, {
                    "aria-label": "실행기 응답 예시",
                    value: i.runnersMode,
                    disabled: i.runnersBusy,
                    onChange: (L) =>
                      d({ runnersMode: L.target.value, runnersMsg: "", runners: [] }),
                    children: [
                      e.jsx(NaraControls.Option, { value: "normal", children: "정상" }),
                      e.jsx(NaraControls.Option, { value: "empty", children: "등록 없음" }),
                      e.jsx(NaraControls.Option, { value: "error", children: "조회 실패" }),
                    ],
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    style: rs,
                    "data-testid": "diagnostics-runners-refresh",
                    disabled: i.runnersBusy,
                    onClick: () => {
                      d({ runnersBusy: !0, runnersMsg: "" }),
                        u(() => {
                          i.runnersMode === "empty"
                            ? d({
                                runnersBusy: !1,
                                runners: [],
                                runnersMsg: "등록된 실행기가 없습니다.",
                              })
                            : i.runnersMode === "error"
                              ? d({
                                  runnersBusy: !1,
                                  runners: [],
                                  runnersMsg: "실행기 목록을 불러오지 못했습니다.",
                                })
                              : d({
                                  runnersBusy: !1,
                                  runners: EC,
                                  runnersMsg: "실행기 2건을 확인했습니다.",
                                });
                        }, 200);
                    },
                    children: i.runnersBusy ? "조회 중…" : "새로고침",
                  }),
                ],
              }),
              i.runners.length > 0
                ? i.runners.map((L) =>
                    e.jsx(
                      "div",
                      {
                        className: "pair",
                        style: Cl,
                        children: e.jsxs("div", {
                          style: ns,
                          children: [
                            e.jsx("strong", { children: L.name }),
                            e.jsxs("span", {
                              style: fa("good"),
                              children: [L.status, " · ", L.version],
                            }),
                          ],
                        }),
                      },
                      L.id,
                    ),
                  )
                : e.jsx("div", {
                    style: ql(i.runnersMode === "error" ? "bad" : "neutral"),
                    children: i.runnersMsg,
                  }),
            ],
          }),
          e.jsxs("div", {
            className: "unit",
            style: Zl,
            children: [
              e.jsxs("div", {
                style: ns,
                children: [
                  e.jsx("h3", { children: "실시간 연결 점검" }),
                  e.jsxs(NaraControls.Select, {
                    "aria-label": "연결 응답 예시",
                    disabled: i.wsProbeBusy,
                    value: i.wsError ? "error" : "normal",
                    onChange: (L) => d({ wsError: L.target.value === "error", wsProbeMsg: "" }),
                    children: [
                      e.jsx(NaraControls.Option, { value: "normal", children: "정상" }),
                      e.jsx(NaraControls.Option, { value: "error", children: "실패" }),
                    ],
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    style: Mi,
                    "data-testid": "diagnostics-ws-probe-btn",
                    disabled: i.sshCookieAuth || i.wsProbeBusy,
                    onClick: () => {
                      d({ wsProbeBusy: !0, wsProbeMsg: "" }),
                        u(() => {
                          d({
                            wsProbeBusy: !1,
                            wsProbeMsg: i.wsError
                              ? "점검에 실패했습니다. 다시 시도해 주세요."
                              : "통과 · 지연 42ms · 만료 300초",
                          });
                        }, 240);
                    },
                    children: i.wsProbeBusy ? "실행 중…" : "연결 점검",
                  }),
                ],
              }),
              e.jsxs(NaraControls.Label, {
                style: {
                  display: "flex",
                  alignItems: "center",
                  gap: 6,
                  fontSize: 12,
                  color: "var(--fg3)",
                },
                children: [
                  e.jsx(NaraControls.Input, {
                    type: "checkbox",
                    disabled: i.wsProbeBusy,
                    checked: i.sshCookieAuth,
                    onChange: (L) => d({ sshCookieAuth: L.target.checked, wsProbeMsg: "" }),
                  }),
                  "SSH 연결 쿠키 인증 사용",
                ],
              }),
              i.sshCookieAuth &&
                e.jsx("p", {
                  children: e.jsx("small", {
                    children: "SSH 연결 쿠키 인증에서는 실시간 점검 버튼을 사용할 수 없습니다.",
                  }),
                }),
              i.wsProbeMsg &&
                e.jsx("div", { style: ql(i.wsError ? "bad" : "good"), children: i.wsProbeMsg }),
            ],
          }),
        ],
      });
    },
    ce = () => {
      var E;
      return e.jsxs("div", {
        style: { display: "flex", flexDirection: "column", gap: 14, minWidth: 0 },
        children: [
          e.jsxs("div", {
            className: "unit",
            style: Zl,
            children: [
              e.jsx("h3", { children: "코딩 작업 흐름" }),
              i.projects.length >= 2 &&
                e.jsxs(NaraControls.Label, {
                  style: Jl,
                  children: [
                    "대상 프로젝트",
                    e.jsx(NaraControls.Select, {
                      "data-testid": "settings-workflow-project-select",
                      style: Kl,
                      value: i.selectedProjectId,
                      onChange: (L) => d({ selectedProjectId: L.target.value }),
                      children: i.projects.map((L) =>
                        e.jsx(NaraControls.Option, { value: L.id, children: L.name }, L.id),
                      ),
                    }),
                  ],
                }),
              e.jsxs("div", {
                className: "bar",
                style: gn,
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    style: Mi,
                    "data-testid": "settings-edit-workflows-btn",
                    disabled: i.projects.length === 0,
                    onClick: () => H(i.editingWorkflowId),
                    children: "작업 흐름 편집",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    style: rs,
                    onClick: () => d({ startDialogOpen: !0 }),
                    children: "시작 창 열기",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    style: rs,
                    onClick: () => d((L) => ({ projects: L.projects.length === 0 ? jm : [] })),
                    children: i.projects.length === 0 ? "후보 복원" : "후보 비우기",
                  }),
                ],
              }),
            ],
          }),
          i.startDialogOpen &&
            e.jsxs(NaraControls.DialogPanel, {
              className: "unit",
              role: "dialog",
              "aria-label": "작업 시작 창",
              style: { ...Zl, border: "1px solid var(--edge)" },
              children: [
                e.jsxs("div", {
                  style: ns,
                  children: [
                    e.jsx("h3", { children: "새 코딩 작업 시작" }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      style: rs,
                      onClick: () => d({ startDialogOpen: !1 }),
                      children: "닫기",
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  style: { ...gn, alignItems: "flex-end" },
                  children: [
                    e.jsxs(NaraControls.Label, {
                      style: { ...Jl, flex: "1 1 180px" },
                      children: [
                        "작업 흐름",
                        e.jsx(NaraControls.Select, {
                          style: Kl,
                          value: i.startSelectedWorkflowId,
                          onChange: (L) => d({ startSelectedWorkflowId: L.target.value }),
                          children: i.workflows.map((L) =>
                            e.jsx(NaraControls.Option, { value: L.id, children: L.name }, L.id),
                          ),
                        }),
                      ],
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      style: rs,
                      "data-testid": "af-start-edit-workflow",
                      onClick: () => H(i.startSelectedWorkflowId),
                      children: "작업 흐름 편집",
                    }),
                  ],
                }),
                i.startRefusalVisible &&
                  e.jsxs("div", {
                    style: ql("bad"),
                    children: [
                      e.jsx("p", {
                        style: { marginBottom: 8 },
                        children: "작업 흐름에 오류가 있어 시작할 수 없습니다",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        style: rs,
                        "data-testid": "af-start-refusal-edit-workflow",
                        onClick: () => H(i.startSelectedWorkflowId),
                        children: "작업 흐름 편집",
                      }),
                    ],
                  }),
                i.wfEngineOutdated &&
                  !i.wfEngineRunningJob &&
                  e.jsxs("div", {
                    style: ql("warn"),
                    children: [
                      e.jsx("p", {
                        style: { marginBottom: 8 },
                        children:
                          "프로젝트 엔진이 오래되었습니다. 설치 엔진과 기기 엔진 버전이 다릅니다.",
                      }),
                      e.jsx("div", {
                        className: "bar",
                        style: gn,
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          style: Mi,
                          "data-testid": "af-start-refusal-upgrade-kit",
                          disabled: i.wfEngineBusy,
                          onClick: () => U("start"),
                          children: i.wfEngineBusy ? "업데이트 중…" : "프로젝트 엔진 업데이트",
                        }),
                      }),
                    ],
                  }),
              ],
            }),
          i.wfEditorOpen &&
            g &&
            e.jsxs(NaraControls.DialogPanel, {
              className: "unit",
              role: "dialog",
              "aria-label": "작업 흐름 편집 창",
              style: { ...Zl, border: "1px solid var(--edge)" },
              children: [
                e.jsxs("div", {
                  style: ns,
                  children: [
                    e.jsxs("h3", {
                      children: [
                        "작업 흐름 편집 · ",
                        ((E = i.projects.find((L) => L.id === i.selectedProjectId)) == null
                          ? void 0
                          : E.name) || "기본 프로젝트",
                      ],
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      style: rs,
                      onClick: () => d({ wfEditorOpen: !1 }),
                      children: "창 닫기",
                    }),
                  ],
                }),
                e.jsx("div", {
                  className: "bar",
                  style: gn,
                  children: i.workflows.map((L) =>
                    e.jsxs(
                      NaraControls.Button,
                      {
                        type: "button",
                        style: {
                          ...rs,
                          background: L.id === g.id ? "var(--solid)" : "var(--s2)",
                          color: L.id === g.id ? "var(--ink)" : "var(--fg)",
                        },
                        onClick: () => H(L.id),
                        children: [L.name, " ", L.builtin ? "(내장)" : ""],
                      },
                      L.id,
                    ),
                  ),
                }),
                i.wfEngineOutdated &&
                  e.jsxs("div", {
                    style: ql("warn"),
                    children: [
                      e.jsx("p", {
                        style: { marginBottom: 8 },
                        children:
                          "현재 엔진은 사용자 정의 보고서 흐름(afdesk/12)을 지원하지 않습니다.",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        style: Mi,
                        "data-testid": "af-workflow-upgrade-kit",
                        disabled: i.wfEngineBusy,
                        onClick: () => U("editor"),
                        children: i.wfEngineBusy ? "업데이트 중…" : "프로젝트 엔진 업데이트",
                      }),
                    ],
                  }),
                i.wfConflictBanner &&
                  e.jsxs("div", {
                    role: "alert",
                    style: ql("bad"),
                    children: [
                      e.jsx("p", {
                        style: { marginBottom: 8 },
                        children: "저장 409 충돌: 다른 세션에서 이 흐름을 먼저 수정했습니다.",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        style: rs,
                        "data-testid": "af-workflow-conflict-reload",
                        onClick: oe,
                        children: "저장된 내용 다시 불러오기",
                      }),
                    ],
                  }),
                e.jsxs(NaraControls.Label, {
                  style: Jl,
                  children: [
                    "흐름 이름",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      style: Kl,
                      value: i.wfNameDraft,
                      disabled: g.builtin,
                      onChange: (L) => d({ wfNameDraft: L.target.value }),
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: Jl,
                  children: [
                    "단계 목록 (쉼표 구분)",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      style: Kl,
                      value: i.wfStepsDraft,
                      disabled: g.builtin,
                      onChange: (L) => d({ wfStepsDraft: L.target.value }),
                    }),
                  ],
                }),
                i.wfTabError &&
                  e.jsx("p", {
                    role: "alert",
                    children: e.jsx("small", {
                      style: { color: "var(--red)" },
                      children: i.wfTabError,
                    }),
                  }),
                e.jsxs("div", {
                  className: "bar",
                  style: gn,
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      style: Mi,
                      "data-testid": "af-workflow-save",
                      disabled: g.builtin || i.wfBusy,
                      onClick: W,
                      children: "저장",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      style: { ...rs, color: "var(--red)" },
                      "data-testid": "af-workflow-delete",
                      disabled: g.builtin || i.wfBusy,
                      onClick: q,
                      children: "삭제",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      style: rs,
                      "data-testid": "af-workflow-refresh",
                      disabled: i.wfBusy,
                      onClick: oe,
                      children: "새로고침",
                    }),
                  ],
                }),
              ],
            }),
          i.wfNotice &&
            e.jsx("div", {
              role: "status",
              style: ql(
                i.wfNotice.includes("실패") || i.wfNotice.includes("충돌") ? "bad" : "good",
              ),
              children: i.wfNotice,
            }),
        ],
      });
    },
    O = () =>
      e.jsxs("div", {
        style: { display: "flex", flexDirection: "column", gap: 14, minWidth: 0 },
        children: [
          e.jsxs("div", {
            className: "unit",
            style: Zl,
            children: [
              e.jsxs("div", {
                style: ns,
                children: [
                  e.jsx("h3", { children: "다가오는 예약 실행" }),
                  e.jsx("span", { style: fa("neutral"), children: "/schedules" }),
                ],
              }),
              i.upcomingError
                ? e.jsxs("div", {
                    "data-testid": "schedules-error",
                    style: ql("bad"),
                    children: [
                      e.jsx("p", {
                        style: { marginBottom: 8 },
                        children: "다가오는 예약 실행 목록을 불러오지 못했습니다.",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        style: rs,
                        "data-testid": "schedules-retry",
                        disabled: i.upcomingBusy,
                        onClick: () => {
                          d({ upcomingBusy: !0 }),
                            u(() => {
                              d({ upcomingBusy: !1, upcomingError: !1, upcomingRuns: RC });
                            }, 220);
                        },
                        children: i.upcomingBusy ? "조회 중…" : "다시 시도",
                      }),
                    ],
                  })
                : i.upcomingRuns.map((E) =>
                    e.jsxs(
                      "div",
                      {
                        style: Cl,
                        children: [
                          e.jsxs("div", {
                            className: "pair",
                            style: ns,
                            children: [
                              e.jsx("strong", { children: E.title }),
                              e.jsx("span", { style: Pi, children: E.owner }),
                            ],
                          }),
                          e.jsx("p", { children: e.jsx("small", { children: E.next }) }),
                        ],
                      },
                      E.id,
                    ),
                  ),
              i.botRoutinesError
                ? e.jsxs("div", {
                    style: ql("warn"),
                    children: [
                      e.jsx("p", {
                        style: { marginBottom: 8 },
                        children: "봇 루틴을 읽지 못했습니다.",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        style: rs,
                        "data-testid": "schedules-bot-retry",
                        disabled: i.botRoutinesBusy,
                        onClick: () => {
                          d({ botRoutinesBusy: !0 }),
                            u(() => {
                              d({ botRoutinesBusy: !1, botRoutinesError: !1, botRoutines: ZC });
                            }, 220);
                        },
                        children: i.botRoutinesBusy ? "조회 중…" : "봇 루틴 다시 시도",
                      }),
                    ],
                  })
                : e.jsxs("div", {
                    style: Cl,
                    children: [
                      e.jsxs("strong", { children: ["봇 루틴 (", i.botRoutines.length, "건)"] }),
                      i.botRoutines.map((E) =>
                        e.jsxs(
                          "div",
                          {
                            className: "pair",
                            style: ns,
                            children: [
                              e.jsx("span", { children: E.title }),
                              e.jsxs("span", { style: Pi, children: [E.cadence, " · ", E.status] }),
                            ],
                          },
                          E.id,
                        ),
                      ),
                    ],
                  }),
            ],
          }),
          e.jsxs("div", {
            className: "unit",
            style: Zl,
            children: [
              e.jsxs("div", {
                style: ns,
                children: [
                  e.jsxs("div", {
                    style: { display: "flex", alignItems: "center", gap: 10, minWidth: 0 },
                    children: [
                      e.jsx(oD, { preset: i.botPreset, size: 36 }),
                      e.jsxs("div", {
                        children: [
                          e.jsx("h3", {
                            style: { fontSize: 15 },
                            children: i.botName || "한결 봇",
                          }),
                          e.jsx("p", {
                            children: e.jsx("small", {
                              children: i.botArchived
                                ? "보관됨 (목록에서 제외됨)"
                                : i.botPaused
                                  ? "멈춤"
                                  : "실행 중",
                            }),
                          }),
                        ],
                      }),
                    ],
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "icon",
                    "data-testid": "toggle-inspector-btn",
                    "aria-label": (i.botName || "한결 봇") + " 메뉴",
                    "aria-haspopup": "menu",
                    "aria-expanded": !1,
                    onClick: (E) => {
                      if (window.naraOpenBotMenu) {
                        window.naraOpenBotMenu(E.currentTarget, {
                          name: i.botName || "한결 봇",
                          id:i.botId, preset:i.botPreset,
                          paused: i.botPaused,
                          approval: i.botApproval,
                          readOnly: i.botReadOnly,
                          archived: i.botArchived,
                          onSettings: () => d({ inspectorOpen: !0 }),
                          onApproval: (v) => {
                            if (!i.botReadOnly && !i.botArchived) d({ botApproval: v });
                          },
                          onTogglePause: () => {
                            if (i.botReadOnly || i.botArchived) return;
                            botOpenerRef.current = "[data-testid=toggle-inspector-btn]";
                            i.botPaused
                              ? d({ botPaused: !1, botStatusMsg: "봇을 재개했습니다." })
                              : d({ botPauseConfirmOpen: !0, botArchiveConfirmOpen: !1 });
                          },
                          onDelete: () => {
                            if (i.botReadOnly || i.botArchived) return;
                            botOpenerRef.current = "[data-testid=toggle-inspector-btn]";
                            d({ botArchiveConfirmOpen: !0, botPauseConfirmOpen: !1 });
                          },
                        });
                        return;
                      }
                      d((v) => ({ inspectorOpen: !v.inspectorOpen }));
                    },
                    children: "⋯",
                  }),
                ],
              }),
              i.inspectorOpen &&
                e.jsxs("div", {
                  style: {
                    display: "flex",
                    flexDirection: "column",
                    gap: 12,
                    borderTop: "1px solid var(--line)",
                    paddingTop: 12,
                  },
                  children: [
                    e.jsx("div", {
                      className: "bar",
                      style: gn,
                      children: e.jsxs(NaraControls.Label, {
                        style: {
                          display: "flex",
                          alignItems: "center",
                          gap: 6,
                          fontSize: 12,
                          color: "var(--fg3)",
                        },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            checked: i.botReadOnly,
                            onChange: (E) =>
                              d((v) => ({
                                botReadOnly: E.target.checked,
                                botArchiveConfirmOpen: E.target.checked
                                  ? !1
                                  : v.botArchiveConfirmOpen,
                                botPauseConfirmOpen: E.target.checked ? !1 : v.botPauseConfirmOpen,
                              })),
                          }),
                          "보기 전용 연결",
                        ],
                      }),
                    }),
                    i.botArchived
                      ? e.jsx("div", {
                          style: ql("neutral"),
                          children: e.jsxs("div", {
                            style: ns,
                            children: [
                              e.jsx("span", { children: "이 봇은 보관되어 목록에서 빠졌습니다." }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                style: rs,
                                disabled: i.botReadOnly,
                                onClick: () => {
                                  if (i.botReadOnly) return;
                                  d({ botArchived: !1, botStatusMsg: "" });
                                },
                                children: "복원",
                              }),
                            ],
                          }),
                        })
                      : e.jsxs("div", {
                          className: "bar",
                          style: gn,
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              style: rs,
                              "data-testid": "inspector-toggle-bot-state",
                              disabled: i.botReadOnly,
                              onClick: () => {
                                if (i.botReadOnly || i.botArchived) return;
                                botOpenerRef.current = "[data-testid=inspector-toggle-bot-state]";
                                i.botPaused
                                  ? d({ botPaused: !1, botStatusMsg: "봇을 재개했습니다." })
                                  : d({ botPauseConfirmOpen: !0, botArchiveConfirmOpen: !1 });
                              },
                              children: i.botPaused ? "봇 재개" : "봇 일시 정지",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              style: { ...rs, color: "var(--red)" },
                              "data-testid": "inspector-archive-bot",
                              disabled: i.botReadOnly,
                              onClick: () => {
                                if (i.botReadOnly || i.botArchived) return;
                                botOpenerRef.current = "[data-testid=inspector-archive-bot]";
                                d({ botArchiveConfirmOpen: !0, botPauseConfirmOpen: !1 });
                              },
                              children: "봇 삭제",
                            }),
                          ],
                        }),
                    i.botArchiveConfirmOpen &&
                      e.jsxs(NaraControls.DialogPanel, {
                        role: "dialog",
                        "aria-label": "봇 삭제 확인",
                        "data-testid": "action579-archive-confirm",
                        style: ql("warn"),
                        onKeyDown: (E) => {
                          if (E.key === "Escape") {
                            E.preventDefault();
                            E.stopPropagation();
                            d({ botArchiveConfirmOpen: !1 });
                            restoreBotFocus();
                          }
                        },
                        children: [
                          e.jsx("p", {
                            style: { marginBottom: 4 },
                            children:
                              (i.botName || "한결 봇") +
                              ((s) => {
                                const c = s.charCodeAt(s.length - 1) - 44032;
                                return c >= 0 && c < 11172
                                  ? c % 28
                                    ? "을"
                                    : "를"
                                  : s.toLowerCase().endsWith("bot")
                                    ? "을"
                                    : "를";
                              })(i.botName || "한결 봇") +
                              " 삭제할까요?",
                          }),
                          e.jsx("p", {
                            style: { marginBottom: 8 },
                            children: e.jsx("small", {
                              children:
                                "목록에서 사라지지만 대화와 기억은 남아요. 이 봇이 답하고 있는 그룹 대화가 멈추고, 대기 중인 요청은 거절돼요.",
                            }),
                          }),
                          e.jsxs("div", {
                            className: "bar",
                            style: gn,
                            children: [
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                style: rs,
                                autoFocus: !0,
                                "data-testid": "action579-archive-cancel",
                                onClick: () => {
                                  d({ botArchiveConfirmOpen: !1 });
                                  restoreBotFocus();
                                },
                                children: "취소",
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "primary",
                                style: { ...Mi, background: "var(--red)" },
                                disabled: i.botReadOnly,
                                "data-testid": "action579-archive-submit",
                                onClick: () => {
                                  if (i.botReadOnly) return;
                                  i.botArchiveFailSim
                                    ? d({
                                        botArchiveConfirmOpen: !1,
                                        botStatusMsg: "봇 보관 실패: 연결 상태를 확인하세요.",
                                      })
                                    : d({
                                        botArchived: !0,
                                        botPauseConfirmOpen: !1,
                                        botArchiveConfirmOpen: !1,
                                        botStatusMsg: "봇을 보관하고 목록에서 제외했습니다.",
                                      });
                                  restoreBotFocus();
                                },
                                children: "봇 삭제",
                              }),
                            ],
                          }),
                        ],
                      }),
                    i.botPauseConfirmOpen &&
                      e.jsxs(NaraControls.DialogPanel, {
                        role: "dialog",
                        "aria-label": "봇 일시 정지 확인",
                        "data-testid": "action579-pause-confirm",
                        style: ql("warn"),
                        onKeyDown: (E) => {
                          if (E.key === "Escape") {
                            E.preventDefault();
                            E.stopPropagation();
                            d({ botPauseConfirmOpen: !1 });
                            restoreBotFocus();
                          }
                        },
                        children: [
                          e.jsx("p", {
                            style: { marginBottom: 8 },
                            children:
                              (i.botName || "한결 봇") +
                              ((s) => {
                                const c = s.charCodeAt(s.length - 1) - 44032;
                                return c >= 0 && c < 11172
                                  ? c % 28
                                    ? "을"
                                    : "를"
                                  : s.toLowerCase().endsWith("bot")
                                    ? "을"
                                    : "를";
                              })(i.botName || "한결 봇") +
                              " 일시 정지할까요?",
                          }),
                          e.jsxs("div", {
                            className: "bar",
                            style: gn,
                            children: [
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                style: rs,
                                autoFocus: !0,
                                "data-testid": "action579-pause-cancel",
                                onClick: () => {
                                  d({ botPauseConfirmOpen: !1 });
                                  restoreBotFocus();
                                },
                                children: "취소",
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "primary",
                                style: Mi,
                                disabled: i.botReadOnly,
                                onClick: () => {
                                  if (i.botReadOnly) return;
                                  d({
                                    botPaused: !0,
                                    botPauseConfirmOpen: !1,
                                    botStatusMsg: "봇을 일시 정지했습니다.",
                                  });
                                  restoreBotFocus();
                                },
                                children: "봇 일시 정지",
                              }),
                            ],
                          }),
                        ],
                      }),
                    e.jsxs("div", {
                      style: Cl,
                      children: [
                        e.jsxs(NaraControls.Button, {
                          type: "button",
                          "data-testid": "inspector-disclosure-routines",
                          "aria-expanded": i.routinesDisclosureOpen,
                          style: { ...ns, width: "100%", padding: "2px 0", minHeight: 34 },
                          onClick: () =>
                            d((E) => ({ routinesDisclosureOpen: !E.routinesDisclosureOpen })),
                          children: [
                            e.jsxs("strong", { children: ["예약 (", i.routines.length, ")"] }),
                            e.jsx("span", {
                              style: Pi,
                              children: i.routinesDisclosureOpen ? "접기" : "펼치기",
                            }),
                          ],
                        }),
                        i.routinesDisclosureOpen &&
                          e.jsxs("div", {
                            style: { display: "flex", flexDirection: "column", gap: 10 },
                            children: [
                              e.jsxs("div", {
                                className: "bar",
                                style: gn,
                                children: [
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    className: "primary",
                                    style: Mi,
                                    "data-testid": "routine-create-btn",
                                    disabled: rtLock,
                                    onClick: () =>
                                      d({
                                        routinePanelOpen: !0,
                                        selectedRoutineId: null,
                                        routineDraft: BC(),
                                        routineSayText: "",
                                        routineSayMsg: "",
                                        routineSayError: "",
                                        routineFormError: "",
                                      }),
                                    children: "+ 새 스케줄 만들기",
                                  }),
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    style: rs,
                                    "data-testid": "routine-refresh-btn",
                                    disabled: Boolean(nw && nw.blocked),
                                    onClick: () =>
                                      d((E) => ({
                                        routineQueryCount: E.routineQueryCount + 1,
                                        botStatusMsg: `예약 목록을 다시 조회했습니다. (${E.routines.length}건)`,
                                      })),
                                    children: "조회",
                                  }),
                                  e.jsxs("span", {
                                    style: Pi,
                                    children: ["조회 ", i.routineQueryCount, "회"],
                                  }),
                                ],
                              }),
                              e.jsx("small", {
                                style: Pi,
                                children:
                                  "시안 예시 · 서버 저장과 실제 자동 실행은 제품에서 확인해요.",
                              }),
                              !i.selectedRoutineId &&
                                i.routines.map((E) =>
                                  e.jsxs(
                                    "div",
                                    {
                                      style: { ...Cl, background: "var(--s1)" },
                                      children: [
                                        e.jsxs("div", {
                                          className: "pair",
                                          style: ns,
                                          children: [
                                            e.jsx("strong", { children: E.title }),
                                            e.jsx("span", {
                                              style: fa(E.status === "paused" ? "warn" : "good"),
                                              children: E.status === "paused" ? "멈춤" : "활성",
                                            }),
                                          ],
                                        }),
                                        e.jsxs("div", {
                                          className: "pair",
                                          style: ns,
                                          children: [
                                            e.jsxs("span", {
                                              style: Pi,
                                              children: [
                                                E.botName || defaultBots[0][0],
                                                " · ",
                                                rtFmt(E),
                                                " · ",
                                                naraZoneLabel(E.timezone),
                                                " · ",
                                                naraRuleLabel(E.timezoneRule || "legacy"),
                                              ],
                                            }),
                                            e.jsxs("div", {
                                              className: "bar",
                                              style: gn,
                                              children: [
                                                e.jsx(NaraControls.Button, {
                                                  type: "button",
                                                  style: rs,
                                                  "data-testid": `routine-detail-btn-${E.id}`,
                                                  onClick: () =>
                                                    d({
                                                      selectedRoutineId: E.id,
                                                      routinePanelOpen: !1,
                                                      routineFormError: "",
                                                    }),
                                                  children: "상세",
                                                }),
                                                e.jsx(NaraControls.Button, {
                                                  type: "button",
                                                  style: rs,
                                                  disabled: rtLock,
                                                  onClick: () =>
                                                    d({
                                                      routinePanelOpen: !0,
                                                      selectedRoutineId: null,
                                                      routineDraft: {
                                                        ...E,
                                                        botName: E.botName || defaultBots[0][0],
                                                        timezoneRule:
                                                          E.timezoneRule === "local"
                                                            ? "local"
                                                            : "legacy",
                                                        dayOfMonth: String(E.dayOfMonth || 1),
                                                        intervalValue: String(E.intervalValue),
                                                      },
                                                      routineSayMsg: "",
                                                      routineSayError: "",
                                                      routineFormError: "",
                                                    }),
                                                  children: "편집",
                                                }),
                                              ],
                                            }),
                                          ],
                                        }),
                                        E.prompt &&
                                          e.jsx("small", { style: Pi, children: E.prompt }),
                                      ],
                                    },
                                    E.id,
                                  ),
                                ),
                              i.selectedRoutineId &&
                                (() => {
                                  const E = i.routines.find((L) => L.id === i.selectedRoutineId);
                                  if (!E) return null;
                                  const L = dD(E);
                                  return e.jsxs("div", {
                                    "data-testid": "routine-detail-panel",
                                    style: {
                                      ...Cl,
                                      border: "1px solid var(--edge)",
                                      padding: 12,
                                      gap: 10,
                                    },
                                    children: [
                                      e.jsxs("div", {
                                        className: "pair",
                                        style: ns,
                                        children: [
                                          e.jsx("strong", { children: E.title }),
                                          e.jsx("span", {
                                            style: fa(E.status === "paused" ? "warn" : "good"),
                                            children: E.status === "paused" ? "멈춤" : "활성",
                                          }),
                                        ],
                                      }),
                                      e.jsxs("div", {
                                        className: "pair",
                                        style: ns,
                                        children: [
                                          e.jsx("span", { style: Pi, children: "담당 봇" }),
                                          e.jsx("span", {
                                            children: E.botName || defaultBots[0][0],
                                          }),
                                        ],
                                      }),
                                      e.jsxs("div", {
                                        className: "pair",
                                        style: ns,
                                        children: [
                                          e.jsx("span", { style: Pi, children: "반복" }),
                                          e.jsxs("span", {
                                            children: [
                                              rtFmt(E),
                                              " · ",
                                              naraZoneLabel(E.timezone),
                                              " (",
                                              E.timezone,
                                              ")",
                                            ],
                                          }),
                                        ],
                                      }),
                                      e.jsxs("div", {
                                        className: "pair",
                                        style: ns,
                                        children: [
                                          e.jsx("span", {
                                            style: Pi,
                                            children: "시간대 계산 규칙",
                                          }),
                                          e.jsx("span", {
                                            "data-testid": "routine-detail-timezone-rule",
                                            children: naraRuleLabel(E.timezoneRule || "legacy"),
                                          }),
                                        ],
                                      }),
                                      e.jsx("small", {
                                        style: Pi,
                                        children:
                                          E.timezone === "Asia/Seoul"
                                            ? "다른 지역 기기에서도 한국 시간(서울) 기준으로 실행돼요."
                                            : "다른 지역 기기에서도 선택한 지역 시각 기준으로 실행돼요.",
                                      }),
                                      E.timezoneRule === "local" &&
                                        naraZoneDstNote(E.timezone) &&
                                        e.jsx("small", {
                                          style: Pi,
                                          children: naraZoneDstNote(E.timezone),
                                        }),
                                      e.jsxs("div", {
                                        style: { ...Cl, background: "var(--s1)" },
                                        children: [
                                          e.jsx("strong", {
                                            style: { fontSize: 12 },
                                            children: "실행할 작업",
                                          }),
                                          e.jsx("p", {
                                            style: { fontSize: 13 },
                                            children: E.prompt || "등록된 작업 내용이 없습니다.",
                                          }),
                                        ],
                                      }),
                                      e.jsxs("div", {
                                        style: { ...Cl, background: "var(--s1)" },
                                        children: [
                                          e.jsx("strong", {
                                            style: { fontSize: 12 },
                                            children:
                                              E.status === "paused"
                                                ? "다음 실행 (예약 보류)"
                                                : "다음 3회 미리보기",
                                          }),
                                          E.status === "paused"
                                            ? e.jsx("small", {
                                                style: Pi,
                                                children: "다시 켜면 다음 예정 시각부터 실행해요.",
                                              })
                                            : L.error
                                              ? e.jsx("small", {
                                                  style: { color: "var(--red)" },
                                                  children: L.error,
                                                })
                                              : L.runs.map((re, pe) =>
                                                  e.jsxs(
                                                    "div",
                                                    {
                                                      className: "pair",
                                                      style: ns,
                                                      children: [
                                                        e.jsxs("span", {
                                                          style: Pi,
                                                          children: [pe + 1, "회"],
                                                        }),
                                                        e.jsx("span", {
                                                          style: { fontSize: 12 },
                                                          children: re,
                                                        }),
                                                      ],
                                                    },
                                                    re,
                                                  ),
                                                ),
                                        ],
                                      }),
                                      e.jsx("small", {
                                        style: Pi,
                                        children:
                                          "이 일정의 상태만 바뀝니다. 다른 일정과 진행 중인 실행은 그대로 유지됩니다.",
                                      }),
                                      e.jsxs("div", {
                                        className: "bar",
                                        style: gn,
                                        children: [
                                          e.jsx(NaraControls.Button, {
                                            type: "button",
                                            className: "primary",
                                            style: Mi,
                                            "data-testid": `routine-toggle-${E.id}`,
                                            disabled: rtLock,
                                            onClick: () =>
                                              d((re) => ({
                                                routines: re.routines.map((pe) =>
                                                  pe.id === E.id
                                                    ? {
                                                        ...pe,
                                                        status:
                                                          pe.status === "paused"
                                                            ? "active"
                                                            : "paused",
                                                      }
                                                    : pe,
                                                ),
                                                botStatusMsg:
                                                  E.status === "paused"
                                                    ? `"${E.title}" 일정을 다시 켰습니다. 다른 일정은 유지됩니다.`
                                                    : `"${E.title}" 일정을 일시정지했습니다. 다른 일정은 유지됩니다.`,
                                              })),
                                            children:
                                              E.status === "paused" ? "다시 켜기" : "일시정지",
                                          }),
                                          e.jsx(NaraControls.Button, {
                                            type: "button",
                                            style: rs,
                                            disabled: rtLock,
                                            onClick: () =>
                                              d({
                                                routinePanelOpen: !0,
                                                selectedRoutineId: null,
                                                routineDraft: {
                                                  ...E,
                                                  botName: E.botName || defaultBots[0][0],
                                                  timezoneRule:
                                                    E.timezoneRule === "local" ? "local" : "legacy",
                                                  dayOfMonth: String(E.dayOfMonth || 1),
                                                  intervalValue: String(E.intervalValue),
                                                },
                                                routineSayMsg: "",
                                                routineSayError: "",
                                                routineFormError: "",
                                              }),
                                            children: "편집",
                                          }),
                                          e.jsx(NaraControls.Button, {
                                            type: "button",
                                            style: rs,
                                            onClick: () => d({ selectedRoutineId: null }),
                                            children: "목록으로",
                                          }),
                                        ],
                                      }),
                                    ],
                                  });
                                })(),
                              i.routinePanelOpen &&
                                e.jsxs("div", {
                                  style: {
                                    ...Cl,
                                    border: "1px solid var(--edge)",
                                    padding: 12,
                                    gap: 10,
                                  },
                                  children: [
                                    e.jsx("h3", {
                                      children: i.routineDraft.id
                                        ? "스케줄 편집"
                                        : "새 스케줄 만들기 (기본 멈춤)",
                                    }),
                                    !i.routineDraft.id &&
                                      e.jsxs("div", {
                                        style: Cl,
                                        children: [
                                          e.jsxs("div", {
                                            className: "bar",
                                            style: { ...gn, alignItems: "flex-end" },
                                            children: [
                                              e.jsxs(NaraControls.Label, {
                                                style: { ...Jl, flex: "1 1 180px" },
                                                children: [
                                                  "말로 채우기",
                                                  e.jsx(NaraControls.Input, {
                                                    type: "text",
                                                    "data-testid": "routine-say-input",
                                                    style: Kl,
                                                    disabled: rtLock || i.routineSayBusy,
                                                    value: i.routineSayText,
                                                    placeholder:
                                                      "예: 매일 오전 9시 30분 점검, 매월 15일 오전 9시 정산",
                                                    onChange: (E) =>
                                                      d({
                                                        routineSayText: E.target.value,
                                                        routineSayError: "",
                                                      }),
                                                    onKeyDown: (E) => {
                                                      E.key === "Enter" &&
                                                        (E.preventDefault(), J());
                                                    },
                                                  }),
                                                ],
                                              }),
                                              e.jsx(NaraControls.Button, {
                                                type: "button",
                                                style: rs,
                                                "data-testid": "routine-say-fill",
                                                disabled:
                                                  !i.routineSayText.trim() ||
                                                  i.routineSayBusy ||
                                                  rtLock,
                                                onClick: J,
                                                children: i.routineSayBusy
                                                  ? "읽는 중…"
                                                  : "칸 채우기",
                                              }),
                                            ],
                                          }),
                                          i.routineSayMsg &&
                                            e.jsx("p", {
                                              role: "status",
                                              children: e.jsx("small", {
                                                style: { color: "var(--green)" },
                                                children: i.routineSayMsg,
                                              }),
                                            }),
                                          i.routineSayError &&
                                            e.jsx("p", {
                                              role: "alert",
                                              children: e.jsx("small", {
                                                style: { color: "var(--red)" },
                                                children: i.routineSayError,
                                              }),
                                            }),
                                        ],
                                      }),
                                    e.jsxs("div", {
                                      className: "bar",
                                      style: gn,
                                      children: [
                                        e.jsxs(NaraControls.Label, {
                                          style: { ...Jl, flex: "1 1 130px" },
                                          children: [
                                            "담당 봇",
                                            e.jsx(NaraControls.Select, {
                                              "data-testid": "routine-bot-select",
                                              style: Kl,
                                              disabled: rtLock,
                                              value: i.routineDraft.botName || defaultBots[0][0],
                                              onChange: (E) =>
                                                d((L) => ({
                                                  routineDraft: {
                                                    ...L.routineDraft,
                                                    botName: E.target.value,
                                                  },
                                                })),
                                              children: defaultBots.map(([E]) =>
                                                e.jsx(NaraControls.Option, { value: E, children: E }, E),
                                              ),
                                            }),
                                          ],
                                        }),
                                        e.jsxs(NaraControls.Label, {
                                          style: { ...Jl, flex: "2 1 180px" },
                                          children: [
                                            "스케줄 이름",
                                            e.jsx(NaraControls.Input, {
                                              type: "text",
                                              "data-testid": "routine-title-input",
                                              style: Kl,
                                              disabled: rtLock,
                                              value: i.routineDraft.title,
                                              onChange: (E) =>
                                                d((L) => ({
                                                  routineFormError: "",
                                                  routineDraft: {
                                                    ...L.routineDraft,
                                                    title: E.target.value,
                                                  },
                                                })),
                                              placeholder: "예: 아침 테스트 요약",
                                            }),
                                          ],
                                        }),
                                      ],
                                    }),
                                    e.jsxs("div", {
                                      className: "bar",
                                      style: gn,
                                      children: [
                                        e.jsxs(NaraControls.Label, {
                                          style: { ...Jl, flex: "1 1 140px" },
                                          children: [
                                            "반복 방식",
                                            e.jsxs(NaraControls.Select, {
                                              "data-testid": "routine-mode-select",
                                              style: Kl,
                                              disabled: rtLock,
                                              value: i.routineDraft.mode,
                                              onChange: (E) =>
                                                d((L) => ({
                                                  routineFormError: "",
                                                  routineDraft: {
                                                    ...L.routineDraft,
                                                    mode: E.target.value,
                                                  },
                                                })),
                                              children: [
                                                e.jsx(NaraControls.Option, {
                                                  value: "daily",
                                                  children: "매일",
                                                }),
                                                e.jsx(NaraControls.Option, {
                                                  value: "weekday",
                                                  children: "평일",
                                                }),
                                                e.jsx(NaraControls.Option, {
                                                  value: "monthly",
                                                  children: "매월",
                                                }),
                                                e.jsx(NaraControls.Option, {
                                                  value: "interval",
                                                  children: "매 N분/시간",
                                                }),
                                                e.jsx(NaraControls.Option, {
                                                  value: "cron",
                                                  children: "직접 입력(Cron)",
                                                }),
                                              ],
                                            }),
                                          ],
                                        }),
                                        e.jsxs(NaraControls.Label, {
                                          style: { ...Jl, flex: "1 1 140px" },
                                          children: [
                                            "시간대",
                                            e.jsx(NaraControls.Select, {
                                              "data-testid": "routine-timezone-select",
                                              style: Kl,
                                              disabled: rtLock,
                                              value: i.routineDraft.timezone,
                                              onChange: (E) =>
                                                d((L) => ({
                                                  routineFormError: "",
                                                  routineDraft: {
                                                    ...L.routineDraft,
                                                    timezone: E.target.value,
                                                  },
                                                })),
                                              children: naraZonesFor(i.routineDraft.timezone).map(
                                                (E) =>
                                                  e.jsx(
                                                    NaraControls.Option,
                                                    { value: E, children: naraZoneLabel(E) },
                                                    E,
                                                  ),
                                              ),
                                            }),
                                          ],
                                        }),
                                        i.routineDraft.id &&
                                          e.jsxs(NaraControls.Label, {
                                            style: { ...Jl, flex: "1 1 160px" },
                                            children: [
                                              "시간대 계산 규칙",
                                              e.jsxs(NaraControls.Select, {
                                                "data-testid": "routine-timezone-rule-select",
                                                style: Kl,
                                                disabled: rtLock,
                                                value:
                                                  i.routineDraft.timezoneRule === "local"
                                                    ? "local"
                                                    : "legacy",
                                                onChange: (E) =>
                                                  d((L) => ({
                                                    routineDraft: {
                                                      ...L.routineDraft,
                                                      timezoneRule: E.target.value,
                                                    },
                                                  })),
                                                children: [
                                                  e.jsx(NaraControls.Option, {
                                                    value: "legacy",
                                                    children: "기존 규칙 (보존)",
                                                  }),
                                                  e.jsx(NaraControls.Option, {
                                                    value: "local",
                                                    children: "지역 시간대 (전환)",
                                                  }),
                                                ],
                                              }),
                                            ],
                                          }),
                                      ],
                                    }),
                                    e.jsx("small", {
                                      style: Pi,
                                      children: i.routineDraft.id
                                        ? "기존 원문·실행 이력을 유지하고, 규칙을 직접 바꿀 때만 다음 실행을 현재 시각 이후로 맞춥니다(놓친 실행 재실행 없음)."
                                        : "새 예약은 기기 시간대를 기본 제안하며 지역 시간대 규칙으로 저장해요. 한국어 설정만으로 지역을 강제하지 않아요.",
                                    }),
                                    (!i.routineDraft.id ||
                                      i.routineDraft.timezoneRule === "local") &&
                                      naraZoneDstNote(i.routineDraft.timezone) &&
                                      e.jsx("small", {
                                        style: Pi,
                                        "data-testid": "routine-dst-note",
                                        children: naraZoneDstNote(i.routineDraft.timezone),
                                      }),
                                    (i.routineDraft.mode === "daily" ||
                                      i.routineDraft.mode === "weekday" ||
                                      i.routineDraft.mode === "monthly") &&
                                      e.jsxs("div", {
                                        className: "bar",
                                        style: gn,
                                        children: [
                                          e.jsxs(NaraControls.Label, {
                                            style: { ...Jl, flex: "1 1 120px" },
                                            children: [
                                              "실행 시각",
                                              e.jsx(NaraControls.Input, {
                                                type: "time",
                                                "data-testid": "routine-time-input",
                                                style: Kl,
                                                disabled: rtLock,
                                                value: i.routineDraft.time,
                                                onChange: (E) =>
                                                  d((L) => ({
                                                    routineFormError: "",
                                                    routineDraft: {
                                                      ...L.routineDraft,
                                                      time: E.target.value,
                                                    },
                                                  })),
                                              }),
                                            ],
                                          }),
                                          i.routineDraft.mode === "monthly" &&
                                            e.jsxs(NaraControls.Label, {
                                              style: { ...Jl, flex: "1 1 120px" },
                                              children: [
                                                "매월 일자",
                                                e.jsx(NaraControls.Input, {
                                                  type: "number",
                                                  min: 1,
                                                  max: 31,
                                                  "data-testid": "routine-day-of-month-input",
                                                  style: Kl,
                                                  disabled: rtLock,
                                                  value: i.routineDraft.dayOfMonth,
                                                  onChange: (E) =>
                                                    d((pe) => ({
                                                      routineFormError: "",
                                                      routineDraft: {
                                                        ...pe.routineDraft,
                                                        dayOfMonth: E.target.value,
                                                      },
                                                    })),
                                                }),
                                              ],
                                            }),
                                        ],
                                      }),
                                    i.routineDraft.mode === "interval" &&
                                      e.jsxs("div", {
                                        className: "bar",
                                        style: gn,
                                        children: [
                                          e.jsxs(NaraControls.Label, {
                                            style: { ...Jl, flex: "1 1 100px" },
                                            children: [
                                              "간격",
                                              e.jsx(NaraControls.Input, {
                                                type: "number",
                                                min: 1,
                                                "data-testid": "routine-interval-value",
                                                style: Kl,
                                                disabled: rtLock,
                                                value: i.routineDraft.intervalValue,
                                                onChange: (E) => {
                                                  const L = E.target.value,
                                                    re =
                                                      L === "" || Number(L) <= 0
                                                        ? "1"
                                                        : String(Math.floor(Number(L)));
                                                  d((pe) => ({
                                                    routineDraft: {
                                                      ...pe.routineDraft,
                                                      intervalValue: re,
                                                    },
                                                  }));
                                                },
                                              }),
                                            ],
                                          }),
                                          e.jsxs(NaraControls.Label, {
                                            style: { ...Jl, flex: "1 1 100px" },
                                            children: [
                                              "단위",
                                              e.jsxs(NaraControls.Select, {
                                                "data-testid": "routine-interval-unit",
                                                style: Kl,
                                                disabled: rtLock,
                                                value: i.routineDraft.intervalUnit,
                                                onChange: (E) =>
                                                  d((L) => ({
                                                    routineDraft: {
                                                      ...L.routineDraft,
                                                      intervalUnit: E.target.value,
                                                    },
                                                  })),
                                                children: [
                                                  e.jsx(NaraControls.Option, {
                                                    value: "minutes",
                                                    children: "분",
                                                  }),
                                                  e.jsx(NaraControls.Option, {
                                                    value: "hours",
                                                    children: "시간",
                                                  }),
                                                ],
                                              }),
                                            ],
                                          }),
                                        ],
                                      }),
                                    i.routineDraft.mode === "cron" &&
                                      e.jsxs(NaraControls.Label, {
                                        style: Jl,
                                        children: [
                                          "Cron 표현식",
                                          e.jsx(NaraControls.Input, {
                                            type: "text",
                                            "data-testid": "routine-custom-cron-input",
                                            style: Kl,
                                            disabled: rtLock,
                                            value: i.routineDraft.cron,
                                            onChange: (E) =>
                                              d((L) => ({
                                                routineDraft: {
                                                  ...L.routineDraft,
                                                  cron: E.target.value,
                                                },
                                              })),
                                            placeholder: "0 9 * * *",
                                          }),
                                        ],
                                      }),
                                    e.jsxs(NaraControls.Label, {
                                      style: Jl,
                                      children: [
                                        "실행할 작업 (실행 지침)",
                                        e.jsx(NaraControls.Multiline, {
                                          rows: 2,
                                          "data-testid": "routine-prompt-input",
                                          style: { ...Kl, resize: "vertical" },
                                          disabled: rtLock,
                                          value: i.routineDraft.prompt,
                                          onChange: (E) =>
                                            d((L) => ({
                                              routineDraft: {
                                                ...L.routineDraft,
                                                prompt: E.target.value,
                                              },
                                            })),
                                          placeholder: "실행할 작업을 입력하세요.",
                                        }),
                                      ],
                                    }),
                                    e.jsxs("div", {
                                      "data-testid": "routine-next-runs-preview",
                                      style: { ...Cl, background: "var(--s1)" },
                                      children: [
                                        e.jsx("strong", {
                                          style: { fontSize: 12 },
                                          children: "다음 3회 미리보기",
                                        }),
                                        S.error
                                          ? e.jsx("p", {
                                              role: "alert",
                                              children: e.jsx("small", {
                                                style: { color: "var(--red)" },
                                                children: S.error,
                                              }),
                                            })
                                          : S.runs.map((E, L) =>
                                              e.jsxs(
                                                "div",
                                                {
                                                  className: "pair",
                                                  style: ns,
                                                  children: [
                                                    e.jsxs("span", {
                                                      style: Pi,
                                                      children: [L + 1, "회"],
                                                    }),
                                                    e.jsx("span", {
                                                      style: { fontSize: 12 },
                                                      children: E,
                                                    }),
                                                  ],
                                                },
                                                E,
                                              ),
                                            ),
                                      ],
                                    }),
                                    i.routineFormError &&
                                      e.jsx("p", {
                                        role: "alert",
                                        children: e.jsx("small", {
                                          style: { color: "var(--red)" },
                                          children: i.routineFormError,
                                        }),
                                      }),
                                    e.jsxs("div", {
                                      className: "bar",
                                      style: gn,
                                      children: [
                                        e.jsx(NaraControls.Button, {
                                          type: "button",
                                          className: "primary",
                                          style: Mi,
                                          "data-testid": "routine-save-btn",
                                          disabled: rtLock || i.routineSaving,
                                          onClick: se,
                                          children: i.routineDraft.id ? "저장" : "스케줄 추가",
                                        }),
                                        e.jsx(NaraControls.Button, {
                                          type: "button",
                                          style: rs,
                                          onClick: () => d({ routinePanelOpen: !1 }),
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
                    i.botStatusMsg &&
                      e.jsx("p", {
                        role: "status",
                        children: e.jsx("small", { children: i.botStatusMsg }),
                      }),
                  ],
                }),
            ],
          }),
        ],
      }),
    ne = () =>
      e.jsx("div", {
        style: { display: "flex", flexDirection: "column", gap: 14, minWidth: 0 },
        children: e.jsxs("div", {
          className: "unit",
          style: Zl,
          children: [
            e.jsxs("div", {
              style: ns,
              children: [
                e.jsx("h3", { children: "모바일 설정" }),
                e.jsxs("div", {
                  className: "bar",
                  style: gn,
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      style: {
                        ...rs,
                        background: i.mobilePlatform === "ios" ? "var(--solid)" : "var(--s2)",
                        color: i.mobilePlatform === "ios" ? "var(--ink)" : "var(--fg)",
                      },
                      onClick: () =>
                        d({ mobilePlatform: "ios", deleteHostTargetId: null, mobileMsg: "" }),
                      children: "iOS",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      style: {
                        ...rs,
                        background: i.mobilePlatform === "android" ? "var(--solid)" : "var(--s2)",
                        color: i.mobilePlatform === "android" ? "var(--ink)" : "var(--fg)",
                      },
                      onClick: () =>
                        d({ mobilePlatform: "android", deleteHostTargetId: null, mobileMsg: "" }),
                      children: "Android",
                    }),
                  ],
                }),
              ],
            }),
            i.mobilePlatform === "ios" &&
              e.jsxs("div", {
                style: Cl,
                children: [
                  e.jsxs("div", {
                    className: "pair",
                    style: ns,
                    "data-testid": "quiet-hours-row",
                    "data-ios-id": "quiet-hours-row",
                    children: [
                      e.jsx("span", { children: "방해 금지" }),
                      e.jsx(ToggleSwitch, { label: "방해 금지", on: i.quietHoursOn, update: on => d(() => ({ quietHoursOn: on })) }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    style: ns,
                    children: [
                      e.jsx("span", { children: "음성 읽기" }),
                      e.jsx(ToggleSwitch, { label: "음성 읽기", on: i.readAloudOn, "data-testid": "read-aloud-toggle", "data-ios-id": "read-aloud-toggle", update: on => d(() => ({ readAloudOn: on })) }),
                    ],
                  }),
                  e.jsx("div", {
                    "data-testid": "settings-connectors-desktop-only-notice",
                    "data-ios-id": "settings-connectors-desktop-only-notice",
                    style: ql("neutral"),
                    children: "커넥터 연동은 데스크톱에서만 설정할 수 있습니다.",
                  }),
                ],
              }),
            e.jsxs("div", {
              style: Cl,
              "data-testid":
                i.mobilePlatform === "ios"
                  ? "registered-hosts-section"
                  : "settings-registered-hosts",
              "data-ios-id": i.mobilePlatform === "ios" ? "registered-hosts-section" : void 0,
              "data-android-tag":
                i.mobilePlatform === "android" ? "settings-registered-hosts" : void 0,
              children: [
                e.jsxs("div", {
                  className: "pair",
                  style: ns,
                  children: [
                    e.jsx("strong", { children: "등록한 컴퓨터" }),
                    e.jsx("span", { style: fa("good"), children: "/api/snapshot 연결됨" }),
                  ],
                }),
                k &&
                  e.jsxs("div", {
                    className: "pair",
                    style: ns,
                    children: [
                      e.jsxs("span", { style: Pi, children: ["현재 프로젝트 (", k.name, ")"] }),
                      e.jsx("span", { style: { fontSize: 12 }, children: k.projects.join(", ") }),
                    ],
                  }),
                v.map((E) => {
                  const L = (k == null ? void 0 : k.id) === E.id;
                  return e.jsx(
                    "div",
                    {
                      style: { ...Cl, background: "var(--s1)" },
                      children: e.jsxs("div", {
                        className: "pair",
                        style: ns,
                        children: [
                          e.jsxs("div", {
                            children: [
                              e.jsx("strong", { children: E.name }),
                              e.jsx("p", {
                                children: e.jsxs("small", {
                                  children: [E.status, " · ", E.projects.length, "개 프로젝트"],
                                }),
                              }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "bar",
                            style: gn,
                            children: [
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                style: {
                                  ...rs,
                                  background: L ? "var(--solid)" : "var(--s2)",
                                  color: L ? "var(--ink)" : "var(--fg)",
                                },
                                onClick: () =>
                                  d((re) => ({
                                    activeHostId: { ...re.activeHostId, [re.mobilePlatform]: E.id },
                                    mobileDetailOpen: !1,
                                    mobileMsg: `${E.name}(으)로 전환했습니다. 이후 요청이 해당 컴퓨터로 전송되며 이전 상세 화면을 닫았습니다.`,
                                  })),
                                children: L ? "사용 중" : "전환",
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                style: { ...rs, color: "var(--red)" },
                                onClick: () => d({ deleteHostTargetId: E.id }),
                                children: "삭제",
                              }),
                            ],
                          }),
                        ],
                      }),
                    },
                    E.id,
                  );
                }),
                i.mobilePlatform === "android" &&
                  i.mobileDetailOpen &&
                  e.jsxs("div", {
                    style: ql("neutral"),
                    children: ["열려 있는 세션 상세 화면 (", k == null ? void 0 : k.name, ")"],
                  }),
                i.deleteHostTargetId &&
                  e.jsxs(NaraControls.DialogPanel, {
                    role: "dialog",
                    "aria-label": "컴퓨터 연결 삭제 확인",
                    style: ql("warn"),
                    children: [
                      e.jsx("p", {
                        style: { marginBottom: 8 },
                        children:
                          "이 휴대폰에 저장된 연결 정보만 삭제합니다. 그 컴퓨터의 기기 등록은 그대로 남습니다.",
                      }),
                      e.jsxs("div", {
                        className: "bar",
                        style: gn,
                        children: [
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            style: rs,
                            onClick: () => d({ deleteHostTargetId: null }),
                            children: "취소",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            style: Mi,
                            onClick: () =>
                              d((E) => {
                                var pe;
                                const L = E.mobilePlatform,
                                  re = E.hosts[L].filter((Be) => Be.id !== E.deleteHostTargetId);
                                return {
                                  hosts: { ...E.hosts, [L]: re },
                                  activeHostId: {
                                    ...E.activeHostId,
                                    [L]: ((pe = re[0]) == null ? void 0 : pe.id) || "",
                                  },
                                  deleteHostTargetId: null,
                                  mobileMsg:
                                    "이 휴대폰의 연결만 삭제했습니다. 컴퓨터의 기기 등록은 유지됩니다.",
                                };
                              }),
                            children: "연결 삭제",
                          }),
                        ],
                      }),
                    ],
                  }),
                i.mobileMsg &&
                  e.jsx("p", {
                    role: "status",
                    children: e.jsx("small", { children: i.mobileMsg }),
                  }),
              ],
            }),
          ],
        }),
      }),
    ie = () => {
      if (i.routeView) return X();
      switch (i.section) {
        case "usage":
          return de();
        case "shortcuts":
          return B();
        case "autonomy":
          return Y();
        case "accounts":
          return Q();
        case "updates":
          return ee();
        case "workflows":
          return ce();
        case "schedules":
          return O();
        case "mobile":
          return ne();
        default:
          return F();
      }
    };
  return e.jsxs("div", {
    style: {
      display: "flex",
      flexDirection: "column",
      gap: 12,
      width: "100%",
      minWidth: 0,
      color: "var(--fg)",
    },
    children: [
      e.jsxs("div", {
        className: "unit",
        style: { ...Zl, padding: 12 },
        children: [
          e.jsxs("div", {
            className: "bar",
            style: { ...gn, justifyContent: "space-between" },
            children: [
              e.jsxs("div", {
                className: "bar",
                style: gn,
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    style: rs,
                    "data-testid": "settings-mobile-back-btn",
                    onClick: () => d((E) => ({ mobileListOpen: !E.mobileListOpen })),
                    children: "설정 목록",
                  }),
                  e.jsx("strong", { style: { fontSize: 14 }, children: x.title }),
                  e.jsx("span", { style: Pi, children: x.path }),
                ],
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                style: rs,
                "data-testid": "settings-exit-btn",
                onClick: () => d({ routeView: "returned" }),
                children: "돌아가기",
              }),
            ],
          }),
          e.jsxs(NaraControls.Label, {
            style: Jl,
            children: [
              "설정 검색",
              e.jsx(NaraControls.Input, {
                type: "search",
                "data-testid": "settings-search-input",
                style: Kl,
                value: i.searchQuery,
                onChange: (E) => d({ searchQuery: E.target.value }),
                placeholder: "제목, 설명, 키워드 검색 (예: 예산)",
              }),
            ],
          }),
          e.jsxs("div", {
            className: "bar",
            style: gn,
            "aria-label": "설정 섹션 목록",
            children: [
              h.map((E) =>
                e.jsx(
                  NaraControls.Button,
                  {
                    type: "button",
                    "data-testid": `settings-nav-${E.id}`,
                    "aria-current": i.section === E.id && !i.routeView ? "page" : void 0,
                    style: {
                      ...rs,
                      background: i.section === E.id && !i.routeView ? "var(--solid)" : "var(--s2)",
                      color: i.section === E.id && !i.routeView ? "var(--ink)" : "var(--fg)",
                    },
                    onClick: () => Z(E.id),
                    children: E.title,
                  },
                  E.id,
                ),
              ),
              e.jsx(NaraControls.Button, {
                type: "button",
                style: rs,
                "data-testid": "settings-nav-dev-config",
                onClick: () => d({ routeView: "agents" }),
                children: "프로바이더별 개발 설정",
              }),
            ],
          }),
          h.length === 0 &&
            e.jsx("p", {
              children: e.jsx("small", { children: "검색어와 맞는 설정 항목이 없습니다." }),
            }),
        ],
      }),
      i.mobileListOpen
        ? e.jsxs("div", {
            className: "unit",
            style: Zl,
            children: [
              e.jsx("h3", { children: "전체 설정 목록" }),
              bu.map((E) =>
                e.jsxs(
                  NaraControls.Button,
                  {
                    type: "button",
                    style: { ...Cl, width: "100%", textAlign: "left" },
                    onClick: () => Z(E.id),
                    children: [
                      e.jsx("strong", { children: E.title }),
                      e.jsx("span", { style: Pi, children: E.desc }),
                    ],
                  },
                  E.id,
                ),
              ),
            ],
          })
        : ie(),
    ],
  });
}
const Vy = [
  { id: "acct-owner", label: "내 계정 (owner@local)", service: "Nara Cloud", status: "연결됨" },
  { id: "acct-team", label: "협업 계정 (team@local)", service: "OpenRouter", status: "연결됨" },
];
const jD = [
  {
    id: "conn-telegram-main",
    name: "운영 알림 봇",
    channel: "Telegram",
    accountId: "acct-owner",
    status: "connected",
    lastChecked: "오후 2:10",
    latencyMs: 38,
    summary: "승인 요청과 작업 완료 알림을 보내고 받아요.",
    detail: "폴링 연결 · 최근 24시간 메시지 42건",
  },
  {
    id: "conn-slack-team",
    name: "팀 Slack",
    channel: "Slack",
    accountId: "acct-owner",
    status: "connected",
    lastChecked: "오후 2:08",
    latencyMs: 64,
    summary: "#ops-nara 채널의 멘션과 승인 스레드를 연결해요.",
    detail: "Webhook 방식 · 최근 24시간 메시지 19건",
  },
  {
    id: "conn-discord-expired",
    name: "커뮤니티 Discord",
    channel: "Discord",
    accountId: "acct-team",
    status: "expired",
    lastChecked: "오후 1:42",
    latencyMs: null,
    summary: "공지 스레드와 질문 답변을 전달해요.",
    detail: "만료됨 · 자격증명을 확인하고 다시 연결하세요.",
  },
  {
    id: "conn-whatsapp-paused",
    name: "현장 WhatsApp",
    channel: "WhatsApp",
    accountId: "acct-owner",
    status: "disconnected",
    lastChecked: "오후 12:55",
    latencyMs: null,
    summary: "긴급 확인 알림만 보내도록 설정했어요.",
    detail: "연결 해제됨 · 필요할 때 다시 연결하세요.",
  },
];
const pD = [
  {
    id: "tg-news",
    name: "소식 알림 봇",
    preset: 2,
    autoReceive: !0,
    receiving: !0,
    gateBlocked: !1,
    lastError: "",
  },
  {
    id: "tg-ops",
    name: "운영 점검 봇",
    preset: 7,
    autoReceive: !0,
    receiving: !1,
    gateBlocked: !1,
    lastError: "getUpdates 409 충돌: 다른 세션이 같은 토큰으로 폴링 중이에요.",
  },
  {
    id: "tg-guard",
    name: "보안 승인 봇",
    preset: 12,
    autoReceive: !0,
    receiving: !1,
    gateBlocked: !0,
    lastError: "gate.blocked: 승인 대기 중이라 수신을 끌 수 없어요.",
  },
  {
    id: "tg-legacy",
    name: "이전 연동 봇",
    preset: 15,
    autoReceive: void 0,
    receiving: void 0,
    gateBlocked: !1,
    lastError: "",
  },
];
const fu = [
  { id: "bot-direct", name: "한결", preset: 8, authType: "direct_api", authLabel: "직접 API" },
  { id: "bot-sub", name: "나래", preset: 4, authType: "subscription", authLabel: "구독 로그인" },
  { id: "bot-local", name: "소담", preset: 9, authType: "local", authLabel: "로컬 실행" },
];
const mD = [
  {
    id: "bind-1",
    botId: "bot-local",
    connectorId: "conn-telegram-main",
    mode: "읽기·응답",
    ownerOnly: !0,
  },
];
const bD = [
  {
    id: "dev-iphone",
    name: "내 iPhone 16 Pro",
    platform: "iOS",
    scope: "대화·승인",
    lastSeen: "방금 전",
  },
  {
    id: "dev-pixel",
    name: "테스트 Pixel 9",
    platform: "Android",
    scope: "읽기 전용",
    lastSeen: "12분 전",
  },
];
const Ky = [
  {
    id: "ext-review-1",
    name: "외부 리뷰 봇",
    targetId: "review-01",
    endpoint: "https://bot-demo.local/review",
    role: "코드 검토·요약",
    provider: "외부 HTTP 에이전트",
    status: "connected",
    roomIds: "room-alpha, room-release",
    lastChecked: "오후 2:05",
  },
  {
    id: "ext-docs-2",
    name: "문서 정리 봇",
    targetId: "docs-02",
    endpoint: "https://bot-demo.local/docs",
    role: "릴리스 노트 작성",
    provider: "Nara 표준 모델",
    status: "degraded",
    roomIds: "room-docs",
    lastChecked: "오후 1:48",
  },
];
const gD = [
  { label: "운영 알림 봇 (Telegram)", count: "42건", avgMs: "38 ms" },
  { label: "팀 Slack", count: "19건", avgMs: "64 ms" },
  { label: "외부 리뷰 봇", count: "7건", avgMs: "112 ms" },
];
const fD = ["Slack", "Telegram", "Discord", "WhatsApp"];
const yD = /^[a-z0-9][a-z0-9-]{1,31}$/;
const kp = { connected: "연결됨", expired: "만료됨", disconnected: "연결 해제됨" };
const Ci = {
  background: "var(--card)",
  border: "1px solid var(--line)",
  borderRadius: "var(--r3)",
  padding: 14,
  display: "grid",
  gap: 10,
  minWidth: 0,
};
const Gl = {
  background: "var(--s1)",
  border: "1px solid var(--line)",
  borderRadius: "var(--r2)",
  padding: 12,
  display: "grid",
  gap: 8,
  minWidth: 0,
};
const gs = { display: "flex", flexWrap: "wrap", alignItems: "center", gap: 8, minWidth: 0 };
const kn = { display: "grid", gap: 5, fontSize: "var(--t2)", color: "var(--fg2)", minWidth: 0 };
const Nn = {
  background: "var(--s1)",
  border: "1px solid var(--line)",
  borderRadius: "var(--r2)",
  padding: "9px 11px",
  color: "var(--fg)",
  width: "100%",
  minHeight: 38,
};
const xn = {
  display: "flex",
  flexWrap: "wrap",
  justifyContent: "space-between",
  alignItems: "center",
  gap: 8,
  minWidth: 0,
  overflowWrap: "anywhere",
};
const Lc = (l) =>
  l === "ok"
    ? {
        background: "var(--s2)",
        color: "var(--green)",
        border: "1px solid var(--line)",
        borderRadius: 999,
        padding: "2px 9px",
        fontSize: "var(--t1)",
        whiteSpace: "nowrap",
      }
    : l === "warn"
      ? {
          background: "var(--ambs)",
          color: "var(--amb)",
          border: "1px solid var(--line)",
          borderRadius: 999,
          padding: "2px 9px",
          fontSize: "var(--t1)",
          whiteSpace: "nowrap",
        }
      : l === "err"
        ? {
            background: "var(--s2)",
            color: "var(--red)",
            border: "1px solid var(--line)",
            borderRadius: 999,
            padding: "2px 9px",
            fontSize: "var(--t1)",
            whiteSpace: "nowrap",
          }
        : {
            background: "var(--s2)",
            color: "var(--fg2)",
            border: "1px solid var(--line)",
            borderRadius: 999,
            padding: "2px 9px",
            fontSize: "var(--t1)",
            whiteSpace: "nowrap",
          };
const xi = (l) => ({
  background: l === "warn" ? "var(--ambs)" : "var(--s2)",
  border: `1px solid ${l === "err" ? "var(--red)" : l === "ok" ? "var(--green)" : "var(--edge)"}`,
  color:
    l === "err"
      ? "var(--red)"
      : l === "ok"
        ? "var(--green)"
        : l === "warn"
          ? "var(--amb)"
          : "var(--fg)",
  borderRadius: "var(--r2)",
  padding: "9px 11px",
  fontSize: "var(--t2)",
  overflowWrap: "anywhere",
});
const Ps = {
  background: "var(--s2)",
  border: "1px solid var(--line)",
  color: "var(--fg)",
  minHeight: 34,
  padding: "0 11px",
  borderRadius: "var(--r2)",
  whiteSpace: "nowrap",
};
const wr = {
  background: "var(--s2)",
  border: "1px solid var(--red)",
  color: "var(--red)",
  minHeight: 34,
  padding: "0 11px",
  borderRadius: "var(--r2)",
  whiteSpace: "nowrap",
};
function rc() {
  const l = new Date();
  return `${String(l.getHours()).padStart(2, "0")}:${String(l.getMinutes()).padStart(2, "0")}:${String(l.getSeconds()).padStart(2, "0")}`;
}
function Jy({ preset: l, size: i = 28 }) {
  return NaraBots.renderFace(React.createElement, {
    preset: l,
    size: i,
    seed: true,
    display: "inline-block",
    imgCover: true,
  });
}
function qy({ seed: l = "DEMO" }) {
  const i = React.useMemo(() => {
    let r = 0;
    for (let u = 0; u < l.length; u += 1) r = (r * 31 + l.charCodeAt(u)) >>> 0;
    const c = [];
    for (let u = 0; u < 9; u += 1)
      for (let d = 0; d < 9; d += 1)
        (u < 3 && d < 3) || (u < 3 && d > 5) || (u > 5 && d < 3)
          ? (u === 0 ||
              u === 2 ||
              u === 6 ||
              u === 8 ||
              d === 0 ||
              d === 2 ||
              d === 6 ||
              d === 8 ||
              (u === 1 && d === 1) ||
              (u === 1 && d === 7) ||
              (u === 7 && d === 1)) &&
            c.push([u, d])
          : ((r >> ((u * 3 + d) % 24)) + u + d) % 2 === 0 && c.push([u, d]);
    return c;
  }, [l]);
  return e.jsx("svg", {
    role: "img",
    "aria-label": `일회용 페어링 QR (${l})`,
    viewBox: "0 0 9 9",
    style: {
      width: 112,
      height: 112,
      padding: 8,
      borderRadius: "var(--r2)",
      background: "var(--bg)",
      border: "1px solid var(--edge)",
      flex: "none",
    },
    children: i.map(([r, c]) =>
      e.jsx(
        "rect",
        { x: c, y: r, width: 0.92, height: 0.92, rx: 0.14, fill: "var(--fg)" },
        `${r}-${c}`,
      ),
    ),
  });
}
function vD(l) {
  const i = Number(l),
    r = {
      tab: "connections",
      connMenuOpen: !1,
      showTodayUsage: !1,
      disconnectDialogConnId: null,
      wizardOpen: !1,
      channelSubTab: "receive",
      credentialTab: "telegram",
      apiFocus: "keys",
      mobileMode: "web",
      pairingCardOpen: !1,
      pairingExpired: !1,
      extPairingOpen: !1,
      extMintedCode: "",
      detailId: "conn-slack-team",
    };
  return i === 176
    ? { ...r, tab: "connections", connMenuOpen: !0 }
    : i === 212
      ? { ...r, tab: "connections", disconnectDialogConnId: "conn-telegram-main" }
      : i === 526
        ? { ...r, tab: "connections" }
        : i === 527
          ? { ...r, tab: "connections" }
          : i === 926
            ? { ...r, tab: "connections" }
            : i === 927
              ? { ...r, tab: "connections", detailId: "conn-discord-expired" }
              : i === 930
                ? { ...r, tab: "connections" }
                : i === 528
                  ? { ...r, tab: "channels", channelSubTab: "receive" }
                  : i === 540
                    ? {
                        ...r,
                        tab: "channels",
                        channelSubTab: "credentials",
                        credentialTab: "telegram",
                      }
                    : i === 541
                      ? {
                          ...r,
                          tab: "channels",
                          channelSubTab: "credentials",
                          credentialTab: "slack",
                        }
                      : i === 542
                        ? {
                            ...r,
                            tab: "channels",
                            channelSubTab: "credentials",
                            credentialTab: "discord",
                          }
                        : i === 543
                          ? {
                              ...r,
                              tab: "channels",
                              channelSubTab: "credentials",
                              credentialTab: "whatsapp",
                            }
                          : i === 586
                            ? { ...r, tab: "channels", channelSubTab: "bindings" }
                            : i === 552
                              ? { ...r, tab: "api", apiFocus: "keys" }
                              : i === 553
                                ? { ...r, tab: "api", apiFocus: "keys" }
                                : i === 634
                                  ? { ...r, tab: "api", apiFocus: "accounts" }
                                  : i === 189
                                    ? { ...r, tab: "mobile", mobileMode: "gpui" }
                                    : i === 190
                                      ? { ...r, tab: "mobile", mobileMode: "web" }
                                      : i === 628
                                        ? {
                                            ...r,
                                            tab: "mobile",
                                            mobileMode: "web",
                                            pairingCardOpen: !0,
                                            pairingExpired: !1,
                                          }
                                        : i === 630
                                          ? { ...r, tab: "mobile", mobileMode: "web" }
                                          : i === 631
                                            ? {
                                                ...r,
                                                tab: "mobile",
                                                mobileMode: "web",
                                                pairingCardOpen: !0,
                                                pairingExpired: !0,
                                              }
                                            : i === 632
                                              ? {
                                                  ...r,
                                                  tab: "mobile",
                                                  mobileMode: "web",
                                                  pairingCardOpen: !0,
                                                  pairingExpired: !1,
                                                }
                                              : i === 932
                                                ? { ...r, tab: "external" }
                                                : i === 933
                                                  ? {
                                                      ...r,
                                                      tab: "external",
                                                      extMintedCode: "EXT-4402-9Q1P",
                                                    }
                                                  : i === 934
                                                    ? { ...r, tab: "external" }
                                                    : r;
}
async function Xy(l, i) {
  if (i) return { ok: !1 };
  try {
    return typeof navigator < "u" &&
      navigator.clipboard &&
      typeof navigator.clipboard.writeText == "function"
      ? (await navigator.clipboard.writeText(l), { ok: !0 })
      : { ok: !1 };
  } catch {
    return { ok: !1 };
  }
}
function ID({ line: l }) {
  const i = Number(l),
    r = React.useMemo(() => vD(i), [i]),
    c = React.useRef([]);
  React.useEffect(
    () => () => {
      c.current.forEach((K) => clearTimeout(K)), (c.current = []);
    },
    [],
  );
  const u = (K, Ae) => {
      const vt = setTimeout(() => {
        (c.current = c.current.filter((is) => is !== vt)), K();
      }, Ae);
      c.current.push(vt);
    },
    [d, h] = React.useState(r.tab),
    [x, j] = React.useState(Vy),
    [p, y] = React.useState(Vy[0].id),
    [g, S] = React.useState(jD),
    [v, k] = React.useState(""),
    [A, z] = React.useState(0),
    [w, N] = React.useState("오후 2:10"),
    [T, D] = React.useState(r.connMenuOpen),
    [Z, H] = React.useState(r.showTodayUsage),
    [U, W] = React.useState(!1),
    [q, oe] = React.useState(!1),
    [J, se] = React.useState(null),
    [X, F] = React.useState(r.detailId),
    [de, B] = React.useState(!1),
    [Y, Q] = React.useState(null),
    [ee, ce] = React.useState(r.disconnectDialogConnId),
    [O, ne] = React.useState(0),
    [ie, E] = React.useState(r.wizardOpen),
    [L, re] = React.useState(1),
    [pe, Be] = React.useState("Slack"),
    [Ke, Xe] = React.useState("새 Slack 알림 채널"),
    [Ge, De] = React.useState("승인·알림"),
    [Re, Le] = React.useState(null),
    [bt, Pe] = React.useState(r.channelSubTab),
    [jt, He] = React.useState(pD),
    [Ee, lt] = React.useState(!1),
    [Me, tt] = React.useState(!1),
    [it, ft] = React.useState(null),
    [At, Dt] = React.useState(r.credentialTab),
    [Mt, ze] = React.useState({ telegram: "webhook", slack: "webhook", discord: "webhook" }),
    [st, gt] = React.useState({ telegram: !0, slack: !0, discord: !0, whatsapp: !0 }),
    [le, me] = React.useState({
      tgToken: "",
      tgSecret: "",
      slAppToken: "",
      slBotToken: "",
      slSigningSecret: "",
      dcBotToken: "",
      dcPublicKey: "",
      waAccessToken: "",
      waPhoneId: "",
      waVerifyToken: "",
      waAppSecret: "",
    }),
    [et, at] = React.useState({ telegram: null, slack: null, discord: null, whatsapp: null }),
    [It, pt] = React.useState("bot-direct"),
    [St, Et] = React.useState("conn-telegram-main"),
    [Ze, Ie] = React.useState(!1),
    [Ce, Je] = React.useState("읽기·응답"),
    [be, kt] = React.useState(!0),
    [ye, ot] = React.useState(!1),
    [dt, ct] = React.useState(mD),
    [Jt, cs] = React.useState(null),
    [Bs, Ds] = React.useState(r.apiFocus),
    [Vs, ts] = React.useState(""),
    [Os, yn] = React.useState(""),
    [Ys, Ft] = React.useState("ok"),
    [_t, es] = React.useState(!1),
    [zs, fs] = React.useState(null),
    [wn, Ks] = React.useState(["provider.local-demo.apiKey"]),
    [ys, Ls] = React.useState(!1),
    [jn, Qt] = React.useState("Nara Cloud"),
    [Ue, ht] = React.useState(""),
    [Gt, Ot] = React.useState(null),
    [vs, Mn] = React.useState(r.mobileMode),
    [_s, xs] = React.useState(!1),
    [Yt, en] = React.useState(""),
    [Rs, nn] = React.useState(""),
    [tn, Ws] = React.useState(null),
    [ln, je] = React.useState(!0),
    [ge, zt] = React.useState("연결됨 (Tailscale 정상)"),
    [Cs, js] = React.useState("VPN 확인됨 · 사설망 경로 정상 · 24ms"),
    [an, Rt] = React.useState(!1),
    [Hs, ps] = React.useState(0),
    [Rn, cl] = React.useState("대화·승인"),
    [An, tl] = React.useState(r.pairingCardOpen),
    [gi, Fs] = React.useState(r.pairingExpired),
    [Xl, ke] = React.useState(1),
    [rt, Pt] = React.useState(!0),
    [sl, Bl] = React.useState(!1),
    [Cn, Us] = React.useState(null),
    [Ln, Dn] = React.useState(bD),
    [Sn, Jn] = React.useState(null),
    [Ol, rn] = React.useState(Ky),
    [xl, Js] = React.useState(Ky[0].id),
    [Zn, Zs] = React.useState(r.extPairingOpen),
    [us, cn] = React.useState(r.extMintedCode),
    [Un, qs] = React.useState(null),
    [Xt, Xs] = React.useState({
      endpoint: "",
      id: "",
      name: "",
      role: "",
      provider: "외부 HTTP 에이전트",
      code: r.extMintedCode || "",
    }),
    [Sl, Hn] = React.useState(null),
    [Qs, Gn] = React.useState(null),
    [jl, kl] = React.useState(null),
    [$l, Nl] = React.useState(0),
    [$, Ye] = React.useState(null),
    yt = x.find((K) => K.id === p) || x[0],
    Ss = g.filter((K) => {
      const Ae = v.trim().toLowerCase();
      return Ae ? K.name.toLowerCase().includes(Ae) || K.channel.toLowerCase().includes(Ae) : !0;
    }),
    ks = g.find((K) => K.id === X) || g[0],
    ol = g.find((K) => K.id === ee) || null,
    wl = Ze ? [] : g.filter((K) => K.status === "connected"),
    Vt = Ol.find((K) => K.id === xl) || Ol[0] || null,
    Ml = `NARA-4402-${String(Xl).padStart(2, "0")}K`,
    Al = `nara-pair://local-demo/pair?scope=${encodeURIComponent(Rn)}&seq=${Xl}`,
    gl = `nara://connect?demo=1&seq=${Xl}`,
    nl = (K) => {
      y(K),
        ee &&
          (ce(null),
          se({
            tone: "warn",
            text: "계정이 바뀌어 이전 연결 해제 확인창을 닫았어요. 해제 요청은 보내지 않았어요.",
          }));
    },
    _l = () => {
      D(!1), H(!0), se({ tone: "ok", text: "오늘 사용량으로 이동하고 연결 메뉴를 닫았어요." });
    },
    Dl = () => {
      const K = rc();
      z((Ae) => Ae + 1), N(K), se({ tone: "ok", text: `연결 목록을 다시 확인했어요 (${K}).` });
    },
    fi = () => {
      Be("Slack"), re(1), E(!0), Le(null);
    },
    qn = () => {
      const K = Ke.trim() || `새 ${pe} 연결`,
        Ae = {
          id: `conn-wiz-${g.length + 1}`,
          name: K,
          channel: pe,
          accountId: p,
          status: "connected",
          lastChecked: rc(),
          latencyMs: 41,
          summary: `${Ge} 범위로 추가한 ${pe} 연결이에요.`,
          detail: "시제품 마법사로 등록됨 · 즉시 사용 가능",
        };
      S((vt) => [Ae, ...vt]), F(Ae.id), E(!1), Le({ tone: "ok", text: `${K} 연결을 추가했어요.` });
    },
    pl = () => {
      if (!ol) return;
      const K = ol.name;
      ne((Ae) => Ae + 1),
        S((Ae) =>
          Ae.map((vt) =>
            vt.id === ol.id ? { ...vt, status: "disconnected", latencyMs: null } : vt,
          ),
        ),
        ce(null),
        se({ tone: "ok", text: `${K} 연결만 해제했어요. 다른 연결은 그대로 유지돼요.` });
    },
    ai = () => {
      if (!ks) return;
      const K = rc(),
        Ae = ks.status === "connected" ? 42 : null;
      S((vt) => vt.map((is) => (is.id === ks.id ? { ...is, lastChecked: K, latencyMs: Ae } : is))),
        Q({
          tone: ks.status === "connected" ? "ok" : "warn",
          text:
            ks.status === "connected"
              ? `상태 검사 완료 · 정상 (${Ae}ms · ${K})`
              : `상태 검사 완료 · 현재 ${kp[ks.status]} 상태예요.`,
        });
    },
    ri = () => {
      if (!ks) return;
      const K = rc();
      S((Ae) =>
        Ae.map((vt) =>
          vt.id === ks.id ? { ...vt, status: "connected", lastChecked: K, latencyMs: 51 } : vt,
        ),
      ),
        B(!1),
        Q({ tone: "ok", text: `${ks.name} 재연결을 완료했어요.` });
    },
    Tl = () => {
      if (!ks) return;
      const K = rc();
      S((Ae) =>
        Ae.map((vt) =>
          vt.id === ks.id ? { ...vt, status: "connected", lastChecked: K, latencyMs: 47 } : vt,
        ),
      ),
        Q({ tone: "ok", text: `${ks.name} 연결을 시작했어요.` });
    },
    En = () => {
      ks &&
        (ne((K) => K + 1),
        S((K) =>
          K.map((Ae) =>
            Ae.id === ks.id ? { ...Ae, status: "disconnected", latencyMs: null } : Ae,
          ),
        ),
        B(!1),
        Q({ tone: "ok", text: `${ks.name} 연결을 해제했어요.` }));
    },
    ml = (K) => {
      if (K.gateBlocked) return;
      if (Ee) {
        ft({
          tone: "err",
          text: `${K.name}: 서버가 요청을 거절했어요 (권한 정책 충돌). 스위치는 그대로 유지했어요.`,
        });
        return;
      }
      const Ae = !K.autoReceive;
      He((vt) =>
        vt.map((is) =>
          is.id !== K.id
            ? is
            : Ae
              ? { ...is, autoReceive: !0, receiving: !is.lastError }
              : { ...is, autoReceive: !1, receiving: !1 },
        ),
      ),
        ft({
          tone: "ok",
          text: Ae ? `${K.name} 메시지 받기를 켰어요.` : `${K.name}: 보내기만 모드로 바꿨어요.`,
        });
    },
    G = (K) => {
      if (K === "telegram") {
        if (!le.tgToken.trim()) {
          at((Ae) => ({ ...Ae, telegram: { tone: "err", text: "Bot Token을 입력하세요" } }));
          return;
        }
        at((Ae) => ({
          ...Ae,
          telegram: {
            tone: "ok",
            text:
              Mt.telegram === "webhook" && !le.tgSecret.trim()
                ? "Telegram 자격증명을 저장했어요 (Webhook Secret 비움 허용)."
                : "Telegram 자격증명을 저장했어요.",
          },
        }));
        return;
      }
      if (K === "slack") {
        if (!le.slBotToken.trim()) {
          at((Ae) => ({ ...Ae, slack: { tone: "err", text: "Bot Token을 입력하세요" } }));
          return;
        }
        at((Ae) => ({
          ...Ae,
          slack: {
            tone: "ok",
            text:
              Mt.slack === "webhook" && !le.slSigningSecret.trim()
                ? "Slack 자격증명을 저장했어요 (Signing Secret 비움 허용)."
                : "Slack 자격증명을 저장했어요.",
          },
        }));
        return;
      }
      if (K === "discord") {
        if (!le.dcBotToken.trim()) {
          at((Ae) => ({ ...Ae, discord: { tone: "err", text: "Bot Token을 입력하세요" } }));
          return;
        }
        at((Ae) => ({
          ...Ae,
          discord: {
            tone: "ok",
            text:
              Mt.discord === "webhook" && !le.dcPublicKey.trim()
                ? "Discord 자격증명을 저장했어요 (Public Key 비움 허용)."
                : "Discord 자격증명을 저장했어요.",
          },
        }));
        return;
      }
      if (K === "whatsapp") {
        if (!le.waAccessToken.trim() || !le.waPhoneId.trim() || !le.waAppSecret.trim()) {
          at((Ae) => ({ ...Ae, whatsapp: { tone: "err", text: "모두 입력하세요" } }));
          return;
        }
        gt((Ae) => ({ ...Ae, whatsapp: !1 })),
          at((Ae) => ({
            ...Ae,
            whatsapp: {
              tone: "ok",
              text: le.waVerifyToken.trim()
                ? "WhatsApp 자격증명을 저장하고 폼을 닫았어요."
                : "WhatsApp 자격증명을 저장하고 폼을 닫았어요 (Verify Token 비움 허용).",
            },
          }));
      }
    },
    _e = () => {
      if (wl.length === 0 || ye) return;
      const K = fu.find((vt) => vt.id === It) || fu[0];
      if ((K.authType === "direct_api" || K.authType === "subscription") && !be) {
        cs({ tone: "err", text: `${K.authLabel} 봇에서는 '나만 말을 걸 수 있게'를 끌 수 없어요.` });
        return;
      }
      const Ae = wl.find((vt) => vt.id === St) || wl[0];
      ot(!0),
        cs({ tone: "info", text: "연결 설정을 저장하고 있어요…" }),
        u(() => {
          ot(!1),
            ct((vt) => [
              {
                id: `bind-${Date.now()}`,
                botId: K.id,
                connectorId: Ae.id,
                mode: Ce,
                ownerOnly: be,
              },
              ...vt,
            ]),
            cs({ tone: "ok", text: `${K.name} 봇에 ${Ae.name} (${Ce}) 연결을 추가했어요.` });
        }, 220);
    },
    xt = () => {
      const K = Vs.trim();
      if (!yD.test(K)) {
        fs({
          tone: "err",
          text: "슬러그 형식이 올바르지 않아요. 영문 소문자, 숫자, 하이픈(-)으로 2~32자를 입력하세요.",
        });
        return;
      }
      if (!Os.trim()) {
        fs({ tone: "err", text: "저장할 API 키 값을 입력하세요." });
        return;
      }
      yn(""), es(!0), fs({ tone: "info", text: `provider.${K}.apiKey 저장 중…` });
      const Ae = Ys;
      u(() => {
        if ((es(!1), Ae === "fail")) {
          fs({
            tone: "err",
            text: `provider.${K}.apiKey 저장에 실패했어요. 잠시 뒤 다시 시도하세요.`,
          });
          return;
        }
        const vt = `provider.${K}.apiKey`;
        Ks((is) => (is.includes(vt) ? is : [vt, ...is])), fs({ tone: "ok", text: `${vt} 저장됨` });
      }, 450);
    },
    Tt = () => {
      const K = Ue.trim() || `${jn} 로컬 계정`,
        Ae = { id: `acct-${Date.now()}`, label: K, service: jn, status: "오프라인 예시 등록" };
      j((vt) => [...vt, Ae]),
        Ls(!1),
        ht(""),
        Ot({ tone: "ok", text: `${jn} 계정 항목을 목록에 추가했어요 (실제 로그인 없음).` });
    },
    Qn = () => {
      an ||
        (Rt(!0),
        u(() => {
          const K = Hs + 1,
            Ae = 18 + (K % 5) * 6,
            vt = rc();
          ps(K),
            zt(ln ? `연결됨 (재확인 ${K}회 · ${vt})` : `꺼짐 (재확인 ${K}회 · ${vt})`),
            js(
              ln
                ? `VPN 확인됨 · 사설망 경로 정상 · ${Ae}ms`
                : "VPN 비활성 · 모바일 인그레스가 꺼져 있어요",
            ),
            Rt(!1),
            Jn({ tone: "ok", text: `Tailscale과 VPN 상태를 다시 확인했어요 (${Ae}ms).` });
        }, 350));
    },
    Xn = () => {
      ke((K) => K + 1),
        Fs(!1),
        tl(!0),
        Us(null),
        Jn({ tone: "ok", text: `새 페어링 QR을 만들었어요 (권한 범위: ${Rn}).` });
    },
    yi = async (K, Ae) => {
      (await Xy(Ae, sl)).ok
        ? Us({
            tone: "ok",
            text:
              K === "uri" ? "URI를 클립보드에 복사했어요." : "모바일 링크를 클립보드에 복사했어요.",
          })
        : Us({
            tone: "err",
            text:
              K === "uri"
                ? "URI 복사에 실패했어요. 클립보드 권한을 확인하세요."
                : "모바일 링크 복사에 실패했어요. 클립보드 권한을 확인하세요.",
          });
    },
    os = () => {
      const K = Rs.trim() || Yt;
      if (!K) {
        Ws({ tone: "err", text: "먼저 일회용 QR을 발급하거나 페어링 코드를 입력하세요." });
        return;
      }
      const Ae = {
        id: `dev-gpui-${Date.now()}`,
        name: `모바일 기기 (${K.slice(-4)})`,
        platform: "iOS",
        scope: "대화·승인",
        lastSeen: "방금 연결됨",
      };
      Dn((vt) => [Ae, ...vt]), nn(""), Ws({ tone: "ok", text: `${Ae.name} 세션을 추가했어요.` });
    },
    fl = (K) => {
      const Ae = Ln.length;
      Dn([]), en("");
      const vt =
        Ae > 0 ? `연결 기기 ${Ae}건의 세션을 모두 회수했어요.` : "회수할 활성 기기 세션이 없어요.";
      Ws({ tone: "ok", text: vt });
    },
    ls = () => {
      const Ae = `EXT-4402-${`${Math.floor(10 + Math.random() * 89)}X${Math.floor(1 + Math.random() * 8)}`}`;
      cn(Ae),
        Xs((vt) => ({ ...vt, code: Ae })),
        qs({ tone: "ok", text: "새 연결 코드를 발급했어요." });
    },
    vn = async () => {
      if (!us) {
        qs({ tone: "err", text: "먼저 연결 코드를 발급하세요." });
        return;
      }
      const K = await Xy(us, !1);
      qs(
        K.ok
          ? { tone: "ok", text: "연결 코드를 클립보드에 복사했어요." }
          : { tone: "err", text: "클립보드 권한이 없어 복사하지 못했어요." },
      );
    },
    Ll = () => {
      cn(""), Zs(!1), qs({ tone: "warn", text: "연결 코드 발급을 취소하고 창을 닫았어요." });
    },
    Pa = () => {
      Zs(!1),
        qs({ tone: "ok", text: "창을 닫았어요. 발급된 코드는 등록 폼에서 이어서 쓸 수 있어요." });
    },
    la = () => {
      const K = Xt.endpoint.trim(),
        Ae = Xt.id.trim(),
        vt = Xt.name.trim(),
        is = Xt.role.trim(),
        aa = Xt.code.trim();
      if (!K || !Ae || !vt || !is || !aa) {
        Hn({ tone: "err", text: "대상 주소, 식별자, 이름, 역할, 연결 코드를 모두 입력하세요." });
        return;
      }
      if (!/^https?:\/\/.+/.test(K)) {
        Hn({ tone: "err", text: "대상 주소는 http:// 또는 https://로 시작해야 해요." });
        return;
      }
      const Di = {
        id: `ext-${Ae}-${Ol.length + 1}`,
        name: vt,
        targetId: Ae,
        endpoint: K,
        role: is,
        provider: Xt.provider,
        status: "connected",
        roomIds: "room-new",
        lastChecked: rc(),
      };
      rn((ki) => [Di, ...ki]), Js(Di.id), Hn({ tone: "ok", text: `${vt} 외부 봇을 연결했어요.` });
    },
    ia = () => {
      const K = rc();
      Nl((Ae) => Ae + 1),
        rn((Ae) => Ae.map((vt) => ({ ...vt, lastChecked: K }))),
        Ye({ tone: "ok", text: `외부 봇 목록을 다시 조회했어요 (${K}).` });
    },
    ka = () => {
      if (!Vt) return;
      const K = rc();
      rn((Ae) =>
        Ae.map((vt) => (vt.id === Vt.id ? { ...vt, status: "connected", lastChecked: K } : vt)),
      ),
        Gn(null),
        Ye({ tone: "ok", text: `${Vt.name} 외부 봇을 재연결했어요.` });
    },
    Na = () => {
      if (!Vt) return;
      const K = Vt.roomIds
        .split(",")
        .map((Ae) => Ae.trim())
        .filter(Boolean);
      if (K.length === 0) {
        Ye({ tone: "err", text: "접근 가능한 방 ID를 1개 이상 입력하세요." });
        return;
      }
      kl({ botName: Vt.name, targetId: Vt.targetId, rooms: K });
    },
    Qi = () => {
      var vt;
      if (!Vt) return;
      const K = Vt.name,
        Ae = Ol.filter((is) => is.id !== Vt.id);
      rn(Ae),
        Js(((vt = Ae[0]) == null ? void 0 : vt.id) || ""),
        Gn(null),
        kl(null),
        Ye({ tone: "ok", text: `${K} 외부 봇 연결을 해제했어요.` });
    };
  return e.jsxs("div", {
    style: { display: "grid", gap: 12, minWidth: 0, width: "100%" },
    children: [
      e.jsx("div", {
        className: "bar",
        role: "tablist",
        "aria-label": "연결 하위 화면",
        style: gs,
        children: [
          ["connections", "연결 목록"],
          ["channels", "채널 설정"],
          ["api", "API 키 · 계정"],
          ["mobile", "모바일 페어링"],
          ["external", "외부 봇"],
        ].map(([K, Ae]) =>
          e.jsx(
            NaraControls.Button,
            {
              type: "button",
              role: "tab",
              "aria-selected": d === K,
              className: d === K ? "primary" : void 0,
              style: d === K ? void 0 : Ps,
              onClick: () => h(K),
              children: Ae,
            },
            K,
          ),
        ),
      }),
      d === "connections" &&
        e.jsxs("div", {
          style: { display: "grid", gap: 12, minWidth: 0 },
          children: [
            e.jsxs("div", {
              className: "unit",
              style: Ci,
              children: [
                e.jsxs("div", {
                  className: "pair",
                  style: xn,
                  children: [
                    e.jsx("h3", { children: "연결" }),
                    e.jsx("span", { style: Lc("ok"), children: yt.label }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: kn,
                  children: [
                    "현재 계정 전환",
                    e.jsx(NaraControls.Select, {
                      "aria-label": "현재 계정 전환",
                      style: Nn,
                      value: p,
                      onChange: (K) => nl(K.target.value),
                      children: x.map((K) =>
                        e.jsx(NaraControls.Option, { value: K.id, children: K.label }, K.id),
                      ),
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  style: gs,
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      style: Ps,
                      "aria-expanded": T,
                      onClick: () => D((K) => !K),
                      children: "연결 메뉴",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "connections-refresh-btn",
                      style: Ps,
                      onClick: Dl,
                      children: "새로고침",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "channels-open-wizard-btn",
                      className: "primary",
                      onClick: fi,
                      children: "연결 추가",
                    }),
                  ],
                }),
                e.jsx("p", {
                  children: e.jsxs("small", {
                    children: ["마지막 확인: ", w, " · 새로고침 ", A, "회 · 해제 요청 ", O, "회"],
                  }),
                }),
                J &&
                  e.jsx("div", {
                    role: J.tone === "err" ? "alert" : "status",
                    style: xi(J.tone),
                    children: J.text,
                  }),
                T &&
                  e.jsxs("div", {
                    className: "unit",
                    role: "menu",
                    "aria-label": "연결 메뉴 항목",
                    style: Gl,
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        role: "menuitem",
                        "data-testid": "connection-today",
                        className: "primary",
                        onClick: _l,
                        children: "오늘 사용량",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        role: "menuitem",
                        style: Ps,
                        onClick: () => {
                          D(!1), H(!1);
                        },
                        children: "메뉴 닫기",
                      }),
                    ],
                  }),
              ],
            }),
            Z &&
              e.jsxs("div", {
                className: "unit",
                role: "region",
                "aria-label": "오늘 사용량",
                style: Ci,
                children: [
                  e.jsxs("div", {
                    className: "pair",
                    style: xn,
                    children: [
                      e.jsx("h3", { children: "오늘 사용량" }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        style: Ps,
                        onClick: () => H(!1),
                        children: "연결 목록으로 돌아가기",
                      }),
                    ],
                  }),
                  e.jsx("p", {
                    children: e.jsx("small", {
                      children: "오늘 하루 동안 주고받은 메시지 건수와 평균 응답 시간이에요.",
                    }),
                  }),
                  gD.map((K) =>
                    e.jsxs(
                      "div",
                      {
                        className: "pair",
                        style: { ...xn, borderTop: "1px solid var(--line)", paddingTop: 8 },
                        children: [
                          e.jsx("span", { children: K.label }),
                          e.jsxs("span", { children: [K.count, " · ", K.avgMs] }),
                        ],
                      },
                      K.label,
                    ),
                  ),
                ],
              }),
            ie &&
              e.jsxs(NaraControls.DialogPanel, {
                className: "unit",
                role: "dialog",
                "aria-label": `외부 채널 연결 (${L}/3)`,
                style: Ci,
                children: [
                  e.jsxs("div", {
                    className: "pair",
                    style: xn,
                    children: [
                      e.jsxs("h3", { children: ["외부 채널 연결 (", L, "/3)"] }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        style: Ps,
                        onClick: () => E(!1),
                        children: "닫기",
                      }),
                    ],
                  }),
                  L === 1 &&
                    e.jsxs("div", {
                      style: { display: "grid", gap: 10 },
                      children: [
                        e.jsx("p", {
                          children: e.jsx("small", { children: "연결할 외부 메신저를 고르세요." }),
                        }),
                        e.jsx("div", {
                          className: "bar",
                          style: gs,
                          children: fD.map((K) =>
                            e.jsx(
                              NaraControls.Button,
                              {
                                type: "button",
                                "aria-pressed": pe === K,
                                className: pe === K ? "primary" : void 0,
                                style: pe === K ? void 0 : Ps,
                                onClick: () => Be(K),
                                children: K,
                              },
                              K,
                            ),
                          ),
                        }),
                        e.jsx("div", {
                          className: "bar",
                          style: gs,
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            onClick: () => re(2),
                            children: "다음 (2/3)",
                          }),
                        }),
                      ],
                    }),
                  L === 2 &&
                    e.jsxs("div", {
                      style: { display: "grid", gap: 10 },
                      children: [
                        e.jsxs(NaraControls.Label, {
                          style: kn,
                          children: [
                            "연결 이름",
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              style: Nn,
                              value: Ke,
                              onChange: (K) => Xe(K.target.value),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: kn,
                          children: [
                            "허용 범위",
                            e.jsxs(NaraControls.Select, {
                              style: Nn,
                              value: Ge,
                              onChange: (K) => De(K.target.value),
                              children: [
                                e.jsx(NaraControls.Option, { value: "승인·알림", children: "승인·알림" }),
                                e.jsx(NaraControls.Option, { value: "알림 전용", children: "알림 전용" }),
                                e.jsx(NaraControls.Option, { value: "대화·승인", children: "대화·승인" }),
                              ],
                            }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          style: gs,
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              style: Ps,
                              onClick: () => re(1),
                              children: "이전",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              onClick: () => re(3),
                              children: "다음 (3/3)",
                            }),
                          ],
                        }),
                      ],
                    }),
                  L === 3 &&
                    e.jsxs("div", {
                      style: { display: "grid", gap: 10 },
                      children: [
                        e.jsxs("div", {
                          className: "pair",
                          style: xn,
                          children: [
                            e.jsx("span", { children: "선택 채널" }),
                            e.jsx("strong", { children: pe }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "pair",
                          style: xn,
                          children: [
                            e.jsx("span", { children: "연결 이름" }),
                            e.jsx("strong", { children: Ke }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "pair",
                          style: xn,
                          children: [
                            e.jsx("span", { children: "허용 범위" }),
                            e.jsx("strong", { children: Ge }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          style: gs,
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              style: Ps,
                              onClick: () => re(2),
                              children: "이전",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              onClick: qn,
                              children: "연결 마치기",
                            }),
                          ],
                        }),
                      ],
                    }),
                ],
              }),
            Re && e.jsx("div", { role: "status", style: xi(Re.tone), children: Re.text }),
            ol &&
              e.jsxs(NaraControls.DialogPanel, {
                className: "unit",
                role: "dialog",
                "aria-label": "연결 해제 확인",
                style: Ci,
                children: [
                  e.jsx("h3", { children: "연결 해제 확인" }),
                  e.jsx("p", {
                    children: e.jsxs("small", {
                      children: [
                        e.jsx("strong", { children: ol.name }),
                        " (",
                        ol.channel,
                        ") 연결만 해제할까요? 다른 연결은 그대로 남아요.",
                      ],
                    }),
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: gs,
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "connector-disconnect-manage",
                        style: Ps,
                        onClick: () => {
                          F(ol.id),
                            ce(null),
                            se({
                              tone: "info",
                              text: "해제 요청을 보내지 않고 관리 화면으로 이동했어요.",
                            });
                        },
                        children: "관리로 이동",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "connector-disconnect-cancel",
                        style: Ps,
                        onClick: () => {
                          ce(null),
                            se({
                              tone: "info",
                              text: "연결 해제를 취소했어요. 해제 요청은 보내지 않았어요.",
                            });
                        },
                        children: "취소",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "connector-disconnect-confirm",
                        style: wr,
                        onClick: pl,
                        children: "해제 확인",
                      }),
                    ],
                  }),
                ],
              }),
            e.jsxs("div", {
              className: "unit",
              style: Ci,
              children: [
                e.jsxs("div", {
                  className: "pair",
                  style: xn,
                  children: [
                    e.jsx("h3", { children: "연결 목록" }),
                    e.jsxs("span", { style: Lc("neutral"), children: [Ss.length, "개 표시"] }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: kn,
                  children: [
                    "연결 이름 검색",
                    e.jsx(NaraControls.Input, {
                      type: "search",
                      "data-testid": "connections-search-input",
                      style: Nn,
                      placeholder: "예: Telegram, 팀 Slack",
                      value: v,
                      onChange: (K) => k(K.target.value),
                    }),
                  ],
                }),
                Ss.length === 0
                  ? e.jsx("p", {
                      children: e.jsx("small", { children: "검색어와 맞는 연결이 없어요." }),
                    })
                  : Ss.map((K) =>
                      e.jsxs(
                        "div",
                        {
                          style: Gl,
                          children: [
                            e.jsxs("div", {
                              className: "pair",
                              style: xn,
                              children: [
                                e.jsx("strong", { children: K.name }),
                                e.jsx("span", {
                                  style: Lc(
                                    K.status === "connected"
                                      ? "ok"
                                      : K.status === "expired"
                                        ? "warn"
                                        : "err",
                                  ),
                                  children: kp[K.status],
                                }),
                              ],
                            }),
                            e.jsx("p", {
                              children: e.jsxs("small", {
                                children: [K.channel, " · ", K.summary],
                              }),
                            }),
                            e.jsxs("div", {
                              className: "bar",
                              style: gs,
                              children: [
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  style: Ps,
                                  onClick: () => {
                                    F(K.id), B(!1), Q(null);
                                  },
                                  children: "상세 보기",
                                }),
                                K.status === "connected" &&
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    style: wr,
                                    onClick: () => ce(K.id),
                                    children: "해제 요청",
                                  }),
                              ],
                            }),
                          ],
                        },
                        K.id,
                      ),
                    ),
              ],
            }),
            ks &&
              e.jsxs("div", {
                className: "unit",
                role: "region",
                "aria-label": "연결 상세",
                style: Ci,
                children: [
                  e.jsxs("div", {
                    className: "pair",
                    style: xn,
                    children: [
                      e.jsxs("h3", { children: ["연결 상세 · ", ks.name] }),
                      e.jsx("span", {
                        style: Lc(
                          ks.status === "connected"
                            ? "ok"
                            : ks.status === "expired"
                              ? "warn"
                              : "err",
                        ),
                        children: kp[ks.status],
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    style: xn,
                    children: [
                      e.jsx("span", { children: "채널" }),
                      e.jsx("span", { children: ks.channel }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    style: xn,
                    children: [
                      e.jsx("span", { children: "최근 확인" }),
                      e.jsx("span", { children: ks.lastChecked }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    style: xn,
                    children: [
                      e.jsx("span", { children: "응답 시간" }),
                      e.jsx("span", { children: ks.latencyMs ? `${ks.latencyMs}ms` : "확인 불가" }),
                    ],
                  }),
                  e.jsx("p", { children: e.jsx("small", { children: ks.detail }) }),
                  e.jsxs("div", {
                    className: "bar",
                    style: gs,
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "connections-channel-check-btn",
                        style: Ps,
                        onClick: ai,
                        children: "상태 검사",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "connections-channel-manage-btn",
                        style: Ps,
                        onClick: () => {
                          h("channels"), Pe("credentials");
                        },
                        children: "관리",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "connections-channel-reconnect-btn",
                        className: "primary",
                        onClick: ri,
                        children: "재연결",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "connections-channel-connect-btn",
                        style: Ps,
                        onClick: Tl,
                        children: "연결하기",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "connections-channel-disconnect-btn",
                        style: wr,
                        onClick: () => B(!0),
                        children: "해제",
                      }),
                    ],
                  }),
                  de &&
                    e.jsxs(NaraControls.DialogPanel, {
                      style: Gl,
                      role: "alertdialog",
                      "aria-label": "채널 해제 확인",
                      children: [
                        e.jsx("p", {
                          children: e.jsxs("small", {
                            children: [ks.name, " 연결을 정말 해제할까요?"],
                          }),
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          style: gs,
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              style: Ps,
                              onClick: () => B(!1),
                              children: "취소",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-testid": "connections-channel-disconnect-confirm",
                              style: wr,
                              onClick: En,
                              children: "해제 확인",
                            }),
                          ],
                        }),
                      ],
                    }),
                  Y && e.jsx("div", { role: "status", style: xi(Y.tone), children: Y.text }),
                ],
              }),
            e.jsxs("div", {
              className: "unit",
              style: Ci,
              children: [
                e.jsx("h3", { children: "채널 표시 항목" }),
                e.jsxs("div", {
                  className: "bar",
                  style: gs,
                  children: [
                    e.jsxs(NaraControls.Button, {
                      type: "button",
                      "data-testid": "channels-personal-toggle",
                      "aria-expanded": U,
                      style: Ps,
                      onClick: () => W((K) => !K),
                      children: ["개인 항목 ", U ? "접기" : "펼치기"],
                    }),
                    e.jsxs(NaraControls.Button, {
                      type: "button",
                      "data-testid": "channels-advanced-toggle",
                      "aria-expanded": q,
                      style: Ps,
                      onClick: () => oe((K) => !K),
                      children: ["고급 항목 ", q ? "접기" : "펼치기"],
                    }),
                  ],
                }),
                U &&
                  e.jsxs("div", {
                    style: Gl,
                    role: "region",
                    "aria-label": "개인 채널 항목",
                    children: [
                      e.jsxs("div", {
                        className: "pair",
                        style: xn,
                        children: [
                          e.jsx("span", { children: "개인 메모 Telegram" }),
                          e.jsx("span", { children: "켜짐" }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "pair",
                        style: xn,
                        children: [
                          e.jsx("span", { children: "개인 일정 알림" }),
                          e.jsx("span", { children: "매일 오전 9시" }),
                        ],
                      }),
                    ],
                  }),
                q &&
                  e.jsxs("div", {
                    style: Gl,
                    role: "region",
                    "aria-label": "고급 채널 항목",
                    children: [
                      e.jsxs("div", {
                        className: "pair",
                        style: xn,
                        children: [
                          e.jsx("span", { children: "웹훅 서명 검증" }),
                          e.jsx("span", { children: "필수" }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "pair",
                        style: xn,
                        children: [
                          e.jsx("span", { children: "재시도 간격" }),
                          e.jsx("span", { children: "15초 · 최대 3회" }),
                        ],
                      }),
                    ],
                  }),
              ],
            }),
          ],
        }),
      d === "channels" &&
        e.jsxs("div", {
          style: { display: "grid", gap: 12, minWidth: 0 },
          children: [
            e.jsx("div", {
              className: "bar",
              role: "tablist",
              "aria-label": "채널 설정 하위 탭",
              style: gs,
              children: [
                ["receive", "연결 관리 (수신)"],
                ["credentials", "프로바이더 자격증명"],
                ["bindings", "봇별 채널 · 계정 연결"],
              ].map(([K, Ae]) =>
                e.jsx(
                  NaraControls.Button,
                  {
                    type: "button",
                    role: "tab",
                    "aria-selected": bt === K,
                    className: bt === K ? "primary" : void 0,
                    style: bt === K ? void 0 : Ps,
                    onClick: () => Pe(K),
                    children: Ae,
                  },
                  K,
                ),
              ),
            }),
            bt === "receive" &&
              e.jsxs("div", {
                className: "unit",
                style: Ci,
                children: [
                  e.jsx("h3", { children: "텔레그램 메시지 받기" }),
                  e.jsx("p", {
                    children: e.jsx("small", {
                      children: "폴링 방식 Telegram 연결마다 수신 상태를 따로 보여 줘요.",
                    }),
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: gs,
                    children: [
                      e.jsxs(NaraControls.Label, {
                        style: { ...gs, fontSize: "var(--t1)", color: "var(--fg3)" },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            checked: Ee,
                            onChange: (K) => lt(K.target.checked),
                          }),
                          "서버 거절 시뮬레이션",
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        style: { ...gs, fontSize: "var(--t1)", color: "var(--fg3)" },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            checked: Me,
                            onChange: (K) => tt(K.target.checked),
                          }),
                          "연결된 봇 없음 보기",
                        ],
                      }),
                    ],
                  }),
                  Me
                    ? e.jsx("div", {
                        style: Gl,
                        role: "status",
                        children:
                          "연결된 Telegram 봇이 없어요. 연결 목록에서 봇을 먼저 추가하세요.",
                      })
                    : jt.map((K) => {
                        const Ae = typeof K.autoReceive == "boolean";
                        let vt = "",
                          is = "neutral";
                        return (
                          Ae &&
                            (K.autoReceive
                              ? K.gateBlocked || K.lastError || !K.receiving
                                ? ((vt = "지금은 받지 않아요"), (is = "warn"))
                                : ((vt = "받는 중"), (is = "ok"))
                              : ((vt = "보내기만"), (is = "neutral"))),
                          e.jsxs(
                            "div",
                            {
                              style: Gl,
                              role: "group",
                              "aria-label": K.name,
                              children: [
                                e.jsxs("div", {
                                  className: "pair",
                                  style: xn,
                                  children: [
                                    e.jsxs("div", {
                                      style: gs,
                                      children: [
                                        e.jsx(Jy, { preset: K.preset, size: 26 }),
                                        e.jsx("strong", { children: K.name }),
                                      ],
                                    }),
                                    Ae && e.jsx("span", { style: Lc(is), children: vt }),
                                  ],
                                }),
                                e.jsxs(NaraControls.Label, {
                                  style: { ...xn, fontSize: "var(--t2)", color: "var(--fg2)" },
                                  children: [
                                    e.jsx("span", { children: "메시지 받기" }),
                                    e.jsx(ToggleSwitch, { label: `${K.name} 메시지 받기`, on: !!K.autoReceive, "data-testid": `telegram-receive-switch-${K.id}`, disabled: K.gateBlocked, update: () => ml(K) }),
                                  ],
                                }),
                                Ae &&
                                  !K.autoReceive &&
                                  e.jsx("p", {
                                    children: e.jsx("small", {
                                      children: "꺼져 있어요. 봇이 보내는 글만 올라가요.",
                                    }),
                                  }),
                                K.gateBlocked &&
                                  e.jsx("p", {
                                    children: e.jsx("small", {
                                      children: "차단 중(gate.blocked)에는 스위치를 끌 수 없어요.",
                                    }),
                                  }),
                                K.lastError &&
                                  e.jsxs("div", {
                                    style: xi("warn"),
                                    children: [
                                      e.jsx("strong", { children: "최근 오류" }),
                                      " · ",
                                      K.lastError,
                                    ],
                                  }),
                              ],
                            },
                            K.id,
                          )
                        );
                      }),
                  it &&
                    e.jsx("div", {
                      role: it.tone === "err" ? "alert" : "status",
                      style: xi(it.tone),
                      children: it.text,
                    }),
                ],
              }),
            bt === "credentials" &&
              e.jsxs("div", {
                className: "unit",
                style: Ci,
                children: [
                  e.jsx("h3", { children: "프로바이더 자격증명" }),
                  e.jsx("div", {
                    className: "bar",
                    role: "tablist",
                    "aria-label": "프로바이더 카드",
                    style: gs,
                    children: [
                      ["telegram", "Telegram"],
                      ["slack", "Slack"],
                      ["discord", "Discord"],
                      ["whatsapp", "WhatsApp"],
                    ].map(([K, Ae]) =>
                      e.jsx(
                        NaraControls.Button,
                        {
                          type: "button",
                          role: "tab",
                          "aria-selected": At === K,
                          className: At === K ? "primary" : void 0,
                          style: At === K ? void 0 : Ps,
                          onClick: () => Dt(K),
                          children: Ae,
                        },
                        K,
                      ),
                    ),
                  }),
                  At === "telegram" &&
                    e.jsxs("div", {
                      style: Gl,
                      children: [
                        e.jsx("div", {
                          className: "bar",
                          style: gs,
                          children: ["polling", "webhook"].map((K) =>
                            e.jsx(
                              NaraControls.Button,
                              {
                                type: "button",
                                "aria-pressed": Mt.telegram === K,
                                className: Mt.telegram === K ? "primary" : void 0,
                                style: Mt.telegram === K ? void 0 : Ps,
                                onClick: () => ze((Ae) => ({ ...Ae, telegram: K })),
                                children: K === "polling" ? "Polling" : "Webhook",
                              },
                              K,
                            ),
                          ),
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: kn,
                          children: [
                            "Bot Token",
                            e.jsx(NaraControls.Input, {
                              type: "password",
                              "data-testid": "telegram-bot-token-input",
                              style: Nn,
                              placeholder: "가짜 테스트 토큰",
                              value: le.tgToken,
                              onChange: (K) => me((Ae) => ({ ...Ae, tgToken: K.target.value })),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: kn,
                          children: [
                            "Webhook Secret",
                            e.jsx(NaraControls.Input, {
                              type: "password",
                              "data-testid": "telegram-webhook-secret-input",
                              style: Nn,
                              placeholder: "비워도 저장할 수 있어요",
                              value: le.tgSecret,
                              onChange: (K) => me((Ae) => ({ ...Ae, tgSecret: K.target.value })),
                            }),
                          ],
                        }),
                        e.jsx("div", {
                          className: "bar",
                          style: gs,
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            onClick: () => G("telegram"),
                            children: "Save Credentials",
                          }),
                        }),
                        et.telegram &&
                          e.jsx("div", {
                            role: et.telegram.tone === "err" ? "alert" : "status",
                            style: xi(et.telegram.tone),
                            children: et.telegram.text,
                          }),
                      ],
                    }),
                  At === "slack" &&
                    e.jsxs("div", {
                      style: Gl,
                      children: [
                        e.jsx("div", {
                          className: "bar",
                          style: gs,
                          children: ["socket", "webhook"].map((K) =>
                            e.jsx(
                              NaraControls.Button,
                              {
                                type: "button",
                                "aria-pressed": Mt.slack === K,
                                className: Mt.slack === K ? "primary" : void 0,
                                style: Mt.slack === K ? void 0 : Ps,
                                onClick: () => ze((Ae) => ({ ...Ae, slack: K })),
                                children: K === "socket" ? "Socket Mode" : "Webhook",
                              },
                              K,
                            ),
                          ),
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: kn,
                          children: [
                            "App Token",
                            e.jsx(NaraControls.Input, {
                              type: "password",
                              "data-testid": "slack-app-token-input",
                              style: Nn,
                              placeholder: "가짜 앱 토큰",
                              value: le.slAppToken,
                              onChange: (K) => me((Ae) => ({ ...Ae, slAppToken: K.target.value })),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: kn,
                          children: [
                            "Bot OAuth Token",
                            e.jsx(NaraControls.Input, {
                              type: "password",
                              "data-testid": "slack-bot-token-input",
                              style: Nn,
                              placeholder: "가짜 봇 토큰",
                              value: le.slBotToken,
                              onChange: (K) => me((Ae) => ({ ...Ae, slBotToken: K.target.value })),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: kn,
                          children: [
                            "Signing Secret",
                            e.jsx(NaraControls.Input, {
                              type: "password",
                              "data-testid": "slack-signing-secret-input",
                              style: Nn,
                              placeholder: "비워도 저장할 수 있어요",
                              value: le.slSigningSecret,
                              onChange: (K) =>
                                me((Ae) => ({ ...Ae, slSigningSecret: K.target.value })),
                            }),
                          ],
                        }),
                        e.jsx("div", {
                          className: "bar",
                          style: gs,
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            onClick: () => G("slack"),
                            children: "Save Credentials",
                          }),
                        }),
                        et.slack &&
                          e.jsx("div", {
                            role: et.slack.tone === "err" ? "alert" : "status",
                            style: xi(et.slack.tone),
                            children: et.slack.text,
                          }),
                      ],
                    }),
                  At === "discord" &&
                    e.jsxs("div", {
                      style: Gl,
                      children: [
                        e.jsx("div", {
                          className: "bar",
                          style: gs,
                          children: ["gateway", "webhook"].map((K) =>
                            e.jsx(
                              NaraControls.Button,
                              {
                                type: "button",
                                "aria-pressed": Mt.discord === K,
                                className: Mt.discord === K ? "primary" : void 0,
                                style: Mt.discord === K ? void 0 : Ps,
                                onClick: () => ze((Ae) => ({ ...Ae, discord: K })),
                                children: K === "gateway" ? "Gateway" : "Webhook",
                              },
                              K,
                            ),
                          ),
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: kn,
                          children: [
                            "Bot Token",
                            e.jsx(NaraControls.Input, {
                              type: "password",
                              "data-testid": "discord-bot-token-input",
                              style: Nn,
                              placeholder: "가짜 봇 토큰",
                              value: le.dcBotToken,
                              onChange: (K) => me((Ae) => ({ ...Ae, dcBotToken: K.target.value })),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: kn,
                          children: [
                            "Public Key",
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              "data-testid": "discord-public-key-input",
                              style: Nn,
                              placeholder: "비워도 저장할 수 있어요",
                              value: le.dcPublicKey,
                              onChange: (K) => me((Ae) => ({ ...Ae, dcPublicKey: K.target.value })),
                            }),
                          ],
                        }),
                        e.jsx("div", {
                          className: "bar",
                          style: gs,
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            onClick: () => G("discord"),
                            children: "Save Credentials",
                          }),
                        }),
                        et.discord &&
                          e.jsx("div", {
                            role: et.discord.tone === "err" ? "alert" : "status",
                            style: xi(et.discord.tone),
                            children: et.discord.text,
                          }),
                      ],
                    }),
                  At === "whatsapp" &&
                    e.jsxs("div", {
                      style: Gl,
                      children: [
                        st.whatsapp
                          ? e.jsxs(e.Fragment, {
                              children: [
                                e.jsxs(NaraControls.Label, {
                                  style: kn,
                                  children: [
                                    "Access Token",
                                    e.jsx(NaraControls.Input, {
                                      type: "password",
                                      "data-testid": "whatsapp-access-token-input",
                                      style: Nn,
                                      placeholder: "가짜 액세스 토큰",
                                      value: le.waAccessToken,
                                      onChange: (K) =>
                                        me((Ae) => ({ ...Ae, waAccessToken: K.target.value })),
                                    }),
                                  ],
                                }),
                                e.jsxs(NaraControls.Label, {
                                  style: kn,
                                  children: [
                                    "Phone Number ID",
                                    e.jsx(NaraControls.Input, {
                                      type: "text",
                                      "data-testid": "whatsapp-phone-id-input",
                                      style: Nn,
                                      placeholder: "예: 100020003000",
                                      value: le.waPhoneId,
                                      onChange: (K) =>
                                        me((Ae) => ({ ...Ae, waPhoneId: K.target.value })),
                                    }),
                                  ],
                                }),
                                e.jsxs(NaraControls.Label, {
                                  style: kn,
                                  children: [
                                    "Verify Token",
                                    e.jsx(NaraControls.Input, {
                                      type: "password",
                                      "data-testid": "whatsapp-verify-token-input",
                                      style: Nn,
                                      placeholder: "비워도 저장할 수 있어요",
                                      value: le.waVerifyToken,
                                      onChange: (K) =>
                                        me((Ae) => ({ ...Ae, waVerifyToken: K.target.value })),
                                    }),
                                  ],
                                }),
                                e.jsxs(NaraControls.Label, {
                                  style: kn,
                                  children: [
                                    "App Secret",
                                    e.jsx(NaraControls.Input, {
                                      type: "password",
                                      "data-testid": "whatsapp-app-secret-input",
                                      style: Nn,
                                      placeholder: "가짜 앱 시크릿",
                                      value: le.waAppSecret,
                                      onChange: (K) =>
                                        me((Ae) => ({ ...Ae, waAppSecret: K.target.value })),
                                    }),
                                  ],
                                }),
                                e.jsx("div", {
                                  className: "bar",
                                  style: gs,
                                  children: e.jsx(NaraControls.Button, {
                                    type: "button",
                                    className: "primary",
                                    onClick: () => G("whatsapp"),
                                    children: "Save Credentials",
                                  }),
                                }),
                              ],
                            })
                          : e.jsxs("div", {
                              style: { display: "grid", gap: 8 },
                              children: [
                                e.jsx("p", {
                                  children: e.jsx("small", {
                                    children: "WhatsApp 자격증명이 저장돼 폼이 닫혔어요.",
                                  }),
                                }),
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  style: Ps,
                                  onClick: () => gt((K) => ({ ...K, whatsapp: !0 })),
                                  children: "다시 열기",
                                }),
                              ],
                            }),
                        et.whatsapp &&
                          e.jsx("div", {
                            role: et.whatsapp.tone === "err" ? "alert" : "status",
                            style: xi(et.whatsapp.tone),
                            children: et.whatsapp.text,
                          }),
                      ],
                    }),
                ],
              }),
            bt === "bindings" &&
              e.jsxs("div", {
                className: "unit",
                role: "region",
                "aria-label": "봇별 채널 · 계정 연결",
                style: Ci,
                children: [
                  e.jsx("h3", { children: "봇별 채널 · 계정 연결" }),
                  e.jsxs(NaraControls.Label, {
                    style: kn,
                    children: [
                      "대상 봇",
                      e.jsx(NaraControls.Select, {
                        "aria-label": "대상 봇",
                        style: Nn,
                        value: It,
                        onChange: (K) => pt(K.target.value),
                        children: fu.map((K) =>
                          e.jsxs(
                            NaraControls.Option,
                            { value: K.id, children: [K.name, " (", K.authLabel, ")"] },
                            K.id,
                          ),
                        ),
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: kn,
                    children: [
                      "커넥터",
                      e.jsx(NaraControls.Select, {
                        "data-testid": "binding-connector-select",
                        style: Nn,
                        disabled: wl.length === 0 || ye,
                        value: wl.length === 0 ? "" : St,
                        onChange: (K) => Et(K.target.value),
                        children:
                          wl.length === 0
                            ? e.jsx(NaraControls.Option, { value: "", children: "연결 가능한 커넥터 없음" })
                            : wl.map((K) =>
                                e.jsxs(
                                  NaraControls.Option,
                                  { value: K.id, children: [K.name, " (", K.channel, ")"] },
                                  K.id,
                                ),
                              ),
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: kn,
                    children: [
                      "허용 범위",
                      e.jsxs(NaraControls.Select, {
                        "data-testid": "binding-mode-select",
                        style: Nn,
                        disabled: ye,
                        value: Ce,
                        onChange: (K) => Je(K.target.value),
                        children: [
                          e.jsx(NaraControls.Option, { value: "읽기·응답", children: "읽기·응답" }),
                          e.jsx(NaraControls.Option, { value: "읽기 전용", children: "읽기 전용" }),
                          e.jsx(NaraControls.Option, { value: "알림만", children: "알림만" }),
                        ],
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: { ...xn, fontSize: "var(--t2)", color: "var(--fg2)" },
                    children: [
                      e.jsx("span", { children: "나만 말을 걸 수 있게" }),
                      e.jsx(ToggleSwitch, { label: "나만 말을 걸 수 있게", on: be, "data-testid": "binding-owner-only-toggle", disabled: ye, update: kt }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: { ...gs, fontSize: "var(--t1)", color: "var(--fg3)" },
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        checked: Ze,
                        onChange: (K) => Ie(K.target.checked),
                      }),
                      "커넥터 없음 시뮬레이션",
                    ],
                  }),
                  e.jsx("div", {
                    className: "bar",
                    style: gs,
                    children: e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "binding-save-btn",
                      className: "primary",
                      disabled: wl.length === 0 || ye,
                      onClick: _e,
                      children: ye ? "처리 중…" : "연결",
                    }),
                  }),
                  Jt &&
                    e.jsx("div", {
                      role: Jt.tone === "err" ? "alert" : "status",
                      style: xi(Jt.tone),
                      children: Jt.text,
                    }),
                  e.jsxs("div", {
                    style: { display: "grid", gap: 6 },
                    children: [
                      e.jsx("p", {
                        children: e.jsxs("small", {
                          children: ["등록된 채널 연결 (", dt.length, "건)"],
                        }),
                      }),
                      dt.map((K) => {
                        const Ae = fu.find((is) => is.id === K.botId) || fu[0],
                          vt = g.find((is) => is.id === K.connectorId);
                        return e.jsxs(
                          "div",
                          {
                            className: "pair",
                            style: Gl,
                            children: [
                              e.jsxs("div", {
                                style: gs,
                                children: [
                                  e.jsx(Jy, { preset: Ae.preset, size: 24 }),
                                  e.jsx("strong", { children: Ae.name }),
                                  e.jsx("span", { children: vt ? vt.name : K.connectorId }),
                                ],
                              }),
                              e.jsxs("div", {
                                className: "pair",
                                style: xn,
                                children: [
                                  e.jsxs("small", {
                                    children: [
                                      K.mode,
                                      " · ",
                                      K.ownerOnly ? "나만 말 걸 수 있음" : "공용 허용",
                                    ],
                                  }),
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    style: Ps,
                                    onClick: () => ct((is) => is.filter((aa) => aa.id !== K.id)),
                                    children: "삭제",
                                  }),
                                ],
                              }),
                            ],
                          },
                          K.id,
                        );
                      }),
                    ],
                  }),
                ],
              }),
          ],
        }),
      d === "api" &&
        e.jsxs("div", {
          style: { display: "grid", gap: 12, minWidth: 0 },
          children: [
            Bs === "accounts" &&
              e.jsxs("div", {
                className: "unit",
                role: "region",
                "aria-label": "연결 계정",
                style: Ci,
                children: [
                  e.jsxs("div", {
                    className: "pair",
                    style: xn,
                    children: [
                      e.jsx("h3", { children: "연결 계정" }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "add-provider-account-btn",
                        className: "primary",
                        onClick: () => Ls(!0),
                        children: "계정 추가",
                      }),
                    ],
                  }),
                  x.map((K) =>
                    e.jsxs(
                      "div",
                      {
                        className: "pair",
                        style: Gl,
                        children: [
                          e.jsxs("div", {
                            className: "pair",
                            style: xn,
                            children: [
                              e.jsx("strong", { children: K.label }),
                              e.jsx("span", { style: Lc("ok"), children: K.status }),
                            ],
                          }),
                          e.jsx("small", { children: K.service }),
                        ],
                      },
                      K.id,
                    ),
                  ),
                  ys &&
                    e.jsxs(NaraControls.DialogPanel, {
                      role: "dialog",
                      "aria-label": "계정 추가",
                      style: Gl,
                      children: [
                        e.jsx("h3", { children: "계정 추가" }),
                        e.jsx("p", {
                          children: e.jsx("small", {
                            children: "오프라인 시제품이라 실제 계정 로그인은 진행하지 않아요.",
                          }),
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: kn,
                          children: [
                            "서비스",
                            e.jsxs(NaraControls.Select, {
                              style: Nn,
                              value: jn,
                              onChange: (K) => Qt(K.target.value),
                              children: [
                                e.jsx(NaraControls.Option, { value: "Nara Cloud", children: "Nara Cloud" }),
                                e.jsx(NaraControls.Option, { value: "OpenRouter", children: "OpenRouter" }),
                                e.jsx(NaraControls.Option, { value: "로컬 실행기", children: "로컬 실행기" }),
                              ],
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: kn,
                          children: [
                            "표시 이름",
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              style: Nn,
                              placeholder: "예: 작업용 계정",
                              value: Ue,
                              onChange: (K) => ht(K.target.value),
                            }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          style: gs,
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              style: Ps,
                              onClick: () => Ls(!1),
                              children: "취소",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              onClick: Tt,
                              children: "목록에 추가",
                            }),
                          ],
                        }),
                      ],
                    }),
                  Gt && e.jsx("div", { role: "status", style: xi(Gt.tone), children: Gt.text }),
                ],
              }),
            e.jsxs("div", {
              className: "unit",
              role: "region",
              "aria-label": "프로바이더 API 키",
              style: Ci,
              children: [
                e.jsx("h3", { children: "프로바이더 API 키" }),
                e.jsxs(NaraControls.Label, {
                  style: kn,
                  children: [
                    "슬러그",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      "data-testid": "provider-secret-slug-input",
                      style: Nn,
                      placeholder: "예: demo-provider",
                      disabled: _t,
                      value: Vs,
                      onChange: (K) => ts(K.target.value),
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: kn,
                  children: [
                    "API 키 값",
                    e.jsx(NaraControls.Input, {
                      type: "password",
                      "data-testid": "provider-secret-value-input",
                      style: Nn,
                      placeholder: "가짜 API 키 입력",
                      disabled: _t,
                      value: Os,
                      onChange: (K) => yn(K.target.value),
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: kn,
                  children: [
                    "응답 시뮬레이션",
                    e.jsxs(NaraControls.Select, {
                      style: Nn,
                      disabled: _t,
                      value: Ys,
                      onChange: (K) => Ft(K.target.value),
                      children: [
                        e.jsx(NaraControls.Option, { value: "ok", children: "저장 성공" }),
                        e.jsx(NaraControls.Option, { value: "fail", children: "저장 실패" }),
                      ],
                    }),
                  ],
                }),
                e.jsx("div", {
                  className: "bar",
                  style: gs,
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "provider-secret-save-btn",
                    className: "primary",
                    disabled: _t,
                    onClick: xt,
                    children: _t ? "저장 중…" : "키 저장",
                  }),
                }),
                zs &&
                  e.jsx("div", {
                    role: zs.tone === "err" ? "alert" : "status",
                    style: xi(zs.tone),
                    children: zs.text,
                  }),
                e.jsx("p", {
                  children: e.jsxs("small", { children: ["저장된 키 항목: ", wn.join(", ")] }),
                }),
              ],
            }),
            Bs !== "accounts" &&
              e.jsxs("div", {
                className: "unit",
                role: "region",
                "aria-label": "연결 계정",
                style: Ci,
                children: [
                  e.jsxs("div", {
                    className: "pair",
                    style: xn,
                    children: [
                      e.jsx("h3", { children: "연결 계정" }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "add-provider-account-btn",
                        className: "primary",
                        onClick: () => Ls(!0),
                        children: "계정 추가",
                      }),
                    ],
                  }),
                  x.map((K) =>
                    e.jsxs(
                      "div",
                      {
                        className: "pair",
                        style: Gl,
                        children: [
                          e.jsxs("div", {
                            className: "pair",
                            style: xn,
                            children: [
                              e.jsx("strong", { children: K.label }),
                              e.jsx("span", { style: Lc("ok"), children: K.status }),
                            ],
                          }),
                          e.jsx("small", { children: K.service }),
                        ],
                      },
                      K.id,
                    ),
                  ),
                  ys &&
                    e.jsxs(NaraControls.DialogPanel, {
                      role: "dialog",
                      "aria-label": "계정 추가",
                      style: Gl,
                      children: [
                        e.jsx("h3", { children: "계정 추가" }),
                        e.jsx("p", {
                          children: e.jsx("small", {
                            children: "오프라인 시제품이라 실제 계정 로그인은 진행하지 않아요.",
                          }),
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: kn,
                          children: [
                            "서비스",
                            e.jsxs(NaraControls.Select, {
                              style: Nn,
                              value: jn,
                              onChange: (K) => Qt(K.target.value),
                              children: [
                                e.jsx(NaraControls.Option, { value: "Nara Cloud", children: "Nara Cloud" }),
                                e.jsx(NaraControls.Option, { value: "OpenRouter", children: "OpenRouter" }),
                                e.jsx(NaraControls.Option, { value: "로컬 실행기", children: "로컬 실행기" }),
                              ],
                            }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          style: gs,
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              style: Ps,
                              onClick: () => Ls(!1),
                              children: "취소",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              onClick: Tt,
                              children: "목록에 추가",
                            }),
                          ],
                        }),
                      ],
                    }),
                  Gt && e.jsx("div", { role: "status", style: xi(Gt.tone), children: Gt.text }),
                ],
              }),
          ],
        }),
      d === "mobile" &&
        e.jsxs("div", {
          style: { display: "grid", gap: 12, minWidth: 0 },
          children: [
            e.jsxs("div", {
              className: "bar",
              role: "tablist",
              "aria-label": "모바일 페어링 화면 모드",
              style: gs,
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  role: "tab",
                  "aria-selected": vs === "web",
                  className: vs === "web" ? "primary" : void 0,
                  style: vs === "web" ? void 0 : Ps,
                  onClick: () => Mn("web"),
                  children: "Web (Tailscale)",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  role: "tab",
                  "aria-selected": vs === "gpui",
                  className: vs === "gpui" ? "primary" : void 0,
                  style: vs === "gpui" ? void 0 : Ps,
                  onClick: () => Mn("gpui"),
                  children: "GPUI 설정",
                }),
              ],
            }),
            vs === "gpui" &&
              e.jsxs("div", {
                className: "unit",
                "data-gpui-id": "settings-pane-root",
                style: Ci,
                children: [
                  e.jsx("h3", { children: "GPUI 모바일 기기 설정" }),
                  e.jsxs("div", {
                    className: "bar",
                    style: gs,
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: () => {
                          xs(!0), Ws(null);
                        },
                        children: "모바일 기기 연결 열기",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-gpui-id": "settings-net-devices-revoke-all",
                        style: wr,
                        onClick: () => fl(),
                        children: "모든 기기 세션 회수",
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    style: Gl,
                    children: [
                      e.jsx("p", {
                        children: e.jsxs("small", {
                          children: ["연결된 기기 (", Ln.length, "대)"],
                        }),
                      }),
                      Ln.length === 0
                        ? e.jsx("p", {
                            children: e.jsx("small", { children: "활성 기기 세션이 없어요." }),
                          })
                        : Ln.map((K) =>
                            e.jsxs(
                              "div",
                              {
                                className: "pair",
                                style: xn,
                                children: [
                                  e.jsxs("span", { children: [K.name, " (", K.platform, ")"] }),
                                  e.jsxs("small", { children: [K.scope, " · ", K.lastSeen] }),
                                ],
                              },
                              K.id,
                            ),
                          ),
                    ],
                  }),
                  _s &&
                    e.jsxs(NaraControls.DialogPanel, {
                      className: "unit",
                      role: "dialog",
                      "aria-label": "모바일 기기 연결",
                      "data-gpui-id": "mobile-pairing-modal",
                      style: Gl,
                      children: [
                        e.jsxs("div", {
                          className: "pair",
                          style: xn,
                          "data-gpui-id": "mobile-pairing-header",
                          children: [
                            e.jsx("h3", { children: "모바일 기기 연결" }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-gpui-id": "mobile-pairing-close",
                              style: Ps,
                              onClick: () => xs(!1),
                              children: "닫기",
                            }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          style: gs,
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-gpui-id": "mobile-issue-qr",
                              className: "primary",
                              onClick: () => {
                                const K = `GPUI-QR-${Math.floor(1e3 + Math.random() * 8999)}`;
                                en(K), Ws({ tone: "ok", text: `일회용 QR (${K})을 발급했어요.` });
                              },
                              children: "일회용 QR 발급",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-gpui-id": "mobile-revoke-all-devices",
                              style: wr,
                              onClick: () => fl(),
                              children: "전체 세션 회수",
                            }),
                          ],
                        }),
                        Yt &&
                          e.jsxs("div", {
                            className: "bar",
                            style: gs,
                            children: [
                              e.jsx(qy, { seed: Yt }),
                              e.jsxs("div", {
                                style: { display: "grid", gap: 4 },
                                children: [
                                  e.jsxs("strong", { children: ["일회용 코드: ", Yt] }),
                                  e.jsx("small", { children: "로컬 시제품 전용 임시 코드예요." }),
                                ],
                              }),
                            ],
                          }),
                        e.jsxs(NaraControls.Label, {
                          style: kn,
                          children: [
                            "페어링 코드 직접 입력",
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              style: Nn,
                              placeholder: "예: GPUI-QR-1234",
                              value: Rs,
                              onChange: (K) => nn(K.target.value),
                            }),
                          ],
                        }),
                        e.jsx("div", {
                          className: "bar",
                          style: gs,
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-gpui-id": "pair-submit-btn",
                            className: "primary",
                            onClick: os,
                            children: "기기 연결 확인",
                          }),
                        }),
                      ],
                    }),
                  tn &&
                    e.jsx("div", {
                      role: tn.tone === "err" ? "alert" : "status",
                      style: xi(tn.tone),
                      children: tn.text,
                    }),
                ],
              }),
            vs === "web" &&
              e.jsxs("div", {
                className: "unit",
                "data-testid": "tailscale-mobile-section",
                style: Ci,
                children: [
                  e.jsx("h3", { children: "모바일 페어링 (Tailscale)" }),
                  e.jsxs("div", {
                    className: "pair",
                    style: xn,
                    children: [
                      e.jsx("span", { children: "Tailscale 상태" }),
                      e.jsx("strong", { "data-testid": "tailscale-state", children: ge }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    style: xn,
                    children: [
                      e.jsx("span", { children: "VPN 프로브" }),
                      e.jsx("span", { "data-testid": "tailscale-vpn-probe", children: Cs }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: { ...xn, fontSize: "var(--t2)", color: "var(--fg2)" },
                    children: [
                      e.jsx("span", { children: "모바일 인그레스" }),
                      e.jsx(ToggleSwitch, {
                        label: "모바일 인그레스",
                        "data-testid": "tailscale-toggle",
                        on: ln,
                        update: (Ae) => {
                          je(Ae),
                            zt(Ae ? "연결됨 (Tailscale 정상)" : "꺼짐"),
                            Ae ||
                              (tl(!1),
                              Jn({
                                tone: "warn",
                                text: "모바일 인그레스를 꺼서 페어링 카드를 숨겼어요.",
                              }));
                        },
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: kn,
                    children: [
                      "권한 범위",
                      e.jsxs(NaraControls.Select, {
                        "data-testid": "tailscale-pair-scope",
                        style: Nn,
                        value: Rn,
                        onChange: (K) => cl(K.target.value),
                        children: [
                          e.jsx(NaraControls.Option, { value: "읽기 전용", children: "읽기 전용" }),
                          e.jsx(NaraControls.Option, { value: "대화·승인", children: "대화·승인" }),
                          e.jsx(NaraControls.Option, { value: "전체 관리", children: "전체 관리" }),
                        ],
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: gs,
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "tailscale-pair-button",
                        className: "primary",
                        disabled: !ln,
                        onClick: Xn,
                        children: "페어링 QR 생성",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "tailscale-recheck",
                        style: Ps,
                        disabled: an,
                        onClick: Qn,
                        children: an ? "확인 중…" : "다시 확인",
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: gs,
                    children: [
                      e.jsxs(NaraControls.Label, {
                        style: { ...gs, fontSize: "var(--t1)", color: "var(--fg3)" },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            checked: sl,
                            onChange: (K) => Bl(K.target.checked),
                          }),
                          "복사 실패 시뮬레이션",
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        style: { ...gs, fontSize: "var(--t1)", color: "var(--fg3)" },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            checked: rt,
                            onChange: (K) => Pt(K.target.checked),
                          }),
                          "앱 링크 포함",
                        ],
                      }),
                    ],
                  }),
                  An &&
                    e.jsxs("div", {
                      style: Gl,
                      "data-testid": "tailscale-pairing-card",
                      children: [
                        e.jsxs("div", {
                          className: "pair",
                          style: xn,
                          children: [
                            e.jsx("strong", { children: "모바일 페어링 카드" }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-testid": "tailscale-dismiss-pairing",
                              style: Ps,
                              onClick: () => tl(!1),
                              children: "숨기기",
                            }),
                          ],
                        }),
                        gi
                          ? e.jsxs("div", {
                              "data-testid": "tailscale-pairing-expired",
                              style: { display: "grid", gap: 8 },
                              children: [
                                e.jsx("div", {
                                  role: "alert",
                                  style: xi("warn"),
                                  children: "이 QR 코드는 이제 쓸 수 없어요.",
                                }),
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  className: "primary",
                                  onClick: Xn,
                                  children: "새로 만들기",
                                }),
                              ],
                            })
                          : e.jsxs(e.Fragment, {
                              children: [
                                e.jsxs("div", {
                                  className: "bar",
                                  style: gs,
                                  children: [
                                    e.jsx(qy, { seed: Ml }),
                                    e.jsxs("div", {
                                      style: { display: "grid", gap: 4, minWidth: 0 },
                                      children: [
                                        e.jsxs("strong", { children: ["권한 범위: ", Rn] }),
                                        e.jsxs("small", {
                                          style: { overflowWrap: "anywhere" },
                                          children: ["임시 URI: ", Al],
                                        }),
                                        e.jsx("small", {
                                          children: "시제품 로컬 값 · 외부 공유 금지",
                                        }),
                                      ],
                                    }),
                                  ],
                                }),
                                e.jsxs("div", {
                                  className: "bar",
                                  style: gs,
                                  children: [
                                    e.jsx(NaraControls.Button, {
                                      type: "button",
                                      "data-testid": "tailscale-copy-uri",
                                      style: Ps,
                                      onClick: () => yi("uri", Al),
                                      children: "URI 복사",
                                    }),
                                    rt &&
                                      e.jsx(NaraControls.Button, {
                                        type: "button",
                                        "data-testid": "tailscale-copy-deeplink",
                                        style: Ps,
                                        onClick: () => yi("deeplink", gl),
                                        children: "모바일 링크 복사",
                                      }),
                                    e.jsx(NaraControls.Button, {
                                      type: "button",
                                      style: Ps,
                                      onClick: () => Fs(!0),
                                      children: "만료 상태로 보기",
                                    }),
                                  ],
                                }),
                              ],
                            }),
                        Cn &&
                          e.jsx("div", {
                            role: Cn.tone === "err" ? "alert" : "status",
                            style: xi(Cn.tone),
                            children: Cn.text,
                          }),
                      ],
                    }),
                  e.jsxs("div", {
                    "data-testid": "tailscale-devices",
                    style: Gl,
                    children: [
                      e.jsx("p", {
                        children: e.jsxs("small", {
                          children: ["연결 기기 목록 (", Ln.length, "대)"],
                        }),
                      }),
                      Ln.length === 0
                        ? e.jsx("p", {
                            children: e.jsx("small", { children: "연결된 기기가 없어요." }),
                          })
                        : Ln.map((K) =>
                            e.jsxs(
                              "div",
                              {
                                className: "pair",
                                style: xn,
                                children: [
                                  e.jsxs("div", {
                                    style: { display: "grid", gap: 2 },
                                    children: [
                                      e.jsx("strong", { children: K.name }),
                                      e.jsxs("small", {
                                        children: [K.platform, " · ", K.scope, " · ", K.lastSeen],
                                      }),
                                    ],
                                  }),
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    "data-testid": "tailscale-revoke-device",
                                    style: wr,
                                    onClick: () => {
                                      Dn((Ae) => Ae.filter((vt) => vt.id !== K.id)),
                                        Jn({ tone: "ok", text: `${K.name} 연결을 해제했어요.` });
                                    },
                                    children: "해제",
                                  }),
                                ],
                              },
                              K.id,
                            ),
                          ),
                    ],
                  }),
                  Sn && e.jsx("div", { role: "status", style: xi(Sn.tone), children: Sn.text }),
                ],
              }),
          ],
        }),
      d === "external" &&
        e.jsxs("div", {
          style: { display: "grid", gap: 12, minWidth: 0 },
          children: [
            e.jsxs("div", {
              className: "unit",
              style: Ci,
              children: [
                e.jsxs("div", {
                  className: "pair",
                  style: xn,
                  children: [
                    e.jsx("h3", { children: "외부 봇 연결 코드" }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "external-bot-open-pairing-btn",
                      className: "primary",
                      onClick: () => {
                        Zs(!0), qs(null);
                      },
                      children: "연결 코드 창 열기",
                    }),
                  ],
                }),
                us &&
                  !Zn &&
                  e.jsx("p", {
                    children: e.jsxs("small", { children: ["사용 가능한 발급 코드: ", us] }),
                  }),
                Zn &&
                  e.jsxs(NaraControls.DialogPanel, {
                    role: "dialog",
                    "aria-label": "외부 봇 연결 코드 발급",
                    style: Gl,
                    children: [
                      e.jsxs("div", {
                        className: "pair",
                        style: xn,
                        children: [
                          e.jsx("strong", { children: "연결 코드 발급" }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "external-bot-close-pairing-btn",
                            style: Ps,
                            onClick: Pa,
                            children: "닫기",
                          }),
                        ],
                      }),
                      e.jsx("p", {
                        children: e.jsx("small", {
                          children: us ? `발급됨: ${us}` : "아직 발급된 코드가 없어요.",
                        }),
                      }),
                      e.jsxs("div", {
                        className: "bar",
                        style: gs,
                        children: [
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "external-bot-mint-code-btn",
                            className: "primary",
                            onClick: ls,
                            children: "코드 발급",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "external-bot-copy-code-btn",
                            style: Ps,
                            onClick: vn,
                            children: "코드 복사",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "external-bot-cancel-pairing-btn",
                            style: wr,
                            onClick: Ll,
                            children: "취소",
                          }),
                        ],
                      }),
                    ],
                  }),
                Un &&
                  e.jsx("div", {
                    role: Un.tone === "err" ? "alert" : "status",
                    style: xi(Un.tone),
                    children: Un.text,
                  }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: Ci,
              children: [
                e.jsx("h3", { children: "외부 봇 등록" }),
                e.jsxs(NaraControls.Label, {
                  style: kn,
                  children: [
                    "대상 주소",
                    e.jsx(NaraControls.Input, {
                      type: "url",
                      "data-testid": "external-bot-pair-endpoint-input",
                      style: Nn,
                      placeholder: "https://bot-demo.local/agent",
                      value: Xt.endpoint,
                      onChange: (K) => Xs((Ae) => ({ ...Ae, endpoint: K.target.value })),
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: kn,
                  children: [
                    "식별자",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      "data-testid": "external-bot-pair-id-input",
                      style: Nn,
                      placeholder: "예: qa-helper-01",
                      value: Xt.id,
                      onChange: (K) => Xs((Ae) => ({ ...Ae, id: K.target.value })),
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: kn,
                  children: [
                    "이름",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      "data-testid": "external-bot-pair-name-input",
                      style: Nn,
                      placeholder: "예: QA 도우미 봇",
                      value: Xt.name,
                      onChange: (K) => Xs((Ae) => ({ ...Ae, name: K.target.value })),
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: kn,
                  children: [
                    "역할",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      "data-testid": "external-bot-pair-role-input",
                      style: Nn,
                      placeholder: "예: 테스트 결과 요약",
                      value: Xt.role,
                      onChange: (K) => Xs((Ae) => ({ ...Ae, role: K.target.value })),
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: kn,
                  children: [
                    "프로바이더",
                    e.jsxs(NaraControls.Select, {
                      "data-testid": "external-bot-pair-provider-select",
                      style: Nn,
                      value: Xt.provider,
                      onChange: (K) => Xs((Ae) => ({ ...Ae, provider: K.target.value })),
                      children: [
                        e.jsx(NaraControls.Option, {
                          value: "외부 HTTP 에이전트",
                          children: "외부 HTTP 에이전트",
                        }),
                        e.jsx(NaraControls.Option, { value: "Nara 표준 모델", children: "Nara 표준 모델" }),
                        e.jsx(NaraControls.Option, { value: "로컬 실행기", children: "로컬 실행기" }),
                      ],
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: kn,
                  children: [
                    "연결 코드",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      "data-testid": "external-bot-pair-code-input",
                      style: Nn,
                      placeholder: us || "EXT-4402-...",
                      value: Xt.code,
                      onChange: (K) => Xs((Ae) => ({ ...Ae, code: K.target.value })),
                    }),
                  ],
                }),
                e.jsx("div", {
                  className: "bar",
                  style: gs,
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    "data-testid": "external-bot-pair-submit-btn",
                    className: "primary",
                    onClick: la,
                    children: "외부 봇 연결",
                  }),
                }),
                Sl &&
                  e.jsx("div", {
                    role: Sl.tone === "err" ? "alert" : "status",
                    style: xi(Sl.tone),
                    children: Sl.text,
                  }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: Ci,
              children: [
                e.jsxs("div", {
                  className: "pair",
                  style: xn,
                  children: [
                    e.jsx("h3", { children: "외부 봇 관리" }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "external-bots-retry-btn",
                      style: Ps,
                      onClick: ia,
                      children: "다시 조회",
                    }),
                  ],
                }),
                e.jsx("p", {
                  children: e.jsxs("small", {
                    children: ["등록된 외부 봇 ", Ol.length, "개 · 재조회 ", $l, "회"],
                  }),
                }),
                e.jsx("div", {
                  className: "bar",
                  style: gs,
                  children: Ol.map((K) =>
                    e.jsx(
                      NaraControls.Button,
                      {
                        type: "button",
                        "aria-pressed": (Vt == null ? void 0 : Vt.id) === K.id,
                        className: (Vt == null ? void 0 : Vt.id) === K.id ? "primary" : void 0,
                        style: (Vt == null ? void 0 : Vt.id) === K.id ? void 0 : Ps,
                        onClick: () => {
                          Js(K.id), Gn(null), kl(null);
                        },
                        children: K.name,
                      },
                      K.id,
                    ),
                  ),
                }),
                Vt
                  ? e.jsxs("div", {
                      style: Gl,
                      children: [
                        e.jsxs("div", {
                          className: "pair",
                          style: xn,
                          children: [
                            e.jsx("strong", { children: Vt.name }),
                            e.jsx("span", {
                              style: Lc(Vt.status === "connected" ? "ok" : "warn"),
                              children: Vt.status === "connected" ? "연결됨" : "확인 필요",
                            }),
                          ],
                        }),
                        e.jsx("p", {
                          children: e.jsxs("small", {
                            children: [
                              Vt.provider,
                              " · ",
                              Vt.role,
                              " · 최근 확인 ",
                              Vt.lastChecked,
                            ],
                          }),
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: kn,
                          children: [
                            "대상 식별자",
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              "data-testid": "external-bot-target-id-input",
                              style: Nn,
                              value: Vt.targetId,
                              onChange: (K) => {
                                const Ae = K.target.value;
                                rn((vt) =>
                                  vt.map((is) => (is.id === Vt.id ? { ...is, targetId: Ae } : is)),
                                );
                              },
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: kn,
                          children: [
                            "접근 가능한 방 ID",
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              "data-testid": "external-bot-room-ids-input",
                              style: Nn,
                              value: Vt.roomIds,
                              onChange: (K) => {
                                const Ae = K.target.value;
                                rn((vt) =>
                                  vt.map((is) => (is.id === Vt.id ? { ...is, roomIds: Ae } : is)),
                                );
                              },
                            }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          style: gs,
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-testid": "external-bot-open-room-btn",
                              className: "primary",
                              onClick: Na,
                              children: "대화 열기",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-testid": "external-bot-reconnect-btn",
                              style: Ps,
                              onClick: ka,
                              children: "재연결",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-testid": "external-bot-disconnect-btn",
                              style: wr,
                              onClick: () => Gn(Vt.id),
                              children: "해제",
                            }),
                          ],
                        }),
                        Qs === Vt.id &&
                          e.jsxs(NaraControls.DialogPanel, {
                            role: "alertdialog",
                            "aria-label": "외부 봇 해제 확인",
                            style: Ci,
                            children: [
                              e.jsx("p", {
                                children: e.jsxs("small", {
                                  children: [
                                    Vt.name,
                                    " (대상: ",
                                    Vt.targetId,
                                    ") 연결을 해제할까요?",
                                  ],
                                }),
                              }),
                              e.jsxs("div", {
                                className: "bar",
                                style: gs,
                                children: [
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    style: Ps,
                                    onClick: () => Gn(null),
                                    children: "취소",
                                  }),
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    "data-testid": "external-bot-disconnect-confirm",
                                    style: wr,
                                    onClick: Qi,
                                    children: "해제 확인",
                                  }),
                                ],
                              }),
                            ],
                          }),
                      ],
                    })
                  : e.jsx("p", {
                      children: e.jsx("small", {
                        children: "관리할 외부 봇이 없어요. 위 폼에서 새 봇을 등록하세요.",
                      }),
                    }),
                jl &&
                  e.jsxs("div", {
                    role: "region",
                    "aria-label": "외부 봇 대화 보기",
                    style: Gl,
                    children: [
                      e.jsxs("div", {
                        className: "pair",
                        style: xn,
                        children: [
                          e.jsxs("strong", { children: ["대화 · ", jl.rooms[0]] }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            style: Ps,
                            onClick: () => kl(null),
                            children: "닫기",
                          }),
                        ],
                      }),
                      e.jsx("p", {
                        children: e.jsxs("small", {
                          children: [
                            jl.botName,
                            " (",
                            jl.targetId,
                            ") 참여 · 접근 가능 방: ",
                            jl.rooms.join(", "),
                          ],
                        }),
                      }),
                    ],
                  }),
                $ &&
                  e.jsx("div", {
                    role: $.tone === "err" ? "alert" : "status",
                    style: xi($.tone),
                    children: $.text,
                  }),
              ],
            }),
          ],
        }),
    ],
  });
}
const $y = {
  60: "start",
  645: "start",
  703: "start",
  65: "scroll",
  66: "scroll",
  67: "scroll",
  63: "dock",
  701: "dock",
  748: "dock",
  778: "dock",
  779: "dock",
  780: "dock",
  781: "dock",
  782: "dock",
  944: "dock",
  693: "model",
  694: "model",
  802: "model",
  804: "model",
  785: "parts",
  786: "parts",
  787: "parts",
  788: "parts",
  925: "workflow",
  936: "workflow",
  939: "workflow",
};
const CD = [
  { id: "start", label: "시작 · 탐색" },
  { id: "scroll", label: "대화 이동 · 연결" },
  { id: "dock", label: "옆 칸 · 브라우저 · QA" },
  { id: "model", label: "모델 · 권한 · 정보" },
  { id: "parts", label: "단독 부품" },
  { id: "workflow", label: "하위 작업 · 개요 · 확인" },
];
const Kh = [
  { id: "workout", name: "운동 기록 앱", archived: !1, summary: "저장 오류 조사와 첫 화면 문구" },
  { id: "billing", name: "결제 서버", archived: !1, summary: "간헐적 테스트 실패 정리" },
  { id: "schedule", name: "주말 일정 정리", archived: !1, summary: "가족 모임과 이동 시간" },
  { id: "legacy-house", name: "작년 집안일 기록", archived: !0, summary: "보관된 프로젝트" },
];
const Np = [
  {
    id: "c-search",
    projectId: "workout",
    title: "대화 검색 속도 개선",
    status: "완료",
    time: "오후 1:09",
  },
  {
    id: "c-crash",
    projectId: "workout",
    title: "운동 저장할 때 앱이 죽음",
    status: "진행 중",
    time: "지금",
  },
  {
    id: "c-copy",
    projectId: "workout",
    title: "첫 화면 문구 다듬기",
    status: "답 기다림",
    time: "24분 전",
  },
  {
    id: "c-billing",
    projectId: "billing",
    title: "가끔 실패하는 테스트 정리",
    status: "진행 중",
    time: "2시간 전",
  },
  { id: "c-walk", projectId: null, title: "주말 산책 코스", status: "완료", time: "어제" },
  {
    id: "c-legacy",
    projectId: "legacy-house",
    title: "이사 체크리스트 정리",
    status: "보관",
    time: "지난달",
  },
];
const yu = [
  { id: "readonly", label: "읽기 전용", rank: 0, desc: "파일과 화면을 보기만 해요." },
  { id: "ask", label: "확인 후 실행", rank: 1, desc: "변경하기 전에 매번 물어봐요." },
  { id: "auto", label: "자동 · 보통", rank: 2, desc: "안전한 작업은 바로 진행해요." },
  { id: "full", label: "전체 허용", rank: 3, desc: "모든 도구 실행을 허용해요." },
];
const _y = ["낮음", "보통", "높음", "최대"];
const Jh = [
  {
    id: "m-claude-sonnet",
    provider: "Claude",
    name: "Claude Sonnet 4.6",
    desc: "일상 대화와 코드 수정",
  },
  {
    id: "m-claude-opus",
    provider: "Claude",
    name: "Claude Opus 4.6",
    desc: "복잡한 설계와 원인 분석",
  },
  {
    id: "m-codex-main",
    provider: "Codex",
    name: "GPT-5.3 Codex",
    desc: "저장소 작업과 빠른 검토",
  },
  { id: "m-local-fast", provider: "로컬", name: "Nara Local 14B", desc: "오프라인 요약과 분류" },
];
const SD = [
  {
    id: "qa-1",
    url: "http://localhost:5173",
    preset: "데스크톱 1280×800",
    status: "대기 중",
    createdAt: "오후 2:05",
  },
  {
    id: "qa-2",
    url: "http://localhost:3000",
    preset: "모바일 390×844",
    status: "실행됨",
    createdAt: "오후 1:42",
  },
];
const vu = [
  {
    id: "flow-crash",
    title: "운동 저장 오류 수정",
    stage: "검토 중",
    owner: "한결",
    summary: "새 OS에서 저장 파일 열기 권한 오류를 고치고 30회 재현 시험을 마쳤어요.",
    updatedAt: "오후 2:10",
  },
  {
    id: "flow-search",
    title: "대화 검색 속도 개선",
    stage: "완료",
    owner: "소라",
    summary: "검색 색인을 적용해 중앙값 420ms에서 86ms로 줄였어요.",
    updatedAt: "오후 1:09",
  },
  {
    id: "flow-copy",
    title: "첫 화면 문구 정리",
    stage: "초안",
    owner: "민지",
    summary: "안내 문구 두 가지를 비교하고 짧은 말투로 다듬는 중이에요.",
    updatedAt: "오전 11:40",
  },
];
const ev = [
  {
    id: "in-1",
    category: "승인 대기",
    title: "저장 파일 권한 설정 변경",
    detail: "운동 기록 앱 · 5분 전",
  },
  {
    id: "in-2",
    category: "질문",
    title: "실제 기기 시험을 나중에 할까요?",
    detail: "운동 기록 앱 · 12분 전",
  },
  {
    id: "in-3",
    category: "결정 필요",
    title: "검색 색인 재생성 시점 선택",
    detail: "결제 서버 · 31분 전",
  },
  {
    id: "in-4",
    category: "승인 대기",
    title: "테스트 데이터 초기화 실행",
    detail: "결제 서버 · 1시간 전",
  },
];
const kD = [
  {
    id: "t1",
    role: "user",
    text: "대화가 많아지면 검색이 느려져. 어디서 시간이 걸리는지 봐줘.",
    time: "오후 1:02",
  },
  {
    id: "t2",
    role: "bot",
    text: "검색할 때마다 대화 본문을 전부 읽고 있었어요. 색인을 먼저 만들고 같은 검색어로 20번 다시 쟀어요.",
    time: "오후 1:04",
  },
  { id: "t3", role: "user", text: "중앙값이랑 가장 느린 5%는 얼마나 줄었어?", time: "오후 1:06" },
  {
    id: "t4",
    role: "bot",
    text: "중앙값은 420ms에서 86ms로, 가장 느린 5%는 810ms에서 154ms로 줄었어요.",
    time: "오후 1:07",
  },
  { id: "t5", role: "user", text: "새로 쓴 대화도 바로 검색돼?", time: "오후 1:08" },
  {
    id: "t6",
    role: "bot",
    text: "네. 메시지를 저장할 때 색인도 같이 갱신해서 바로 찾을 수 있어요.",
    time: "오후 1:09",
  },
  {
    id: "t7",
    role: "user",
    text: "삭제한 메시지는 결과에서 빠지는지도 확인해줘.",
    time: "오후 1:11",
  },
  {
    id: "t8",
    role: "bot",
    text: "삭제 직후 색인에서 지워서 결과에서 바로 빠져요. 테스트 8개 모두 통과했어요.",
    time: "오후 1:13",
  },
];
const ND = [
  { id: "b1", role: "user", text: "오늘 냉장고에 우유 남았어?", time: "오전 9:12" },
  {
    id: "b2",
    role: "bot",
    text: "어제 저녁 사진 기준으로 우유 1팩이 30%쯤 남아 있어요.",
    time: "오전 9:13",
  },
  { id: "b3", role: "user", text: "계란은 몇 개야?", time: "오전 9:14" },
  {
    id: "b4",
    role: "bot",
    text: "계란은 4개 남았어요. 장보기 목록에 올릴까요?",
    time: "오전 9:15",
  },
  { id: "b5", role: "user", text: "응, 우유랑 계란 같이 적어줘.", time: "오전 9:16" },
  {
    id: "b6",
    role: "bot",
    text: "장보기 목록에 우유 1팩과 계란 1판을 추가했어요.",
    time: "오전 9:17",
  },
];
const wD = [
  { id: "ao1", role: "bot", text: "지난주 촬영본 12시간 분량 정리를 마쳤어요.", time: "어제" },
  { id: "ao2", role: "user", text: "중복된 구간은 빼고 묶어줘.", time: "어제" },
];
const MD = [
  { id: "a1", role: "user", text: "마을 이야기 영상 가편집 목록 보여줘.", time: "오후 2:01" },
  {
    id: "a2",
    role: "bot",
    text: "새로 찾은 발언 19개(36분 12초)를 시간 순서로 묶었어요.",
    time: "오후 2:04",
  },
  { id: "a3", role: "user", text: "10분 안으로 줄일 수 있어?", time: "오후 2:06" },
  {
    id: "a4",
    role: "bot",
    text: "핵심 발언 6개를 남기면 9분 40초로 맞출 수 있어요.",
    time: "오후 2:08",
  },
];
const AD = {
  display: "grid",
  gap: 12,
  width: "100%",
  maxWidth: "100%",
  minWidth: 0,
  boxSizing: "border-box",
  color: "var(--fg)",
  fontSize: "var(--t2)",
  lineHeight: 1.5,
};
const Si = {
  display: "grid",
  gap: 10,
  padding: 12,
  borderRadius: "var(--r2)",
  background: "var(--card)",
  border: "1px solid var(--line)",
  minWidth: 0,
  maxWidth: "100%",
  boxSizing: "border-box",
};
const In = {
  display: "grid",
  gap: 8,
  padding: 10,
  borderRadius: "var(--r1)",
  background: "var(--s1)",
  border: "1px solid var(--line)",
  minWidth: 0,
  maxWidth: "100%",
  boxSizing: "border-box",
};
const Bt = { display: "flex", flexWrap: "wrap", alignItems: "center", gap: 8, minWidth: 0 };
const Ut = {
  display: "inline-flex",
  alignItems: "center",
  justifyContent: "center",
  gap: 6,
  minHeight: 34,
  padding: "6px 12px",
  borderRadius: "var(--r1)",
  border: "1px solid var(--line)",
  background: "var(--s2)",
  color: "var(--fg)",
  fontSize: "var(--t2)",
  fontWeight: 500,
  cursor: "pointer",
  boxSizing: "border-box",
  maxWidth: "100%",
  whiteSpace: "normal",
  textAlign: "center",
};
const As = { ...Ut, background: "var(--solid)", color: "var(--ink)", borderColor: "var(--solid)" };
const lr = { ...Ut, background: "transparent" };
const qh = { opacity: 0.5, cursor: "not-allowed" };
const Yi = {
  width: "100%",
  minWidth: 0,
  boxSizing: "border-box",
  padding: "8px 10px",
  borderRadius: "var(--r1)",
  border: "1px solid var(--line)",
  background: "var(--well)",
  color: "var(--fg)",
  fontSize: "var(--t2)",
  fontFamily: "inherit",
};
const $i = {
  display: "grid",
  gap: 4,
  minWidth: 0,
  fontSize: "var(--t1)",
  color: "var(--fg2)",
  fontWeight: 500,
};
const ya = (l) =>
  l === "ok"
    ? {
        padding: "2px 8px",
        borderRadius: 999,
        fontSize: "var(--t1)",
        background: "var(--s2)",
        color: "var(--green)",
        border: "1px solid var(--line)",
        whiteSpace: "nowrap",
      }
    : l === "warn"
      ? {
          padding: "2px 8px",
          borderRadius: 999,
          fontSize: "var(--t1)",
          background: "var(--ambs)",
          color: "var(--amb)",
          border: "1px solid var(--line)",
          whiteSpace: "nowrap",
        }
      : l === "err"
        ? {
            padding: "2px 8px",
            borderRadius: 999,
            fontSize: "var(--t1)",
            background: "var(--s2)",
            color: "var(--red)",
            border: "1px solid var(--line)",
            whiteSpace: "nowrap",
          }
        : l === "blue"
          ? {
              padding: "2px 8px",
              borderRadius: 999,
              fontSize: "var(--t1)",
              background: "var(--s2)",
              color: "var(--blue)",
              border: "1px solid var(--line)",
              whiteSpace: "nowrap",
            }
          : {
              padding: "2px 8px",
              borderRadius: 999,
              fontSize: "var(--t1)",
              background: "var(--s2)",
              color: "var(--fg2)",
              border: "1px solid var(--line)",
              whiteSpace: "nowrap",
            };
const wp = (l) => ({
  padding: "8px 10px",
  borderRadius: "var(--r2)",
  background: l ? "var(--mine)" : "var(--s2)",
  color: l ? "var(--mink)" : "var(--fg)",
  alignSelf: l ? "flex-end" : "flex-start",
  maxWidth: "90%",
  overflowWrap: "anywhere",
});
const ji = { margin: 0, fontSize: "var(--t4)", fontWeight: 600, color: "var(--fg)" };
const li = { margin: 0, color: "var(--fg3)", fontSize: "var(--t1)", overflowWrap: "anywhere" };
function tv({ presetIndex: l = 0, size: i = 28 }) {
  return NaraBots.renderFace(React.createElement, {
    preset: l,
    wrap: true,
    size: i,
    display: "inline-grid",
    placeItems: "center",
    imgSize: i,
  });
}
function DD() {
  return e.jsx("svg", {
    width: "14",
    height: "14",
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: "2",
    strokeLinecap: "round",
    strokeLinejoin: "round",
    "aria-hidden": "true",
    children: e.jsx("path", { d: "M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z" }),
  });
}
function TD() {
  return e.jsx("svg", {
    width: "14",
    height: "14",
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: "2.4",
    strokeLinecap: "round",
    strokeLinejoin: "round",
    "aria-hidden": "true",
    children: e.jsx("polyline", { points: "20 6 9 17 4 12" }),
  });
}
function sv() {
  return e.jsxs("svg", {
    width: "14",
    height: "14",
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: "2",
    strokeLinecap: "round",
    strokeLinejoin: "round",
    "aria-hidden": "true",
    children: [
      e.jsx("circle", { cx: "11", cy: "11", r: "8" }),
      e.jsx("line", { x1: "21", y1: "21", x2: "16.65", y2: "16.65" }),
    ],
  });
}
function nv({ filled: l }) {
  return e.jsx("svg", {
    width: "14",
    height: "14",
    viewBox: "0 0 24 24",
    fill: l ? "currentColor" : "none",
    stroke: "currentColor",
    strokeWidth: "2",
    strokeLinecap: "round",
    strokeLinejoin: "round",
    "aria-hidden": "true",
    children: e.jsx("polygon", {
      points:
        "12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2",
    }),
  });
}
function Wi({ label: l, value: i }) {
  return e.jsxs("div", {
    className: "pair",
    style: {
      display: "flex",
      flexWrap: "wrap",
      justifyContent: "space-between",
      alignItems: "center",
      gap: 6,
      minWidth: 0,
    },
    children: [
      e.jsx("span", { style: { color: "var(--fg3)", fontSize: "var(--t1)" }, children: l }),
      e.jsx("strong", {
        style: { color: "var(--fg)", fontSize: "var(--t2)", overflowWrap: "anywhere" },
        children: i,
      }),
    ],
  });
}
function zD({ line: l }) {
  const i = $y[l] || "start",
    [r, c] = React.useState(i),
    [u, d] = React.useState("workout"),
    [h, x] = React.useState(!1),
    [j, p] = React.useState(l === 60 ? "first-empty" : l === 703 ? "project-new" : "session"),
    [y, g] = React.useState(!1),
    [S, v] = React.useState(!1),
    [k, A] = React.useState(""),
    [z, w] = React.useState("c-search"),
    [N, T] = React.useState(""),
    [D, Z] = React.useState(l === 65 ? 240 : 0),
    [H, U] = React.useState(!1),
    [W, q] = React.useState("dock"),
    oe = React.useRef(null),
    [J, se] = React.useState(l === 66 ? 220 : 0),
    [X, F] = React.useState(!1),
    de = React.useRef(null),
    [B, Y] = React.useState(l === 67 ? 210 : 0),
    [Q, ee] = React.useState(!1),
    [ce, O] = React.useState(!1),
    [ne, ie] = React.useState("error"),
    [E, L] = React.useState(!1),
    [re, pe] = React.useState("내일 회의 전까지 정리해줘"),
    [Be, Ke] = React.useState(MD),
    Xe = React.useRef(null),
    [Ge, De] = React.useState(l === 782 || l === 944 ? "compact" : "wide"),
    [Re, Le] = React.useState(!(l === 781 || l === 782)),
    [bt, Pe] = React.useState(!1),
    [jt, He] = React.useState(l === 63 ? "details" : l === 748 ? "qa" : "browser"),
    [Ee, lt] = React.useState("대화 · 대화 검색 속도 개선"),
    [Me, tt] = React.useState(!1),
    [it, ft] = React.useState("inherit"),
    [At, Dt] = React.useState("75"),
    [Mt, ze] = React.useState(80),
    [st, gt] = React.useState(""),
    [le, me] = React.useState(0),
    [et, at] = React.useState("62% 사용 · 프로젝트 기본값(80%) 따름"),
    [It, pt] = React.useState("http://localhost:5173"),
    [St, Et] = React.useState(l !== 701),
    [Ze, Ie] = React.useState([]),
    [Ce, Je] = React.useState(0),
    [be, kt] = React.useState(""),
    [ye, ot] = React.useState(0),
    [dt, ct] = React.useState(l === 781 || l === 782),
    [Jt, cs] = React.useState(!0),
    [Bs, Ds] = React.useState(
      l === 781 || l === 782
        ? { url: "http://localhost:5173", capturedAt: "오후 2:14", count: 0 }
        : null,
    ),
    Vs = React.useRef(null),
    [ts, Os] = React.useState(SD),
    [yn, Ys] = React.useState(""),
    [Ft, _t] = React.useState("데스크톱 1280×800"),
    [es, zs] = React.useState(""),
    [fs, wn] = React.useState(""),
    [Ks, ys] = React.useState(1),
    [Ls, jn] = React.useState(!1),
    [Qt, Ue] = React.useState(!1),
    [ht, Gt] = React.useState(!0),
    [Ot, vs] = React.useState(l !== 693),
    [Mn, _s] = React.useState("chat"),
    [xs, Yt] = React.useState(l === 693 || l === 694),
    [en, Rs] = React.useState("m-claude-sonnet"),
    [nn, tn] = React.useState(["m-claude-sonnet"]),
    [Ws, ln] = React.useState("auto"),
    [je, ge] = React.useState(l === 694 ? "auto" : "full"),
    [zt, Cs] = React.useState(!1),
    [js, an] = React.useState(!1),
    [Rt, Hs] = React.useState(!1),
    [ps, Rn] = React.useState("보통"),
    [cl, An] = React.useState(""),
    [tl, gi] = React.useState(!1),
    [Fs, Xl] = React.useState(!1),
    [ke, rt] = React.useState(!0),
    [Pt, sl] = React.useState("connected"),
    [Bl, Cn] = React.useState(!1),
    [Us, Ln] = React.useState("favorites"),
    [Dn, Sn] = React.useState(""),
    [Jn, Ol] = React.useState("오후 2:10"),
    [rn, xl] = React.useState(1),
    [Js, Zn] = React.useState(!1),
    [Zs, us] = React.useState("실행된 동작이 없어요."),
    [cn, Un] = React.useState(""),
    [qs, Xt] = React.useState(!1),
    [Xs, Sl] = React.useState(!1),
    [Hn, Qs] = React.useState([]),
    Gn = React.useRef(null),
    [jl, kl] = React.useState("검색 색인을 매일 새벽 4시에 다시 만들도록 설정했어요."),
    [$l, Nl] = React.useState(!1),
    [$, Ye] = React.useState(""),
    [yt, Ss] = React.useState(0),
    [ks, ol] = React.useState([]),
    [wl, Vt] = React.useState("parent"),
    [Ml, Al] = React.useState(vu),
    [gl, nl] = React.useState(vu[0].id),
    [_l, Dl] = React.useState(vu[0].title),
    [fi, qn] = React.useState(vu[0].stage),
    [pl, ai] = React.useState(vu[0].summary),
    [ri, Tl] = React.useState(""),
    [En, ml] = React.useState(!1),
    [G, _e] = React.useState("전체");
  React.useEffect(() => {
    c($y[l] || "start"),
      l === 60 && p("first-empty"),
      l === 703 && p("project-new"),
      l === 65 && Z(240),
      l === 66 && se(220),
      l === 67 && Y(210),
      l === 63 && (He("details"), Le(!0), tt(!1)),
      l === 701 && (He("browser"), Le(!0), Et(!1)),
      l === 748 && (He("qa"), Le(!0)),
      (l === 778 || l === 779 || l === 780) && (He("browser"), Le(!0)),
      l === 781 &&
        (De("wide"),
        Le(!1),
        ct(!0),
        cs(!0),
        Ds({ url: "http://localhost:5173", capturedAt: "오후 2:14", count: 0 })),
      l === 782 &&
        (De("compact"),
        Le(!1),
        ct(!0),
        Ds({ url: "http://localhost:5173", capturedAt: "오후 2:14", count: 0 })),
      l === 944 && (De("compact"), Le(!0)),
      l === 693 && (vs(!1), Yt(!0), _s("chat")),
      l === 694 && (vs(!0), Yt(!0), ge("auto")),
      l === 804 && (vs(!0), Yt(!1), Cn(!1));
  }, [l]),
    React.useEffect(() => {
      const te = Ml.find((Ct) => Ct.id === gl);
      te && (Dl(te.title), qn(te.stage), ai(te.summary));
    }, [gl, Ml]);
  const xt = Kh.find((te) => te.id === u) || Kh[0],
    Tt = React.useMemo(() => Kh.filter((te) => (te.archived ? te.id === u || h : !0)), [u, h]),
    Qn = Jh.find((te) => te.id === en) || Jh[0],
    Xn = yu.find((te) => te.id === Ws) || yu[2],
    yi = yu.find((te) => te.id === je) || yu[3],
    os = React.useMemo(() => {
      const te = k.trim().toLowerCase(),
        Ct = Kh.filter((ae) => !ae.archived && (!te || ae.name.toLowerCase().includes(te))),
        yl = Np.filter(
          (ae) =>
            !te || ae.title.toLowerCase().includes(te) || ae.status.toLowerCase().includes(te),
        );
      return { projHits: Ct, convHits: yl };
    }, [k]),
    fl = React.useMemo(() => {
      const te = Dn.trim().toLowerCase();
      return Jh.filter(
        (Ct) =>
          !(
            (Us === "favorites" && !nn.includes(Ct.id)) ||
            (Us !== "favorites" && Us !== "all" && Ct.provider !== Us) ||
            (te && !Ct.name.toLowerCase().includes(te) && !Ct.provider.toLowerCase().includes(te))
          ),
      );
    }, [Us, Dn, nn]),
    ls = React.useMemo(() => (G === "전체" ? ev : ev.filter((te) => te.category === G)), [G]);
  function vn(te) {
    tn((Ct) => (Ct.includes(te) ? Ct.filter((yl) => yl !== te) : [...Ct, te]));
  }
  function Ll(te) {
    St && Ie((Ct) => [te, ...Ct].slice(0, 8));
  }
  function Pa() {
    let te = "";
    try {
      const Ct = Vs.current;
      Ct && typeof Ct.toDataURL == "function" && (te = Ct.toDataURL("image/png"));
    } catch {
      te = "";
    }
    Ds({ url: It, capturedAt: "방금", count: Ce, preview: te }), ct(!0), cs(!0), Le(!1);
  }
  function la() {
    ct(!1), He("browser"), Le(!0);
  }
  function ia() {
    const te = At.trim(),
      Ct = Number(te);
    if (!te || !Number.isInteger(Ct) || Ct < 1 || Ct > 100) {
      gt("1부터 100 사이의 정수를 입력하세요.");
      return;
    }
    const yl = le + 1;
    gt(""),
      ft("custom"),
      ze(Ct),
      me(yl),
      at(`62% 사용 · 이 대화 기준 ${Ct}%에서 자동 압축 (스냅샷 ${yl}회)`);
  }
  function ka() {
    const te = le + 1;
    gt(""), ft("provider"), me(te), at(`62% 사용 · 프로바이더 기본 압축 사용 중 (스냅샷 ${te}회)`);
  }
  function Na() {
    const te = le + 1;
    gt(""),
      ft("inherit"),
      ze(80),
      Dt("80"),
      me(te),
      at(`62% 사용 · 프로젝트 기본값(80%) 따름 (스냅샷 ${te}회)`);
  }
  function Qi(te) {
    if ((te.preventDefault(), Qt)) {
      wn("읽기 전용 대화에서는 세션을 만들 수 없어요."), zs("");
      return;
    }
    if (!ht) {
      wn("로컬 브라우저 기능을 사용할 수 없어요."), zs("");
      return;
    }
    const Ct = yn.trim(),
      yl = /^https?:\/\/(localhost|127\.0\.0\.1)(:\d+)?(\/.*)?$/i.test(Ct);
    if (!Ct || !yl) {
      wn("로컬 테스트 URL(예: http://localhost:5173)을 입력하세요."), zs("");
      return;
    }
    if (Ls) {
      wn("로컬 브라우저 세션 생성에 실패했어요. 잠시 뒤 다시 시도하세요."), zs("");
      return;
    }
    const ae = { id: `qa-${Date.now()}`, url: Ct, preset: Ft, status: "준비됨", createdAt: "방금" };
    Os((Nt) => [ae, ...Nt]),
      Ys(""),
      ys((Nt) => Nt + 1),
      wn(""),
      zs(`세션을 만들고 목록을 다시 불러왔어요 (총 ${ts.length + 1}건).`);
  }
  function K(te) {
    if (zt && te.rank > 0) {
      An("읽기 전용 대화에서는 더 높은 실행 권한을 고를 수 없어요.");
      return;
    }
    ln(te.id), An(`실행 권한을 '${te.label}'으로 저장했어요.`), an(!1);
  }
  function Ae() {
    const te = _l.trim();
    if (!te) {
      Tl("제목을 입력하세요.");
      return;
    }
    Al((Ct) =>
      Ct.map((yl) =>
        yl.id === gl ? { ...yl, title: te, stage: fi, summary: pl.trim(), updatedAt: "방금" } : yl,
      ),
    ),
      Tl(`'${te}' 세부 내용을 저장했어요.`);
  }
  function vt() {
    Z(0), oe.current && (oe.current.scrollTop = oe.current.scrollHeight);
  }
  function is() {
    se(0), de.current && (de.current.scrollTop = de.current.scrollHeight);
  }
  function aa() {
    Y(0), Xe.current && (Xe.current.scrollTop = Xe.current.scrollHeight);
  }
  function Di() {
    ie("loaded"), Ke((te) => (te.some((Ct) => Ct.id === "ao1") ? te : [...wD, ...te]));
  }
  const ki = D >= 160 && !H,
    Vi = J >= 160 && !X,
    ur = B >= 160 && !Q && !ce,
    ra =
      j === "new"
        ? "/new"
        : j === "first-empty"
          ? "/"
          : j === "project-new"
            ? `/projects/${xt.id}/new`
            : `/projects/${xt.id}/sessions/${z}`,
    Ki = Np.find((te) => te.id === z) || Np[0];
  return e.jsxs("div", {
    style: AD,
    children: [
      e.jsx("nav", {
        className: "bar",
        "aria-label": "영역 이동",
        style: { ...Bt, paddingBottom: 4, borderBottom: "1px solid var(--line)" },
        children: CD.map((te) =>
          e.jsx(
            NaraControls.Button,
            {
              type: "button",
              className: r === te.id ? "primary" : "",
              "aria-pressed": r === te.id,
              onClick: () => c(te.id),
              style: r === te.id ? As : Ut,
              children: te.label,
            },
            te.id,
          ),
        ),
      }),
      r === "start" &&
        e.jsxs("div", {
          style: { display: "grid", gap: 12 },
          children: [
            e.jsxs("div", {
              className: "unit",
              style: Si,
              children: [
                e.jsxs("div", {
                  style: { ...Bt, justifyContent: "space-between" },
                  children: [
                    e.jsxs(NaraControls.Button, {
                      type: "button",
                      "data-testid": "project-title-menu",
                      "aria-expanded": y,
                      onClick: () => g((te) => !te),
                      style: Ut,
                      children: [
                        e.jsx("span", { children: xt.name }),
                        xt.archived && e.jsx("span", { style: ya("warn"), children: "보관됨" }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "bar",
                      style: Bt,
                      children: [
                        e.jsxs(NaraControls.Button, {
                          type: "button",
                          "data-testid": "ambient-palette-trigger",
                          onClick: () => v(!0),
                          style: Ut,
                          children: [e.jsx(sv, {}), "검색"],
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => p("new"),
                          style: Ut,
                          children: "새 대화",
                        }),
                      ],
                    }),
                  ],
                }),
                y &&
                  e.jsxs("div", {
                    role: "menu",
                    "aria-label": "프로젝트 바꾸기",
                    style: In,
                    children: [
                      e.jsxs("div", {
                        style: { ...Bt, justifyContent: "space-between" },
                        children: [
                          e.jsx("strong", {
                            style: { fontSize: "var(--t2)" },
                            children: "프로젝트 바꾸기",
                          }),
                          e.jsxs(NaraControls.Label, {
                            style: {
                              display: "inline-flex",
                              alignItems: "center",
                              gap: 6,
                              fontSize: "var(--t1)",
                              color: "var(--fg3)",
                            },
                            children: [
                              e.jsx(NaraControls.Input, {
                                type: "checkbox",
                                checked: h,
                                onChange: (te) => {
                                  x(te.target.checked), te.target.checked && d("legacy-house");
                                },
                              }),
                              "보관 프로젝트 열기",
                            ],
                          }),
                        ],
                      }),
                      Tt.map((te) => {
                        const Ct = te.id === u;
                        return e.jsxs(
                          NaraControls.Button,
                          {
                            type: "button",
                            role: "menuitemradio",
                            "aria-checked": Ct,
                            onClick: () => {
                              d(te.id),
                                g(!1),
                                (j === "new" || j === "first-empty") && p("project-new");
                            },
                            style: {
                              ...(Ct ? As : Ut),
                              justifyContent: "space-between",
                              width: "100%",
                            },
                            children: [
                              e.jsxs("span", {
                                children: [te.name, te.archived ? " (보관됨)" : ""],
                              }),
                              Ct &&
                                e.jsxs("span", {
                                  "aria-label": "현재 프로젝트",
                                  style: { display: "inline-flex", alignItems: "center", gap: 4 },
                                  children: [e.jsx(TD, {}), " 선택됨"],
                                }),
                            ],
                          },
                          te.id,
                        );
                      }),
                    ],
                  }),
                e.jsx("div", {
                  className: "unit",
                  style: In,
                  children: e.jsxs("div", {
                    style: { ...Bt, justifyContent: "space-between" },
                    children: [
                      e.jsx("span", {
                        style: { fontSize: "var(--t1)", color: "var(--fg3)" },
                        children: "사이드바 필터",
                      }),
                      e.jsxs("div", {
                        style: {
                          display: "flex",
                          alignItems: "center",
                          gap: 6,
                          flex: "1 1 180px",
                          minWidth: 0,
                        },
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "text",
                            "aria-label": "사이드바 필터 입력",
                            placeholder: "대화나 프로젝트 찾기",
                            value: N,
                            onChange: (te) => T(te.target.value),
                            style: Yi,
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "sidebar-search-btn",
                            "aria-label": "사이드바 검색 열기",
                            onClick: () => {
                              A(N), v(!0);
                            },
                            style: Ut,
                            children: e.jsx(sv, {}),
                          }),
                        ],
                      }),
                    ],
                  }),
                }),
                e.jsx(Wi, { label: "현재 경로", value: ra }),
                e.jsxs("div", {
                  className: "bar",
                  style: Bt,
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => p("first-empty"),
                      style: j === "first-empty" ? As : Ut,
                      children: "첫 화면 보기",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => p("project-new"),
                      style: j === "project-new" ? As : Ut,
                      children: "프로젝트 새 대화",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => p("session"),
                      style: j === "session" ? As : Ut,
                      children: "열린 대화",
                    }),
                  ],
                }),
                j === "first-empty" &&
                  e.jsxs("div", {
                    className: "unit",
                    style: In,
                    children: [
                      e.jsx("h3", {
                        style: ji,
                        children: "첫 프로젝트를 추가하거나 바로 대화를 시작하세요",
                      }),
                      e.jsx("p", {
                        style: li,
                        children: "프로젝트가 없어도 바로 질문하고 작업을 정리할 수 있어요.",
                      }),
                      e.jsx("div", {
                        className: "bar",
                        style: Bt,
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          "data-testid": "first-project-new-chat",
                          onClick: () => p("new"),
                          style: As,
                          children: "프로젝트 없이 시작",
                        }),
                      }),
                    ],
                  }),
                j === "project-new" &&
                  e.jsxs("div", {
                    className: "unit",
                    style: In,
                    children: [
                      e.jsxs("h3", { style: ji, children: [xt.name, " 새 대화"] }),
                      e.jsx("p", { style: li, children: xt.summary }),
                      e.jsxs("div", {
                        className: "bar",
                        style: Bt,
                        children: [
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            onClick: () => p("session"),
                            style: As,
                            children: "이 프로젝트로 시작",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "new-session-projectless",
                            onClick: () => p("new"),
                            style: Ut,
                            children: "프로젝트 없이",
                          }),
                        ],
                      }),
                    ],
                  }),
                j === "new" &&
                  e.jsxs("div", {
                    className: "unit",
                    "data-testid": "projectless-new-screen",
                    style: In,
                    children: [
                      e.jsxs("div", {
                        style: { ...Bt, justifyContent: "space-between" },
                        children: [
                          e.jsx("h3", { style: ji, children: "무엇을 할까요?" }),
                          e.jsx("span", { style: ya("blue"), children: "프로젝트 없는 새 대화" }),
                        ],
                      }),
                      e.jsx("p", {
                        style: li,
                        children:
                          "오케스트레이터가 알맞은 도구와 프로젝트를 나중에 이어 줄 수 있어요.",
                      }),
                      e.jsxs("div", {
                        style: Bt,
                        children: [
                          e.jsx("span", {
                            style: ya(""),
                            children: "저장할 때 앱이 죽는 원인 찾기",
                          }),
                          e.jsx("span", { style: ya(""), children: "이번 주 미납 정리하기" }),
                          e.jsx("span", { style: ya(""), children: "10분 영상으로 줄이기" }),
                        ],
                      }),
                    ],
                  }),
                j === "session" &&
                  e.jsxs("div", {
                    className: "unit",
                    style: In,
                    children: [
                      e.jsx("h3", { style: ji, children: Ki.title }),
                      e.jsx(Wi, { label: "프로젝트", value: xt.name }),
                      e.jsx(Wi, { label: "상태", value: `${Ki.status} · ${Ki.time}` }),
                    ],
                  }),
              ],
            }),
            S &&
              e.jsxs(NaraControls.DialogPanel, {
                className: "unit",
                role: "dialog",
                "aria-label": "명령 팔레트",
                style: { ...Si, borderColor: "var(--blue)" },
                children: [
                  e.jsxs("div", {
                    style: { ...Bt, justifyContent: "space-between" },
                    children: [
                      e.jsx("h3", { style: ji, children: "명령 팔레트" }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => v(!1),
                        style: lr,
                        children: "닫기",
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: $i,
                    children: [
                      "검색어",
                      e.jsx(NaraControls.Input, {
                        type: "search",
                        placeholder: "프로젝트, 대화, 상태 입력",
                        value: k,
                        onChange: (te) => A(te.target.value),
                        style: Yi,
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    style: { display: "grid", gap: 6 },
                    children: [
                      e.jsxs("small", {
                        style: li,
                        children: ["프로젝트 (", os.projHits.length, ")"],
                      }),
                      os.projHits.map((te) =>
                        e.jsxs(
                          NaraControls.Button,
                          {
                            type: "button",
                            onClick: () => {
                              d(te.id), p("project-new"), v(!1);
                            },
                            style: { ...Ut, justifyContent: "space-between", width: "100%" },
                            children: [
                              e.jsx("span", { children: te.name }),
                              e.jsx("small", { style: { color: "var(--fg3)" }, children: "이동" }),
                            ],
                          },
                          te.id,
                        ),
                      ),
                      e.jsxs("small", { style: li, children: ["대화 (", os.convHits.length, ")"] }),
                      os.convHits.map((te) =>
                        e.jsxs(
                          NaraControls.Button,
                          {
                            type: "button",
                            onClick: () => {
                              w(te.id), te.projectId && d(te.projectId), p("session"), v(!1);
                            },
                            style: { ...Ut, justifyContent: "space-between", width: "100%" },
                            children: [
                              e.jsx("span", { children: te.title }),
                              e.jsx("span", { style: ya(""), children: te.status }),
                            ],
                          },
                          te.id,
                        ),
                      ),
                      os.projHits.length === 0 &&
                        os.convHits.length === 0 &&
                        e.jsx("p", { style: li, children: "일치하는 프로젝트나 대화가 없어요." }),
                    ],
                  }),
                ],
              }),
          ],
        }),
      r === "scroll" &&
        e.jsxs("div", {
          style: { display: "grid", gap: 12 },
          children: [
            e.jsxs("div", {
              className: "unit",
              style: Si,
              children: [
                e.jsxs("div", {
                  style: { ...Bt, justifyContent: "space-between" },
                  children: [
                    e.jsx("h3", { style: ji, children: "웹 대화 타임라인" }),
                    e.jsxs("div", {
                      className: "bar",
                      style: Bt,
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => q("dock"),
                          style: W === "dock" ? As : Ut,
                          children: "통합 상태 독",
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => q("transcript"),
                          style: W === "transcript" ? As : Ut,
                          children: "독립 Transcript",
                        }),
                      ],
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  style: Bt,
                  children: [
                    e.jsxs(NaraControls.Label, {
                      style: {
                        display: "inline-flex",
                        alignItems: "center",
                        gap: 6,
                        fontSize: "var(--t1)",
                        color: "var(--fg2)",
                      },
                      children: [
                        "끝과의 거리(px)",
                        e.jsx(NaraControls.Input, {
                          type: "range",
                          min: 0,
                          max: 360,
                          value: D,
                          "aria-label": "웹 대화 끝과의 거리",
                          onChange: (te) => Z(Number(te.target.value)),
                        }),
                        e.jsxs("span", { children: [D, "px"] }),
                      ],
                    }),
                    e.jsxs(NaraControls.Label, {
                      style: {
                        display: "inline-flex",
                        alignItems: "center",
                        gap: 6,
                        fontSize: "var(--t1)",
                        color: "var(--fg2)",
                      },
                      children: [
                        e.jsx(NaraControls.Input, {
                          type: "checkbox",
                          checked: H,
                          onChange: (te) => U(te.target.checked),
                        }),
                        "승인 카드 표시 중",
                      ],
                    }),
                  ],
                }),
                e.jsx("div", {
                  ref: oe,
                  onScroll: (te) => {
                    const Ct = te.currentTarget;
                    Z(Math.max(0, Math.round(Ct.scrollHeight - Ct.scrollTop - Ct.clientHeight)));
                  },
                  style: {
                    ...In,
                    maxHeight: 150,
                    overflowY: "auto",
                    display: "flex",
                    flexDirection: "column",
                    gap: 8,
                  },
                  children: kD.map((te) =>
                    e.jsxs(
                      "div",
                      {
                        style: wp(te.role === "user"),
                        children: [
                          e.jsx("div", { children: te.text }),
                          e.jsx("small", {
                            style: { opacity: 0.75, fontSize: "var(--t1)" },
                            children: te.time,
                          }),
                        ],
                      },
                      te.id,
                    ),
                  ),
                }),
                H &&
                  e.jsx("div", {
                    style: {
                      ...In,
                      borderColor: "var(--amb)",
                      background: "var(--ambs)",
                      color: "var(--amb)",
                    },
                    children: e.jsx("strong", { children: "확인 대기 중인 승인 카드가 있어요" }),
                  }),
                e.jsxs("div", {
                  className: "pair",
                  style: {
                    display: "flex",
                    flexWrap: "wrap",
                    justifyContent: "space-between",
                    alignItems: "center",
                    gap: 8,
                  },
                  children: [
                    e.jsx("span", {
                      style: ya(D <= 48 ? "ok" : "blue"),
                      children:
                        D <= 48
                          ? "자동 추적 중 (끝에서 48px 이내)"
                          : `위쪽 기록 보는 중 (${D}px 위)`,
                    }),
                    ki &&
                      W === "dock" &&
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        "data-testid": "scroll-to-bottom-button",
                        "aria-label": "맨 아래로 이동",
                        onClick: vt,
                        style: As,
                        children: "맨 아래로 이동",
                      }),
                    ki &&
                      W === "transcript" &&
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        "data-testid": "transcript-latest-btn",
                        "aria-label": "맨 아래로 이동",
                        onClick: vt,
                        style: As,
                        children: "맨 아래로 이동",
                      }),
                  ],
                }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: Si,
              children: [
                e.jsxs("div", {
                  style: { ...Bt, justifyContent: "space-between" },
                  children: [
                    e.jsxs("div", {
                      style: Bt,
                      children: [
                        e.jsx(tv, { presetIndex: 12, size: 28 }),
                        e.jsx("h3", { style: ji, children: "1:1 봇 대화 (냉장고 봇)" }),
                      ],
                    }),
                    e.jsx("span", {
                      style: ya(J <= 48 ? "ok" : "blue"),
                      children: J <= 48 ? "최신 답변 추적 중" : `${J}px 위`,
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  style: Bt,
                  children: [
                    e.jsxs(NaraControls.Label, {
                      style: {
                        display: "inline-flex",
                        alignItems: "center",
                        gap: 6,
                        fontSize: "var(--t1)",
                        color: "var(--fg2)",
                      },
                      children: [
                        "끝과의 거리(px)",
                        e.jsx(NaraControls.Input, {
                          type: "range",
                          min: 0,
                          max: 320,
                          value: J,
                          "aria-label": "봇 대화 끝과의 거리",
                          onChange: (te) => se(Number(te.target.value)),
                        }),
                        e.jsxs("span", { children: [J, "px"] }),
                      ],
                    }),
                    e.jsxs(NaraControls.Label, {
                      style: {
                        display: "inline-flex",
                        alignItems: "center",
                        gap: 6,
                        fontSize: "var(--t1)",
                        color: "var(--fg2)",
                      },
                      children: [
                        e.jsx(NaraControls.Input, {
                          type: "checkbox",
                          checked: X,
                          onChange: (te) => F(te.target.checked),
                        }),
                        "승인 카드 표시 중",
                      ],
                    }),
                  ],
                }),
                e.jsx("div", {
                  ref: de,
                  onScroll: (te) => {
                    const Ct = te.currentTarget;
                    se(Math.max(0, Math.round(Ct.scrollHeight - Ct.scrollTop - Ct.clientHeight)));
                  },
                  style: {
                    ...In,
                    maxHeight: 130,
                    overflowY: "auto",
                    display: "flex",
                    flexDirection: "column",
                    gap: 8,
                  },
                  children: ND.map((te) =>
                    e.jsxs(
                      "div",
                      {
                        style: wp(te.role === "user"),
                        children: [
                          e.jsx("div", { children: te.text }),
                          e.jsx("small", {
                            style: { opacity: 0.75, fontSize: "var(--t1)" },
                            children: te.time,
                          }),
                        ],
                      },
                      te.id,
                    ),
                  ),
                }),
                Vi &&
                  e.jsx("div", {
                    style: { display: "flex", justifyContent: "flex-end" },
                    children: e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      "data-testid": "bot-chat-latest-btn",
                      onClick: is,
                      style: As,
                      children: "맨 아래로",
                    }),
                  }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: Si,
              children: [
                e.jsxs("div", {
                  style: { ...Bt, justifyContent: "space-between" },
                  children: [
                    e.jsx("h3", { style: ji, children: "Android 대화 이동 · 연결" }),
                    e.jsx("span", {
                      style: ya(E ? "err" : "ok"),
                      children: E ? "연결 끊김" : "연결됨",
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  style: Bt,
                  children: [
                    e.jsxs(NaraControls.Label, {
                      style: {
                        display: "inline-flex",
                        alignItems: "center",
                        gap: 6,
                        fontSize: "var(--t1)",
                        color: "var(--fg2)",
                      },
                      children: [
                        "끝과의 거리(dp)",
                        e.jsx(NaraControls.Input, {
                          type: "range",
                          min: 0,
                          max: 320,
                          value: B,
                          "aria-label": "Android 대화 끝과의 거리",
                          onChange: (te) => Y(Number(te.target.value)),
                        }),
                        e.jsxs("span", { children: [B, "dp"] }),
                      ],
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => O((te) => !te),
                      style: ce ? As : Ut,
                      children: "첫 로딩 전환",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => ee((te) => !te),
                      style: Q ? As : Ut,
                      children: "카드 겹침 전환",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => L((te) => !te),
                      style: E ? As : Ut,
                      children: "연결 끊김 전환",
                    }),
                  ],
                }),
                ce
                  ? e.jsxs("div", {
                      "data-testid": "conversation-loading",
                      role: "status",
                      style: In,
                      children: [
                        e.jsx("strong", { children: "대화를 불러오는 중…" }),
                        e.jsx("p", { style: li, children: "최근 메시지를 확인하고 있어요." }),
                      ],
                    })
                  : e.jsxs(e.Fragment, {
                      children: [
                        e.jsx("div", {
                          "data-testid": "older-messages",
                          style: In,
                          children:
                            ne === "error"
                              ? e.jsxs("div", {
                                  style: { ...Bt, justifyContent: "space-between" },
                                  children: [
                                    e.jsx("span", {
                                      style: { color: "var(--red)", fontSize: "var(--t1)" },
                                      children: "불러오지 못했어요 · 다시 시도",
                                    }),
                                    e.jsx(NaraControls.Button, {
                                      type: "button",
                                      onClick: Di,
                                      style: Ut,
                                      children: "다시 시도",
                                    }),
                                  ],
                                })
                              : e.jsx("span", {
                                  style: { color: "var(--green)", fontSize: "var(--t1)" },
                                  children: "이전 대화 2건을 불러왔어요.",
                                }),
                        }),
                        E &&
                          e.jsx("div", {
                            "data-testid": "conversation-disconnected-note",
                            role: "status",
                            style: { ...In, borderColor: "var(--red)" },
                            children: e.jsxs("div", {
                              style: { ...Bt, justifyContent: "space-between" },
                              children: [
                                e.jsx("span", {
                                  style: { color: "var(--red)" },
                                  children: "연결이 끊겼어요. 입력 중인 글은 그대로 남아요.",
                                }),
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  onClick: () => L(!1),
                                  style: As,
                                  children: "다시 연결",
                                }),
                              ],
                            }),
                          }),
                        e.jsx("div", {
                          ref: Xe,
                          onScroll: (te) => {
                            const Ct = te.currentTarget;
                            Y(
                              Math.max(
                                0,
                                Math.round(Ct.scrollHeight - Ct.scrollTop - Ct.clientHeight),
                              ),
                            );
                          },
                          style: {
                            ...In,
                            maxHeight: 130,
                            overflowY: "auto",
                            display: "flex",
                            flexDirection: "column",
                            gap: 8,
                          },
                          children: Be.map((te) =>
                            e.jsxs(
                              "div",
                              {
                                style: wp(te.role === "user"),
                                children: [
                                  e.jsx("div", { children: te.text }),
                                  e.jsx("small", {
                                    style: { opacity: 0.75, fontSize: "var(--t1)" },
                                    children: te.time,
                                  }),
                                ],
                              },
                              te.id,
                            ),
                          ),
                        }),
                        Q &&
                          e.jsx("div", {
                            style: {
                              ...In,
                              borderColor: "var(--amb)",
                              background: "var(--ambs)",
                              color: "var(--amb)",
                            },
                            children: "결정 카드가 열려 있어 이동 버튼을 숨겼어요.",
                          }),
                        ur &&
                          e.jsx("div", {
                            style: { display: "flex", justifyContent: "flex-end" },
                            children: e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              "data-testid": "scroll-to-end",
                              onClick: aa,
                              style: As,
                              children: "맨 아래로",
                            }),
                          }),
                      ],
                    }),
                e.jsxs(NaraControls.Label, {
                  style: $i,
                  children: [
                    "Android 입력 중인 글",
                    e.jsx(NaraControls.Input, {
                      type: "text",
                      value: re,
                      onChange: (te) => pe(te.target.value),
                      style: Yi,
                    }),
                  ],
                }),
              ],
            }),
          ],
        }),
      r === "dock" &&
        e.jsxs("div", {
          style: { display: "grid", gap: 12 },
          children: [
            e.jsx("div", {
              className: "unit",
              style: Si,
              children: e.jsxs("div", {
                style: { ...Bt, justifyContent: "space-between" },
                children: [
                  e.jsx(Wi, { label: "현재 화면", value: Ee }),
                  e.jsxs("div", {
                    className: "bar",
                    style: Bt,
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => De("wide"),
                        style: Ge === "wide" ? As : Ut,
                        children: "넓은 화면 (1181px 이상)",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => De("compact"),
                        style: Ge === "compact" ? As : Ut,
                        children: "좁은 창 (1180px 이하)",
                      }),
                      !Re &&
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          onClick: () => Le(!0),
                          style: As,
                          children: "작업 패널 열기",
                        }),
                    ],
                  }),
                ],
              }),
            }),
            Re &&
              e.jsxs("div", {
                className: "unit",
                "data-testid": "dock-panel",
                style: { ...Si, borderColor: bt ? "var(--blue)" : "var(--line)", width: "100%" },
                children: [
                  e.jsxs("div", {
                    style: { ...Bt, justifyContent: "space-between" },
                    children: [
                      e.jsxs("div", {
                        className: "bar",
                        style: Bt,
                        children: [
                          Ge === "compact" &&
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-testid": "nara-dock-back",
                              onClick: () => {
                                Le(!1), lt("이전 화면으로 돌아감 · 대화 검색 속도 개선");
                              },
                              style: Ut,
                              children: "뒤로",
                            }),
                          e.jsx("h3", { style: ji, children: "작업 패널" }),
                          e.jsx("span", {
                            style: ya(""),
                            children: bt ? "넓은 너비" : "기본 너비",
                          }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "bar",
                        style: Bt,
                        children: [
                          Ge === "wide" &&
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-testid": "nara-dock-width-toggle",
                              "aria-label": bt ? "옆 칸 좁게 보기" : "옆 칸 넓게 보기",
                              onClick: () => Pe((te) => !te),
                              style: Ut,
                              children: bt ? "옆 칸 좁게 보기" : "옆 칸 넓게 보기",
                            }),
                          Ge === "wide" &&
                            jt === "browser" &&
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              "data-testid": "nara-pin-pip",
                              onClick: Pa,
                              style: As,
                              children: "작은 화면으로 보기",
                            }),
                        ],
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: Bt,
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => He("browser"),
                        style: jt === "browser" ? As : Ut,
                        children: "브라우저",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => He("qa"),
                        style: jt === "qa" ? As : Ut,
                        children: "QA",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => He("details"),
                        style: jt === "details" ? As : Ut,
                        children: "상세 (자동 압축)",
                      }),
                    ],
                  }),
                  jt === "browser" &&
                    e.jsxs("div", {
                      className: "unit",
                      "data-testid": "browser-panel",
                      style: In,
                      children: [
                        e.jsxs("div", {
                          className: "bar",
                          style: { ...Bt, justifyContent: "space-between" },
                          children: [
                            e.jsx("div", {
                              className: "bar",
                              style: Bt,
                              children: ["http://localhost:5173", "http://localhost:3000"].map(
                                (te) =>
                                  e.jsx(
                                    NaraControls.Button,
                                    {
                                      type: "button",
                                      onClick: () => pt(te),
                                      style: It === te ? As : Ut,
                                      children: te.replace("http://", ""),
                                    },
                                    te,
                                  ),
                              ),
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => Et((te) => !te),
                              style: St ? Ut : As,
                              children: St ? "첫 화면 대기로 전환" : "첫 화면 불러오기",
                            }),
                          ],
                        }),
                        e.jsxs("div", {
                          "data-testid": "browser-viewport",
                          style: {
                            borderRadius: "var(--r1)",
                            border: "1px solid var(--line)",
                            background: "var(--well)",
                            padding: 10,
                            display: "grid",
                            gap: 8,
                          },
                          children: [
                            e.jsx("div", {
                              role: "application",
                              tabIndex: 0,
                              "data-testid": "browser-canvas",
                              "aria-label": "세션 브라우저 캔버스",
                              onClick: () => {
                                St &&
                                  (Je((te) => te + 1),
                                  Ll(`클릭 전송 → ${It} (누름 횟수 ${Ce + 1})`));
                              },
                              onKeyDown: (te) => {
                                St &&
                                  (te.key.length === 1 || te.key === "Enter") &&
                                  Ll(`키 입력 전송 → ${te.key}`);
                              },
                              onWheel: () => {
                                St && Ll("휠 스크롤 전송");
                              },
                              onPaste: (te) => {
                                if (!St) return;
                                const Ct = te.clipboardData ? te.clipboardData.getData("text") : "";
                                Ll(`붙여넣기 전송 → ${Ct || "(텍스트)"}`);
                              },
                              onContextMenu: (te) => {
                                te.preventDefault(),
                                  ot((Ct) => Ct + 1),
                                  St && Ll("오른쪽 클릭 메뉴 차단됨");
                              },
                              style: {
                                minHeight: 110,
                                borderRadius: "var(--r1)",
                                border: "1px dashed var(--edge)",
                                background: "var(--s1)",
                                padding: 12,
                                display: "grid",
                                alignContent: "center",
                                justifyItems: "center",
                                gap: 6,
                                cursor: St ? "pointer" : "wait",
                                outline: "none",
                              },
                              children: St
                                ? e.jsxs(e.Fragment, {
                                    children: [
                                      e.jsx("canvas", {
                                        ref: Vs,
                                        width: 160,
                                        height: 40,
                                        style: {
                                          width: 160,
                                          height: 40,
                                          borderRadius: 6,
                                          border: "1px solid var(--line)",
                                          background: "var(--card)",
                                        },
                                      }),
                                      e.jsxs("strong", { children: ["오늘의 운동 · ", It] }),
                                      e.jsxs("small", {
                                        style: li,
                                        children: [
                                          "누르기·키 입력·휠·붙여넣기 전달됨 · 누름 ",
                                          Ce,
                                          "회",
                                        ],
                                      }),
                                    ],
                                  })
                                : e.jsxs(e.Fragment, {
                                    children: [
                                      e.jsx("strong", { children: "Waiting for the first frame…" }),
                                      e.jsx("small", {
                                        style: li,
                                        children: "첫 화면이 오기 전에는 입력을 보내지 않아요.",
                                      }),
                                    ],
                                  }),
                            }),
                            e.jsxs("div", {
                              className: "bar",
                              style: Bt,
                              children: [
                                e.jsxs(NaraControls.Label, {
                                  style: { ...$i, flex: "1 1 180px" },
                                  children: [
                                    "키 입력 / 붙여넣기 시험",
                                    e.jsx(NaraControls.Input, {
                                      type: "text",
                                      value: be,
                                      placeholder: St
                                        ? "여기에 입력하거나 붙여넣기"
                                        : "첫 화면 대기 중",
                                      disabled: !St,
                                      onChange: (te) => {
                                        kt(te.target.value),
                                          Ll(`키 입력 전송 → ${te.target.value}`);
                                      },
                                      onPaste: (te) => {
                                        const Ct = te.clipboardData
                                          ? te.clipboardData.getData("text")
                                          : "";
                                        Ll(`붙여넣기 전송 → ${Ct || "(텍스트)"}`);
                                      },
                                      style: Yi,
                                    }),
                                  ],
                                }),
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  disabled: !St,
                                  onClick: () => Ll("휠 스크롤 전송"),
                                  style: { ...Ut, ...(St ? {} : qh) },
                                  children: "휠 보내기",
                                }),
                              ],
                            }),
                            e.jsx(Wi, { label: "전달된 입력", value: `${Ze.length}건` }),
                            e.jsx(Wi, { label: "우클릭 메뉴 차단", value: `${ye}회` }),
                            Ze.length > 0 &&
                              e.jsx("div", {
                                style: { display: "grid", gap: 4 },
                                children: Ze.slice(0, 3).map((te, Ct) =>
                                  e.jsx("small", { style: li, children: te }, Ct),
                                ),
                              }),
                          ],
                        }),
                      ],
                    }),
                  jt === "qa" &&
                    e.jsxs("div", {
                      className: "unit",
                      style: In,
                      children: [
                        e.jsxs("div", {
                          className: "bar",
                          style: Bt,
                          children: [
                            e.jsxs(NaraControls.Label, {
                              style: {
                                display: "inline-flex",
                                alignItems: "center",
                                gap: 6,
                                fontSize: "var(--t1)",
                                color: "var(--fg2)",
                              },
                              children: [
                                e.jsx(NaraControls.Input, {
                                  type: "checkbox",
                                  checked: Qt,
                                  onChange: (te) => Ue(te.target.checked),
                                }),
                                "읽기 전용",
                              ],
                            }),
                            e.jsxs(NaraControls.Label, {
                              style: {
                                display: "inline-flex",
                                alignItems: "center",
                                gap: 6,
                                fontSize: "var(--t1)",
                                color: "var(--fg2)",
                              },
                              children: [
                                e.jsx(NaraControls.Input, {
                                  type: "checkbox",
                                  checked: ht,
                                  onChange: (te) => Gt(te.target.checked),
                                }),
                                "브라우저 가용",
                              ],
                            }),
                            e.jsxs(NaraControls.Label, {
                              style: {
                                display: "inline-flex",
                                alignItems: "center",
                                gap: 6,
                                fontSize: "var(--t1)",
                                color: "var(--fg2)",
                              },
                              children: [
                                e.jsx(NaraControls.Input, {
                                  type: "checkbox",
                                  checked: Ls,
                                  onChange: (te) => jn(te.target.checked),
                                }),
                                "실패 상황",
                              ],
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Form, {
                          "data-testid": "qa-local-browser-create-form",
                          onSubmit: Qi,
                          style: { display: "grid", gap: 8 },
                          children: [
                            e.jsxs(NaraControls.Label, {
                              style: $i,
                              children: [
                                "로컬 테스트 URL",
                                e.jsx(NaraControls.Input, {
                                  type: "text",
                                  "data-testid": "qa-local-browser-url-input",
                                  placeholder: "http://localhost:5173",
                                  value: yn,
                                  disabled: Qt || !ht,
                                  onChange: (te) => Ys(te.target.value),
                                  style: Yi,
                                }),
                              ],
                            }),
                            e.jsxs(NaraControls.Label, {
                              style: $i,
                              children: [
                                "프리셋",
                                e.jsxs(NaraControls.Select, {
                                  "data-testid": "qa-local-browser-preset-select",
                                  value: Ft,
                                  disabled: Qt || !ht,
                                  onChange: (te) => _t(te.target.value),
                                  style: Yi,
                                  children: [
                                    e.jsx(NaraControls.Option, {
                                      value: "데스크톱 1280×800",
                                      children: "데스크톱 1280×800",
                                    }),
                                    e.jsx(NaraControls.Option, {
                                      value: "태블릿 768×1024",
                                      children: "태블릿 768×1024",
                                    }),
                                    e.jsx(NaraControls.Option, {
                                      value: "모바일 390×844",
                                      children: "모바일 390×844",
                                    }),
                                  ],
                                }),
                              ],
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "submit",
                              className: "primary",
                              "data-testid": "qa-local-browser-create-btn",
                              disabled: Qt || !ht,
                              style: { ...As, ...(Qt || !ht ? qh : {}) },
                              children: "만들기",
                            }),
                          ],
                        }),
                        es &&
                          e.jsx("p", {
                            role: "status",
                            style: { margin: 0, color: "var(--green)", fontSize: "var(--t1)" },
                            children: es,
                          }),
                        fs &&
                          e.jsx("p", {
                            role: "alert",
                            style: { margin: 0, color: "var(--red)", fontSize: "var(--t1)" },
                            children: fs,
                          }),
                        e.jsx(Wi, { label: "세션 목록 조회 횟수", value: `${Ks}회` }),
                        e.jsx("div", {
                          style: { display: "grid", gap: 6 },
                          children: ts.map((te) =>
                            e.jsxs(
                              "div",
                              {
                                className: "pair",
                                style: { ...In, background: "var(--card)" },
                                children: [
                                  e.jsxs("div", {
                                    style: { ...Bt, justifyContent: "space-between" },
                                    children: [
                                      e.jsx("strong", { children: te.url }),
                                      e.jsx("span", { style: ya("ok"), children: te.status }),
                                    ],
                                  }),
                                  e.jsxs("small", {
                                    style: li,
                                    children: [te.preset, " · ", te.createdAt],
                                  }),
                                ],
                              },
                              te.id,
                            ),
                          ),
                        }),
                      ],
                    }),
                  jt === "details" &&
                    e.jsxs("div", {
                      className: "unit",
                      style: In,
                      children: [
                        e.jsx(Wi, { label: "현재 압축 모드", value: it }),
                        e.jsx(Wi, { label: "세션 사용량 스냅샷", value: et }),
                        e.jsx(Wi, { label: "스냅샷 갱신", value: `${le}회` }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-testid": "session-compaction-toggle",
                          "aria-expanded": Me,
                          onClick: () => tt((te) => !te),
                          style: Ut,
                          children: "이 대화만 다르게",
                        }),
                        Me &&
                          e.jsxs("div", {
                            style: { ...In, background: "var(--card)" },
                            children: [
                              e.jsxs(NaraControls.Label, {
                                style: $i,
                                children: [
                                  "자동 압축 임계값 (1–100%)",
                                  e.jsx(NaraControls.Input, {
                                    type: "number",
                                    min: 1,
                                    max: 100,
                                    "data-testid": "compaction-threshold-input",
                                    value: At,
                                    onChange: (te) => Dt(te.target.value),
                                    style: Yi,
                                  }),
                                ],
                              }),
                              st &&
                                e.jsx("p", {
                                  role: "alert",
                                  style: { margin: 0, color: "var(--red)", fontSize: "var(--t1)" },
                                  children: st,
                                }),
                              e.jsxs("div", {
                                className: "bar",
                                style: Bt,
                                children: [
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    className: "primary",
                                    "data-testid": "compaction-apply-custom",
                                    onClick: ia,
                                    style: As,
                                    children: "이 대화 임계값 저장",
                                  }),
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    "data-testid": "compaction-delegate-provider",
                                    onClick: ka,
                                    style: Ut,
                                    children: "프로바이더 기본 압축에 위임",
                                  }),
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    "data-testid": "compaction-release-override",
                                    onClick: Na,
                                    style: lr,
                                    children: "덮어쓰기 해제 (inherit)",
                                  }),
                                ],
                              }),
                              e.jsx(Wi, {
                                label: "적용 임계값",
                                value:
                                  it === "custom"
                                    ? `${Mt}% (custom)`
                                    : it === "provider"
                                      ? "프로바이더 기본"
                                      : "프로젝트 상속 (inherit)",
                              }),
                            ],
                          }),
                      ],
                    }),
                ],
              }),
            !Re &&
              dt &&
              Ge === "wide" &&
              e.jsxs("div", {
                className: "unit",
                style: { ...Si, borderColor: "var(--blue)" },
                children: [
                  e.jsxs("div", {
                    style: { ...Bt, justifyContent: "space-between" },
                    children: [
                      e.jsxs("strong", {
                        style: { fontSize: "var(--t2)" },
                        children: ["고정된 작은 화면 · ", (Bs == null ? void 0 : Bs.url) || It],
                      }),
                      e.jsxs("div", {
                        className: "bar",
                        style: Bt,
                        children: [
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "nara-pip-toggle",
                            "aria-expanded": Jt,
                            onClick: () => cs((te) => !te),
                            style: Ut,
                            children: Jt ? "작은 화면 접기" : "작은 화면 펼치기",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "nara-pip-close",
                            "aria-label": "작은 화면 닫기",
                            onClick: () => ct(!1),
                            style: lr,
                            children: "작은 화면 닫기",
                          }),
                        ],
                      }),
                    ],
                  }),
                  Jt &&
                    e.jsxs(NaraControls.Button, {
                      type: "button",
                      "data-testid": "nara-pip-body",
                      onClick: la,
                      style: {
                        ...In,
                        textAlign: "left",
                        cursor: "pointer",
                        color: "var(--fg)",
                        width: "100%",
                      },
                      children: [
                        e.jsx("strong", { children: "오늘의 운동 미리보기" }),
                        e.jsxs("small", {
                          style: li,
                          children: [
                            "캡처 시각: ",
                            (Bs == null ? void 0 : Bs.capturedAt) || "방금",
                            " · 누르면 우측 브라우저 탭으로 크게 열어요.",
                          ],
                        }),
                      ],
                    }),
                ],
              }),
            !Re &&
              dt &&
              Ge === "compact" &&
              e.jsx("div", {
                className: "unit",
                "data-testid": "nara-pip-strip",
                style: { ...Si, borderColor: "var(--blue)" },
                children: e.jsxs("div", {
                  style: { ...Bt, justifyContent: "space-between" },
                  children: [
                    e.jsxs("span", {
                      children: ["작은 화면 고정됨 · ", (Bs == null ? void 0 : Bs.url) || It],
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: la,
                      style: As,
                      children: "열기",
                    }),
                  ],
                }),
              }),
            !Re &&
              !dt &&
              e.jsx("div", {
                className: "unit",
                style: In,
                children: e.jsx("p", {
                  style: li,
                  children:
                    "고정된 작은 화면이 없어요. 작업 패널을 열어 브라우저를 다시 볼 수 있어요.",
                }),
              }),
          ],
        }),
      r === "model" &&
        e.jsxs("div", {
          style: { display: "grid", gap: 12 },
          children: [
            e.jsxs("div", {
              className: "unit",
              style: Si,
              children: [
                e.jsxs("div", {
                  style: { ...Bt, justifyContent: "space-between" },
                  children: [
                    e.jsx("h3", { style: ji, children: "모델 선택기 · 권한" }),
                    e.jsxs("div", {
                      className: "bar",
                      style: Bt,
                      children: [
                        e.jsxs(NaraControls.Label, {
                          style: {
                            display: "inline-flex",
                            alignItems: "center",
                            gap: 6,
                            fontSize: "var(--t1)",
                            color: "var(--fg2)",
                          },
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              checked: Ot,
                              onChange: (te) => {
                                vs(te.target.checked), te.target.checked && _s("chat");
                              },
                            }),
                            "제공자 연결됨",
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: {
                            display: "inline-flex",
                            alignItems: "center",
                            gap: 6,
                            fontSize: "var(--t1)",
                            color: "var(--fg2)",
                          },
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              checked: zt,
                              onChange: (te) => Cs(te.target.checked),
                            }),
                            "읽기 전용 대화",
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: {
                            display: "inline-flex",
                            alignItems: "center",
                            gap: 6,
                            fontSize: "var(--t1)",
                            color: "var(--fg2)",
                          },
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              checked: Rt,
                              onChange: (te) => Hs(te.target.checked),
                            }),
                            "640px 미만",
                          ],
                        }),
                      ],
                    }),
                  ],
                }),
                Mn !== "chat"
                  ? e.jsxs("div", {
                      className: "unit",
                      "data-testid": "settings-destination",
                      style: { ...In, borderColor: "var(--blue)" },
                      children: [
                        e.jsx("h3", {
                          style: ji,
                          children: Mn === "wizard" ? "설정 마법사" : "설정 · 제공자 섹션",
                        }),
                        e.jsx("p", {
                          style: li,
                          children:
                            Mn === "wizard"
                              ? "모델을 쓰기 위해 제공자 계정을 연결하세요."
                              : "연결된 제공자 상태와 기본 모델을 관리할 수 있어요.",
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          style: Bt,
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              onClick: () => {
                                vs(!0), _s("chat");
                              },
                              style: As,
                              children: "연결 완료하고 돌아가기",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => _s("chat"),
                              style: lr,
                              children: "대화로 돌아가기",
                            }),
                          ],
                        }),
                      ],
                    })
                  : e.jsxs(e.Fragment, {
                      children: [
                        e.jsxs("div", {
                          className: "bar",
                          style: Bt,
                          children: [
                            e.jsxs(NaraControls.Button, {
                              type: "button",
                              onClick: () => Yt((te) => !te),
                              style: Ut,
                              children: [
                                Ws === "full" &&
                                  e.jsx("span", {
                                    "aria-label": "전체 허용 방패 표시",
                                    style: { display: "inline-flex", color: "var(--amb)" },
                                    children: e.jsx(DD, {}),
                                  }),
                                e.jsx("span", { children: Qn.name }),
                                e.jsx("span", { style: ya(""), children: Xn.label }),
                              ],
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => _s("providers"),
                              style: lr,
                              children: "연결 안내 보기",
                            }),
                          ],
                        }),
                        xs &&
                          e.jsx("div", {
                            className: "unit",
                            style: In,
                            children: Ot
                              ? e.jsxs("div", {
                                  style: { display: "grid", gap: 10 },
                                  children: [
                                    e.jsx("div", {
                                      style: { display: "grid", gap: 6 },
                                      children: Jh.map((te) => {
                                        const Ct = nn.includes(te.id);
                                        return e.jsxs(
                                          "div",
                                          {
                                            className: "pair",
                                            style: {
                                              ...Bt,
                                              justifyContent: "space-between",
                                              padding: 6,
                                              borderRadius: "var(--r1)",
                                              background: "var(--card)",
                                              border: "1px solid var(--line)",
                                            },
                                            children: [
                                              e.jsx(NaraControls.Button, {
                                                type: "button",
                                                onClick: () => Rs(te.id),
                                                style: en === te.id ? As : lr,
                                                children: te.name,
                                              }),
                                              e.jsx(NaraControls.Button, {
                                                type: "button",
                                                "aria-label": `${te.name} 별표`,
                                                "aria-pressed": Ct,
                                                onClick: () => vn(te.id),
                                                style: lr,
                                                children: e.jsx(nv, { filled: Ct }),
                                              }),
                                            ],
                                          },
                                          te.id,
                                        );
                                      }),
                                    }),
                                    e.jsxs("div", {
                                      "data-testid": "model-picker-options",
                                      style: { ...In, background: "var(--card)" },
                                      children: [
                                        e.jsxs("div", {
                                          className: "bar",
                                          style: { ...Bt, justifyContent: "space-between" },
                                          children: [
                                            e.jsxs(NaraControls.Button, {
                                              type: "button",
                                              "aria-expanded": js,
                                              onClick: () => an((te) => !te),
                                              style: Ut,
                                              children: ["실행 권한: ", Xn.label],
                                            }),
                                            yi.rank < 3 &&
                                              e.jsxs("span", {
                                                "data-testid": "permissions-cap",
                                                style: ya("warn"),
                                                children: ["소유자 상한: ", yi.label],
                                              }),
                                          ],
                                        }),
                                        Rt &&
                                          e.jsxs(NaraControls.Label, {
                                            style: $i,
                                            children: [
                                              "생각하는 정도",
                                              e.jsx(NaraControls.Select, {
                                                value: ps,
                                                onChange: (te) => Rn(te.target.value),
                                                style: Yi,
                                                children: _y.map((te) =>
                                                  e.jsx(NaraControls.Option, { value: te, children: te }, te),
                                                ),
                                              }),
                                            ],
                                          }),
                                        js &&
                                          e.jsx("div", {
                                            "data-testid": "permissions-menu",
                                            role: "menu",
                                            style: { display: "grid", gap: 6 },
                                            children: yu.map((te) => {
                                              const Ct = zt && te.rank > 0;
                                              return e.jsxs(
                                                NaraControls.Button,
                                                {
                                                  type: "button",
                                                  role: "menuitemradio",
                                                  "aria-checked": Ws === te.id,
                                                  "aria-disabled": Ct,
                                                  onClick: () => K(te),
                                                  style: {
                                                    ...(Ws === te.id ? As : Ut),
                                                    ...(Ct ? qh : {}),
                                                    justifyContent: "space-between",
                                                    width: "100%",
                                                  },
                                                  children: [
                                                    e.jsx("span", { children: te.label }),
                                                    e.jsx("small", {
                                                      style: { opacity: 0.85 },
                                                      children: Ct
                                                        ? "읽기 전용 대화에서는 선택 불가"
                                                        : te.desc,
                                                    }),
                                                  ],
                                                },
                                                te.id,
                                              );
                                            }),
                                          }),
                                        cl &&
                                          e.jsx("p", { role: "status", style: li, children: cl }),
                                      ],
                                    }),
                                  ],
                                })
                              : e.jsxs("div", {
                                  style: { display: "grid", gap: 8 },
                                  children: [
                                    e.jsx("p", {
                                      style: li,
                                      children: "아직 연결된 프로바이더가 없어요.",
                                    }),
                                    e.jsx(NaraControls.Button, {
                                      type: "button",
                                      className: "primary",
                                      "data-testid": "model-picker-connect-shortcut",
                                      onClick: () => {
                                        Yt(!1), _s("wizard");
                                      },
                                      style: As,
                                      children: "프로바이더 연결",
                                    }),
                                  ],
                                }),
                          }),
                      ],
                    }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: Si,
              children: [
                e.jsxs("div", {
                  style: { ...Bt, justifyContent: "space-between" },
                  children: [
                    e.jsx("h3", { style: ji, children: "iOS 프로젝트 대화" }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "session-info-button",
                      "aria-label": "대화 정보",
                      onClick: () => gi((te) => !te),
                      style: Ut,
                      children: "대화 정보",
                    }),
                  ],
                }),
                e.jsx("p", {
                  style: li,
                  children:
                    "대화 본문에는 상태·권한·할 일 설정이 보이지 않아요. 오른쪽 위 버튼으로 시트를 여세요.",
                }),
                tl &&
                  e.jsxs(NaraControls.DialogPanel, {
                    role: "dialog",
                    "aria-label": "iOS 대화 정보 시트",
                    style: { ...In, borderColor: "var(--blue)" },
                    children: [
                      e.jsx(Wi, { label: "상태 · 모델", value: `진행 중 · ${Qn.name}` }),
                      e.jsxs("div", {
                        className: "pair",
                        style: { ...Bt, justifyContent: "space-between" },
                        children: [
                          e.jsx("span", { children: "실행 권한" }),
                          e.jsxs("strong", {
                            "data-testid": "session-autonomy",
                            children: [Xn.label, " (보기만 됨)"],
                          }),
                        ],
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "session-info-pin-toggle",
                        "aria-pressed": Fs,
                        onClick: () => Xl((te) => !te),
                        style: Fs ? As : Ut,
                        children: Fs ? "상단 고정 해제" : "이 대화 상단 고정",
                      }),
                      Pt !== "none" &&
                        e.jsxs(NaraControls.Button, {
                          type: "button",
                          "data-testid": "session-work-items-toggle",
                          "aria-pressed": ke,
                          onClick: () => rt((te) => !te),
                          style: ke ? As : Ut,
                          children: ["할 일 표시: ", ke ? "켜짐" : "꺼짐"],
                        }),
                      e.jsxs(NaraControls.Label, {
                        style: $i,
                        children: [
                          "저장소 연결 상태",
                          e.jsxs(NaraControls.Select, {
                            value: Pt,
                            onChange: (te) => sl(te.target.value),
                            style: Yi,
                            children: [
                              e.jsx(NaraControls.Option, { value: "connected", children: "연결됨" }),
                              e.jsx(NaraControls.Option, { value: "expired", children: "연결 만료" }),
                              e.jsx(NaraControls.Option, { value: "none", children: "연결 없음" }),
                            ],
                          }),
                        ],
                      }),
                    ],
                  }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: Si,
              children: [
                e.jsxs("div", {
                  style: { ...Bt, justifyContent: "space-between" },
                  children: [
                    e.jsx("h3", { style: ji, children: "Android 모델 선택" }),
                    e.jsxs(NaraControls.Button, {
                      type: "button",
                      "data-testid": "composer-model-picker",
                      onClick: () => Cn((te) => !te),
                      style: Ut,
                      children: [Qn.name, " · ", ps],
                    }),
                  ],
                }),
                Bl &&
                  e.jsxs("div", {
                    "data-testid": "model-picker-sheet",
                    role: "dialog",
                    "aria-label": "Android 모델 선택 시트",
                    style: { ...In, borderColor: "var(--blue)" },
                    children: [
                      e.jsxs("div", {
                        className: "bar",
                        style: Bt,
                        children: [
                          e.jsxs(NaraControls.Label, {
                            style: { ...$i, flex: "1 1 180px" },
                            children: [
                              "모델 검색",
                              e.jsx(NaraControls.Input, {
                                type: "search",
                                "data-testid": "model-picker-search",
                                placeholder: "모델 이름 또는 제공자",
                                value: Dn,
                                onChange: (te) => Sn(te.target.value),
                                style: Yi,
                              }),
                            ],
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "model-picker-refresh-all",
                            onClick: () => {
                              Ol("방금"), xl((te) => te + 1);
                            },
                            style: Ut,
                            children: "새로 고침",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => Cn(!1),
                            style: lr,
                            children: "시트 닫기",
                          }),
                        ],
                      }),
                      e.jsxs("div", {
                        style: { display: "flex", flexWrap: "wrap", gap: 10, minWidth: 0 },
                        children: [
                          e.jsxs("div", {
                            "data-testid": "model-picker-rail",
                            style: { display: "grid", gap: 6, flex: "0 0 112px" },
                            children: [
                              e.jsxs(NaraControls.Button, {
                                type: "button",
                                "data-testid": "model-picker-tab-favorites",
                                "aria-pressed": Us === "favorites",
                                onClick: () => Ln("favorites"),
                                style: Us === "favorites" ? As : Ut,
                                children: ["별표 (", nn.length, ")"],
                              }),
                              ["Claude", "Codex", "로컬", "all"].map((te) =>
                                e.jsx(
                                  NaraControls.Button,
                                  {
                                    type: "button",
                                    "aria-pressed": Us === te,
                                    onClick: () => Ln(te),
                                    style: Us === te ? As : Ut,
                                    children: te === "all" ? "전체" : te,
                                  },
                                  te,
                                ),
                              ),
                            ],
                          }),
                          e.jsxs("div", {
                            "data-testid": "model-picker-list",
                            style: { display: "grid", gap: 6, flex: "1 1 200px", minWidth: 0 },
                            children: [
                              fl.length === 0
                                ? e.jsx("p", { style: li, children: "조건에 맞는 모델이 없어요." })
                                : fl.map((te) => {
                                    const Ct = nn.includes(te.id);
                                    return e.jsxs(
                                      "div",
                                      {
                                        className: "pair",
                                        style: {
                                          ...Bt,
                                          justifyContent: "space-between",
                                          padding: 6,
                                          borderRadius: "var(--r1)",
                                          background: "var(--card)",
                                          border: "1px solid var(--line)",
                                        },
                                        children: [
                                          e.jsx(NaraControls.Button, {
                                            type: "button",
                                            "aria-pressed": en === te.id,
                                            onClick: () => Rs(te.id),
                                            style: en === te.id ? As : lr,
                                            children: te.name,
                                          }),
                                          e.jsx(NaraControls.Button, {
                                            type: "button",
                                            "aria-label": `${te.name} 즐겨찾기`,
                                            "aria-pressed": Ct,
                                            onClick: () => vn(te.id),
                                            style: lr,
                                            children: e.jsx(nv, { filled: Ct }),
                                          }),
                                        ],
                                      },
                                      te.id,
                                    );
                                  }),
                              e.jsxs("small", {
                                style: li,
                                children: ["목록 갱신: ", Jn, " (", rn, "회) · 웹 별표와 동기화됨"],
                              }),
                            ],
                          }),
                        ],
                      }),
                      e.jsxs("div", {
                        "data-testid": "model-picker-options",
                        style: { ...In, background: "var(--card)" },
                        children: [
                          e.jsxs(NaraControls.Label, {
                            style: $i,
                            children: [
                              "생각하는 정도",
                              e.jsx(NaraControls.Select, {
                                "data-testid": "model-picker-effort",
                                value: ps,
                                onChange: (te) => Rn(te.target.value),
                                style: Yi,
                                children: _y.map((te) =>
                                  e.jsx(NaraControls.Option, { value: te, children: te }, te),
                                ),
                              }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "pair",
                            style: { ...Bt, justifyContent: "space-between" },
                            children: [
                              e.jsx("span", { children: "실행 권한" }),
                              e.jsxs("strong", {
                                "data-testid": "model-picker-permission",
                                "aria-readonly": "true",
                                children: [Xn.label, " (보기만 됨)"],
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
        }),
      r === "parts" &&
        e.jsxs("div", {
          style: { display: "grid", gap: 12 },
          children: [
            e.jsxs("div", {
              className: "unit",
              style: Si,
              children: [
                e.jsxs("div", {
                  style: { ...Bt, justifyContent: "space-between" },
                  children: [
                    e.jsx("h3", { style: ji, children: "Nara 머리줄 미리보기" }),
                    e.jsxs("div", {
                      className: "bar",
                      style: Bt,
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => us("공유 실행됨"),
                          style: Ut,
                          children: "공유",
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => us("내보내기 실행됨"),
                          style: Ut,
                          children: "내보내기",
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => us("복사 실행됨"),
                          style: Ut,
                          children: "복사",
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-testid": "nara-head-overflow",
                          "aria-expanded": Js,
                          onClick: () => Zn((te) => !te),
                          style: Ut,
                          children: "더 보기",
                        }),
                      ],
                    }),
                  ],
                }),
                Js &&
                  e.jsxs("div", {
                    role: "menu",
                    "aria-label": "추가 동작",
                    style: In,
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        role: "menuitem",
                        onClick: () => {
                          us("기록 내려받기 실행됨"), Zn(!1);
                        },
                        style: Ut,
                        children: "기록 내려받기",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        role: "menuitem",
                        onClick: () => {
                          us("진단 정보 복사 실행됨"), Zn(!1);
                        },
                        style: Ut,
                        children: "진단 정보 복사",
                      }),
                    ],
                  }),
                e.jsx(Wi, { label: "마지막 동작", value: Zs }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: Si,
              children: [
                e.jsx("h3", { style: ji, children: "Nara 입력창 미리보기" }),
                e.jsxs("div", {
                  className: "bar",
                  style: Bt,
                  children: [
                    e.jsxs(NaraControls.Label, {
                      style: {
                        display: "inline-flex",
                        alignItems: "center",
                        gap: 6,
                        fontSize: "var(--t1)",
                        color: "var(--fg2)",
                      },
                      children: [
                        e.jsx(NaraControls.Input, {
                          type: "checkbox",
                          checked: qs,
                          onChange: (te) => Xt(te.target.checked),
                        }),
                        "오프라인",
                      ],
                    }),
                    e.jsxs(NaraControls.Label, {
                      style: {
                        display: "inline-flex",
                        alignItems: "center",
                        gap: 6,
                        fontSize: "var(--t1)",
                        color: "var(--fg2)",
                      },
                      children: [
                        e.jsx(NaraControls.Input, {
                          type: "checkbox",
                          checked: Xs,
                          onChange: (te) => Sl(te.target.checked),
                        }),
                        "잠금 상태",
                      ],
                    }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: $i,
                  children: [
                    "메시지 입력",
                    e.jsx(NaraControls.Input, {
                      ref: Gn,
                      type: "text",
                      placeholder: "보낼 내용을 입력하세요",
                      value: cn,
                      onChange: (te) => Un(te.target.value),
                      style: Yi,
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  style: Bt,
                  children: [
                    cn.trim().length === 0 &&
                      !qs &&
                      !Xs &&
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "nara-input-insert-suggestion",
                        onClick: () => {
                          Un("변경된 파일만 먼저 요약해줘"), Gn.current && Gn.current.focus();
                        },
                        style: Ut,
                        children: "넣기",
                      }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      "data-testid": "nara-input-send",
                      disabled: qs || Xs || cn.trim().length === 0,
                      onClick: () => {
                        const te = cn.trim();
                        te && (Qs((Ct) => [te, ...Ct]), Un(""));
                      },
                      style: { ...As, ...(qs || Xs || cn.trim().length === 0 ? qh : {}) },
                      children: "보내기",
                    }),
                  ],
                }),
                Hn.length > 0 && e.jsx(Wi, { label: "전송된 메시지", value: Hn[0] }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: Si,
              children: [
                e.jsx("h3", { style: ji, children: "Nara 메시지 정정 미리보기" }),
                e.jsxs("div", {
                  style: In,
                  children: [
                    e.jsxs("div", {
                      style: { ...Bt, justifyContent: "space-between" },
                      children: [
                        e.jsxs("div", {
                          style: Bt,
                          children: [
                            e.jsx(tv, { presetIndex: 2, size: 24 }),
                            e.jsx("strong", { children: "안내 봇" }),
                          ],
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-testid": "nara-msg-correction",
                          onClick: () => {
                            Ye(jl), Nl(!0);
                          },
                          style: Ut,
                          children: "정정",
                        }),
                      ],
                    }),
                    e.jsx("p", { style: { margin: 0 }, children: jl }),
                  ],
                }),
                $l &&
                  e.jsxs("div", {
                    style: { ...In, borderColor: "var(--blue)" },
                    children: [
                      e.jsxs(NaraControls.Label, {
                        style: $i,
                        children: [
                          "정정할 내용",
                          e.jsx(NaraControls.Input, {
                            type: "text",
                            value: $,
                            onChange: (te) => Ye(te.target.value),
                            style: Yi,
                          }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "bar",
                        style: Bt,
                        children: [
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            onClick: () => {
                              $.trim() && kl($.trim()), Ss((te) => te + 1), Nl(!1);
                            },
                            style: As,
                            children: "정정 저장",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => Nl(!1),
                            style: lr,
                            children: "취소",
                          }),
                        ],
                      }),
                    ],
                  }),
                e.jsx(Wi, { label: "정정 호출 횟수", value: `${yt}회` }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: Si,
              children: [
                e.jsxs("div", {
                  style: { ...Bt, justifyContent: "space-between" },
                  children: [
                    e.jsx("h3", { style: ji, children: "Nara 보기 영역 미리보기" }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "nara-view-quote",
                      "aria-label": "골라서 말하기",
                      onClick: () => ol((te) => ["검색 색인 적용 후 중앙값 86ms 달성", ...te]),
                      style: Ut,
                      children: "인용",
                    }),
                  ],
                }),
                e.jsx("div", {
                  style: In,
                  children: e.jsx("p", {
                    style: { margin: 0 },
                    children:
                      "측정 결과: 검색 색인 적용 후 중앙값 86ms, 가장 느린 5%는 154ms를 기록했어요.",
                  }),
                }),
                e.jsx(Wi, { label: "인용됨", value: ks.length > 0 ? ks[0] : "없음" }),
              ],
            }),
          ],
        }),
      r === "workflow" &&
        e.jsxs("div", {
          style: { display: "grid", gap: 12 },
          children: [
            e.jsxs("div", {
              className: "unit",
              style: Si,
              children: [
                e.jsx("h3", { style: ji, children: "하위 작업 대기 줄" }),
                wl === "parent"
                  ? e.jsx("div", {
                      "data-testid": "subagent-wait-strip",
                      style: { ...In, borderColor: "var(--blue)" },
                      children: e.jsxs("div", {
                        style: { ...Bt, justifyContent: "space-between" },
                        children: [
                          e.jsx("span", {
                            children: "하위 작업 1건 진행 중 · 검색 색인 테스트 확인",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            "data-testid": "agents-sheet-open-thread",
                            onClick: () => Vt("child"),
                            style: As,
                            children: "하위 대화 열기",
                          }),
                        ],
                      }),
                    })
                  : e.jsxs("div", {
                      style: In,
                      children: [
                        e.jsxs("div", {
                          style: { ...Bt, justifyContent: "space-between" },
                          children: [
                            e.jsx("strong", { children: "하위 대화 · 검색 색인 테스트 확인" }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-testid": "agents-sheet-back",
                              onClick: () => Vt("parent"),
                              style: Ut,
                              children: "돌아가기",
                            }),
                          ],
                        }),
                        e.jsx("p", {
                          style: li,
                          children: "통합 테스트 8개 중 7개 통과했고 마지막 1개를 확인 중이에요.",
                        }),
                      ],
                    }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: Si,
              children: [
                e.jsx("h3", { style: ji, children: "개요 흐름 세부 내용" }),
                e.jsx("div", {
                  className: "bar",
                  style: Bt,
                  children: Ml.map((te) =>
                    e.jsxs(
                      NaraControls.Button,
                      {
                        type: "button",
                        onClick: () => {
                          nl(te.id), Tl("");
                        },
                        style: gl === te.id ? As : Ut,
                        children: [te.title, " (", te.stage, ")"],
                      },
                      te.id,
                    ),
                  ),
                }),
                e.jsxs("div", {
                  "data-testid": "overview-flow-details",
                  style: In,
                  children: [
                    e.jsxs(NaraControls.Label, {
                      style: $i,
                      children: [
                        "흐름 제목",
                        e.jsx(NaraControls.Input, {
                          type: "text",
                          value: _l,
                          onChange: (te) => Dl(te.target.value),
                          style: Yi,
                        }),
                      ],
                    }),
                    e.jsxs(NaraControls.Label, {
                      style: $i,
                      children: [
                        "진행 단계",
                        e.jsxs(NaraControls.Select, {
                          value: fi,
                          onChange: (te) => qn(te.target.value),
                          style: Yi,
                          children: [
                            e.jsx(NaraControls.Option, { value: "초안", children: "초안" }),
                            e.jsx(NaraControls.Option, { value: "검토 중", children: "검토 중" }),
                            e.jsx(NaraControls.Option, { value: "완료", children: "완료" }),
                          ],
                        }),
                      ],
                    }),
                    e.jsxs(NaraControls.Label, {
                      style: $i,
                      children: [
                        "요약",
                        e.jsx(NaraControls.Input, {
                          type: "text",
                          value: pl,
                          onChange: (te) => ai(te.target.value),
                          style: Yi,
                        }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "bar",
                      style: Bt,
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          "data-testid": "flow-detail-save",
                          onClick: Ae,
                          style: As,
                          children: "저장",
                        }),
                        ri &&
                          e.jsx("span", {
                            role: "status",
                            style: { fontSize: "var(--t1)", color: "var(--green)" },
                            children: ri,
                          }),
                      ],
                    }),
                  ],
                }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: Si,
              children: [
                e.jsxs("div", {
                  style: { ...Bt, justifyContent: "space-between" },
                  children: [
                    e.jsx("h3", { style: ji, children: "확인 목록 (좁은 창)" }),
                    e.jsxs(NaraControls.Button, {
                      type: "button",
                      "data-testid": "inbox-mobile-filter-btn",
                      "aria-expanded": En,
                      onClick: () => ml((te) => !te),
                      style: Ut,
                      children: ["필터 · ", G],
                    }),
                  ],
                }),
                En &&
                  e.jsx("div", {
                    className: "bar",
                    role: "group",
                    "aria-label": "확인 항목 필터",
                    style: Bt,
                    children: ["전체", "승인 대기", "질문", "결정 필요"].map((te) =>
                      e.jsx(
                        NaraControls.Button,
                        {
                          type: "button",
                          "aria-pressed": G === te,
                          onClick: () => {
                            _e(te), ml(!1);
                          },
                          style: G === te ? As : Ut,
                          children: te,
                        },
                        te,
                      ),
                    ),
                  }),
                e.jsx("div", {
                  style: { display: "grid", gap: 6 },
                  children: ls.map((te) =>
                    e.jsxs(
                      "div",
                      {
                        className: "pair",
                        style: { ...In, background: "var(--card)" },
                        children: [
                          e.jsxs("div", {
                            style: { ...Bt, justifyContent: "space-between" },
                            children: [
                              e.jsx("strong", { children: te.title }),
                              e.jsx("span", {
                                style: ya(te.category === "승인 대기" ? "warn" : "blue"),
                                children: te.category,
                              }),
                            ],
                          }),
                          e.jsx("small", { style: li, children: te.detail }),
                        ],
                      },
                      te.id,
                    ),
                  ),
                }),
              ],
            }),
          ],
        }),
    ],
  });
}
const OC = "nara-studio-4404-web-runs-v1";
const Mp = [
  {
    id: "bot-deposit",
    name: "입금 봇",
    preset: 7,
    role: "미입금 내역을 찾아 메일로 안내해요.",
    model: "자동",
    hostId: "host-local",
    schedule: "평일 10:00",
    status: "running",
    tone: "정중하고 짧은 문장으로 미입금 금액과 마감일만 분명하게 안내해요.",
    lastReply: "오늘 입금 확인 3건을 마쳤고 미확인 2건은 초안으로 보관했어요.",
  },
  {
    id: "bot-fridge",
    name: "냉장고 봇",
    preset: 12,
    role: "유통기한이 가까운 재료를 아침마다 알려줘요.",
    model: "로컬",
    hostId: "host-local",
    schedule: "매일 09:00",
    status: "running",
    tone: "가볍고 친근한 말투로 먼저 써야 할 재료 3가지만 추려 말해요.",
    lastReply: "우유(내일 만료)와 두부(모레 만료)를 먼저 쓰는 것이 좋아요.",
  },
  {
    id: "bot-transcribe",
    name: "받아적기 봇",
    preset: 2,
    role: "음성 메모를 글로 옮기고 핵심 할 일을 뽑아요.",
    model: "자동",
    hostId: "host-office",
    schedule: "수동 실행",
    status: "running",
    tone: "군더더기 없이 시간순으로 정리하고 결정 사항을 따로 표시해요.",
    lastReply: "회의 녹음 18분을 받아 적어 할 일 4건을 정리했어요.",
  },
];
const lv = [
  { id: "host-local", kind: "로컬 Mac", name: "이 Mac", address: "localhost" },
  {
    id: "host-office",
    kind: "Linux 서버",
    name: "사무실 서버",
    address: "office.example.invalid",
  },
];
const Ap = [
  {
    id: "tpl-deposit",
    name: "입금 확인 봇",
    preset: 7,
    role: "못 받은 돈을 찾아 메일로 안내해요.",
    hostKind: "로컬 Mac",
    schedule: "평일 10:00",
  },
  {
    id: "tpl-sensor",
    name: "온도 지킴이",
    preset: 12,
    role: "센서 값을 보고 이상하면 바로 알려줘요.",
    hostKind: "Linux 서버",
    schedule: "15분마다",
  },
  {
    id: "tpl-transcribe",
    name: "받아적기 봇",
    preset: 2,
    role: "음성 파일을 글로 옮기고 요약해요.",
    hostKind: "로컬 Mac",
    schedule: "수동 실행",
  },
  {
    id: "tpl-inventory",
    name: "재고 알림 봇",
    preset: 12,
    role: "매일 아침 모자란 물건을 정리해요.",
    hostKind: "로컬 Mac",
    schedule: "매일 08:30",
  },
  {
    id: "tpl-report",
    name: "주간 보고 봇",
    preset: 1,
    role: "한 주 기록을 모아 짧은 보고서를 써요.",
    hostKind: "클라우드 작업 공간",
    schedule: "금요일 17:00",
  },
  {
    id: "tpl-mail",
    name: "메일 분류 봇",
    preset: 9,
    role: "중요한 답장 메일만 따로 추려 보여줘요.",
    hostKind: "로컬 Mac",
    schedule: "매시간",
  },
];
const Dp = [
  {
    id: "local-1",
    name: "주간 정리 봇",
    path: "~/NaraBots/weekly-summary",
    files: 4,
    summary: "BOT.md 및 예약 예시 1개",
  },
  {
    id: "local-2",
    name: "가게 재고 봇",
    path: "~/NaraBots/store-inventory",
    files: 3,
    summary: "BOT.md 및 안내 스크립트 1개",
  },
];
const iv = {
  "bot-deposit": [
    {
      id: "run-seed-1",
      prompt: "어제까지 들어온 입금 내역을 요약해 줘.",
      response: "입금 12건이 확인됐고 2건은 거래처명 확인이 필요해요.",
      stage: "완료",
      time: "오전 10:02",
      saved: !0,
    },
  ],
  "bot-fridge": [
    {
      id: "run-seed-2",
      prompt: "이번 주에 먼저 먹어야 할 재료가 뭐야?",
      response: "우유, 두부, 시금치 순서로 먼저 사용하는 것을 권해요.",
      stage: "완료",
      time: "오전 9:01",
      saved: !0,
    },
  ],
  "bot-transcribe": [
    {
      id: "run-seed-3",
      prompt: "방금 회의 녹음에서 결정된 것만 뽑아 줘.",
      response: "결정 사항 3건과 다음 주 확인 항목 2건을 정리했어요.",
      stage: "완료",
      time: "오후 1:15",
      saved: !0,
    },
  ],
};
const LC = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
const HC = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
function RD() {
  try {
    const l = window.localStorage.getItem(OC);
    if (!l) return null;
    const i = JSON.parse(l);
    return Array.isArray(i) ? i : null;
  } catch {
    return null;
  }
}
function ZD(l) {
  try {
    return (window.localStorage.setItem(OC, JSON.stringify(l)), !0);
  } catch {
    return !1;
  }
}
function ED() {
  const l = new Date(),
    i = l.getHours(),
    r = String(l.getMinutes()).padStart(2, "0");
  return `${i < 12 ? "오전" : "오후"} ${i % 12 || 12}:${r}`;
}
function Iu({ preset: l = 0, size: i = 32 }) {
  return NaraBots.renderFace(React.createElement, {
    preset: l,
    size: i,
    seed: true,
    display: "inline-block",
    imgCover: true,
  });
}
function PD(l) {
  const i = Number(l);
  return i === 76
    ? { mode: "runtime", platform: "mac", runtimeTab: "chat", wallState: "hidden" }
    : i === 77
      ? { mode: "runtime", platform: "web", runtimeTab: "chat", wallState: "hidden" }
      : i === 78
        ? { mode: "runtime", platform: "ios", runtimeTab: "chat", wallState: "open" }
        : i === 79
          ? { mode: "runtime", platform: "android", runtimeTab: "chat", wallState: "hidden" }
          : i === 600
            ? { mode: "catalog", view: "botsHome" }
            : i === 601
              ? { mode: "catalog", view: "createBot", hostDrawerOpen: !1 }
              : i === 602
                ? { mode: "catalog", view: "botsHome" }
                : i === 603
                  ? { mode: "catalog", view: "picker", pickerTab: "templates" }
                  : i === 604
                    ? { mode: "catalog", view: "picker", pickerTab: "templates" }
                    : i === 605
                      ? {
                          mode: "catalog",
                          view: "picker",
                          pickerTab: "my_bots",
                          pickerSelectedBotId: "bot-deposit",
                        }
                      : i === 606
                        ? {
                            mode: "catalog",
                            view: "picker",
                            pickerTab: "my_bots",
                            pickerSelectedBotId: "bot-deposit",
                          }
                        : i === 608
                          ? {
                              mode: "catalog",
                              view: "picker",
                              pickerTab: "templates",
                              importOpen: !1,
                              importTab: "link",
                            }
                          : i === 609
                            ? {
                                mode: "catalog",
                                view: "picker",
                                pickerTab: "templates",
                                importOpen: !0,
                                importTab: "link",
                              }
                            : i === 610
                              ? {
                                  mode: "catalog",
                                  view: "picker",
                                  pickerTab: "templates",
                                  importOpen: !0,
                                  importTab: "bundle",
                                }
                              : i === 611
                                ? {
                                    mode: "catalog",
                                    view: "picker",
                                    pickerTab: "templates",
                                    importOpen: !0,
                                    importTab: "local",
                                    localEmptyScenario: !0,
                                  }
                                : i === 612
                                  ? {
                                      mode: "catalog",
                                      view: "picker",
                                      pickerTab: "templates",
                                      importOpen: !0,
                                      importTab: "link",
                                      importPreview: {
                                        name: "가게 주문 안내 봇",
                                        sourceLabel: "https://bots.example.invalid/order-helper.md",
                                        permissions: "먼저 묻기",
                                        scripts: "없음",
                                        risk: "위험한 것 없음",
                                        blocked: !1,
                                        filesCount: 0,
                                      },
                                    }
                                  : i === 613
                                    ? {
                                        mode: "catalog",
                                        view: "installConfirm",
                                        verifyDetailsOpen: !0,
                                        hashExpanded: !1,
                                        pendingInstall: {
                                          name: "가게 주문 안내 봇",
                                          sourceLabel:
                                            "https://bots.example.invalid/order-helper.md",
                                          permissions: "먼저 묻기",
                                          packageHash: LC,
                                          manifestHash: HC,
                                        },
                                      }
                                    : { mode: "catalog", view: "botsHome" };
}
const Mr = { display: "grid", gap: 12, minWidth: 0, maxWidth: "100%", overflowWrap: "anywhere" };
const _i = {
  display: "grid",
  gap: 10,
  padding: 14,
  borderRadius: 12,
  background: "var(--card)",
  border: "1px solid var(--line)",
  minWidth: 0,
};
const Fi = {
  display: "grid",
  gap: 8,
  padding: 10,
  borderRadius: 10,
  background: "var(--s1)",
  border: "1px solid var(--line)",
  minWidth: 0,
};
const pi = { display: "flex", flexWrap: "wrap", alignItems: "center", gap: 8, minWidth: 0 };
const sn = {
  display: "flex",
  flexWrap: "wrap",
  alignItems: "center",
  justifyContent: "space-between",
  gap: 8,
  minWidth: 0,
};
const ea = { display: "grid", gap: 5, fontSize: 13, color: "var(--fg2)", minWidth: 0 };
const Ea = {
  width: "100%",
  padding: "9px 11px",
  borderRadius: 9,
  border: "1px solid var(--line)",
  background: "var(--s1)",
  color: "var(--fg)",
  fontSize: 14,
  minWidth: 0,
};
const mi = {
  border: "1px solid var(--line)",
  background: "var(--s1)",
  color: "var(--fg2)",
  minHeight: 34,
  padding: "0 12px",
  borderRadius: 9,
  fontSize: 13,
};
const av = (l = "default") => ({
  display: "inline-flex",
  alignItems: "center",
  gap: 4,
  padding: "2px 8px",
  borderRadius: 999,
  fontSize: 12,
  border: "1px solid var(--line)",
  background: l === "warn" ? "var(--ambs)" : "var(--s2)",
  color:
    l === "warn"
      ? "var(--amb)"
      : l === "ok"
        ? "var(--green)"
        : l === "err"
          ? "var(--red)"
          : "var(--fg2)",
  whiteSpace: "nowrap",
});
const Tp = {
  display: "grid",
  gridTemplateColumns: "repeat(auto-fit, minmax(min(100%, 220px), 1fr))",
  gap: 10,
  minWidth: 0,
};
function ta(l) {
  return {
    ...mi,
    background: l ? "var(--s3)" : "var(--s1)",
    color: l ? "var(--fg)" : "var(--fg2)",
    fontWeight: l ? 600 : 400,
    borderColor: l ? "var(--edge)" : "var(--line)",
  };
}
function BD({ line: l }) {
  const i = Number(l),
    r = React.useMemo(() => PD(i), [i]),
    c = r.platform === "ios" || r.platform === "android",
    [u, d] = React.useState(Mp),
    [h, x] = React.useState(lv),
    [j, p] = React.useState(Mp[0].id),
    [y, g] = React.useState(() => {
      if (r.platform === "web") {
        const ke = RD();
        if (ke && ke.length > 0) return { ...iv, "bot-deposit": ke };
      }
      return iv;
    }),
    [S, v] = React.useState(r.runtimeTab || "chat"),
    [k, A] = React.useState(""),
    [z, w] = React.useState(""),
    [N, T] = React.useState(null),
    [D, Z] = React.useState(!1),
    [H, U] = React.useState(!1),
    [W, q] = React.useState(""),
    [oe, J] = React.useState(12),
    [se, X] = React.useState(4),
    [F, de] = React.useState(r.wallState || "hidden"),
    [B, Y] = React.useState(""),
    [Q, ee] = React.useState("휴일에는 재촉 메일을 보내지 않기"),
    [ce, O] = React.useState("휴일에는 재촉 메일을 보내지 않기"),
    [ne, ie] = React.useState(3),
    [E, L] = React.useState(3),
    [re, pe] = React.useState(null),
    [Be, Ke] = React.useState(!1),
    [Xe, Ge] = React.useState(""),
    [De, Re] = React.useState(r.view || "botsHome"),
    [Le, bt] = React.useState(!1),
    [Pe, jt] = React.useState(""),
    [He, Ee] = React.useState(!1),
    [lt, Me] = React.useState(r.pickerTab || "templates"),
    [tt, it] = React.useState(r.pickerSelectedBotId || Mp[0].id),
    [ft, At] = React.useState(""),
    [Dt, Mt] = React.useState({ name: "", role: "", hostId: lv[0].id, preset: 5 }),
    [ze, st] = React.useState(""),
    [gt, le] = React.useState(!!r.hostDrawerOpen),
    [me, et] = React.useState({ kind: "원격 Mac", name: "", address: "" }),
    [at, It] = React.useState(""),
    [pt, St] = React.useState(!!r.importOpen),
    [Et, Ze] = React.useState(r.importTab || "link"),
    [Ie, Ce] = React.useState(""),
    [Je, be] = React.useState(""),
    [kt, ye] = React.useState(null),
    [ot, dt] = React.useState(""),
    [ct, Jt] = React.useState(""),
    [cs, Bs] = React.useState(!!r.localEmptyScenario),
    [Ds, Vs] = React.useState(Dp[0].id),
    [ts, Os] = React.useState(!1),
    [yn, Ys] = React.useState(""),
    [Ft, _t] = React.useState(r.importPreview || null),
    [es, zs] = React.useState(!1),
    [fs, wn] = React.useState(!1),
    [Ks, ys] = React.useState(!1),
    [Ls, jn] = React.useState(""),
    [Qt, Ue] = React.useState(r.pendingInstall || null),
    [ht, Gt] = React.useState(r.verifyDetailsOpen !== void 0 ? r.verifyDetailsOpen : !0),
    [Ot, vs] = React.useState(!!r.hashExpanded),
    [Mn, _s] = React.useState(""),
    xs = React.useRef([]);
  React.useEffect(
    () => () => {
      xs.current.forEach((ke) => window.clearTimeout(ke)), (xs.current = []);
    },
    [],
  ),
    React.useEffect(() => {
      if (
        r.mode !== "runtime" ||
        r.platform !== "ios" ||
        (u.find((Pt) => Pt.id === j) || u[0]).status !== "running"
      )
        return;
      const rt = window.setInterval(() => {
        J((Pt) => Pt + 1), X((Pt) => Pt + 1);
      }, 1e3);
      return () => window.clearInterval(rt);
    }, [r.mode, r.platform, u, j]);
  const Yt = u.find((ke) => ke.id === j) || u[0],
    en = y[Yt.id] || [],
    Rs = u.find((ke) => ke.id === tt) || u[0] || null,
    nn = (ke) => {
      var rt;
      return ((rt = h.find((Pt) => Pt.id === ke)) == null ? void 0 : rt.name) || "이 Mac";
    };
  function tn(ke, rt) {
    const Pt = window.setTimeout(ke, rt);
    xs.current.push(Pt);
  }
  function Ws(ke) {
    d((rt) =>
      rt.map((Pt) =>
        Pt.id === ke ? { ...Pt, status: Pt.status === "running" ? "paused" : "running" } : Pt,
      ),
    );
  }
  function ln() {
    const ke = k.trim();
    if (!ke) {
      w("보낼 내용을 입력해 주세요.");
      return;
    }
    if (Yt.status === "paused") {
      w("일시정지된 봇이에요. 봇 설정에서 다시 시작한 뒤 보내 주세요.");
      return;
    }
    w(""), U(!1);
    const rt = `run-${Date.now()}`;
    T({
      id: rt,
      botId: Yt.id,
      prompt: ke,
      stage: "단계: 의도 확인 → 내역 조회",
      streamingText: `${Yt.name}이(가) 요청을 살피고 있어요…`,
    }),
      A(""),
      tn(() => {
        T((Pt) =>
          Pt && Pt.id === rt
            ? {
                ...Pt,
                stage: "단계: 내역 조회 → 답변 정리",
                streamingText: `"${ke}" 기준으로 최근 기록을 대조해 답변을 쓰고 있어요.`,
              }
            : Pt,
        );
      }, 180),
      tn(() => {
        const Pt = {
          id: rt,
          prompt: ke,
          response: `"${ke}" 확인을 마쳤어요. 현재 상태는 정상이며 요약 2건을 기록에 남겼어요.`,
          stage: "완료",
          time: ED(),
          saved: !0,
        };
        g((sl) => {
          const Bl = [Pt, ...(sl[Yt.id] || [])];
          if (r.platform === "web" && Yt.id === "bot-deposit") {
            const Cn = ZD(Bl);
            q(
              Cn
                ? "브라우저 저장소에 영구 저장했어요 (새로고침 후 유지)."
                : "임시 메모리에 저장했어요.",
            );
          }
          return { ...sl, [Yt.id]: Bl };
        }),
          T((sl) => (sl && sl.id === rt ? null : sl));
      }, 420);
  }
  function je() {
    if (H) {
      U(!1);
      return;
    }
    U(!0), A("오늘 미입금 건만 짧게 알려 줘"), w("");
  }
  function ge() {
    if (Be) return;
    const ke = ce.trim();
    if (!ke) {
      Ge("기억 내용을 입력해 주세요.");
      return;
    }
    if (E !== ne) {
      pe({
        latestText: Q,
        pinned: "고정됨",
        priority: "높음",
        scope: "이 봇만",
        expiry: "없음",
        rev: ne,
      }),
        Ge("다른 곳에서 기억이 먼저 바뀌었어요. 최신 내용을 확인해 주세요.");
      return;
    }
    const rt = ne + 1;
    ee(ke), ie(rt), L(rt), pe(null), Ge(`기억을 저장했어요 (버전 r${rt}).`);
  }
  function zt() {
    const ke = ce.trim();
    if (!ke || Be) return;
    const rt = ne + 1;
    ee(ke), ie(rt), L(rt), pe(null), Ge(`최신 내용을 확인한 뒤 덮어썼어요 (버전 r${rt}).`);
  }
  function Cs() {
    Ke(!1),
      ee("주말과 공휴일에는 재촉 메일을 다음 영업일로 미루기"),
      ie((ke) => ke + 1),
      pe(null),
      Ge("다른 기기에서 기억이 먼저 수정된 상태로 전환했어요.");
  }
  function js() {
    Ke(!0), pe(null), Ge("");
  }
  function an() {
    jt(""),
      bt(!0),
      tn(() => {
        if ((bt(!1), He)) {
          jt("템플릿 목록을 불러오지 못했어요. 연결 상태를 확인한 뒤 다시 시도해 주세요.");
          return;
        }
        Me("templates"), Re("picker");
      }, 150);
  }
  function Rt() {
    var ke;
    Mt({
      name: "",
      role: "",
      hostId: ((ke = h[0]) == null ? void 0 : ke.id) || "host-local",
      preset: 5,
    }),
      st(""),
      It(""),
      Re("createBot");
  }
  function Hs() {
    const ke = me.name.trim();
    if (!ke) return;
    const rt = `host-${Date.now()}`,
      Pt = {
        id: rt,
        kind: me.kind,
        name: ke,
        address: me.address.trim() || `${ke}.example.invalid`,
      };
    x((sl) => [...sl, Pt]),
      Mt((sl) => ({ ...sl, hostId: rt })),
      et({ kind: me.kind, name: "", address: "" }),
      le(!1),
      It(`호스트 등록을 요청했어요: ${Pt.name} (${Pt.kind})`);
  }
  function ps() {
    const ke = Dt.name.trim();
    if (!ke) {
      st("봇 이름을 입력해 주세요.");
      return;
    }
    const rt = {
      id: `bot-${Date.now()}`,
      name: ke,
      preset: Dt.preset,
      role: Dt.role.trim() || "사용자가 정한 작업을 도와줘요.",
      model: "자동",
      hostId: Dt.hostId,
      schedule: "수동 실행",
      status: "running",
      tone: "짧고 분명하게 핵심만 답해요.",
      lastReply: "새 봇이 준비됐어요.",
    };
    d((Pt) => [...Pt, rt]),
      g((Pt) => ({ ...Pt, [rt.id]: [] })),
      p(rt.id),
      At(`${rt.name}을(를) 만들었어요.`),
      Re("botsHome");
  }
  function Rn() {
    Rs && (p(Rs.id), At(`${Rs.name} 상세 화면을 열었어요.`), Re("botsHome"));
  }
  function cl() {
    Rs &&
      (Mt({ name: `${Rs.name} 사본`, role: Rs.role, hostId: Rs.hostId, preset: Rs.preset }),
      st(""),
      It(""),
      Re("createBot"));
  }
  function An() {
    if ((Ys(""), jn(""), Et === "link")) {
      const rt = Ie.trim();
      if (!rt) return;
      Os(!0),
        tn(() => {
          if ((Os(!1), !/^https:\/\/[^\s/]+\.[^\s]+/.test(rt) || rt.includes("fail"))) {
            _t(null),
              Ys("주소를 불러오지 못했어요. https:// 로 시작하는 안전한 주소를 입력해 주세요.");
            return;
          }
          _t({
            name: "링크에서 가져온 봇",
            sourceLabel: Je.trim() ? `${rt} (해시 지정)` : rt,
            permissions: "먼저 묻기",
            scripts: "없음",
            risk: "위험한 것 없음",
            blocked: !1,
            filesCount: es ? 2 : 0,
          });
        }, 150);
      return;
    }
    if (Et === "bundle") {
      if (!ct.trim() && !kt) return;
      Os(!0),
        tn(() => {
          Os(!1),
            _t({
              name: ot.trim() || (kt == null ? void 0 : kt.name) || "붙여넣은 봇",
              sourceLabel: kt ? `파일: ${kt.name}` : "붙여넣은 BOT.md 내용",
              permissions: "먼저 묻기",
              scripts: "없음",
              risk: "위험한 것 없음",
              blocked: !1,
              filesCount: kt ? 1 : 0,
            });
        }, 120);
      return;
    }
    const ke = Dp.find((rt) => rt.id === Ds);
    !ke ||
      cs ||
      _t({
        name: ke.name,
        sourceLabel: ke.path,
        permissions: "먼저 묻기",
        scripts: "없음",
        risk: "위험한 것 없음",
        blocked: !1,
        filesCount: ke.files,
      });
  }
  function tl() {
    if (!Ft || Ft.blocked || Ks) return;
    if ((Ys(""), !(es || Ft.filesCount > 0))) {
      Ue({
        name: Ft.name,
        sourceLabel: Ft.sourceLabel,
        permissions: Ft.permissions,
        packageHash: LC,
        manifestHash: HC,
      }),
        Gt(!0),
        vs(!1),
        _s(""),
        St(!1),
        Re("installConfirm");
      return;
    }
    ys(!0),
      tn(() => {
        if ((ys(!1), fs)) {
          Ys("파일 추가 요청에 실패했어요. 권한을 확인하고 다시 시도해 주세요.");
          return;
        }
        St(!1), _t(null), jn(`${Ft.name} 파일 추가를 요청했어요.`);
      }, 150);
  }
  function gi() {
    var rt;
    if (!Qt) return;
    const ke = {
      id: `bot-install-${Date.now()}`,
      name: Qt.name,
      preset: 10,
      role: "설치 확인 창에서 승인한 봇이에요.",
      model: "자동",
      hostId: ((rt = h[0]) == null ? void 0 : rt.id) || "host-local",
      schedule: "꺼짐",
      status: "paused",
      tone: "정확하고 간결하게 안내해요.",
      lastReply: "예약을 꺼 둔 채로 설치했어요.",
    };
    d((Pt) => [...Pt, ke]),
      g((Pt) => ({ ...Pt, [ke.id]: [] })),
      p(ke.id),
      _s(`${ke.name}을(를) 설치했어요. 예약은 꺼 둔 상태예요.`),
      Re("botsHome");
  }
  const Fs = !Ie.trim() || ts,
    Xl = (!ct.trim() && !kt) || ts;
  if (r.mode === "runtime") {
    const ke =
      r.platform === "mac"
        ? "Mac 데스크톱"
        : r.platform === "web"
          ? "웹"
          : r.platform === "ios"
            ? "iOS"
            : "Android";
    return e.jsxs("div", {
      style: Mr,
      "data-flow-mode": "runtime",
      "data-platform": r.platform,
      children: [
        e.jsxs("div", {
          style: _i,
          children: [
            e.jsxs("div", {
              style: sn,
              children: [
                e.jsxs("div", {
                  style: { display: "flex", alignItems: "center", gap: 10, minWidth: 0 },
                  children: [
                    e.jsx(Iu, { preset: Yt.preset, size: 40 }),
                    e.jsxs("div", {
                      style: { minWidth: 0 },
                      children: [
                        e.jsx("h3", { style: { overflowWrap: "anywhere" }, children: Yt.name }),
                        e.jsx("p", {
                          children: e.jsxs("small", { children: [ke, " · ", Yt.role] }),
                        }),
                      ],
                    }),
                  ],
                }),
                e.jsx("span", {
                  style: av(Yt.status === "running" ? "ok" : "warn"),
                  children: Yt.status === "running" ? "실행 중" : "일시정지됨",
                }),
              ],
            }),
            e.jsxs("div", {
              className: "bar",
              style: pi,
              role: "tablist",
              "aria-label": "봇 화면 탭",
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  role: "tab",
                  "aria-selected": S === "chat",
                  style: ta(S === "chat"),
                  onClick: () => v("chat"),
                  children: "대화",
                }),
                r.platform === "ios" &&
                  e.jsxs(e.Fragment, {
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        role: "tab",
                        "aria-selected": S === "memory",
                        style: ta(S === "memory"),
                        onClick: () => v("memory"),
                        children: "기억",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        role: "tab",
                        "aria-selected": S === "tone",
                        style: ta(S === "tone"),
                        onClick: () => v("tone"),
                        children: "말투",
                      }),
                    ],
                  }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  role: "tab",
                  "aria-selected": S === "settings",
                  style: ta(S === "settings"),
                  onClick: () => v("settings"),
                  children: "봇 설정",
                }),
              ],
            }),
          ],
        }),
        S === "chat" &&
          e.jsxs("div", {
            style: Mr,
            children: [
              r.platform === "ios" &&
                F === "open" &&
                e.jsxs("div", {
                  className: "unit",
                  style: _i,
                  "aria-label": "브라우저 로그인 필요 안내",
                  children: [
                    e.jsx("h3", { children: "브라우저 로그인이 필요해요" }),
                    e.jsx("p", {
                      children: e.jsx("small", {
                        children: "은행 포털 로그인이 만료되어 작업이 잠시 대기 중이에요.",
                      }),
                    }),
                    e.jsxs("div", {
                      className: "bar",
                      style: pi,
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          onClick: () => {
                            de("done"), Y("로그인 벽 작업을 완료로 끝냈어요.");
                          },
                          children: "완료로 처리",
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          style: mi,
                          onClick: () => de("postponed"),
                          children: "나중에",
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          style: { ...mi, color: "var(--red)" },
                          onClick: () => {
                            de("aborted"), Y("로그인 벽 작업을 취소로 끝냈어요.");
                          },
                          children: "취소로 끝내기",
                        }),
                      ],
                    }),
                  ],
                }),
              r.platform === "ios" &&
                F === "postponed" &&
                e.jsx("div", {
                  className: "unit",
                  style: Fi,
                  children: e.jsxs("div", {
                    style: sn,
                    children: [
                      e.jsx("small", { children: "브라우저 로그인 안내가 한 줄로 접혀 있어요." }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        style: mi,
                        onClick: () => de("open"),
                        children: "보류된 로그인 안내 다시 보기",
                      }),
                    ],
                  }),
                }),
              B &&
                e.jsx("div", {
                  className: "unit",
                  style: Fi,
                  role: "status",
                  children: e.jsxs("div", {
                    style: sn,
                    children: [
                      e.jsx("small", { children: B }),
                      r.platform === "ios" &&
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          style: mi,
                          onClick: () => {
                            de("open"), Y("");
                          },
                          children: "로그인 안내 다시 열기",
                        }),
                    ],
                  }),
                }),
              r.platform === "ios" &&
                Yt.status === "running" &&
                e.jsxs("div", {
                  className: "unit",
                  style: Fi,
                  "aria-label": "실행 상태 카드",
                  children: [
                    e.jsxs("div", {
                      className: "pair",
                      style: sn,
                      children: [
                        e.jsx("span", { children: "마지막 응답 확인" }),
                        e.jsxs("small", { children: ["정상 · ", se, "회"] }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "pair",
                      style: sn,
                      children: [
                        e.jsx("span", { children: "경과 시간" }),
                        e.jsxs("small", { children: [oe, "초"] }),
                      ],
                    }),
                  ],
                }),
              e.jsxs("div", {
                className: "unit",
                style: _i,
                "aria-label": "실행 기록",
                children: [
                  e.jsxs("div", {
                    style: sn,
                    children: [
                      e.jsx("h3", { children: "대화 및 실행 기록" }),
                      e.jsxs("small", { children: [en.length, "건"] }),
                    ],
                  }),
                  D &&
                    e.jsxs("div", {
                      style: Fi,
                      "aria-label": "진단 정보",
                      children: [
                        e.jsxs("div", {
                          className: "pair",
                          style: sn,
                          children: [
                            e.jsx("span", { children: "실행 호스트" }),
                            e.jsx("small", { children: nn(Yt.hostId) }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "pair",
                          style: sn,
                          children: [
                            e.jsx("span", { children: "모델" }),
                            e.jsx("small", { children: Yt.model }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "pair",
                          style: sn,
                          children: [
                            e.jsx("span", { children: "응답 상태" }),
                            e.jsx("small", {
                              children:
                                Yt.status === "running" ? "실행 중 (지연 84ms)" : "일시정지됨",
                            }),
                          ],
                        }),
                      ],
                    }),
                  N &&
                    e.jsxs("div", {
                      style: Fi,
                      role: "status",
                      "aria-live": "polite",
                      "aria-label": "진행 중인 응답",
                      children: [
                        e.jsxs("div", {
                          style: sn,
                          children: [
                            e.jsx("strong", { children: "작업 중" }),
                            e.jsx("small", { children: N.stage }),
                          ],
                        }),
                        e.jsx("p", { children: N.prompt }),
                        e.jsx("p", { children: e.jsx("small", { children: N.streamingText }) }),
                      ],
                    }),
                  en.map((rt) =>
                    e.jsxs(
                      "div",
                      {
                        style: Fi,
                        children: [
                          e.jsxs("div", {
                            style: sn,
                            children: [
                              e.jsx("strong", { children: rt.prompt }),
                              e.jsxs("small", { children: [rt.stage, " · ", rt.time] }),
                            ],
                          }),
                          e.jsx("p", { children: e.jsx("small", { children: rt.response }) }),
                        ],
                      },
                      rt.id,
                    ),
                  ),
                  W &&
                    e.jsx("p", {
                      role: "status",
                      children: e.jsx("small", { style: { color: "var(--green)" }, children: W }),
                    }),
                ],
              }),
              e.jsxs("div", {
                className: "unit",
                style: _i,
                "aria-label": "봇 대화 입력",
                children: [
                  e.jsxs(NaraControls.Label, {
                    style: ea,
                    children: [
                      "메시지 입력",
                      e.jsx(NaraControls.Multiline, {
                        rows: 2,
                        style: { ...Ea, resize: "vertical" },
                        placeholder: `${Yt.name}에게 맡길 일을 입력하세요`,
                        value: k,
                        onChange: (rt) => {
                          A(rt.target.value), z && w("");
                        },
                      }),
                    ],
                  }),
                  z &&
                    e.jsx("p", {
                      role: "alert",
                      style: { color: "var(--red)" },
                      children: e.jsx("small", { style: { color: "var(--red)" }, children: z }),
                    }),
                  e.jsxs("div", {
                    className: "bar",
                    style: pi,
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        disabled: !!N,
                        onClick: ln,
                        children: "전송",
                      }),
                      r.platform === "android" &&
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "aria-pressed": H,
                          style: ta(H),
                          onClick: je,
                          children: H ? "음성 입력 중…" : "음성 입력",
                        }),
                      r.platform === "mac" &&
                        e.jsxs(NaraControls.Button, {
                          type: "button",
                          "aria-pressed": D,
                          style: ta(D),
                          onClick: () => Z((rt) => !rt),
                          children: ["진단 ", D ? "끄기" : "보기"],
                        }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        style: mi,
                        onClick: () => v("settings"),
                        children: "봇 설정 열기",
                      }),
                    ],
                  }),
                  e.jsx("p", {
                    children: e.jsx("small", {
                      children:
                        "대화 화면에서는 멈출 수 없어요. 일시정지는 봇 설정에서 바꿀 수 있어요.",
                    }),
                  }),
                ],
              }),
            ],
          }),
        S === "memory" &&
          r.platform === "ios" &&
          e.jsxs("div", {
            className: "unit",
            style: _i,
            "aria-label": "활성 기억 편집",
            children: [
              e.jsxs("div", {
                style: sn,
                children: [
                  e.jsx("h3", { children: "활성 기억" }),
                  e.jsxs("small", { children: ["버전 r", ne] }),
                ],
              }),
              e.jsx("div", {
                style: Fi,
                children: e.jsxs("div", {
                  className: "pair",
                  style: sn,
                  children: [
                    e.jsx("span", { children: "현재 저장된 내용" }),
                    e.jsx("small", { children: Be ? "철회됨/만료됨" : Q }),
                  ],
                }),
              }),
              e.jsxs(NaraControls.Label, {
                style: ea,
                children: [
                  "활성 기억 내용",
                  e.jsx(NaraControls.Multiline, {
                    rows: 2,
                    style: { ...Ea, resize: "vertical" },
                    value: ce,
                    onChange: (rt) => O(rt.target.value),
                    disabled: Be,
                  }),
                ],
              }),
              re &&
                e.jsxs("div", {
                  style: Fi,
                  role: "status",
                  "aria-label": "기억 충돌 최신 정보",
                  children: [
                    e.jsx("strong", { children: "다른 곳에서 먼저 바뀐 최신 내용" }),
                    e.jsx("p", { children: e.jsx("small", { children: re.latestText }) }),
                    e.jsxs("div", {
                      className: "pair",
                      style: sn,
                      children: [
                        e.jsx("span", { children: "고정" }),
                        e.jsx("small", { children: re.pinned }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "pair",
                      style: sn,
                      children: [
                        e.jsx("span", { children: "우선순위" }),
                        e.jsx("small", { children: re.priority }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "pair",
                      style: sn,
                      children: [
                        e.jsx("span", { children: "범위" }),
                        e.jsx("small", { children: re.scope }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "pair",
                      style: sn,
                      children: [
                        e.jsx("span", { children: "만료" }),
                        e.jsx("small", { children: re.expiry }),
                      ],
                    }),
                    e.jsx("div", {
                      className: "bar",
                      style: pi,
                      children: e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: zt,
                        children: "최신 내용 확인 후 덮어쓰기",
                      }),
                    }),
                  ],
                }),
              Be &&
                e.jsx("p", {
                  role: "alert",
                  style: { color: "var(--red)" },
                  children: e.jsx("small", {
                    style: { color: "var(--red)" },
                    children: "다른 곳에서 철회되거나 만료된 기억이에요. 더 이상 저장할 수 없어요.",
                  }),
                }),
              Xe && e.jsx("p", { role: "status", children: e.jsx("small", { children: Xe }) }),
              e.jsxs("div", {
                className: "bar",
                style: pi,
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    disabled: Be,
                    onClick: ge,
                    children: "기억 저장",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    style: mi,
                    onClick: Cs,
                    children: "다른 기기 변경 반영",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    style: mi,
                    onClick: js,
                    children: "철회·만료 반영",
                  }),
                ],
              }),
            ],
          }),
        S === "tone" &&
          r.platform === "ios" &&
          e.jsxs("div", {
            className: "unit",
            style: _i,
            "aria-label": "말투 읽기 전용",
            children: [
              e.jsx("h3", { children: "말투" }),
              e.jsx("div", { style: Fi, children: e.jsx("p", { children: Yt.tone }) }),
              e.jsx("p", {
                role: "note",
                children: e.jsx("small", {
                  children:
                    "휴대폰에서는 말투를 볼 수만 있어요. 수정과 삭제는 Mac이나 웹에서 해 주세요.",
                }),
              }),
            ],
          }),
        S === "settings" &&
          e.jsxs("div", {
            className: "unit",
            style: _i,
            "aria-label": "봇 설정",
            children: [
              e.jsx("h3", { children: "봇 설정" }),
              e.jsxs("div", {
                className: "pair",
                style: sn,
                children: [
                  e.jsx("span", { children: "현재 상태" }),
                  e.jsx("small", { children: Yt.status === "running" ? "실행 중" : "일시정지됨" }),
                ],
              }),
              e.jsxs("div", {
                className: "pair",
                style: sn,
                children: [
                  e.jsx("span", { children: "실행 호스트" }),
                  e.jsx("small", { children: nn(Yt.hostId) }),
                ],
              }),
              e.jsxs("div", {
                className: "pair",
                style: sn,
                children: [
                  e.jsx("span", { children: "예약" }),
                  e.jsx("small", { children: Yt.schedule }),
                ],
              }),
              e.jsxs("div", {
                className: "bar",
                style: pi,
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    onClick: () => Ws(Yt.id),
                    children: Yt.status === "running" ? "봇 일시정지" : "봇 다시 시작",
                  }),
                  e.jsxs(NaraControls.Button, {
                    type: "button",
                    "aria-pressed": D,
                    style: ta(D),
                    onClick: () => Z((rt) => !rt),
                    children: ["진단 ", D ? "끄기" : "보기"],
                  }),
                ],
              }),
              D &&
                e.jsxs("div", {
                  style: Fi,
                  "aria-label": "설정 진단 상세",
                  children: [
                    e.jsxs("div", {
                      className: "pair",
                      style: sn,
                      children: [
                        e.jsx("span", { children: "연결 상태" }),
                        e.jsx("small", { children: "정상" }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "pair",
                      style: sn,
                      children: [
                        e.jsx("span", { children: "최근 응답" }),
                        e.jsx("small", { children: Yt.lastReply }),
                      ],
                    }),
                  ],
                }),
              e.jsx("p", {
                children: e.jsxs("small", {
                  children: [
                    "봇 일시정지와 재개는 이 설정 화면에서만 할 수 있어요.",
                    c ? " 휴대폰에서는 새 봇을 만들 수 없어요." : "",
                  ],
                }),
              }),
            ],
          }),
      ],
    });
  }
  return e.jsxs("div", {
    style: Mr,
    "data-flow-mode": "catalog",
    "data-view": De,
    children: [
      De === "botsHome" &&
        e.jsxs("div", {
          style: Mr,
          children: [
            e.jsxs("div", {
              className: "unit",
              style: _i,
              children: [
                e.jsxs("div", {
                  style: sn,
                  children: [
                    e.jsxs("div", {
                      children: [
                        e.jsx("h3", { children: "내 봇" }),
                        e.jsx("p", {
                          children: e.jsx("small", {
                            children: "실행 중인 봇을 열거나 새 봇을 만들 수 있어요.",
                          }),
                        }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "bar",
                      style: pi,
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          onClick: Rt,
                          children: "새 봇 추가",
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          style: mi,
                          disabled: Le,
                          onClick: an,
                          children: Le ? "불러오는 중…" : `${Ap.length}개 템플릿 갤러리`,
                        }),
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
                    color: "var(--fg3)",
                  },
                  children: [
                    e.jsx(NaraControls.Input, {
                      type: "checkbox",
                      checked: He,
                      onChange: (ke) => Ee(ke.target.checked),
                    }),
                    "오프라인 상태 보기",
                  ],
                }),
                Pe &&
                  e.jsx("p", {
                    role: "alert",
                    style: { color: "var(--red)" },
                    children: e.jsx("small", { style: { color: "var(--red)" }, children: Pe }),
                  }),
                (ft || Mn) &&
                  e.jsx("p", {
                    role: "status",
                    children: e.jsx("small", {
                      style: { color: "var(--green)" },
                      children: Mn || ft,
                    }),
                  }),
              ],
            }),
            e.jsx("div", {
              style: Tp,
              children: u.map((ke) => {
                const rt = ke.id === Yt.id;
                return e.jsxs(
                  "div",
                  {
                    className: "unit",
                    style: { ..._i, borderColor: rt ? "var(--edge)" : "var(--line)" },
                    children: [
                      e.jsxs("div", {
                        style: { display: "flex", alignItems: "center", gap: 10 },
                        children: [
                          e.jsx(Iu, { preset: ke.preset, size: 34 }),
                          e.jsxs("div", {
                            style: { minWidth: 0 },
                            children: [
                              e.jsx("strong", { children: ke.name }),
                              e.jsx("p", {
                                children: e.jsxs("small", {
                                  children: [nn(ke.hostId), " · ", ke.schedule],
                                }),
                              }),
                            ],
                          }),
                        ],
                      }),
                      e.jsx("p", { children: e.jsx("small", { children: ke.role }) }),
                      e.jsxs("div", {
                        className: "pair",
                        style: sn,
                        children: [
                          e.jsx("span", {
                            style: av(ke.status === "running" ? "ok" : "warn"),
                            children: ke.status === "running" ? "실행 중" : "일시정지됨",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            style: mi,
                            onClick: () => {
                              p(ke.id), At(`${ke.name}을(를) 선택했어요.`);
                            },
                            children: rt ? "선택됨" : "열기",
                          }),
                        ],
                      }),
                    ],
                  },
                  ke.id,
                );
              }),
            }),
          ],
        }),
      De === "createBot" &&
        e.jsxs(NaraControls.DialogPanel, {
          className: "unit",
          style: _i,
          role: "dialog",
          "aria-label": "빈 봇 만들기 창",
          children: [
            e.jsxs("div", {
              style: sn,
              children: [
                e.jsx("h3", { children: "빈 봇 만들기" }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  style: mi,
                  onClick: () => Re("botsHome"),
                  children: "닫기",
                }),
              ],
            }),
            e.jsxs(NaraControls.Label, {
              style: ea,
              children: [
                "봇 이름",
                e.jsx(NaraControls.Input, {
                  type: "text",
                  style: Ea,
                  placeholder: "예: 아침 재고 알림 봇",
                  value: Dt.name,
                  onChange: (ke) => {
                    Mt((rt) => ({ ...rt, name: ke.target.value })), ze && st("");
                  },
                }),
              ],
            }),
            e.jsxs(NaraControls.Label, {
              style: ea,
              children: [
                "하는 일",
                e.jsx(NaraControls.Multiline, {
                  rows: 2,
                  style: { ...Ea, resize: "vertical" },
                  placeholder: "봇이 맡을 일을 짧게 적어 주세요",
                  value: Dt.role,
                  onChange: (ke) => Mt((rt) => ({ ...rt, role: ke.target.value })),
                }),
              ],
            }),
            e.jsxs("div", {
              style: Fi,
              children: [
                e.jsxs("div", {
                  style: sn,
                  children: [
                    e.jsxs(NaraControls.Label, {
                      style: { ...ea, flex: 1 },
                      children: [
                        "어디서 돌까요",
                        e.jsx(NaraControls.Select, {
                          style: Ea,
                          value: Dt.hostId,
                          onChange: (ke) => Mt((rt) => ({ ...rt, hostId: ke.target.value })),
                          children: h.map((ke) =>
                            e.jsxs(
                              NaraControls.Option,
                              { value: ke.id, children: [ke.name, " (", ke.kind, ")"] },
                              ke.id,
                            ),
                          ),
                        }),
                      ],
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "aria-expanded": gt,
                      style: { ...mi, alignSelf: "end" },
                      onClick: () => le((ke) => !ke),
                      children: "+ 호스트 추가",
                    }),
                  ],
                }),
                gt &&
                  e.jsxs("div", {
                    style: { ..._i, background: "var(--s2)" },
                    "aria-label": "호스트 추가 양식",
                    children: [
                      e.jsxs(NaraControls.Label, {
                        style: ea,
                        children: [
                          "호스트 종류",
                          e.jsxs(NaraControls.Select, {
                            style: Ea,
                            value: me.kind,
                            onChange: (ke) => et((rt) => ({ ...rt, kind: ke.target.value })),
                            children: [
                              e.jsx(NaraControls.Option, { value: "원격 Mac", children: "원격 Mac" }),
                              e.jsx(NaraControls.Option, { value: "Linux 서버", children: "Linux 서버" }),
                              e.jsx(NaraControls.Option, {
                                value: "클라우드 작업 공간",
                                children: "클라우드 작업 공간",
                              }),
                            ],
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        style: ea,
                        children: [
                          "호스트 이름",
                          e.jsx(NaraControls.Input, {
                            type: "text",
                            style: Ea,
                            placeholder: "예: 작업용 미니PC",
                            value: me.name,
                            onChange: (ke) => et((rt) => ({ ...rt, name: ke.target.value })),
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        style: ea,
                        children: [
                          "호스트 주소",
                          e.jsx(NaraControls.Input, {
                            type: "text",
                            style: Ea,
                            placeholder: "host.example.invalid",
                            value: me.address,
                            onChange: (ke) => et((rt) => ({ ...rt, address: ke.target.value })),
                          }),
                        ],
                      }),
                      e.jsx("div", {
                        className: "bar",
                        style: pi,
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          disabled: !me.name.trim(),
                          onClick: Hs,
                          children: "등록",
                        }),
                      }),
                    ],
                  }),
                at &&
                  e.jsx("p", {
                    role: "status",
                    children: e.jsx("small", { style: { color: "var(--green)" }, children: at }),
                  }),
              ],
            }),
            ze &&
              e.jsx("p", {
                role: "alert",
                style: { color: "var(--red)" },
                children: e.jsx("small", { style: { color: "var(--red)" }, children: ze }),
              }),
            e.jsxs("div", {
              className: "bar",
              style: pi,
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: ps,
                  children: "만들기",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  style: mi,
                  onClick: () => Re("botsHome"),
                  children: "취소",
                }),
              ],
            }),
          ],
        }),
      De === "picker" &&
        e.jsxs(NaraControls.DialogPanel, {
          className: "unit",
          style: _i,
          role: "dialog",
          "aria-label": "봇 고르기 창",
          children: [
            e.jsxs("div", {
              style: sn,
              children: [
                e.jsx("h3", { children: "봇 고르기" }),
                e.jsxs("div", {
                  className: "bar",
                  style: pi,
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      style: mi,
                      onClick: Rt,
                      children: "+ 빈 봇",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "aria-expanded": pt,
                      style: ta(pt),
                      onClick: () => {
                        St((ke) => {
                          const rt = !ke;
                          return (rt && Ze("link"), rt);
                        });
                      },
                      children: "링크에서",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      style: mi,
                      onClick: () => Re("botsHome"),
                      children: "닫기",
                    }),
                  ],
                }),
              ],
            }),
            Ls &&
              e.jsx("p", {
                role: "status",
                children: e.jsx("small", { style: { color: "var(--green)" }, children: Ls }),
              }),
            pt &&
              e.jsxs("div", {
                className: "unit",
                style: Fi,
                "aria-label": "봇 가져오기 패널",
                children: [
                  e.jsxs("div", {
                    style: sn,
                    children: [
                      e.jsx("h3", { children: "봇 가져오기" }),
                      e.jsxs("div", {
                        className: "bar",
                        style: pi,
                        role: "tablist",
                        "aria-label": "가져오기 방법",
                        children: [
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            role: "tab",
                            "aria-selected": Et === "link",
                            style: ta(Et === "link"),
                            onClick: () => {
                              Ze("link"), Ys("");
                            },
                            children: "링크",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            role: "tab",
                            "aria-selected": Et === "bundle",
                            style: ta(Et === "bundle"),
                            onClick: () => {
                              Ze("bundle"), Ys("");
                            },
                            children: "파일·붙여넣기",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            role: "tab",
                            "aria-selected": Et === "local",
                            style: ta(Et === "local"),
                            onClick: () => {
                              Ze("local"), Ys("");
                            },
                            children: "로컬 환경",
                          }),
                        ],
                      }),
                    ],
                  }),
                  Et === "link" &&
                    e.jsxs("div", {
                      style: Mr,
                      "aria-label": "링크로 가져오기 양식",
                      children: [
                        e.jsxs(NaraControls.Label, {
                          style: ea,
                          children: [
                            "가져올 주소",
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              style: Ea,
                              placeholder: "https://bots.example.invalid/helper.md",
                              value: Ie,
                              onChange: (ke) => {
                                Ce(ke.target.value), yn && Ys("");
                              },
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: ea,
                          children: [
                            "해시 (선택)",
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              style: Ea,
                              placeholder: "SHA-256 해시 값",
                              value: Je,
                              onChange: (ke) => be(ke.target.value),
                            }),
                          ],
                        }),
                        e.jsx("div", {
                          className: "bar",
                          style: pi,
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            disabled: Fs,
                            onClick: An,
                            children: ts ? "검사 중…" : "안전 미리보기",
                          }),
                        }),
                      ],
                    }),
                  Et === "bundle" &&
                    e.jsxs("div", {
                      style: Mr,
                      "aria-label": "파일·붙여넣기 양식",
                      children: [
                        e.jsxs(NaraControls.Label, {
                          style: ea,
                          children: [
                            "파일 선택",
                            e.jsx(NaraControls.Input, {
                              type: "file",
                              accept: ".zip,.md,.json,.txt",
                              style: Ea,
                              onChange: (ke) => {
                                var Pt;
                                const rt =
                                  ((Pt = ke.target.files) == null ? void 0 : Pt[0]) || null;
                                ye(rt), rt && !ot && dt(rt.name);
                              },
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: ea,
                          children: [
                            "파일 이름",
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              style: Ea,
                              placeholder: "예: my-bot.zip",
                              value: ot,
                              onChange: (ke) => dt(ke.target.value),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: ea,
                          children: [
                            "붙여넣기",
                            e.jsx(NaraControls.Multiline, {
                              rows: 3,
                              style: { ...Ea, resize: "vertical" },
                              placeholder: "BOT.md 내용을 붙여 넣어 주세요",
                              value: ct,
                              onChange: (ke) => Jt(ke.target.value),
                            }),
                          ],
                        }),
                        e.jsx("div", {
                          className: "bar",
                          style: pi,
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            disabled: Xl,
                            onClick: An,
                            children: ts ? "검사 중…" : "안전 미리보기",
                          }),
                        }),
                      ],
                    }),
                  Et === "local" &&
                    e.jsxs("div", {
                      style: Mr,
                      "aria-label": "로컬 환경 후보",
                      children: [
                        e.jsxs(NaraControls.Label, {
                          style: {
                            display: "inline-flex",
                            alignItems: "center",
                            gap: 6,
                            fontSize: 12,
                            color: "var(--fg3)",
                          },
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              checked: !cs,
                              onChange: (ke) => Bs(!ke.target.checked),
                            }),
                            "감지된 폴더 보기",
                          ],
                        }),
                        cs
                          ? e.jsx("div", {
                              style: { ..._i, background: "var(--card)" },
                              children: e.jsx("p", {
                                children: "감지된 로컬 봇 디렉터리가 없습니다.",
                              }),
                            })
                          : e.jsxs("div", {
                              style: Mr,
                              children: [
                                Dp.map((ke) =>
                                  e.jsxs(
                                    NaraControls.Button,
                                    {
                                      type: "button",
                                      "aria-pressed": Ds === ke.id,
                                      style: {
                                        ...ta(Ds === ke.id),
                                        display: "grid",
                                        gap: 2,
                                        padding: 10,
                                        textAlign: "left",
                                      },
                                      onClick: () => Vs(ke.id),
                                      children: [
                                        e.jsx("strong", { children: ke.name }),
                                        e.jsxs("small", { children: [ke.path, " · ", ke.summary] }),
                                      ],
                                    },
                                    ke.id,
                                  ),
                                ),
                                e.jsx("div", {
                                  className: "bar",
                                  style: pi,
                                  children: e.jsx(NaraControls.Button, {
                                    type: "button",
                                    className: "primary",
                                    onClick: An,
                                    children: "안전 미리보기",
                                  }),
                                }),
                              ],
                            }),
                      ],
                    }),
                  yn &&
                    e.jsx("p", {
                      role: "alert",
                      style: { color: "var(--red)" },
                      children: e.jsx("small", { style: { color: "var(--red)" }, children: yn }),
                    }),
                  Ft &&
                    e.jsxs("div", {
                      style: { ..._i, background: "var(--card)" },
                      "aria-label": "안전 요약",
                      children: [
                        e.jsx("h3", { children: "안전 요약" }),
                        e.jsxs("div", {
                          className: "pair",
                          style: sn,
                          children: [
                            e.jsx("span", { children: "가져올 봇" }),
                            e.jsx("small", { children: Ft.name }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "pair",
                          style: sn,
                          children: [
                            e.jsx("span", { children: "권한" }),
                            e.jsx("small", { children: Ft.permissions }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "pair",
                          style: sn,
                          children: [
                            e.jsx("span", { children: "스크립트" }),
                            e.jsx("small", { children: Ft.scripts }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "pair",
                          style: sn,
                          children: [
                            e.jsx("span", { children: "검사 결과" }),
                            e.jsx("small", { children: Ft.risk }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          style: pi,
                          children: [
                            e.jsxs(NaraControls.Label, {
                              style: {
                                display: "inline-flex",
                                alignItems: "center",
                                gap: 6,
                                fontSize: 12,
                                color: "var(--fg3)",
                              },
                              children: [
                                e.jsx(NaraControls.Input, {
                                  type: "checkbox",
                                  checked: es,
                                  onChange: (ke) => zs(ke.target.checked),
                                }),
                                "넘길 파일 포함",
                              ],
                            }),
                            e.jsxs(NaraControls.Label, {
                              style: {
                                display: "inline-flex",
                                alignItems: "center",
                                gap: 6,
                                fontSize: 12,
                                color: "var(--fg3)",
                              },
                              children: [
                                e.jsx(NaraControls.Input, {
                                  type: "checkbox",
                                  checked: fs,
                                  onChange: (ke) => wn(ke.target.checked),
                                }),
                                "권한 부족 상태",
                              ],
                            }),
                          ],
                        }),
                        e.jsx("div", {
                          className: "bar",
                          style: pi,
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            disabled: Ft.blocked || Ks,
                            onClick: tl,
                            children: Ks ? "추가 중…" : "승인",
                          }),
                        }),
                      ],
                    }),
                ],
              }),
            e.jsxs("div", {
              className: "bar",
              style: pi,
              role: "tablist",
              "aria-label": "봇 고르기 분류",
              children: [
                e.jsxs(NaraControls.Button, {
                  type: "button",
                  role: "tab",
                  "aria-selected": lt === "templates",
                  style: ta(lt === "templates"),
                  onClick: () => Me("templates"),
                  children: ["템플릿 (", Ap.length, ")"],
                }),
                e.jsxs(NaraControls.Button, {
                  type: "button",
                  role: "tab",
                  "aria-selected": lt === "my_bots",
                  style: ta(lt === "my_bots"),
                  onClick: () => Me("my_bots"),
                  children: ["내 봇 (", u.length, ")"],
                }),
              ],
            }),
            lt === "templates" &&
              e.jsx("div", {
                style: Tp,
                "aria-label": "템플릿 목록",
                children: Ap.map((ke) =>
                  e.jsxs(
                    "div",
                    {
                      style: Fi,
                      children: [
                        e.jsxs("div", {
                          style: { display: "flex", alignItems: "center", gap: 10 },
                          children: [
                            e.jsx(Iu, { preset: ke.preset, size: 32 }),
                            e.jsx("strong", { children: ke.name }),
                          ],
                        }),
                        e.jsx("p", { children: e.jsx("small", { children: ke.role }) }),
                        e.jsxs("div", {
                          className: "pair",
                          style: sn,
                          children: [
                            e.jsx("small", { children: ke.hostKind }),
                            e.jsx("small", { children: ke.schedule }),
                          ],
                        }),
                      ],
                    },
                    ke.id,
                  ),
                ),
              }),
            lt === "my_bots" &&
              e.jsxs("div", {
                style: Tp,
                "aria-label": "내 봇 목록",
                children: [
                  e.jsx("div", {
                    style: Mr,
                    children:
                      u.length === 0
                        ? e.jsx("p", {
                            children: e.jsx("small", { children: "아직 만든 내 봇이 없어요." }),
                          })
                        : u.map((ke) =>
                            e.jsxs(
                              NaraControls.Button,
                              {
                                type: "button",
                                "aria-pressed": tt === ke.id,
                                style: {
                                  ...ta(tt === ke.id),
                                  display: "flex",
                                  alignItems: "center",
                                  gap: 10,
                                  padding: 10,
                                  textAlign: "left",
                                },
                                onClick: () => it(ke.id),
                                children: [
                                  e.jsx(Iu, { preset: ke.preset, size: 28 }),
                                  e.jsxs("span", {
                                    children: [
                                      e.jsx("strong", { children: ke.name }),
                                      e.jsx("br", {}),
                                      e.jsx("small", { children: nn(ke.hostId) }),
                                    ],
                                  }),
                                ],
                              },
                              ke.id,
                            ),
                          ),
                  }),
                  Rs &&
                    e.jsxs("div", {
                      style: Fi,
                      "aria-label": "내 봇 상세",
                      children: [
                        e.jsxs("div", {
                          style: { display: "flex", alignItems: "center", gap: 10 },
                          children: [
                            e.jsx(Iu, { preset: Rs.preset, size: 36 }),
                            e.jsxs("div", {
                              children: [
                                e.jsx("strong", { children: Rs.name }),
                                e.jsx("p", {
                                  children: e.jsxs("small", {
                                    children: [Rs.schedule, " · ", nn(Rs.hostId)],
                                  }),
                                }),
                              ],
                            }),
                          ],
                        }),
                        e.jsx("p", { children: e.jsx("small", { children: Rs.role }) }),
                        e.jsxs("div", {
                          className: "bar",
                          style: pi,
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              onClick: Rn,
                              children: "열기",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              style: mi,
                              onClick: cl,
                              children: "복제해서 새로 만들기",
                            }),
                          ],
                        }),
                      ],
                    }),
                ],
              }),
          ],
        }),
      De === "installConfirm" &&
        Qt &&
        e.jsxs(NaraControls.DialogPanel, {
          className: "unit",
          style: _i,
          role: "dialog",
          "aria-label": "봇 설치 확인 창",
          children: [
            e.jsxs("div", {
              style: sn,
              children: [
                e.jsx("h3", { children: "봇 설치 확인" }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  style: mi,
                  onClick: () => Re("picker"),
                  children: "취소",
                }),
              ],
            }),
            e.jsxs("div", {
              style: Fi,
              children: [
                e.jsxs("div", {
                  className: "pair",
                  style: sn,
                  children: [
                    e.jsx("span", { children: "설치할 봇" }),
                    e.jsx("small", { children: Qt.name }),
                  ],
                }),
                e.jsxs("div", {
                  className: "pair",
                  style: sn,
                  children: [
                    e.jsx("span", { children: "요청하는 권한" }),
                    e.jsx("small", { children: Qt.permissions }),
                  ],
                }),
                e.jsxs("div", {
                  className: "pair",
                  style: sn,
                  children: [
                    e.jsx("span", { children: "안전 검사" }),
                    e.jsx("small", { children: "위험한 것 없음" }),
                  ],
                }),
                e.jsx("p", {
                  children: e.jsx("small", {
                    children: "예약은 꺼 둔 채로 넣어요. 비밀 값은 가져오지 않아요.",
                  }),
                }),
              ],
            }),
            e.jsxs("div", {
              style: Fi,
              children: [
                e.jsxs("div", {
                  style: sn,
                  children: [
                    e.jsx("strong", { children: "상세 검증 정보 보기" }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "aria-expanded": ht,
                      style: mi,
                      onClick: () => Gt((ke) => !ke),
                      children: ht ? "접기" : "펼치기",
                    }),
                  ],
                }),
                ht &&
                  e.jsxs("div", {
                    style: Mr,
                    children: [
                      e.jsxs("div", {
                        style: ea,
                        children: [
                          e.jsx("span", { children: "패키지 SHA-256" }),
                          e.jsx("code", {
                            "aria-label": "패키지 SHA-256 값",
                            style: {
                              display: "block",
                              padding: 6,
                              borderRadius: 6,
                              background: "var(--s2)",
                              fontSize: 12,
                              whiteSpace: Ot ? "normal" : "nowrap",
                              overflow: Ot ? "visible" : "hidden",
                              textOverflow: Ot ? "clip" : "ellipsis",
                              wordBreak: Ot ? "break-all" : "normal",
                            },
                            children: Qt.packageHash,
                          }),
                        ],
                      }),
                      e.jsxs("div", {
                        style: ea,
                        children: [
                          e.jsx("span", { children: "매니페스트 SHA-256" }),
                          e.jsx("code", {
                            "aria-label": "매니페스트 SHA-256 값",
                            style: {
                              display: "block",
                              padding: 6,
                              borderRadius: 6,
                              background: "var(--s2)",
                              fontSize: 12,
                              whiteSpace: Ot ? "normal" : "nowrap",
                              overflow: Ot ? "visible" : "hidden",
                              textOverflow: Ot ? "clip" : "ellipsis",
                              wordBreak: Ot ? "break-all" : "normal",
                            },
                            children: Qt.manifestHash,
                          }),
                        ],
                      }),
                      e.jsx("div", {
                        className: "bar",
                        style: pi,
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          "aria-expanded": Ot,
                          style: mi,
                          onClick: () => vs((ke) => !ke),
                          children: Ot ? "해시 접기" : "해시 전체 보기",
                        }),
                      }),
                    ],
                  }),
              ],
            }),
            e.jsxs("div", {
              className: "bar",
              style: pi,
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: gi,
                  children: "승인하고 넣기",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  style: mi,
                  onClick: () => Re("picker"),
                  children: "취소",
                }),
              ],
            }),
          ],
        }),
    ],
  });
}
const hd = ["Codex", "Claude", "Antigravity", "Grok Build"];
const ux = ["agentflow-desk", "nara-mobile", "studio-web"];
function OD({ line: l }) {
  const [i, r] = React.useState(0),
    [c, u] = React.useState(!1),
    [d, h] = React.useState(!1),
    [x, j] = React.useState("검색 응답 시간을 확인해 줘."),
    [p, y] = React.useState(!1),
    [g, S] = React.useState(""),
    [v, k] = React.useState(!1),
    [A, z] = React.useState(
      hd.map(() => ({ name: "업무", mobile: !1, status: "연결됨", saved: "", version: "확인 전" })),
    ),
    w = A[i],
    N = (Q) => z((ee) => ee.map((ce, O) => (O === i ? { ...ce, ...Q } : ce))),
    [T, D] = React.useState([229, 651].includes(l) ? "accounts" : "quota"),
    [Z, H] = React.useState(ux[0]),
    [U, W] = React.useState(""),
    [q, oe] = React.useState(""),
    [J, se] = React.useState(!1),
    Y = (Q) => {
      r(Q), h(!1), y(!1), oe(""), se(!1), W(""), S("");
    };
  return l === 254
    ? e.jsx(NaraAccountFlow.Switch,{showLimit:true})
    : l === 651 && T === "accounts"
      ? e.jsxs("div", {
          className: "unit",
          children: [
            e.jsx("h3", { children: "계정 알림" }),
            e.jsx(NaraControls.Button, { onClick: () => D("profile"), children: "전환됨 · 개인 → 업무" }),
          ],
        })
      : ["accounts", "profile", "cli"].includes(T)
        ? e.jsxs(e.Fragment, {
            children: [
              e.jsxs("div", {
                className: "bar",
                children: [
                  e.jsx(NaraControls.Button, {
                    "aria-pressed": T !== "cli",
                    onClick: () => D("profile"),
                    children: "계정",
                  }),
                  e.jsx(NaraControls.Button, {
                    "aria-pressed": T === "cli",
                    onClick: () => D("cli"),
                    children: "CLI 업데이트",
                  }),
                ],
              }),
              e.jsxs("div", {
                className: "unit",
                children: [
                  e.jsxs(NaraControls.Label, {
                    children: [
                      "프로바이더",
                      e.jsx(NaraControls.Select, {
                        value: i,
                        onChange: (Q) => Y(+Q.target.value),
                        children: hd.map((Q, ee) => e.jsx(NaraControls.Option, { value: ee, children: Q }, Q)),
                      }),
                    ],
                  }),
                  T === "cli"
                    ? e.jsxs(e.Fragment, {
                        children: [
                          e.jsxs("h3", { children: [hd[i], " · ", w.version] }),
                          e.jsx(NaraControls.Button, {
                            onClick: () =>
                              N({
                                version: [
                                  "새 버전 · 0.180.0 → 0.181.0",
                                  "최신 버전 · 2.1.358",
                                  "조회 미지원",
                                  "직접 관리",
                                ][i],
                              }),
                            children: "업데이트 확인",
                          }),
                        ],
                      })
                    : e.jsxs(e.Fragment, {
                        children: [
                          e.jsxs(NaraControls.Label, {
                            children: [
                              "프로젝트",
                              e.jsx(NaraControls.Select, {
                                onChange: (Q) => H(Q.target.value),
                                value: Z,
                                children: ux.map((Q) => e.jsx(NaraControls.Option, { children: Q }, Q)),
                              }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("b", { children: "개인" }),
                              e.jsx("small", { children: w[Z] ? "연결됨" : "기본 계정" }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("b", { children: w.name }),
                              e.jsx("small", {
                                children: w.status === "연결됨" && w[Z] ? "기본 계정" : w.status,
                              }),
                            ],
                          }),
                          w.status === "연결됨"
                            ? e.jsxs(e.Fragment, {
                                children: [
                                  e.jsxs("div", {
                                    className: "bar",
                                    children: [
                                      e.jsx(NaraControls.Button, {
                                        onClick: () => N({ [Z]: !0 }),
                                        children: "기본 계정 지정",
                                      }),
                                      e.jsx(NaraControls.Button, {
                                        onClick: () => W(w.name),
                                        children: "별칭 변경",
                                      }),
                                      e.jsx(NaraControls.Button, {
                                        onClick: () => se(!J),
                                        children: J ? "진단 접기" : "연결 점검",
                                      }),
                                    ],
                                  }),
                                  J &&
                                    e.jsx("p", {
                                      children: "로그인 유효 · MacBook Pro · 응답 86 ms",
                                    }),
                                  U !== "" &&
                                    e.jsxs(e.Fragment, {
                                      children: [
                                        e.jsxs(NaraControls.Label, {
                                          children: [
                                            "새 별칭",
                                            e.jsx(NaraControls.Input, {
                                              value: U,
                                              maxLength: 32,
                                              onChange: (Q) => W(Q.target.value || " "),
                                            }),
                                          ],
                                        }),
                                        e.jsx(NaraControls.Button, {
                                          disabled: !U.trim() || U.trim() === "개인",
                                          onClick: () => {
                                            N({ name: U.trim() }), W("");
                                          },
                                          children: "별칭 저장",
                                        }),
                                      ],
                                    }),
                                  e.jsxs(NaraControls.Label, {
                                    className: "bar",
                                    children: [
                                      e.jsx(NaraControls.Input, {
                                        type: "checkbox",
                                        checked: w.mobile,
                                        onChange: (Q) => N({ mobile: Q.target.checked }),
                                      }),
                                      "모바일 전환 허용",
                                    ],
                                  }),
                                  e.jsx("div", {
                                    className: "bar",
                                    children: ["로그아웃", "연결 해제"].map((Q) =>
                                      e.jsx(NaraControls.Button, { onClick: () => oe(Q), children: Q }, Q),
                                    ),
                                  }),
                                  q &&
                                    e.jsxs(e.Fragment, {
                                      children: [
                                        e.jsxs("p", {
                                          children: [
                                            w.name,
                                            " 계정을 계속 사용하려면 다시 로그인해야 해요.",
                                          ],
                                        }),
                                        e.jsxs("div", {
                                          className: "bar",
                                          children: [
                                            e.jsx(NaraControls.Button, {
                                              onClick: () => oe(""),
                                              children: "취소",
                                            }),
                                            e.jsxs(NaraControls.Button, {
                                              className: "primary",
                                              onClick: () => {
                                                N({ status: q + " 완료", [Z]: !1 }), oe("");
                                              },
                                              children: [q, " 확인"],
                                            }),
                                          ],
                                        }),
                                      ],
                                    }),
                                ],
                              })
                            : e.jsx(NaraControls.Button, {
                                onClick: () => N({ status: "연결됨" }),
                                children: "다시 연결",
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
                className: "unit",
                children: [
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("h3", { children: "계정 한도" }),
                      e.jsx(NaraControls.Button, { onClick: () => u(!c), children: c ? "사용됨" : "잔여" }),
                    ],
                  }),
                  hd.map((Q, ee) => {
                    const ce = [24, 78, 0, 0][ee];
                    return e.jsxs(
                      "div",
                      {
                        className: "pair",
                        children: [
                          e.jsx("b", { children: Q }),
                          e.jsx("span", {
                            children: ee === 3 ? "조회 불가" : (c ? 100 - ce : ce) + "%",
                          }),
                          ee !== 3 &&
                            e.jsx(NaraControls.Progress, {
                              "aria-label": Q,
                              value: c ? 100 - ce : ce,
                              max: "100",
                            }),
                        ],
                      },
                      Q,
                    );
                  }),
                ],
              }),
              e.jsxs("div", {
                className: "unit",
                children: [
                  e.jsxs(NaraControls.Label, {
                    children: [
                      "초안",
                      e.jsx(NaraControls.Multiline, { value: x, onChange: (Q) => j(Q.target.value) }),
                    ],
                  }),
                  e.jsxs("p", {
                    children: [
                      hd[i],
                      " · ",
                      i === 0 ? "개인 · 기본 모델" : "계정과 모델 선택 전",
                      p ? " · 추천 적용" : "",
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    className: "bar",
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        checked: v,
                        onChange: (Q) => {
                          k(Q.target.checked), h(!1);
                        },
                      }),
                      "실행 중인 작업에 연결",
                    ],
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    children: [
                      e.jsx(NaraControls.Button, { disabled: v, onClick: () => h(!0), children: "비교" }),
                      p && e.jsx(NaraControls.Button, { onClick: () => y(!1), children: "추천 해제" }),
                      e.jsx(NaraControls.Button, {
                        className: "primary",
                        disabled: !x.trim() || v,
                        onClick: () => S(hd[i] + (p ? " · 추천 사용" : "") + " · " + x),
                        children: "보내기",
                      }),
                    ],
                  }),
                  d &&
                    e.jsxs(e.Fragment, {
                      children: [
                        e.jsx("p", {
                          children: i === 1 ? "추가 추천 없음" : "추천 · Claude · 78% 남음",
                        }),
                        e.jsx("small", {
                          children: "Antigravity · 한도 소진　Grok Build · 조회 불가",
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          children: [
                            e.jsx(NaraControls.Button, { onClick: () => h(!1), children: "유지" }),
                            i !== 1 &&
                              e.jsx(NaraControls.Button, {
                                onClick: () => {
                                  Y(1), y(!0);
                                },
                                children: "적용",
                              }),
                          ],
                        }),
                      ],
                    }),
                  g &&
                    e.jsxs(e.Fragment, {
                      children: [
                        e.jsx("p", { children: g }),
                        e.jsx(NaraControls.Button, { onClick: () => h(!0), children: "다시 비교" }),
                      ],
                    }),
                ],
              }),
            ],
          });
}
function LD() {
  const [l, i] = React.useState([]),
    [r, c] = React.useState("");
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsx("h3", { children: "봇 설정" }),
      ["한결", "보리"].map((u) =>
        e.jsxs(
          "div",
          {
            className: "pair",
            children: [
              e.jsxs("b", { children: [u, " · ", l.includes(u) ? "일시정지" : "활성"] }),
              e.jsx(NaraControls.Button, {
                "aria-label": u + " " + (l.includes(u) ? "재개" : "일시정지"),
                onClick: () => (l.includes(u) ? i(l.filter((d) => d !== u)) : c(u)),
                children: l.includes(u) ? "재개" : "일시정지",
              }),
            ],
          },
          u,
        ),
      ),
      r &&
        e.jsxs(e.Fragment, {
          children: [
            e.jsxs("p", { children: [r, "의 새 작업을 일시정지할까요?"] }),
            e.jsxs("div", {
              className: "bar",
              children: [
                e.jsx(NaraControls.Button, { onClick: () => c(""), children: "취소" }),
                e.jsx(NaraControls.Button, {
                  className: "primary",
                  onClick: () => {
                    i([...l, r]), c("");
                  },
                  children: "확인",
                }),
              ],
            }),
          ],
        }),
    ],
  });
}
function HD() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState(""),
    u = React.useRef();
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsx("div", {
        className: "bar",
        children: ["연결", "오늘 사용량", "알림", "작업 도구"].map((d) =>
          e.jsx(
            NaraControls.Button,
            {
              "aria-pressed": l === d,
              onClick: (h) => {
                (u.current = h.currentTarget), i(l === d ? "" : d);
              },
              children: d,
            },
            d,
          ),
        ),
      }),
      l &&
        e.jsxs("section", {
          className: "unit",
          children: [
            e.jsxs("div", {
              className: "pair",
              children: [
                e.jsx("h3", { children: l }),
                e.jsx(NaraControls.Button, {
                  onClick: () => {
                    i(""), u.current.focus();
                  },
                  children: "닫기",
                }),
              ],
            }),
            l === "연결"
              ? e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsx(NaraControls.Button, { onClick: () => i("네트워크"), children: "네트워크" }),
                    e.jsx(NaraControls.Button, { onClick: () => i("채널 설정"), children: "채널 설정" }),
                  ],
                })
              : e.jsx("p", {
                  children: {
                    네트워크: "MacBook Pro · 이 기기에서만 허용",
                    "채널 설정": "메일 · 읽기 전용",
                    알림: "한결이 코드 검토를 마쳤어요.",
                    "작업 도구": "브라우저 · 터미널 · 파일",
                    "오늘 사용량": "오늘 · 24,850 토큰",
                  }[l],
                }),
          ],
        }),
      e.jsxs(NaraControls.Label, {
        children: [
          "프로젝트 검색",
          e.jsx(NaraControls.Input, { type: "search", value: r, onChange: (d) => c(d.target.value) }),
        ],
      }),
      ux.filter((d) => d.includes(r.trim())).map((d) => e.jsx("b", { children: d }, d)),
      !ux.some((d) => d.includes(r.trim())) &&
        e.jsx("p", { children: "일치하는 프로젝트가 없어요." }),
    ],
  });
}
function GD() {
  const [l, i] = React.useState(29),
    [r, c] = React.useState(0),
    u = [13, 24, 12, 19, 35, 31, 25];
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsx("h3", { children: "일별 토큰" }),
      e.jsx("div", {
        className: "weekBars",
        children: u.map((d, h) =>
          e.jsxs(
            NaraControls.Button,
            {
              onFocus: () => i(h + 23),
              onMouseEnter: () => i(h + 23),
              onClick: () => c(h + 23),
              children: [e.jsx("i", { style: { height: d * 3 } }), h + 23, "일"],
            },
            h,
          ),
        ),
      }),
      e.jsxs("p", { children: ["12월 ", l, "일 · ", u[l - 23], ",000 토큰"] }),
      r > 0 &&
        e.jsxs(e.Fragment, {
          children: [
            e.jsxs("b", { children: ["12월 ", r, "일 대화"] }),
            e.jsxs("div", {
              className: "pair",
              children: [
                e.jsx("span", { children: "검색 개선" }),
                e.jsxs("span", { children: [u[r - 23] - 5, ",000"] }),
              ],
            }),
            e.jsxs("div", {
              className: "pair",
              children: [
                e.jsx("span", { children: "회의 기록" }),
                e.jsx("span", { children: "5,000" }),
              ],
            }),
          ],
        }),
    ],
  });
}
function YD() {
  const [l, i] = React.useState(0);
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsx("h3", { children: "MacBook Pro" }),
      e.jsx("p", {
        role: "status",
        children: [
          "호스트가 응답하지 않아요.",
          "다시 시작하는 중…",
          "다시 시작을 요청했어요. 호스트를 확인하고 있어요.",
          "다시 사용할 수 있어요.",
        ][l],
      }),
      l < 2
        ? e.jsx(NaraControls.Button, {
            disabled: l === 1,
            onClick: () => {
              i(1), setTimeout(() => i(2), 550);
            },
            children: "다시 시작",
          })
        : l === 2 && e.jsx(NaraControls.Button, { onClick: () => i(3), children: "상태 확인" }),
    ],
  });
}
function WD({ line: l }) {
  return l === 172
    ? e.jsx(LD, {})
    : l === 655
      ? e.jsx(YD, {})
      : l === 707
        ? e.jsx(GD, {})
        : l === 56 || l === 947
          ? e.jsx(HD, {})
          : e.jsx(OD, { line: l });
}
