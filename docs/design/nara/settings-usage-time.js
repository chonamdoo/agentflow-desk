(() => {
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
        label: "이번 주 (실제 0% 사용)",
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
        label: "이번 주 (실제 0% 사용)",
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
        label: "이번 주 (실제 0% 사용)",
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
        label: "이번 주 (실제 0% 사용)",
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

  const FOCUSABLE_SELECTOR = [
    "button:not(:disabled)",
    "[href]",
    "input:not(:disabled)",
    "select:not(:disabled)",
    "textarea:not(:disabled)",
    "summary",
    "[tabindex]:not([tabindex='-1'])",
  ].join(",");

  const escapeHtml = value =>
    String(value ?? "").replace(/[&<>"]/g, mark => ({
      "&": "&amp;",
      "<": "&lt;",
      ">": "&gt;",
      '"': "&quot;",
    }[mark]));

  const formatAttrs = values =>
    Object.entries(values || {})
      .filter(([, value]) => value !== undefined && value !== null && value !== false)
      .map(([name, value]) => (value === true ? ` ${name}` : ` ${name}="${escapeHtml(value)}"`))
      .join("");

  const iconSvg = (name, size = 16) =>
    typeof NaraIcons !== "undefined" && typeof NaraIcons.icon === "function"
      ? NaraIcons.icon(name, size)
      : "";

  const partButton = opts =>
    typeof NaraParts !== "undefined" && typeof NaraParts.button === "function"
      ? NaraParts.button(opts)
      : `<button type="button" class="b${opts.kind === "primary" ? " p" : ""}"${formatAttrs(opts.data)}>${escapeHtml(opts.label)}</button>`;

  const partRow = (actions, end) =>
    typeof NaraParts !== "undefined" && typeof NaraParts.row === "function"
      ? NaraParts.row(actions, end)
      : `<div class="nac">${actions.join("")}</div>`;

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
    if (diffDays === 0) return `${t.hh}:${t.mm} ${tzShort}에 잼`;
    if (diffDays === -1) return `어제 ${t.m}/${t.d} ${t.hh}:${t.mm} ${tzShort}에 잼`;
    return `${t.m}/${t.d} ${t.hh}:${t.mm} ${tzShort}에 잼`;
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

  const calcReading = (win, nowIso) => {
    if (!win || win.usedPercent === null || win.usedPercent === undefined) {
      return {
        kind: "unknown",
        remaining: null,
        used: null,
        heroText: "확인 안 됨",
        pairText: "측정 기록 없음 (0% 아님)",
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
    const isSubOne = rawRem > 0 && rawRem < 1 && win.remainingIsZero === false;
    const isExhausted = win.remainingIsZero === true || win.quotaOrigin === "zero" || (rawRem === 0 && !isSubOne);
    const rem = isExhausted ? 0 : isSubOne ? 0 : Math.round(rawRem);
    const used = isExhausted ? 100 : isSubOne ? 99 : Math.round(100 - rem);
    const heroText = isSubOne ? "1% 미만 남음" : `${rem}% 남음`;
    const pairText = isSubOne ? "99% 초과 사용" : `${used}% 사용`;
    const isLow = !isExhausted && (isSubOne || rem <= 20);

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

  const initParams = () => new URLSearchParams(window.naraParams || location.search);

  let root = null;
  let shell = null;
  let toolsEl = null;
  let sideEl = null;
  let lightsEl = null;
  let headEl = null;
  let titleEl = null;
  let bodyEl = null;
  let logEl = null;
  let footEl = null;
  let compHintEl = null;
  let clockEl = null;
  let overlayEl = null;
  let isStandaloneCover = false;
  let externalOpener = null;
  let limitsReturnKey = "head:usage";
  let detailReturnKey = "limits:detail-claude";
  let detailOpenedFrom = "limits";
  const waitingDialogs = new Set();
  const nativeShowModal = HTMLDialogElement.prototype.showModal;

  HTMLDialogElement.prototype.showModal = function () {
    if (root && root.isConnected && !root.contains(this)) waitingDialogs.add(this);
    else nativeShowModal.call(this);
  };

  const state = {
    view: "limits",
    preset: "normal",
    deviceTz: "Asia/Seoul",
    serverTz: "Asia/Seoul",
    selectedAlt: "work",
    groupMode: "provider",
    expandedExtra: true,
    proofOpen: false,
    startedNewChat: false,
    isWeb: false,
    isPhone: false,
  };

  const isVisibleFocusable = el => {
    if (!el || !el.isConnected || el.disabled) return false;
    if (el.closest("[inert]")) return false;
    if (el.getClientRects().length === 0) return false;
    const cs = getComputedStyle(el);
    return cs.visibility !== "hidden" && cs.display !== "none";
  };

  const getFocusableList = container => {
    if (!container) return [];
    return [...container.querySelectorAll(FOCUSABLE_SELECTOR)].filter(isVisibleFocusable);
  };

  const getFocusKey = el => {
    if (!el || !root || !root.contains(el)) return null;
    const keyed = el.closest("[data-focus-key]");
    return keyed ? keyed.dataset.focusKey : null;
  };

  const findByFocusKey = (key, scope = root) => {
    if (!key || !scope) return null;
    const nodes = scope.querySelectorAll("[data-focus-key]");
    for (const node of nodes) {
      if (node.dataset.focusKey === key && isVisibleFocusable(node)) return node;
    }
    return null;
  };

  const focusNode = node => {
    if (!node || !node.isConnected) return false;
    node.focus({ preventScroll: true });
    return document.activeElement === node;
  };

  const focusByKeys = (keys, scope = root) => {
    for (const key of keys) {
      const target = findByFocusKey(key, scope);
      if (target && focusNode(target)) return true;
    }
    return false;
  };

  const focusActiveDialog = preferredKeys => {
    const dialog = overlayEl ? overlayEl.querySelector('[role="dialog"]') : null;
    if (!dialog) return false;
    if (preferredKeys && preferredKeys.length && focusByKeys(preferredKeys, dialog)) return true;
    const items = getFocusableList(dialog);
    if (items.length && focusNode(items[0])) return true;
    return focusNode(dialog);
  };

  const resetStateFromParams = (params, overrides = {}) => {
    const presetKey = validPreset(overrides.preset || params.get("preset") || "normal");
    const preset = PRESETS[presetKey];
    state.preset = presetKey;
    state.view = validView(overrides.view || params.get("usageView") || params.get("view") || (presetKey === "scheduled" ? "alert" : "limits"));
    state.deviceTz = validTz(overrides.deviceTz || params.get("deviceTz"), preset.defaultDeviceTz);
    state.serverTz = validTz(overrides.serverTz || params.get("serverTz"), preset.defaultServerTz);
    state.groupMode = (overrides.groupMode || params.get("groupMode")) === "account" ? "account" : "provider";
    state.selectedAlt = "work";
    state.expandedExtra = true;
    state.proofOpen = false;
    state.startedNewChat = false;
    state.isPhone = Boolean(params.get("phone"));
    state.isWeb = !state.isPhone && (params.has("web") || params.get("platform") === "web" || document.documentElement.classList.contains("web"));
    limitsReturnKey = "head:usage";
    detailReturnKey = "limits:detail-claude";
    detailOpenedFrom = "limits";
    if (params.get("theme") === "light") document.documentElement.classList.add("light");
    else if (params.get("theme") === "dark") document.documentElement.classList.remove("light");
  };

  const renderLimitCard = (win, nowIso, showOriginAlways = false) => {
    const r = calcReading(win, nowIso);
    const countdown = formatCountdown(win.resetsAt, nowIso);
    const deviceReset = win.resetsAt
      ? formatInstant(win.resetsAt, nowIso, state.deviceTz, { alwaysDate: true })
      : "초기화 시각 미확인";
    const tzDiff = state.deviceTz !== state.serverTz;
    const serverReset = win.resetsAt && tzDiff
      ? formatInstant(win.resetsAt, nowIso, state.serverTz, { alwaysDate: true })
      : null;
    const measuredShort = formatMeasured(win.measuredAt, nowIso, state.deviceTz);
    const showOrigin = showOriginAlways || r.kind !== "measured" || win.quotaOrigin === "shared" || win.usedPercent === 0;
    const hasSeparateResume = Boolean(win.resumeAt && win.resetsAt && win.resumeAt !== win.resetsAt);
    const resumeLabel = hasSeparateResume
      ? `${formatInstant(win.resumeAt, nowIso, state.deviceTz, { alwaysDate: true })} (${formatCountdown(win.resumeAt, nowIso)})`
      : null;

    const barHtml = r.remaining !== null
      ? `<div class="nut-ubr" role="img" aria-label="${escapeHtml(r.ariaLabel)}">
          <div class="nut-br ${r.isExhausted ? "nut-out" : ""}"><i style="width:${r.barWidth}%"></i></div>
          ${r.timePct !== null ? `<s style="left:${r.timePct}%" title="초기화까지 남은 시간 ${Math.round(r.timePct)}%"></s>` : ""}
        </div>`
      : "";

    const heroClass = r.isExhausted
      ? "nut-wn"
      : r.kind === "unknown" || r.kind === "stale"
        ? "nut-muted"
        : "";

    return `<article class="nut-uc" data-kind="${escapeHtml(r.kind)}">
      <div class="nut-uch">
        <span class="nut-uch-title">
          <span>${escapeHtml(win.label)}</span>
          ${showOrigin ? `<span class="nut-bdg ${r.originClass}">${escapeHtml(r.originBadge)}</span>` : ""}
        </span>
        <time class="nut-num">${escapeHtml(measuredShort)}</time>
      </div>
      <div class="nut-ucv">
        <strong class="nut-num ${heroClass}">${escapeHtml(r.heroText)}</strong>
        <span class="nut-used-pair nut-num">${escapeHtml(r.pairText)}</span>
        ${r.isLow ? `<span class="nut-uw">${iconSvg("warn", 15)}곧 차요</span>` : ""}
        ${countdown ? `<span class="nut-rst-chip nut-num">${escapeHtml(countdown === "초기화 시각 지남" ? countdown : `${countdown} 초기화`)}</span>` : ""}
      </div>
      ${barHtml}
      <div class="nut-uc-meta nut-num">
        <div class="nut-meta-line">
          <span>한도 초기화</span>
          <b>${escapeHtml(deviceReset)}</b>
        </div>
        ${serverReset ? `<div class="nut-meta-line"><span>서버 시간대 기준</span><span>${escapeHtml(serverReset)}</span></div>` : ""}
        ${resumeLabel ? `<div class="nut-meta-line"><span>자동 이어 하기 예약</span><b>${escapeHtml(resumeLabel)}</b></div>` : ""}
        ${r.timePct !== null ? `<div class="nut-meta-line"><span>구간 남은 시간 (호출량 아님)</span><span>${Math.round(r.timePct)}% · ${escapeHtml(r.paceText)}</span></div>` : ""}
        ${r.kind === "unknown" ? `<div class="nut-meta-line"><span>안내</span><span>측정값이 없어 0%로 쓰지 않아요</span></div>` : ""}
        ${r.kind === "stale" ? `<div class="nut-meta-line"><span>안내</span><span>이전 날짜 기록이라 최신 막대를 그리지 않아요</span></div>` : ""}
      </div>
    </article>`;
  };

  const renderThreadHtml = preset => {
    const ex = preset.exhaustedWindow;
    const nowIso = preset.nowIso;
    const tzDiff = state.deviceTz !== state.serverTz;
    const resetDev = formatInstant(ex.resetsAt, nowIso, state.deviceTz, { alwaysDate: true });
    const resetCountdown = formatCountdown(ex.resetsAt, nowIso);
    const resumeDev = ex.resumeAt ? formatInstant(ex.resumeAt, nowIso, state.deviceTz, { alwaysDate: true }) : null;
    const resumeCountdown = ex.resumeAt ? formatCountdown(ex.resumeAt, nowIso) : null;
    const resetSrv = tzDiff ? formatInstant(ex.resetsAt, nowIso, state.serverTz, { alwaysDate: true }) : null;
    const resumeSrv = tzDiff && ex.resumeAt ? formatInstant(ex.resumeAt, nowIso, state.serverTz, { alwaysDate: true }) : null;
    const measuredDev = formatInstant(ex.measuredAt, nowIso, state.deviceTz, { alwaysDate: true });

    const alts = [
      { id: "work", name: "Claude · 회사 계정", desc: "5시간 80% 남음 (20% 사용) · 검증됨", disabled: false },
      { id: "unknown", name: "Claude · 예비 계정", desc: "한도 확인 안 됨 · 실측 전 전환 보류", disabled: true },
    ];

    const selectedAltObj = alts.find(alt => alt.id === state.selectedAlt) || alts[0];
    const actions = partRow([
      partButton({ label: "새 대화 시작하기", kind: "primary", data: { "data-start-new-chat": "1", "data-focus-key": "alert:new-chat", "aria-pressed": String(state.startedNewChat) } }),
      partButton({ label: "한도 상세 보기", kind: "tonal", data: { "data-open": "detail", "data-focus-key": "alert:detail" } }),
    ]);

    const startedCard = state.startedNewChat
      ? `<div class="note0 nut-note" role="status" data-part="note" data-tone="ok" data-testid="new-chat-started">
          <i class="ld ok">${iconSvg("ok", 20)}</i>
          <div class="nut-note-body">
            <div>
              <h2>${escapeHtml(selectedAltObj.name)}으로 새 대화를 열었어요</h2>
              <p>검증된 계정(${escapeHtml(selectedAltObj.desc)})으로 전환했습니다. 이전 대화 기록과 초안은 그대로 보존됩니다.</p>
            </div>
            <div class="nut-note-acts">
              ${partRow([
                partButton({ label: "원래 대화로 돌아가기", kind: "tonal", data: { "data-reset-new-chat": "1", "data-focus-key": "alert:reset-chat" } }),
              ])}
            </div>
          </div>
        </div>`
      : "";

    return `
      <div class="nut-me">야간 빌드 실패 로그를 확인하고 수정 PR 초안을 만들어 줘.</div>
      <div class="nut-say">
        <span class="nut-logo" aria-hidden="true">C</span>
        <div>
          <div class="nut-say-nm">Claude · 내 계정</div>
          <p>로그를 수집하던 중 5시간 세션 한도에 도달해 요청을 멈췄습니다. 입력한 내용과 대화 기록은 그대로 보존됩니다.</p>
        </div>
      </div>

      <div class="note0 nut-note" role="status" data-part="note" data-tone="failed">
        <i class="ld bad">${iconSvg("warn", 20)}</i>
        <div class="nut-note-body">
          <div>
            <h2>Claude · 내 계정의 5시간 한도가 찼어요</h2>
            <p>초기화 시각과 자동 이어 하기 예약 시각이 다르면 두 시각을 따로 표시합니다.</p>
          </div>
          <dl class="nut-kv nut-num">
            <dt>한도 상태</dt>
            <dd class="nut-wn">0% 남음 (100% 사용 · 소진됨)</dd>
            <dt>한도 초기화</dt>
            <dd><strong>${escapeHtml(resetDev)}</strong> (${escapeHtml(resetCountdown)})</dd>
            ${resumeDev ? `<dt>자동 이어 하기 예약</dt><dd><strong>${escapeHtml(resumeDev)}</strong> (${escapeHtml(resumeCountdown)} · 초기화와 별도)</dd>` : ""}
            ${tzDiff ? `<dt>서버 시간대 기준</dt><dd>초기화 ${escapeHtml(resetSrv)}${resumeSrv ? ` · 예약 ${escapeHtml(resumeSrv)}` : ""}</dd>` : ""}
            <dt>잰 시각</dt>
            <dd>${escapeHtml(measuredDev)}</dd>
          </dl>

          <div class="nut-alt-grid" role="group" aria-label="새 대화에 쓸 검증된 계정">
            ${alts.map(alt => `
              <button type="button" class="nut-alt-btn" data-alt="${escapeHtml(alt.id)}" data-focus-key="alt:${escapeHtml(alt.id)}" aria-pressed="${state.selectedAlt === alt.id}" ${alt.disabled ? "disabled" : ""}>
                <b>${escapeHtml(alt.name)}</b>
                <small class="nut-num">${escapeHtml(alt.desc)}</small>
              </button>
            `).join("")}
          </div>

          <div class="nut-note-acts">${actions}</div>
        </div>
      </div>

      ${startedCard}

      <div class="nut-adn nut-bad nut-num" role="status">
        ${iconSvg("info", 16)}
        <span>Claude · 내 계정 한도 도달 · 초기화 ${escapeHtml(resetDev)}${resumeDev ? ` · 예약 ${escapeHtml(resumeDev)}` : ""}</span>
      </div>

      <details class="nut-proof"${state.proofOpen ? " open" : ""}>
        <summary data-focus-key="proof:summary">${iconSvg("info", 15)}<span>실제 데이터 근거와 시안 예시 구분</span></summary>
        <div class="nut-proof-body">
          <dl class="nut-kv">
            <dt>실제 계약 근거</dt>
            <dd><code>RateLimitWindow</code>(<code>usedPercent</code>, <code>usedPercentAt</code>, <code>resetsAt</code>, <code>windowMinutes</code>, <code>observedAt</code>, <code>stale</code>, <code>quotaOrigin</code>, <code>remainingIsZero</code>), <code>LimitResume.resumeAt</code>, <code>UsageReport.timezone</code></dd>
            <dt>시안 합성 예시</dt>
            <dd>이 화면의 계정명(내 계정·가게 계정·사무실 계정·회사 계정), 수치(80% 남음/20% 사용, 100% 남음/0% 사용, 0% 남음, 1% 미만, 오래된 값, 미확인), 시각과 시간대 조합은 승인 확인용 합성 데이터이며 실제 과금 지표를 섞지 않았습니다.</dd>
            <dt>표시 규칙 (#4750)</dt>
            <dd>막대 방향은 남음 유지 · 같은 구간·시점에서만 사용 비율 병기 · 24시간 표기(<code>00:00</code>) 유지 · 남은 시간 눈금과 호출량 구분 · 서로 다른 구간·계정 합산 금지.</dd>
          </dl>
        </div>
      </details>
    `;
  };

  const renderLimitsOverlayHtml = preset => {
    const nowIso = preset.nowIso;
    const primary = preset.primaryWindow;
    const weeklyZero = preset.weeklyZeroUsed;
    const exhausted = preset.exhaustedWindow;
    const subOne = preset.subOneWindow;
    const stale = preset.staleWindow;
    const unknownWin = {
      label: "5시간 세션",
      usedPercent: null,
      resetsAt: null,
      windowMinutes: null,
      measuredAt: null,
      quotaOrigin: "unknown",
      remainingIsZero: null,
      stale: false,
    };
    const sharedWin = {
      label: "이번 주",
      usedPercent: 20,
      resetsAt: weeklyZero.resetsAt,
      windowMinutes: 10080,
      measuredAt: primary.measuredAt,
      quotaOrigin: "shared",
      sharedCount: 2,
      remainingIsZero: false,
      stale: false,
    };
    const staleMeasuredFull = formatInstant(stale.measuredAt, nowIso, state.deviceTz, { alwaysDate: true });

    const accountModeRows = [
      {
        logo: "C",
        name: "내 계정",
        sub: `Claude · 이 Mac · ${formatMeasured(primary.measuredAt, nowIso, state.deviceTz)}`,
        badge: `<span class="nut-bdg">실측 한도</span>`,
        val: "80% 남음 · 20% 사용",
        wn: false,
      },
      {
        logo: "C",
        name: "가게 계정",
        sub: `Claude · 이 Mac · ${formatMeasured(exhausted.measuredAt, nowIso, state.deviceTz)}`,
        badge: `<span class="nut-bdg nut-zero">소진됨</span>`,
        val: "0% 남음 · 100% 사용",
        wn: true,
      },
      {
        logo: "C",
        name: "사무실 계정",
        sub: `Claude · Mac mini · ${formatMeasured(stale.measuredAt, nowIso, state.deviceTz)}`,
        badge: `<span class="nut-bdg nut-stale">오래된 값</span>`,
        val: "오래된 값",
        wn: false,
      },
      {
        logo: "X",
        name: "회사 계정",
        sub: `Codex · 이 Mac · ${formatMeasured(sharedWin.measuredAt, nowIso, state.deviceTz)}`,
        badge: `<span class="nut-bdg">공유 한도 · 2개 계정</span>`,
        val: "80% 남음 · 5시간 미확인",
        wn: false,
      },
    ];

    const limitsMainHtml = state.groupMode === "account"
      ? `<div class="nut-acc-list">
          ${accountModeRows.map((item, idx) => `
            <button type="button" class="nut-acc-row-card" data-open="detail" data-focus-key="limits:acc-row-${idx}">
              <span class="nut-logo" aria-hidden="true">${escapeHtml(item.logo)}</span>
              <span class="nut-acc-row-tx">
                <span class="nut-acc-row-top"><b>${escapeHtml(item.name)}</b>${item.badge}</span>
                <small class="nut-num">${escapeHtml(item.sub)}</small>
              </span>
              <span class="nut-acc-row-val nut-num ${item.wn ? "nut-wn" : ""}">${escapeHtml(item.val)}${iconSvg("r", 16)}</span>
            </button>
          `).join("")}
        </div>`
      : `<section class="nut-ug">
          <h3><span class="nut-logo" aria-hidden="true">C</span><span>Claude</span></h3>
          <div class="nut-acc-bar">
            <span class="nut-acc-name">내 계정</span>
            <span class="nut-acc-sub">이 Mac · 같은 구간·시점 대조</span>
            <button type="button" class="nut-det" data-open="detail" data-focus-key="limits:detail-claude">상세 ${iconSvg("r", 14)}</button>
          </div>
          <div class="nut-ucs">
            ${renderLimitCard(primary, nowIso, false)}
            ${renderLimitCard(weeklyZero, nowIso, true)}
          </div>

          <button type="button" class="nut-rw" data-toggle-extra="1" data-focus-key="limits:toggle-extra" aria-expanded="${state.expandedExtra}">
            <span class="nut-rw-tx"><b>가게 계정</b><small>이 Mac · 소진(0%)과 1% 미만 구분</small></span>
            <em class="nut-wn nut-num">0% 남음</em>
            <span class="nut-chev">${iconSvg("d", 16)}</span>
          </button>
          ${state.expandedExtra ? `<div class="nut-ucs">
            ${renderLimitCard(exhausted, nowIso, true)}
            ${renderLimitCard(subOne, nowIso, false)}
          </div>` : ""}

          <div class="nut-acc-bar">
            <span class="nut-acc-name">사무실 계정</span>
            <span class="nut-acc-sub">Mac mini · 오래된 값</span>
            <span class="nut-bdg nut-stale">오래된 값</span>
          </div>
          <div class="nut-ucs">
            ${renderLimitCard(stale, nowIso, true)}
          </div>
        </section>

        <section class="nut-ug">
          <h3><span class="nut-logo" aria-hidden="true">X</span><span>Codex</span></h3>
          <div class="nut-acc-bar">
            <span class="nut-acc-name">회사 계정</span>
            <span class="nut-acc-sub">이 Mac · 미확인·공유 한도 구분</span>
            <button type="button" class="nut-det" data-open="detail" data-focus-key="limits:detail-codex">상세 ${iconSvg("r", 14)}</button>
          </div>
          <div class="nut-ucs">
            ${renderLimitCard(unknownWin, nowIso, true)}
            ${renderLimitCard(sharedWin, nowIso, true)}
          </div>
        </section>`;

    return `
      <div class="nut-scrim" data-dismiss="1"></div>
      <div class="nut-sheet" role="dialog" aria-modal="true" aria-label="사용량" tabindex="-1">
        <div class="nut-uhd">
          <h2>사용량</h2>
          <div class="nut-sgm" role="group" aria-label="묶기 기준">
            <button type="button" data-group="provider" data-focus-key="group:provider" aria-pressed="${state.groupMode === "provider"}">프로바이더별</button>
            <button type="button" data-group="account" data-focus-key="group:account" aria-pressed="${state.groupMode === "account"}">계정별</button>
          </div>
          <div class="nut-sgm" role="group" aria-label="사용량 보기">
            <button type="button" data-focus-key="metric:limits" aria-pressed="true">한도</button>
            <button type="button" disabled title="이 시안은 한도·시각 표시 범위만 다룹니다">비용</button>
            <button type="button" disabled title="이 시안은 한도·시각 표시 범위만 다룹니다">토큰</button>
          </div>
          <button type="button" class="nut-ib" data-open="detail" data-focus-key="limits:header-detail" aria-label="계정 상세 보기" title="계정 상세 보기">${iconSvg("r", 18)}</button>
          <button type="button" class="nut-ib" data-dismiss="1" data-focus-key="limits:close" aria-label="닫기" title="닫고 대화 알림 보기">${iconSvg("x", 18)}</button>
        </div>
        <div class="nut-ulb">
          ${limitsMainHtml}

          <p class="nut-cap">세로 눈금은 초기화까지 남은 시간이에요. 막대가 눈금보다 길면 여유가 있어요. 남은 시간 비율은 호출량이 아니며, 서로 다른 구간과 계정의 %는 더하지 않아요.</p>

          <p class="nut-unt" role="status">
            ${iconSvg("warn", 16)}
            <span>Mac mini 한도를 새로고침하지 못했어요. ${escapeHtml(staleMeasuredFull)}에 마지막으로 확인한 값이에요.</span>
          </p>
        </div>
      </div>
    `;
  };

  const renderAccountDetailOverlayHtml = preset => {
    const nowIso = preset.nowIso;
    const primary = preset.primaryWindow;
    const exhausted = preset.exhaustedWindow;
    const r = calcReading(primary, nowIso);
    const tzDiff = state.deviceTz !== state.serverTz;
    const nowDev = formatInstant(nowIso, nowIso, state.deviceTz, { alwaysDate: true });
    const nowSrv = formatInstant(nowIso, nowIso, state.serverTz, { alwaysDate: true });
    const resetDev = formatInstant(primary.resetsAt, nowIso, state.deviceTz, { alwaysDate: true });
    const resetSrv = formatInstant(primary.resetsAt, nowIso, state.serverTz, { alwaysDate: true });
    const exResetDev = formatInstant(exhausted.resetsAt, nowIso, state.deviceTz, { alwaysDate: true });
    const exResumeDev = exhausted.resumeAt
      ? formatInstant(exhausted.resumeAt, nowIso, state.deviceTz, { alwaysDate: true })
      : "예약 없음";

    return `
      <div class="nut-scrim" data-dismiss="1"></div>
      <div class="nut-sheet" role="dialog" aria-modal="true" aria-label="계정 상세" tabindex="-1">
        <div class="nut-uhd">
          <button type="button" class="b sm" data-open="limits" data-focus-key="detail:back">${iconSvg("back", 15)}<span>목록으로</span></button>
          <div class="nut-det-head">
            <span class="nut-logo" aria-hidden="true">C</span>
            <div class="nut-det-head-tx">
              <div class="nut-det-head-name">내 계정</div>
              <div class="nut-cap nut-num">Claude · …8f2a · 이 Mac</div>
            </div>
          </div>
          <button type="button" class="nut-ib" data-dismiss="1" data-focus-key="detail:close" aria-label="닫기">${iconSvg("x", 18)}</button>
        </div>
        <div class="nut-ulb">
          <section class="nut-det-section">
            <div class="nut-det-badges">
              <span class="nut-bdg">실측 한도</span>
              <span class="nut-bdg nut-well">단독 계정</span>
              <span class="nut-cap nut-num nut-det-measured">${escapeHtml(formatMeasured(primary.measuredAt, nowIso, state.deviceTz))}</span>
            </div>
            <div class="nut-ucs">
              ${renderLimitCard(primary, nowIso, true)}
              ${renderLimitCard(exhausted, nowIso, true)}
            </div>
          </section>

          <section class="nut-det-section">
            <div class="nut-det-heading">접근성 읽기 · 기준 시각 대조 (5시간 세션)</div>
            <dl class="nut-kv nut-num">
              <dt>읽어 주는 이름</dt>
              <dd><strong>${escapeHtml(r.ariaLabel)}</strong></dd>
              <dt>같은 구간·시점 비율</dt>
              <dd><strong>${escapeHtml(r.heroText)}</strong> · ${escapeHtml(r.pairText)} (막대 방향: 남음 ${r.barWidth}%)</dd>
              <dt>구간 남은 시간</dt>
              <dd>${r.timePct !== null ? `${Math.round(r.timePct)}% 남음 (${escapeHtml(formatCountdown(primary.resetsAt, nowIso))}) · 호출량과 별도` : "미확인"}</dd>
              <dt>기준 현재 시각</dt>
              <dd>기기 ${escapeHtml(nowDev)}${tzDiff ? ` · 서버 ${escapeHtml(nowSrv)}` : " (서버와 같은 시간대)"}</dd>
              <dt>5시간 초기화 시각</dt>
              <dd>기기 ${escapeHtml(resetDev)}${tzDiff ? ` · 서버 ${escapeHtml(resetSrv)}` : ""}</dd>
              <dt>소진 시 초기화 vs 예약</dt>
              <dd>초기화 ${escapeHtml(exResetDev)} · 예약 실행 ${escapeHtml(exResumeDev)}</dd>
              <dt>데이터 구분</dt>
              <dd>합성 예시 데이터 (계약: <code>RateLimitWindow</code> · <code>LimitResume</code>)</dd>
            </dl>
          </section>
        </div>
      </div>
    `;
  };

  const ensureStructure = () => {
    if (toolsEl) return;
    const openUsageBtn = partButton({ label: "사용량 보기", size: "line", data: { "data-open": "limits", "data-focus-key": "head:usage" } });
    root.innerHTML = `
      <div class="nut-tools" role="region" aria-label="시안 확인 조건">
        <div class="nut-tools-grp">
          <span class="nut-tools-lbl">화면</span>
          <button type="button" class="nut-tools-btn" data-view="limits" data-focus-key="view:limits" aria-pressed="true">사용량 · 한도</button>
          <button type="button" class="nut-tools-btn" data-view="detail" data-focus-key="view:detail" aria-pressed="false">계정 상세</button>
          <button type="button" class="nut-tools-btn" data-view="alert" data-focus-key="view:alert" aria-pressed="false">대화 · 한도 알림</button>
        </div>
        <div class="nut-tools-grp">
          <span class="nut-tools-lbl">시나리오</span>
          <button type="button" class="nut-tools-btn" data-preset="normal" data-focus-key="preset:normal" aria-pressed="true">20% 사용 / 80% 남음</button>
          <button type="button" class="nut-tools-btn" data-preset="midnight" data-focus-key="preset:midnight" aria-pressed="false">자정·다음 날</button>
          <button type="button" class="nut-tools-btn" data-preset="dst" data-focus-key="preset:dst" aria-pressed="false">서머타임</button>
          <button type="button" class="nut-tools-btn" data-preset="scheduled" data-focus-key="preset:scheduled" aria-pressed="false">예약이 더 늦을 때</button>
        </div>
        <div class="nut-tools-grp">
          <span class="nut-tools-lbl">기기 시간대</span>
          <select data-tz="device" data-focus-key="tz:device" aria-label="기기 시간대">
            ${TZ_OPTIONS.map(opt => `<option value="${opt.value}">${escapeHtml(opt.deviceLabel)}</option>`).join("")}
          </select>
        </div>
        <div class="nut-tools-grp">
          <span class="nut-tools-lbl">서버 시간대</span>
          <select data-tz="server" data-focus-key="tz:server" aria-label="서버 시간대">
            ${TZ_OPTIONS.map(opt => `<option value="${opt.value}">${escapeHtml(opt.serverBase)}</option>`).join("")}
          </select>
        </div>
        <span class="nut-tools-tag">예시 데이터</span>
        <button type="button" class="nut-tools-btn" data-leave="1" data-focus-key="leave" hidden>닫기</button>
      </div>
      <div class="nut-frame">
        <aside class="nut-side" aria-label="탐색">
          <div class="nut-brand">
            <div class="nut-lights" aria-hidden="true"${state.isWeb || state.isPhone ? " hidden" : ""}><i></i><i></i><i></i></div>
            <div class="nut-mark"><span class="nut-mark-ic" aria-hidden="true">N</span><span>Nara</span></div>
          </div>
          <button type="button" class="nut-rw" data-sidebar-chat="new" data-focus-key="side:new" aria-current="false">
            <span class="nut-rw-tx"><b>새 대화</b></span>
          </button>
          <div class="nut-lab">프로젝트</div>
          <button type="button" class="nut-rw" data-sidebar-chat="limit" data-focus-key="side:thread-limit" aria-current="false">
            <span class="nut-rw-tx"><b>한도 표시 정리</b><small>Claude · 내 계정</small></span>
            <em class="nut-wn nut-num">0% 남음</em>
          </button>
          <button type="button" class="nut-rw" data-open="limits" data-focus-key="side:thread-batch">
            <span class="nut-rw-tx"><b>야간 배치 점검</b><small>Codex · 회사 계정</small></span>
            <em class="nut-num">80% 남음</em>
          </button>
          <div class="nut-side-foot">
            <button type="button" class="nut-rw" data-open="limits" data-focus-key="side:usage" aria-current="true">
              <span class="nut-rw-tx"><b>사용량</b><small>80% 남음 · 1개 소진</small></span>
              <em class="nut-wn">확인</em>
            </button>
          </div>
        </aside>

        <section class="nut-mid" aria-label="대화 및 사용량">
          <header class="nut-head">
            <h1 data-thread-title="1">한도 표시 정리</h1>
            ${openUsageBtn}
          </header>
          <div class="nut-body" data-overlay="true">
            <div class="nut-log"></div>
            <div class="nut-foot">
              <div class="nut-comp">
                <span data-comp-hint="1">할 일을 적어 주세요 (예시 화면)</span>
                <span class="nut-num" data-clock="1"></span>
              </div>
            </div>
            <div class="nut-overlay-host"></div>
          </div>
        </section>
      </div>
    `;

    toolsEl = root.querySelector(".nut-tools");
    sideEl = root.querySelector(".nut-side");
    lightsEl = root.querySelector(".nut-lights");
    headEl = root.querySelector(".nut-head");
    titleEl = root.querySelector("[data-thread-title]");
    bodyEl = root.querySelector(".nut-body");
    logEl = root.querySelector(".nut-log");
    footEl = root.querySelector(".nut-foot");
    compHintEl = root.querySelector("[data-comp-hint]");
    clockEl = root.querySelector("[data-clock]");
    overlayEl = root.querySelector(".nut-overlay-host");
  };

  const syncToolsBar = () => {
    if (!toolsEl) return;
    toolsEl.querySelectorAll("button[data-view]").forEach(btn => {
      btn.setAttribute("aria-pressed", String(btn.dataset.view === state.view));
    });
    toolsEl.querySelectorAll("button[data-preset]").forEach(btn => {
      btn.setAttribute("aria-pressed", String(btn.dataset.preset === state.preset));
    });
    const deviceSelect = toolsEl.querySelector('select[data-tz="device"]');
    if (deviceSelect && deviceSelect.value !== state.deviceTz) deviceSelect.value = state.deviceTz;
    const serverSelect = toolsEl.querySelector('select[data-tz="server"]');
    if (serverSelect) {
      for (const option of serverSelect.options) {
        const meta = TZ_OPTIONS.find(item => item.value === option.value);
        if (meta) {
          option.textContent = `${meta.serverBase} (${meta.value === state.deviceTz ? "기기와 같음" : "기기와 다름"})`;
        }
      }
      if (serverSelect.value !== state.serverTz) serverSelect.value = state.serverTz;
    }
    const leaveBtn = toolsEl.querySelector("[data-leave]");
    if (leaveBtn) leaveBtn.hidden = isStandaloneCover;
  };

  const syncSideBar = hasOverlay => {
    if (!sideEl) return;
    if (lightsEl) lightsEl.hidden = state.isWeb || state.isPhone;
    const newChatBtn = sideEl.querySelector('[data-focus-key="side:new"]');
    if (newChatBtn) newChatBtn.setAttribute("aria-current", String(state.view === "alert" && state.startedNewChat));
    const limitThread = sideEl.querySelector('[data-focus-key="side:thread-limit"]');
    if (limitThread) limitThread.setAttribute("aria-current", String(state.view === "alert" && !state.startedNewChat));
    const usageBtn = sideEl.querySelector('[data-focus-key="side:usage"]');
    if (usageBtn) usageBtn.setAttribute("aria-current", String(hasOverlay));
  };

  const setBackgroundInert = hasOverlay => {
    if (sideEl) sideEl.inert = hasOverlay;
    if (headEl) headEl.inert = hasOverlay;
    if (logEl) logEl.inert = hasOverlay;
    if (footEl) footEl.inert = hasOverlay;
  };

  const render = (focusPlan = { mode: "preserve" }) => {
    if (!root) return;
    ensureStructure();

    const activeEl = document.activeElement;
    const activeInTools = Boolean(toolsEl && toolsEl.contains(activeEl));
    const activeInSide = Boolean(sideEl && sideEl.contains(activeEl));
    const activeInHead = Boolean(headEl && headEl.contains(activeEl));
    const activeInLog = Boolean(logEl && logEl.contains(activeEl));
    const activeInOverlay = Boolean(overlayEl && overlayEl.contains(activeEl));
    const prevKey = getFocusKey(activeEl);
    const prevLogScroll = logEl ? logEl.scrollTop : 0;
    const prevUlb = overlayEl ? overlayEl.querySelector(".nut-ulb") : null;
    const prevUlbScroll = prevUlb ? prevUlb.scrollTop : 0;

    const preset = PRESETS[state.preset];
    const hasOverlay = state.view === "limits" || state.view === "detail";

    syncToolsBar();
    syncSideBar(hasOverlay);
    bodyEl.dataset.overlay = String(hasOverlay);
    if (titleEl) titleEl.textContent = state.startedNewChat ? "새 대화 · Claude · 회사 계정" : "한도 표시 정리";
    if (compHintEl) compHintEl.textContent = state.startedNewChat ? "Claude · 회사 계정으로 새 대화를 이어서 적어 주세요 (예시 화면)" : "할 일을 적어 주세요 (예시 화면)";
    clockEl.textContent = formatInstant(preset.nowIso, preset.nowIso, state.deviceTz, { alwaysDate: true });

    const scope = focusPlan.scope || "all";
    if (scope === "all" || scope === "log") {
      logEl.innerHTML = renderThreadHtml(preset);
      logEl.scrollTop = prevLogScroll;
    }

    if (scope === "all" || scope === "overlay") {
      if (state.view === "limits") {
        overlayEl.innerHTML = renderLimitsOverlayHtml(preset);
      } else if (state.view === "detail") {
        overlayEl.innerHTML = renderAccountDetailOverlayHtml(preset);
      } else {
        overlayEl.innerHTML = "";
      }
      const nextUlb = overlayEl.querySelector(".nut-ulb");
      if (nextUlb && focusPlan.preserveOverlayScroll) nextUlb.scrollTop = prevUlbScroll;
    }

    setBackgroundInert(hasOverlay);

    if (focusPlan.mode === "dialog") {
      focusActiveDialog(focusPlan.keys || []);
      return;
    }
    if (focusPlan.mode === "keys") {
      if (!focusByKeys(focusPlan.keys || [])) {
        if (hasOverlay) focusActiveDialog([]);
        else focusByKeys(["head:usage", "alert:new-chat", "view:alert"]);
      }
      return;
    }
    if (focusPlan.mode === "preserve") {
      if (activeInTools || activeInSide || activeInHead) {
        if (activeEl && isVisibleFocusable(activeEl)) return;
      }
      if ((activeInLog || activeInOverlay) && prevKey) {
        if (focusByKeys([prevKey])) return;
      }
      if (hasOverlay && !activeInTools) {
        focusActiveDialog([]);
      }
    }
  };

  const transitionToView = (nextView, triggerKey, source) => {
    const prevView = state.view;
    if (nextView === prevView) {
      if (triggerKey) focusByKeys([triggerKey]);
      return;
    }

    if (nextView === "limits") {
      if (prevView === "alert") {
        if (triggerKey) limitsReturnKey = triggerKey;
        state.view = "limits";
        render({ mode: "dialog", keys: ["group:provider"] });
        return;
      }
      if (prevView === "detail") {
        const preferred = detailOpenedFrom === "limits" && detailReturnKey && detailReturnKey.startsWith("limits:")
          ? [detailReturnKey, "group:provider"]
          : ["group:provider"];
        state.view = "limits";
        render({ mode: "dialog", keys: preferred });
        return;
      }
    }

    if (nextView === "detail") {
      if (prevView === "limits") {
        detailOpenedFrom = "limits";
        detailReturnKey = triggerKey && triggerKey.startsWith("limits:") ? triggerKey : "group:provider";
      } else {
        detailOpenedFrom = "alert";
        detailReturnKey = triggerKey || "alert:detail";
        if (triggerKey) limitsReturnKey = triggerKey;
      }
      state.view = "detail";
      render({ mode: "dialog", keys: ["detail:back"] });
      return;
    }

    if (nextView === "alert") {
      state.view = "alert";
      if (source === "tools" && triggerKey) {
        render({ mode: "keys", keys: [triggerKey, "head:usage"] });
        return;
      }
      const restoreKeys = prevView === "detail" && detailOpenedFrom === "alert"
        ? [detailReturnKey, "alert:detail", "head:usage", "view:alert"]
        : [limitsReturnKey, "head:usage", "alert:new-chat", "view:alert"];
      render({ mode: "keys", keys: restoreKeys });
    }
  };

  const dismissOverlay = () => {
    if (state.view === "detail" || state.view === "limits") {
      transitionToView("alert", null, "dismiss");
    }
  };

  const stepBackOverlay = () => {
    if (state.view === "detail") {
      if (detailOpenedFrom === "alert") {
        transitionToView("alert", null, "escape");
      } else {
        transitionToView("limits", null, "escape");
      }
      return true;
    }
    if (state.view === "limits") {
      transitionToView("alert", null, "escape");
      return true;
    }
    return false;
  };

  const hideShell = hidden => {
    if (!shell) return;
    shell.inert = hidden;
    shell.style.visibility = hidden ? "hidden" : "";
  };

  const close = () => {
    if (!root || !root.isConnected) return;
    hideShell(false);
    root.remove();
    waitingDialogs.forEach(dialog => {
      if (dialog.isConnected) nativeShowModal.call(dialog);
    });
    waitingDialogs.clear();
    if (externalOpener && externalOpener.isConnected && typeof externalOpener.focus === "function") {
      externalOpener.focus({ preventScroll: true });
    }
    externalOpener = null;
  };

  const trapModalTab = event => {
    if (event.key !== "Tab" || !overlayEl) return;
    const dialog = overlayEl.querySelector('[role="dialog"]');
    if (!dialog) return;
    const active = document.activeElement;
    if (toolsEl && toolsEl.contains(active)) return;
    const items = getFocusableList(dialog);
    if (!items.length) {
      event.preventDefault();
      focusNode(dialog);
      return;
    }
    const first = items[0];
    const last = items[items.length - 1];
    if (!dialog.contains(active)) {
      event.preventDefault();
      focusNode(event.shiftKey ? last : first);
      return;
    }
    if (event.shiftKey && (active === first || active === dialog)) {
      event.preventDefault();
      focusNode(last);
    } else if (!event.shiftKey && active === last) {
      event.preventDefault();
      focusNode(first);
    }
  };

  const attachEvents = target => {
    target.addEventListener("click", event => {
      const leaveBtn = event.target.closest("[data-leave]");
      if (leaveBtn) {
        close();
        return;
      }
      const dismissEl = event.target.closest("[data-dismiss]");
      if (dismissEl) {
        dismissOverlay();
        return;
      }
      const viewBtn = event.target.closest("button[data-view]");
      if (viewBtn) {
        transitionToView(validView(viewBtn.dataset.view), getFocusKey(viewBtn), "tools");
        return;
      }
      const presetBtn = event.target.closest("button[data-preset]");
      if (presetBtn) {
        const nextPreset = validPreset(presetBtn.dataset.preset);
        state.preset = nextPreset;
        state.deviceTz = PRESETS[nextPreset].defaultDeviceTz;
        state.serverTz = PRESETS[nextPreset].defaultServerTz;
        if (nextPreset === "scheduled") state.view = "alert";
        render({ mode: "keys", keys: [getFocusKey(presetBtn)], preserveOverlayScroll: true });
        return;
      }
      const startNewChatBtn = event.target.closest("[data-start-new-chat]");
      if (startNewChatBtn) {
        state.startedNewChat = true;
        render({ mode: "keys", keys: [getFocusKey(startNewChatBtn) || "alert:new-chat"], scope: "log" });
        return;
      }
      const resetNewChatBtn = event.target.closest("[data-reset-new-chat]");
      if (resetNewChatBtn) {
        state.startedNewChat = false;
        render({ mode: "keys", keys: ["alert:new-chat"], scope: "log" });
        return;
      }
      const sidebarChatBtn = event.target.closest("[data-sidebar-chat]");
      if (sidebarChatBtn) {
        state.startedNewChat = sidebarChatBtn.dataset.sidebarChat === "new";
        if (state.view === "alert") {
          render({ mode: "keys", keys: [getFocusKey(sidebarChatBtn)], scope: "log" });
        } else {
          transitionToView("alert", getFocusKey(sidebarChatBtn), "app");
        }
        return;
      }
      const openBtn = event.target.closest("[data-open]");
      if (openBtn) {
        transitionToView(validView(openBtn.dataset.open), getFocusKey(openBtn), "app");
        return;
      }
      const grpBtn = event.target.closest("button[data-group]");
      if (grpBtn) {
        state.groupMode = grpBtn.dataset.group === "account" ? "account" : "provider";
        render({ mode: "keys", keys: [getFocusKey(grpBtn)], scope: "overlay", preserveOverlayScroll: false });
        return;
      }
      const altBtn = event.target.closest("button[data-alt]");
      if (altBtn && !altBtn.disabled) {
        state.selectedAlt = altBtn.dataset.alt;
        render({ mode: "keys", keys: [getFocusKey(altBtn)], scope: "log" });
        return;
      }
      const toggleBtn = event.target.closest("[data-toggle-extra]");
      if (toggleBtn) {
        state.expandedExtra = !state.expandedExtra;
        render({ mode: "keys", keys: [getFocusKey(toggleBtn)], scope: "overlay", preserveOverlayScroll: true });
      }
    });

    target.addEventListener("change", event => {
      const select = event.target.closest("select[data-tz]");
      if (!select) return;
      if (select.dataset.tz === "device") {
        state.deviceTz = validTz(select.value, state.deviceTz);
        render({ mode: "keys", keys: ["tz:device"], preserveOverlayScroll: true });
      } else if (select.dataset.tz === "server") {
        state.serverTz = validTz(select.value, state.serverTz);
        render({ mode: "keys", keys: ["tz:server"], preserveOverlayScroll: true });
      }
    });

    target.addEventListener("toggle", event => {
      const details = event.target;
      if (details && details.matches && details.matches("details.nut-proof")) {
        state.proofOpen = details.open;
      }
    }, true);

    target.addEventListener("keydown", trapModalTab);
  };

  const open = (overrides = {}, standalone = false) => {
    const params = initParams();
    isStandaloneCover = standalone;
    if (!standalone && document.activeElement && (!root || !root.contains(document.activeElement))) {
      externalOpener = document.activeElement;
    }
    resetStateFromParams(params, overrides);
    shell = document.getElementById("root");
    if (!root) {
      root = document.createElement("div");
      root.className = "nut-shell";
      root.dataset.cover = "";
      root.dataset.testid = "settings-usage-time";
      root.setAttribute("role", "main");
      root.setAttribute("aria-label", "사용량 한도와 시각 표시");
      attachEvents(root);
    }
    if (state.isPhone) root.dataset.touch = "";
    else delete root.dataset.touch;
    hideShell(true);
    if (shell) {
      shell.querySelectorAll("dialog:modal").forEach(dialog => {
        dialog.close();
        waitingDialogs.add(dialog);
      });
    }
    if (!root.isConnected) document.body.append(root);
    const hasOverlay = state.view === "limits" || state.view === "detail";
    render(hasOverlay
      ? { mode: "dialog", keys: state.view === "detail" ? ["detail:back"] : ["group:provider"] }
      : { mode: "keys", keys: ["head:usage", "alert:new-chat", "view:alert"] });
  };

  window.addEventListener("keydown", event => {
    if (!root || !root.isConnected) return;
    if (event.key === "Escape") {
      if (stepBackOverlay()) {
        event.preventDefault();
        event.stopImmediatePropagation();
      } else if (!isStandaloneCover) {
        event.preventDefault();
        event.stopImmediatePropagation();
        close();
      }
      return;
    }
    if (event.metaKey || event.ctrlKey) {
      if (["n", "k", ","].includes(event.key.toLowerCase())) event.preventDefault();
      event.stopImmediatePropagation();
    }
  }, true);

  window.addEventListener("nara-open-usage-time", event => {
    open(event && event.detail ? event.detail : {}, false);
  });

  window.NaraUsageTimeReview = {
    open: (overrides = {}) => open(overrides, false),
    close,
    isOpen: () => Boolean(root && root.isConnected),
  };

  const boot = () => {
    const params = initParams();
    const active = params.get("settingsReview") === "usageTime" || params.get("screen") === "usageTime";
    if (!active) return;
    open({}, true);
  };

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", boot, { once: true });
  } else {
    boot();
  }
})();
