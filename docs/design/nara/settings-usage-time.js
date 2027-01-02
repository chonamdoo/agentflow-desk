const UsageTime = (() => {
  const TZ_OPTIONS = [
    { value: "Asia/Seoul", deviceLabel: "서울 KST (UTC+9)", serverBase: "서울 KST" },
    { value: "America/New_York", deviceLabel: "뉴욕 ET (America/New_York)", serverBase: "뉴욕 ET" },
    { value: "UTC", deviceLabel: "런던 UTC (UTC+0)", serverBase: "런던 UTC" },
  ];

  const PRESETS = {
    normal: {
      name: "20% 사용 / 80% 남음",
      nowIso: "2026-12-31T05:00:00Z",
      defaultDeviceTz: "Asia/Seoul",
      defaultServerTz: "Asia/Seoul",
      primaryWindow: {
        label: "5시간 세션",
        usedPercent: 20,
        resetsAt: "2026-12-31T08:00:00Z",
        windowMinutes: 300,
        measuredAt: "2026-12-31T04:58:00Z",
        quotaOrigin: "measured",
        remainingIsZero: false,
        stale: false,
      },
      weeklyZeroUsed: {
        label: "이번 주",
        usedPercent: 0,
        resetsAt: "2027-01-05T05:00:00Z",
        windowMinutes: 10080,
        measuredAt: "2026-12-31T04:58:00Z",
        quotaOrigin: "measured",
        remainingIsZero: false,
        stale: false,
      },
      exhaustedWindow: {
        label: "5시간 세션",
        usedPercent: 100,
        resetsAt: "2026-12-31T06:00:00Z",
        resumeAt: "2026-12-31T06:05:00Z",
        windowMinutes: 300,
        measuredAt: "2026-12-31T04:59:00Z",
        quotaOrigin: "zero",
        remainingIsZero: true,
        stale: false,
      },
      subOneWindow: {
        label: "이번 주",
        usedPercent: 99.6,
        resetsAt: "2027-01-02T05:00:00Z",
        windowMinutes: 10080,
        measuredAt: "2026-12-31T04:59:00Z",
        quotaOrigin: "measured",
        remainingIsZero: false,
        stale: false,
      },
      staleWindow: {
        label: "이번 주",
        usedPercent: 62,
        resetsAt: "2027-01-03T05:00:00Z",
        windowMinutes: 10080,
        measuredAt: "2026-12-30T09:20:00Z",
        quotaOrigin: "stale",
        remainingIsZero: false,
        stale: true,
      },
    },
    midnight: {
      name: "자정·다음 날 전환",
      nowIso: "2026-12-31T14:55:00Z",
      defaultDeviceTz: "Asia/Seoul",
      defaultServerTz: "UTC",
      primaryWindow: {
        label: "5시간 세션",
        usedPercent: 20,
        resetsAt: "2026-12-31T15:00:00Z",
        windowMinutes: 300,
        measuredAt: "2026-12-31T14:54:00Z",
        quotaOrigin: "measured",
        remainingIsZero: false,
        stale: false,
      },
      weeklyZeroUsed: {
        label: "이번 주",
        usedPercent: 0,
        resetsAt: "2027-01-06T15:00:00Z",
        windowMinutes: 10080,
        measuredAt: "2026-12-31T14:54:00Z",
        quotaOrigin: "measured",
        remainingIsZero: false,
        stale: false,
      },
      exhaustedWindow: {
        label: "5시간 세션",
        usedPercent: 100,
        resetsAt: "2026-12-31T15:00:00Z",
        resumeAt: "2026-12-31T15:05:00Z",
        windowMinutes: 300,
        measuredAt: "2026-12-31T14:54:00Z",
        quotaOrigin: "zero",
        remainingIsZero: true,
        stale: false,
      },
      subOneWindow: {
        label: "이번 주",
        usedPercent: 99.6,
        resetsAt: "2027-01-01T15:00:00Z",
        windowMinutes: 10080,
        measuredAt: "2026-12-31T14:54:00Z",
        quotaOrigin: "measured",
        remainingIsZero: false,
        stale: false,
      },
      staleWindow: {
        label: "이번 주",
        usedPercent: 62,
        resetsAt: "2027-01-02T15:00:00Z",
        windowMinutes: 10080,
        measuredAt: "2026-12-30T09:20:00Z",
        quotaOrigin: "stale",
        remainingIsZero: false,
        stale: true,
      },
    },
    dst: {
      name: "서머타임 (서머타임 해제)",
      nowIso: "2026-11-01T05:30:00Z",
      defaultDeviceTz: "America/New_York",
      defaultServerTz: "Asia/Seoul",
      primaryWindow: {
        label: "5시간 세션",
        usedPercent: 20,
        resetsAt: "2026-11-01T09:40:00Z",
        windowMinutes: 300,
        measuredAt: "2026-11-01T04:40:00Z",
        quotaOrigin: "measured",
        remainingIsZero: false,
        stale: false,
      },
      weeklyZeroUsed: {
        label: "이번 주",
        usedPercent: 0,
        resetsAt: "2026-11-08T05:00:00Z",
        windowMinutes: 10080,
        measuredAt: "2026-11-01T04:40:00Z",
        quotaOrigin: "measured",
        remainingIsZero: false,
        stale: false,
      },
      exhaustedWindow: {
        label: "5시간 세션",
        usedPercent: 100,
        resetsAt: "2026-11-01T07:00:00Z",
        resumeAt: "2026-11-01T07:10:00Z",
        windowMinutes: 300,
        measuredAt: "2026-11-01T05:25:00Z",
        quotaOrigin: "zero",
        remainingIsZero: true,
        stale: false,
      },
      subOneWindow: {
        label: "이번 주",
        usedPercent: 99.6,
        resetsAt: "2026-11-03T05:00:00Z",
        windowMinutes: 10080,
        measuredAt: "2026-11-01T05:25:00Z",
        quotaOrigin: "measured",
        remainingIsZero: false,
        stale: false,
      },
      staleWindow: {
        label: "이번 주",
        usedPercent: 62,
        resetsAt: "2026-11-04T05:00:00Z",
        windowMinutes: 10080,
        measuredAt: "2026-10-31T18:20:00Z",
        quotaOrigin: "stale",
        remainingIsZero: false,
        stale: true,
      },
    },
    scheduled: {
      name: "예약이 더 늦을 때",
      nowIso: "2026-12-31T14:55:00Z",
      defaultDeviceTz: "Asia/Seoul",
      defaultServerTz: "America/New_York",
      primaryWindow: {
        label: "5시간 세션",
        usedPercent: 20,
        resetsAt: "2026-12-31T17:55:00Z",
        windowMinutes: 300,
        measuredAt: "2026-12-31T14:54:00Z",
        quotaOrigin: "measured",
        remainingIsZero: false,
        stale: false,
      },
      weeklyZeroUsed: {
        label: "이번 주",
        usedPercent: 0,
        resetsAt: "2027-01-05T15:00:00Z",
        windowMinutes: 10080,
        measuredAt: "2026-12-31T14:54:00Z",
        quotaOrigin: "measured",
        remainingIsZero: false,
        stale: false,
      },
      exhaustedWindow: {
        label: "5시간 세션",
        usedPercent: 100,
        resetsAt: "2026-12-31T15:00:00Z",
        resumeAt: "2026-12-31T15:05:00Z",
        windowMinutes: 300,
        measuredAt: "2026-12-31T14:54:00Z",
        quotaOrigin: "zero",
        remainingIsZero: true,
        stale: false,
      },
      subOneWindow: {
        label: "이번 주",
        usedPercent: 99.6,
        resetsAt: "2027-01-01T15:00:00Z",
        windowMinutes: 10080,
        measuredAt: "2026-12-31T14:54:00Z",
        quotaOrigin: "measured",
        remainingIsZero: false,
        stale: false,
      },
      staleWindow: {
        label: "이번 주",
        usedPercent: 62,
        resetsAt: "2027-01-02T15:00:00Z",
        windowMinutes: 10080,
        measuredAt: "2026-12-30T09:20:00Z",
        quotaOrigin: "stale",
        remainingIsZero: false,
        stale: true,
      },
    },
  };

  const tzParts = (date, timeZone) => {
    const fmt = new Intl.DateTimeFormat("en-US", {
      timeZone,
      year: "numeric",
      month: "numeric",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
      timeZoneName: "shortOffset",
    });
    const map = {};
    for (const part of fmt.formatToParts(date)) map[part.type] = part.value;
    const shortNameFmt = new Intl.DateTimeFormat("en-US", {
      timeZone,
      timeZoneName: "short",
    });
    let abbr = "";
    for (const part of shortNameFmt.formatToParts(date)) {
      if (part.type === "timeZoneName") abbr = part.value;
    }
    const offset = (map.timeZoneName || "GMT").replace("GMT", "UTC");
    const normOffset = offset === "UTC" ? "UTC+0" : offset;
    if (timeZone === "Asia/Seoul") abbr = "KST";
    if (timeZone === "UTC") abbr = "UTC";
    return {
      y: Number(map.year),
      m: Number(map.month),
      d: Number(map.day),
      hh: map.hour,
      mm: map.minute,
      abbr,
      offset: normOffset,
      tzLabel: abbr === "UTC" ? "UTC+0" : `${abbr} (${normOffset})`,
    };
  };

  const dayOrdinal = (y, m, d) => Math.floor(Date.UTC(y, m - 1, d) / 86400000);

  const formatInstant = (iso, nowIso, timeZone, opts = {}) => {
    if (!iso) return "미확인";
    const target = new Date(iso);
    const now = new Date(nowIso);
    const t = tzParts(target, timeZone);
    const n = tzParts(now, timeZone);
    const diffDays = dayOrdinal(t.y, t.m, t.d) - dayOrdinal(n.y, n.m, n.d);
    let dayPrefix = "";
    if (diffDays === 0) {
      dayPrefix = opts.alwaysDate ? `오늘 ${t.m}/${t.d}` : "오늘";
    } else if (diffDays === 1) {
      dayPrefix = t.y !== n.y ? `내일 ${t.y}.${t.m}/${t.d}` : `내일 ${t.m}/${t.d}`;
    } else if (diffDays === -1) {
      dayPrefix = `어제 ${t.m}/${t.d}`;
    } else if (t.y !== n.y) {
      dayPrefix = `${t.y}.${t.m}/${t.d}`;
    } else {
      dayPrefix = `${t.m}/${t.d}`;
    }
    return `${dayPrefix} ${t.hh}:${t.mm} ${t.tzLabel}`;
  };

  const formatMeasured = (iso, nowIso, timeZone) => {
    if (!iso) return "측정 기록 없음";
    const target = new Date(iso);
    const now = new Date(nowIso);
    const t = tzParts(target, timeZone);
    const n = tzParts(now, timeZone);
    const diffDays = dayOrdinal(t.y, t.m, t.d) - dayOrdinal(n.y, n.m, n.d);
    const tzShort = t.abbr === "UTC" ? "UTC+0" : t.abbr;
    if (diffDays === 0) return `${t.hh}:${t.mm} ${tzShort} 확인`;
    if (diffDays === -1) return `어제 ${t.m}/${t.d} ${t.hh}:${t.mm} ${tzShort} 확인`;
    return `${t.m}/${t.d} ${t.hh}:${t.mm} ${tzShort} 확인`;
  };

  const formatCountdown = (targetIso, nowIso) => {
    if (!targetIso) return null;
    const diffMs = Date.parse(targetIso) - Date.parse(nowIso);
    if (!Number.isFinite(diffMs)) return null;
    if (diffMs <= 0) return "초기화 시각 지남";
    const mins = Math.max(1, Math.ceil(diffMs / 60000));
    if (mins < 60) return `${mins}분 뒤`;
    const hours = Math.floor(mins / 60);
    const remMins = mins % 60;
    if (hours < 24) return remMins ? `${hours}시간 ${remMins}분 뒤` : `${hours}시간 뒤`;
    const days = Math.floor(hours / 24);
    const remHours = hours % 24;
    return remHours ? `${days}일 ${remHours}시간 뒤` : `${days}일 뒤`;
  };

  const calcReading = (win, nowIso, threshold = 20) => {
    if (!win || win.usedPercent === null || win.usedPercent === undefined) {
      return {
        kind: "unknown",
        remaining: null,
        used: null,
        heroText: "확인 안 됨",
        pairText: "측정 기록 없음",
        originBadge: "정보 없음",
        originClass: "",
        isExhausted: false,
        isLow: false,
        timePct: null,
        paceText: null,
        ariaLabel: `${win ? win.label : "한도"}: 확인 안 됨, 측정 기록 없음`,
      };
    }
    if (win.stale || win.quotaOrigin === "stale") {
      const rem = Math.max(0, Math.min(100, Math.round(100 - win.usedPercent)));
      const used = 100 - rem;
      return {
        kind: "stale",
        remaining: null,
        lastRemaining: rem,
        lastUsed: used,
        heroText: "오래된 값",
        pairText: `이전 측정 ${rem}% 남음 · ${used}% 사용`,
        originBadge: "오래된 값",
        originClass: "nut-stale",
        isExhausted: false,
        isLow: false,
        timePct: null,
        paceText: null,
        ariaLabel: `${win.label}: 오래된 값, 이전 측정 ${rem}% 남음(${used}% 사용), 새로고침 필요`,
      };
    }
    const rawRem = Math.max(0, Math.min(100, 100 - win.usedPercent));
    const isSubOne = rawRem < 1 && win.remainingIsZero === false && win.quotaOrigin !== "zero";
    const isExhausted = win.remainingIsZero === true || win.quotaOrigin === "zero" || (rawRem === 0 && !isSubOne);
    const rem = isExhausted ? 0 : isSubOne ? Math.max(0.1, Math.round(rawRem * 10) / 10) : Math.round(rawRem);
    const used = isExhausted ? 100 : isSubOne ? 99 : Math.round(100 - rem);
    const heroText = isSubOne ? "1% 미만 남음" : `${rem}% 남음`;
    const pairText = isSubOne ? "99% 초과 사용" : `${used}% 사용`;
    const isLow = !isExhausted && threshold > 0 && rem <= threshold;

    let timePct = null;
    let paceText = null;
    if (win.resetsAt && win.windowMinutes > 0) {
      const remMs = Date.parse(win.resetsAt) - Date.parse(nowIso);
      if (remMs > 0) {
        timePct = Math.round(Math.min(1, remMs / (win.windowMinutes * 60000)) * 1000) / 10;
        const diff = (isSubOne ? 0.4 : rem) - timePct;
        paceText = diff > 5 ? "여유 있음" : diff < -5 ? "빠른 소진" : "적정 속도";
      }
    }

    const originBadge =
      isExhausted
        ? "소진됨"
        : win.quotaOrigin === "shared"
          ? `공유 한도 · ${win.sharedCount || 2}개 계정`
          : "실측 한도";
    const originClass = isExhausted ? "nut-zero" : "";
    const timeSentence = timePct !== null
      ? `, 초기화까지 남은 시간 ${Math.round(timePct)}%(호출량 아님)`
      : "";
    const ariaLabel = `${win.label}: 호출량 한도 ${heroText}(${pairText})${timeSentence}`;

    return {
      kind: isExhausted ? "exhausted" : "measured",
      remaining: rem,
      barWidth: isSubOne ? 1 : rem,
      used,
      heroText,
      pairText,
      originBadge,
      originClass,
      isExhausted,
      isLow,
      isSubOne,
      timePct,
      paceText,
      ariaLabel,
    };
  };

  const validPreset = value => (Object.hasOwn(PRESETS, value) ? value : "normal");
  const validView = value => (["limits", "detail", "alert"].includes(value) ? value : "limits");
  const validTz = (value, fallback) => (TZ_OPTIONS.some(opt => opt.value === value) ? value : fallback);

  const active = urlParams.get("settingsReview") === "usageTime";
  const example = validPreset(urlParams.get("preset"));
  const preset = PRESETS[example];
  const deviceTz = validTz(urlParams.get("deviceTz"), preset.defaultDeviceTz);
  const serverTz = validTz(urlParams.get("serverTz"), preset.defaultServerTz);
  const view = validView(urlParams.get("usageView") || urlParams.get("view") || (example === "scheduled" ? "alert" : "limits"));
  const initial = active && view !== "alert";
  const byAccount = active && urlParams.get("groupMode") === "account";
  const { nowIso, primaryWindow, exhaustedWindow, weeklyZeroUsed, subOneWindow, staleWindow } = preset;
  const unknown = { label: "5시간 세션", usedPercent: null };
  const shared = { ...weeklyZeroUsed, usedPercent: 20, quotaOrigin: "shared", sharedCount: 2 };
  const instant = (stamp, zone = deviceTz) => formatInstant(stamp, nowIso, zone, { alwaysDate: true });
  function accounts() {
    const row = (name, id, windows, machine = 0) => {
      const first = windows[0];
      const reading = calcReading(first, nowIso);
      return [name, "Pro", reading.remaining, first.label, formatCountdown(first.resetsAt, nowIso) || "", machine, id + "@example.com", 0, 1, null, windows];
    };
    return [
      [row("회사 계정", "company", [unknown, shared])],
      [row("내 계정", "personal", [primaryWindow, weeklyZeroUsed]),
        row("가게 계정", "shop", [exhaustedWindow, subOneWindow]),
        row("사무실 계정", "office", [staleWindow], 1)],
      [],
      [],
    ];
  }
  function Time({ title, stamp }) {
    if (!stamp) return null;
    return e.jsxs("span", {
      className: "usageStamp",
      children: [
        e.jsx("span", { children: title }),
        e.jsx("time", { dateTime: stamp, children: instant(stamp) }),
        deviceTz !== serverTz && e.jsx("small", { children: "서버 " + instant(stamp, serverTz) }),
      ],
    });
  }
  function Reading({ win, limit, expanded }) {
    const info = calcReading(win, nowIso, limit);
    const measured = formatMeasured(win.measuredAt, nowIso, deviceTz);
    const separate = win.resumeAt && win.resumeAt !== win.resetsAt;
    return e.jsxs("span", {
      className: "quotaWindow",
      "data-kind": info.kind,
      children: [
        e.jsxs("span", {
          className: "between",
          children: [
            e.jsx("small", { children: win.label }),
            e.jsx("b", { className: info.isLow || info.isExhausted ? "warning" : "", children: info.heroText }),
          ],
        }),
        info.remaining != null && e.jsx(UsageTrack, {
          remaining: info.barWidth, time: info.timePct, limit, label: info.ariaLabel,
        }),
        e.jsx("small", { children: [info.pairText, (info.isLow ? "임박" : ""), info.originBadge].filter(Boolean).join(" · ") }),
        win.resetsAt && info.remaining != null && e.jsx("small", { children: formatCountdown(win.resetsAt, nowIso) + " 초기화" }),
        (expanded || separate) && e.jsx(Time, { title: "한도 초기화", stamp: win.resetsAt }),
        separate && e.jsx(Time, { title: "자동 이어 하기", stamp: win.resumeAt }),
        expanded && info.timePct !== null && e.jsx("small", { children: "초기화까지 남은 시간 " + Math.round(info.timePct) + "% · " + info.paceText }),
        (expanded || win.stale) && win.measuredAt && e.jsx("small", { children: measured }),
        win.stale && e.jsx("small", { className: "warning", children: "갱신하지 못했어요. 마지막 기록을 표시합니다." }),
      ],
    });
  }
  function Row({ name, provider, windows, limit, first }) {
    const [expanded, setExpanded] = React.useState((view === "detail" || first) && windows[0].usedPercent != null);
    return e.jsxs(NaraControls.Button, {
      type: "button", className: "quota timedQuota", "aria-expanded": expanded,
      onClick: () => setExpanded(!expanded),
      children: [
        e.jsxs("span", {
          className: "between",
          children: [e.jsx("b", { children: name }), e.jsx("small", { children: expanded ? "접기" : "시각 보기" })],
        }),
        windows.map((win, index) => e.jsx(Reading, { win, limit, expanded }, index)),
        expanded && e.jsx("small", { className: "hint", children: provider }),
      ],
    });
  }
  function Alert({ blocked }) {
    const [changed, setChanged] = React.useState(false);
    const [selecting, setSelecting] = React.useState(false);
    const win = exhaustedWindow;
    const open = () => window.dispatchEvent(new CustomEvent("nara-usage-detail"));
    const choose = () => {
      if (changed) setChanged(false);
      else if (selecting) { setChanged(true); setSelecting(false); }
      else setSelecting(true);
    };
    return e.jsxs("section", {
      className: "nut-shell usageNotice",
      "data-part": "usage-alert",
      "aria-label": "한도 알림",
      children: [
        e.jsx("b", { role: "status", children: changed ? "내 계정으로 새 대화를 열었어요" : "가게 계정의 5시간 한도를 다 썼어요" }),
        e.jsx("p", { children: changed ? "원래 대화와 작성 중인 내용은 그대로 남아 있어요." : "초기화까지 " + formatCountdown(win.resetsAt, nowIso).replace(/ 뒤$/, "") + " 남았어요." }),
        !changed && e.jsx(Time, { title: "한도 초기화", stamp: win.resetsAt }),
        !changed && win.resumeAt && win.resumeAt !== win.resetsAt && e.jsx(Time, { title: "자동 이어 하기", stamp: win.resumeAt }),
        selecting && e.jsxs("div", {
          className: "usageAlternatives",
          children: [
            e.jsx("b", { children: "Claude · 내 계정으로 새 대화를 열까요?" }),
            e.jsx("p", { children: "5시간 한도 80% 남음 · 원래 대화와 초안을 유지해요." }),
            e.jsx("small", { children: "회사 계정은 한도를 확인한 뒤 선택할 수 있어요." }),
          ],
        }),
        e.jsx(InlineActions, {
          kind: changed ? "returnToThread" : selecting ? "confirmAlternate" : "usageLimit",
          disabled: blocked, onPrimary: choose, onSecondary: selecting ? () => setSelecting(false) : open,
        }),
      ],
    });
  }
  function useOpen(setPage, setTab) {
    React.useEffect(() => {
      if (!active) return;
      const open = () => { setTab(0); setPage("usage"); };
      window.addEventListener("nara-usage-detail", open);
      return () => window.removeEventListener("nara-usage-detail", open);
    }, [setPage, setTab]);
  }
  return { active, initial, byAccount, accounts, Alert, Row, useOpen };
})();
