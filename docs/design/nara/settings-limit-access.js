(() => {
  const params = new URLSearchParams(window.naraParams || window.location.search || "");
  const review = params.get("settingsReview");
  if (review !== "limitPolicy" && review !== "permissionScope") return;

  const ensureStylesheet = () => {
    if (document.querySelector('link[href*="settings-limit-access.css"]')) return;
    const link = document.createElement("link");
    link.rel = "stylesheet";
    link.href = "settings-limit-access.css";
    (document.head || document.documentElement).append(link);
  };

  ensureStylesheet();

  const surface = params.get("phone") ? "phone" : params.get("web") ? "web" : "mac";
  const screenParam = params.get("screen") || "";
  const targetContentClass = review === "limitPolicy" ? "chatOptions" : "safety";

  const esc = (value) =>
    String(value ?? "").replace(/[&<>"]/g, (ch) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[ch]));

  const icon = (name, size = 16, extraClass = "") => {
    const raw =
      typeof NaraIcons !== "undefined" && typeof NaraIcons.icon === "function"
        ? NaraIcons.icon(name, size)
        : "";
    if (!raw || !extraClass) return raw;
    return raw.replace("<svg", `<svg class="${esc(extraClass)}"`);
  };

  const chip = (label, tone = "") =>
    `<span class="nla-chip${tone ? ` ${tone}` : ""}">${esc(label)}</span>`;

  const noteStrip = (iconName, bodyHtml, tone = "") =>
    `<div class="nla-note${tone ? ` ${tone}` : ""}">${icon(iconName, 16)}<div>${bodyHtml}</div></div>`;

  const kvList = (rows) =>
    `<dl class="nla-kv">${rows
      .map(([k, v, cls = ""]) => `<dt>${esc(k)}</dt><dd${cls ? ` class="${cls}"` : ""}>${esc(v)}</dd>`)
      .join("")}</dl>`;

  const switchControl = ({ label, checked, toggleKey, focusId }) =>
    `<button type="button" class="switch" role="switch" aria-label="${esc(label)}" aria-checked="${String(Boolean(checked))}" data-nla-toggle="${esc(toggleKey)}" data-nla-focus="${esc(focusId)}"><i></i></button>`;

  const actionButton = ({ label, kind = "", action, focusId, iconName = "", danger = false }) => {
    const cls = `b sm${kind === "primary" ? " p" : kind === "text" ? " q" : ""}${danger ? " danger" : ""}`;
    const lead = iconName ? icon(iconName, 13) : "";
    return `<button type="button" class="${cls}" data-nla-action="${esc(action)}" data-nla-focus="${esc(focusId)}">${lead}<span>${esc(label)}</span></button>`;
  };

  const toolBar = (rows) => {
    const rowHtml = rows
      .filter((groups) => groups.length > 0)
      .map(
        (groups) =>
          `<div class="nla-tool-row">${groups
            .map(
              ({ label, ariaLabel, items }) =>
                `<div class="nla-tool-group" role="group" aria-label="${esc(ariaLabel || label)}">` +
                `<span class="nla-tool-label">${esc(label)}</span>` +
                `<div class="nla-tool-seg">${items
                  .map(
                    (it) =>
                      `<button type="button" class="nla-tool-btn" aria-pressed="${String(Boolean(it.active))}" data-nla-set="${esc(it.key)}" data-nla-val="${esc(it.value)}" data-nla-focus="${esc(`${it.key}:${it.value}`)}">${esc(it.label)}</button>`,
                  )
                  .join("")}</div></div>`,
            )
            .join("")}</div>`,
      )
      .join("");
    return `<div class="nla-toolbar" aria-label="시안 상태 전환">${rowHtml}</div>`;
  };

  const optionCard = ({ interactive, selected, title, desc, badgeHtml = "", code = "", choiceValue = "" }) => {
    const dot = `<span class="nla-radio" aria-hidden="true">${selected ? icon("ok", 12) : ""}</span>`;
    const body =
      `<span class="nla-pick-head">${dot}<span class="nla-pick-title">${esc(title)}</span>${badgeHtml}</span>` +
      `<span class="nla-pick-desc">${esc(desc)}</span>` +
      (code ? `<span class="nla-pick-code">${esc(code)}</span>` : "");
    if (interactive) {
      return `<button type="button" class="nla-pick" aria-pressed="${String(Boolean(selected))}" data-nla-set="limitChoice" data-nla-val="${esc(choiceValue)}" data-nla-focus="${esc(`limitChoice:${choiceValue}`)}">${body}</button>`;
    }
    return `<div class="nla-pick" role="listitem" data-selected="${String(Boolean(selected))}">${body}</div>`;
  };

  const initialPreset = ["fresh", "existing_on", "existing_off", "unknown"].includes(params.get("preset"))
    ? params.get("preset")
    : "fresh";

  const presetDefaultChoice = {
    fresh: "notify_only",
    existing_on: "auto_continue",
    existing_off: "manual",
    unknown: "manual",
  };

  const state = {
    limitView: params.get("limitView") === "card" ? "card" : "settings",
    serverMode: params.get("server") === "legacy" ? "legacy" : "supported",
    installPreset: initialPreset,
    limitChoice: presetDefaultChoice[initialPreset],
    legacyAutoRetry: true,
    transientRetry: true,
    advancedOpen: true,
    cardScenario: [
      "auto_scheduled",
      "notify_scheduled",
      "running",
      "unknown",
      "cancel_failed",
      "cancelled",
      "legacy",
    ].includes(params.get("card"))
      ? params.get("card")
      : "auto_scheduled",
    notifPermission: params.get("notif") === "denied" ? "denied" : "granted",
    cardLocalState: null,
    permScenario: [
      "capped_session",
      "project_override",
      "pm_role",
      "unattended",
      "unavailable",
    ].includes(params.get("perm"))
      ? params.get("perm")
      : "capped_session",
    projectOverrideCleared: false,
    notice: "",
  };

  const deviceScopeLabel = () => (surface === "web" ? "이 브라우저" : surface === "phone" ? "이 기기" : "이 Mac");
  const surfaceChatLabel = () => (surface === "web" ? "웹 대화" : surface === "phone" ? "모바일 대화" : "Mac 대화");

  const renderToast = () =>
    state.notice
      ? `<div class="nla-toast" role="status" data-testid="settings-review-toast">${icon("info", 14)}<span>${esc(state.notice)}</span></div>`
      : "";

  const renderLimitSettings = () => {
    const serverRow = [
      {
        label: "보기",
        ariaLabel: "한도 시안 보기 전환",
        items: [
          { key: "limitView", value: "settings", label: "한도 해제 후", active: state.limitView === "settings" },
          { key: "limitView", value: "card", label: "대화 속 한도 카드", active: state.limitView === "card" },
        ],
      },
      {
        label: "서버",
        ariaLabel: "서버 버전",
        items: [
          { key: "serverMode", value: "supported", label: "새 서버", active: state.serverMode === "supported" },
          { key: "serverMode", value: "legacy", label: "구형 서버", active: state.serverMode === "legacy" },
        ],
      },
    ];

    const presetRow =
      state.serverMode === "supported"
        ? [
            {
              label: "이전 설정",
              ariaLabel: "이전 설정 상태",
              items: [
                { key: "installPreset", value: "fresh", label: "새로 설치", active: state.installPreset === "fresh" },
                { key: "installPreset", value: "existing_on", label: "이전에 켬", active: state.installPreset === "existing_on" },
                { key: "installPreset", value: "existing_off", label: "이전에 끔", active: state.installPreset === "existing_off" },
                { key: "installPreset", value: "unknown", label: "확인 불가", active: state.installPreset === "unknown" },
              ],
            },
          ]
        : [];

    const bar = toolBar([serverRow, presetRow]);
    const toast = renderToast();

    if (state.serverMode === "legacy") {
      return `${bar}${toast}
        <section class="nla-section" data-testid="limit-policy-legacy">
          <div class="nla-section-head">
            <div class="nla-section-head-top">
              <h3>에이전트 세션</h3>
              ${chip("구형 서버 · 결합 안내", "warn")}
            </div>
            <p class="nla-section-desc">현재 연결 서버는 한도 후 동작 분리 계약을 지원하지 않습니다. #4730의 결합 안내와 기존 스위치만 표시합니다.</p>
          </div>
          <div class="nla-card">
            ${noteStrip(
              "warn",
              "<strong>구형 서버 안내 (#4730):</strong> 이 스위치는 짧은 일시 오류 재시도와 사용 한도 초기화 후 자동 재개를 함께 제어합니다. 분리 선택(‘직접 계속 · 알림만 · 자동으로 계속’)은 서버 지원 후에만 열립니다.",
              "warn",
            )}
            <div class="nla-row">
              <div class="nla-copy">
                <div class="nla-label">일시적 실패 후 자동 재시도 ${chip("결합 스위치", "muted")}</div>
                <p class="nla-help">API 과부하나 연결 끊김이 나면 20초, 90초, 5분 뒤에 다시 시도합니다. 사용 한도가 차면 Nara를 켜 둔 동안 한도가 풀린 뒤 정해진 계정으로 자동 재개합니다. 끄면 두 동작이 모두 꺼집니다.</p>
              </div>
              ${switchControl({
                label: "일시적 실패 후 자동 재시도",
                checked: state.legacyAutoRetry,
                toggleKey: "legacy",
                focusId: "toggle:legacy",
              })}
            </div>
          </div>
        </section>
        <p class="nla-foot">${icon("info", 14)}<span>독립 예시 화면입니다. 기존 권한·예약·설정 저장은 일어나지 않습니다.</span></p>`;
    }

    const presetMeta = {
      fresh: {
        badge: chip("새로 설치", "needs"),
        text: "처음 설치하면 알림만 보냅니다. 기존에 고른 동작은 유지합니다.",
      },
      existing_on: {
        badge: chip("이전에 켬", "warn"),
        text: "기존 설정(sessions.autoRetry = true)을 묵시적으로 끄지 않고 그대로 보존합니다. 기존 예약도 유지됩니다.",
      },
      existing_off: {
        badge: chip("이전에 끔", "muted"),
        text: "기존 설정(sessions.autoRetry = false)을 ‘직접 계속’으로 보존합니다. 자동 실행으로 확대하지 않습니다.",
      },
      unknown: {
        badge: chip("신규 확인 불가", "bad"),
        text: "신규 설치 여부를 확실히 판별할 수 없어 자동 실행을 기본으로 켜지 않습니다. 현재 값을 확인한 뒤 직접 선택하세요.",
      },
    }[state.installPreset];

    const choices = [
      {
        id: "manual",
        title: "직접 계속",
        badgeHtml: state.installPreset === "existing_off" ? chip("이전에 끔", "muted") : "",
        desc: "예약을 만들지 않고 알림도 보내지 않습니다. 한도가 풀린 뒤 직접 이어서 보냅니다.",
      },
      {
        id: "notify_only",
        title: "알림만",
        badgeHtml: state.installPreset === "fresh" ? chip("기본값", "needs") : "",
        desc: "한도가 풀리면 알려 줍니다. 직접 이어 갈 때까지 작업은 멈춰 있습니다.",
      },
      {
        id: "auto_continue",
        title: "자동으로 계속",
        badgeHtml: state.installPreset === "existing_on" ? chip("이전에 켬", "warn") : "",
        desc: "Nara를 켜 두면 해제 시각 뒤 자동으로 이어서 실행합니다. 추가 요청·비용이 발생할 수 있습니다.",
      },
    ];

    const cardsHtml = choices
      .map((opt) =>
        optionCard({
          interactive: true,
          selected: state.limitChoice === opt.id,
          title: opt.title,
          desc: opt.desc,
          badgeHtml: opt.badgeHtml,
          choiceValue: opt.id,
        }),
      )
      .join("");

    const noteHtml =
      state.limitChoice === "auto_continue"
        ? noteStrip(
            "warn",
            "<strong>자동 실행 비용 주의:</strong> ‘자동으로 계속’은 한도가 풀린 뒤 모델을 다시 호출하므로 추가 요청과 사용량·비용이 발생할 수 있습니다. 특정 대화만 막으려면 대화 속 한도 카드에서 ‘이번 예약만 취소’를 누르세요.",
            "warn",
          )
        : noteStrip("info", "기기 알림이 꺼져 있어도 대화와 확인함에서 한도 상태를 볼 수 있습니다.");

    return `${bar}${toast}
      <section class="nla-section" data-testid="limit-policy-supported">
        <div class="nla-section-head">
          <div class="nla-section-head-top">
            <h3>에이전트 세션</h3>
            ${chip("새 서버", "good")}
          </div>
          <p class="nla-section-desc">기본 설정에서는 사용 한도에 닿았을 때의 동작만 고릅니다. 일시 오류 재시도는 아래 ‘고급’에서 따로 설정합니다.</p>
        </div>
        <div class="nla-card">
          <div class="nla-row">
            <div class="nla-copy">
              <div class="nla-label">사용 한도 도달 후 동작 ${presetMeta.badge}</div>
              <p class="nla-help">${esc(presetMeta.text)}</p>
            </div>
            ${chip("연결 서버 공통", "muted")}
          </div>
          <div class="nla-pick-grid three" role="group" aria-label="사용 한도 도달 후 동작">${cardsHtml}</div>
          ${noteHtml}
        </div>
      </section>
      <details class="nla-adv" data-testid="limit-policy-advanced"${state.advancedOpen ? " open" : ""}>
        <summary>
          <span class="nla-adv-left">${icon("r", 16, "nla-chev")}<span>고급 · 일시 오류 재시도</span></span>
          ${chip("한도 후 동작과 분리", "muted")}
        </summary>
        <div class="nla-row">
          <div class="nla-copy">
            <div class="nla-label">일시적 오류 시 자동 재시도</div>
            <p class="nla-help">서버 과부하·일시 연결 끊김에만 20초, 90초, 5분 뒤에 다시 시도합니다. 사용 한도 도달 후 알림·재개 예약에는 영향을 주지 않습니다.</p>
          </div>
          ${switchControl({
            label: "일시적 오류 시 자동 재시도",
            checked: state.transientRetry,
            toggleKey: "transient",
            focusId: "toggle:transient",
          })}
        </div>
      </details>
      <p class="nla-foot">${icon("info", 14)}<span>시안 로컬 상태만 바뀝니다. 실제 재개·예약·설정 저장은 일어나지 않습니다.</span></p>`;
  };

  const renderLimitCard = () => {
    const scenario = state.cardLocalState || state.cardScenario;
    const bar = toolBar([
      [
        {
          label: "보기",
          ariaLabel: "한도 시안 보기 전환",
          items: [
            { key: "limitView", value: "settings", label: "한도 해제 후", active: state.limitView === "settings" },
            { key: "limitView", value: "card", label: "대화 속 한도 카드", active: state.limitView === "card" },
          ],
        },
        {
          label: "기기 알림 권한",
          ariaLabel: "기기 알림 권한",
          items: [
            { key: "notifPermission", value: "granted", label: "허용", active: state.notifPermission === "granted" },
            { key: "notifPermission", value: "denied", label: "거부", active: state.notifPermission === "denied" },
          ],
        },
      ],
      [
        {
          label: "카드 상태",
          ariaLabel: "카드 상태",
          items: [
            { key: "cardScenario", value: "auto_scheduled", label: "자동 실행 예약됨", active: state.cardScenario === "auto_scheduled" },
            { key: "cardScenario", value: "notify_scheduled", label: "알림만 예약됨", active: state.cardScenario === "notify_scheduled" },
            { key: "cardScenario", value: "running", label: "이미 실행 중", active: state.cardScenario === "running" },
            { key: "cardScenario", value: "unknown", label: "시각 미상", active: state.cardScenario === "unknown" },
            { key: "cardScenario", value: "cancel_failed", label: "취소 실패 · 단절", active: state.cardScenario === "cancel_failed" },
            { key: "cardScenario", value: "cancelled", label: "취소됨 (1건)", active: state.cardScenario === "cancelled" },
            { key: "cardScenario", value: "legacy", label: "구형 서버 (#4730)", active: state.cardScenario === "legacy" },
          ],
        },
      ],
    ]);

    const notifBanner =
      state.notifPermission === "denied"
        ? `<div class="nla-inline-banner plain" role="status">${icon("bell", 16)}<span>${esc(deviceScopeLabel())}의 알림 권한이 거부되어도 이 한도 카드와 왼쪽 <strong>확인함</strong>에서 해제 시각과 예약 상태를 계속 볼 수 있습니다.</span></div>`
        : "";

    const cards = {
      auto_scheduled: {
        iconName: "cal",
        iconTone: "warn",
        title: "예시 프로바이더 · 내 계정 (합성)의 사용 한도가 찼어요",
        badge: chip("자동 실행 예약됨", "warn"),
        desc: "해제 예상 시각과 실제 자동 실행 예정 시각이 다릅니다. Nara를 켜 두면 예약 시각에 이 대화를 이어서 실행합니다.",
        rows: [
          ["한도 해제 예상 시각", "오늘 14:00 (합성)", ""],
          ["실행 예정 시각", "오늘 14:02 (합성 · 2분 여유)", "warn"],
          ["대상 계정", "예시 프로바이더 · 내 계정 (합성)", ""],
          ["예약 범위", "이 대화의 이번 요청 1건만", ""],
        ],
        banner: `<div class="nla-inline-banner"><span><strong>비용 주의:</strong> 자동 실행 시 추가 모델 요청과 사용량·비용이 발생할 수 있습니다.</span></div>`,
        actions:
          actionButton({ label: "이번 예약만 취소", action: "cancel_one", focusId: "action:cancel_one" }) +
          actionButton({ label: "한도 설정", kind: "text", action: "open_limit_settings", focusId: "action:open_limit_settings" }),
      },
      notify_scheduled: {
        iconName: "bell",
        iconTone: "",
        title: "예시 프로바이더 · 내 계정 (합성)의 사용 한도가 찼어요",
        badge: chip("알림만 예약됨", "needs"),
        desc: "한도가 풀리면 알려 줍니다. 직접 이어 갈 때까지 작업은 멈춰 있습니다.",
        rows: [
          ["한도 해제 예상 시각", "오늘 14:00 (합성)", ""],
          ["알림 예정 시각", "오늘 14:01 (합성)", ""],
          ["대상 계정", "예시 프로바이더 · 내 계정 (합성)", ""],
          ["자동 실행", "0건 (알림만)", "muted"],
        ],
        banner: "",
        actions:
          actionButton({ label: "이번 알림만 취소", action: "cancel_notify", focusId: "action:cancel_notify" }) +
          actionButton({ label: "한도 설정", kind: "text", action: "open_limit_settings", focusId: "action:open_limit_settings" }),
      },
      running: {
        iconName: "refresh",
        iconTone: "",
        title: "재개 턴이 이미 실행 중이에요",
        badge: chip("실행 중", "needs"),
        desc: "예약이 이미 시작되어 ‘이번 예약만 취소’로 되돌릴 수 없습니다. 멈추려면 아래 중단 경로를 사용하세요.",
        rows: [
          ["현재 상태", "재개 턴 실행 중 (예약 소비됨)", ""],
          ["시작 시각", "오늘 14:02 (합성)", ""],
          ["대상 계정", "예시 프로바이더 · 내 계정 (합성)", ""],
          ["취소 가능 여부", "불가 · 중단 경로 사용", "muted"],
        ],
        banner: "",
        actions:
          actionButton({ label: "실행 중단", action: "stop_turn", focusId: "action:stop_turn", iconName: "stop", danger: true }) +
          actionButton({ label: "한도 설정", kind: "text", action: "open_limit_settings", focusId: "action:open_limit_settings" }),
      },
      unknown: {
        iconName: "info",
        iconTone: "muted",
        title: "언제 다시 쓸 수 있는지 알 수 없어요",
        badge: chip("시각 미상", "muted"),
        desc: "응답에 한도 해제 시각이 없어 예약을 만들지 않았습니다(자동 실행 0건). 프로바이더의 계정 사용량 화면에서 직접 확인한 뒤 다시 보내세요.",
        rows: [
          ["한도 해제 예상 시각", "미상 (서버 값 없음)", "muted"],
          ["알림 · 실행 예정 시각", "예약 없음", "muted"],
          ["대상 계정", "예시 프로바이더 · 내 계정 (합성)", ""],
          ["직접 확인 방법", "계정 사용량 확인 후 직접 재전송", ""],
        ],
        banner: "",
        actions:
          actionButton({ label: "직접 다시 보내기", action: "manual_retry", focusId: "action:manual_retry", iconName: "refresh" }) +
          actionButton({ label: "한도 설정", kind: "text", action: "open_limit_settings", focusId: "action:open_limit_settings" }),
      },
      cancel_failed: {
        iconName: "warn",
        iconTone: "bad",
        title: "이번 예약을 취소하지 못했어요",
        badge: chip("취소 미확인", "bad"),
        desc: "서버 연결이 끊겼거나 저장 요청이 실패했습니다. 취소 성공으로 처리하지 않았으니 다시 연결된 뒤 상태를 확인하세요.",
        rows: [
          ["한도 해제 예상 시각", "오늘 14:00 (합성)", ""],
          ["실행 예정 시각", "오늘 14:02 (확인 필요)", "bad"],
          ["대상 계정", "예시 프로바이더 · 내 계정 (합성)", ""],
          ["취소 결과", "미확인 (성공 처리 안 함)", "bad"],
        ],
        banner: `<div class="nla-inline-banner bad"><span>저장 실패·연결 단절·이미 끝난 사건은 취소 성공으로 표시하지 않습니다.</span></div>`,
        actions:
          actionButton({ label: "상태 다시 확인", action: "recheck", focusId: "action:recheck", iconName: "refresh" }) +
          actionButton({ label: "한도 설정", kind: "text", action: "open_limit_settings", focusId: "action:open_limit_settings" }),
      },
      cancelled: {
        iconName: "ok",
        iconTone: "muted",
        title: "이 대화의 이번 예약 1건을 취소했어요",
        badge: chip("취소됨", "muted"),
        desc: "다른 기기와 서버 재시작 뒤에도 같은 취소 상태가 유지됩니다. 한도 설정과 다른 대화의 예약은 바뀌지 않습니다.",
        rows: [
          ["한도 해제 예상 시각", "오늘 14:00 (합성)", ""],
          ["예약 상태", "취소됨 (이 대화 1건만)", "muted"],
          ["대상 계정", "예시 프로바이더 · 내 계정 (합성)", ""],
          ["전역 한도 설정", "변경 없음", "muted"],
        ],
        banner: "",
        actions:
          actionButton({ label: "직접 다시 보내기", action: "manual_retry", focusId: "action:manual_retry", iconName: "refresh" }) +
          actionButton({ label: "한도 설정", kind: "text", action: "open_limit_settings", focusId: "action:open_limit_settings" }),
      },
      legacy: {
        iconName: "warn",
        iconTone: "muted",
        title: "예시 프로바이더의 사용 한도가 찼어요",
        badge: chip("구형 서버 (#4730)", "muted"),
        desc: "Nara를 켜 두면 오늘 14:02(합성)에 저절로 이어서 해요. 이 서버는 ‘이번 예약만 취소’ 분리 조작을 지원하지 않습니다.",
        rows: [
          ["초기화 시각", "오늘 14:00 (합성)", ""],
          ["이어 하기 상태", "자동 이어 하기 예약됨 (limitResume)", ""],
          ["대상 계정", "서버 미제공 (표시 생략)", "muted"],
        ],
        banner: "",
        actions: actionButton({
          label: "한도 설정",
          kind: "text",
          action: "open_limit_settings",
          focusId: "action:open_limit_settings",
        }),
      },
    };

    const data = cards[scenario] || cards.auto_scheduled;

    return `${bar}${renderToast()}
      <div class="nla-chat-stack" data-testid="limit-card-preview">
        <div class="nla-chat-head">
          <div class="nla-chat-title-wrap">
            <h3>결제 API 리팩터링</h3>
            <span class="nla-chat-sub">${esc(surfaceChatLabel())} · 예시 프로바이더 · 합성</span>
          </div>
          ${chip("합성 대화", "muted")}
        </div>
        ${notifBanner}
        <div class="nla-me">결제 실패 재시도 분기를 단순화하고 테스트를 돌려줘.</div>
        <div class="nla-say">
          <div class="nla-say-av" aria-hidden="true">${icon("say", 14)}</div>
          <div>
            <div class="nla-say-nm">예시 프로바이더 (합성)</div>
            <div class="nla-say-body">응답을 이어가던 중 사용 한도에 도달해 멈췄습니다. 아래 카드에서 해제 시각과 예약 상태를 확인하세요.</div>
          </div>
        </div>
        <div role="status" class="nla-recovery" data-part="note" data-testid="limit-recovery-card">
          <span class="nla-ico${data.iconTone ? ` ${data.iconTone}` : ""}" aria-hidden="true">${icon(data.iconName, 18)}</span>
          <div class="nla-recovery-main">
            <div class="nla-recovery-head">
              <strong>${esc(data.title)}</strong>
              ${data.badge}
            </div>
            <p class="nla-recovery-desc">${esc(data.desc)}</p>
            ${kvList(data.rows)}
            ${data.banner}
            <details class="nla-raw">
              <summary>오류 원문 보기</summary>
              <div>usage_limit_reached (합성 예시 · 실제 로그 아님)</div>
            </details>
            <div class="nla-acts">${data.actions}</div>
          </div>
        </div>
        <div class="nla-context">
          <div><strong>다른 대화 영향 없음:</strong> ‘API 문서 정리’ 대화의 예약 상태는 변경되지 않습니다.</div>
          <span>예약 · 취소 결과 기준: 연결 서버</span>
        </div>
        <div class="nla-comp-mock" aria-hidden="true">
          <span>메시지를 입력하세요 (독립 예시)</span>
          <span class="nla-comp-send">${icon("up", 14)}</span>
        </div>
      </div>`;
  };

  const renderPermissionScope = () => {
    const bar = toolBar([
      [
        {
          label: "권한 사례",
          ariaLabel: "권한 사례",
          items: [
            { key: "permScenario", value: "capped_session", label: "대화 명시값 · 상한 적용", active: state.permScenario === "capped_session" },
            { key: "permScenario", value: "project_override", label: "프로젝트 예외 · 상속 복귀", active: state.permScenario === "project_override" },
            { key: "permScenario", value: "pm_role", label: "관리 역할 · 읽기 전용", active: state.permScenario === "pm_role" },
            { key: "permScenario", value: "unattended", label: "무인 실행 · 상한 제한", active: state.permScenario === "unattended" },
            { key: "permScenario", value: "unavailable", label: "확인 불가 (단절 · 구버전)", active: state.permScenario === "unavailable" },
          ],
        },
      ],
    ]);

    const cases = {
      capped_session: {
        badge: chip("상한으로 낮춤", "warn"),
        requested: "전체 허용",
        requestedSrc: "대화 명시값",
        effective: "자동",
        effectiveTone: "warn",
        reason: "소유자 상한(‘자동’)을 넘어 실행 직전에 낮췄습니다.",
        chain: [
          ["전체 기본: 자동", ""],
          ["대화 명시: 전체 허용", ""],
          ["소유자 상한: 자동", "cap"],
          ["실제 적용: 자동", "final"],
        ],
        selectedLevel: "full",
        canClearProject: false,
      },
      project_override: state.projectOverrideCleared
        ? {
            badge: chip("상속 복귀됨", "good"),
            requested: "자동",
            requestedSrc: "전체 기본 상속",
            effective: "자동",
            effectiveTone: "good",
            reason: "프로젝트 예외를 지워 이 프로젝트만 전체 기본(‘자동’)을 상속합니다.",
            chain: [
              ["전체 기본: 자동", ""],
              ["프로젝트 예외: 없음", ""],
              ["소유자 상한: 자동", ""],
              ["실제 적용: 자동", "final"],
            ],
            selectedLevel: "auto",
            canClearProject: false,
          }
        : {
            badge: chip("프로젝트 예외", "needs"),
            requested: "승인 필요",
            requestedSrc: "프로젝트 예외 (결제 API 개선)",
            effective: "승인 필요",
            effectiveTone: "",
            reason: "이 프로젝트의 명시값이 전체 기본(‘자동’)보다 우선합니다.",
            chain: [
              ["전체 기본: 자동", ""],
              ["프로젝트 예외: 승인 필요", "final"],
              ["소유자 상한: 자동", ""],
              ["실제 적용: 승인 필요", "final"],
            ],
            selectedLevel: "supervised",
            canClearProject: true,
          },
      pm_role: {
        badge: chip("관리 역할 제한", "muted"),
        requested: "자동",
        requestedSrc: "전체 기본",
        effective: "읽기 전용",
        effectiveTone: "muted",
        reason: "관리 역할(PM)은 대화 명시값이 없으면 ‘읽기 전용’으로 고정됩니다.",
        chain: [
          ["전체 기본: 자동", ""],
          ["역할 규칙(PM): 읽기 전용", "cap"],
          ["실제 적용: 읽기 전용", "final"],
        ],
        selectedLevel: "auto",
        canClearProject: false,
      },
      unattended: {
        badge: chip("무인 상한 적용", "warn"),
        requested: "자동",
        requestedSrc: "프로젝트 기본",
        effective: "승인 필요",
        effectiveTone: "warn",
        reason: "무인 실행(예약 작업)은 무인 실행 상한(‘승인 필요’)을 넘지 못합니다.",
        chain: [
          ["프로젝트 기본: 자동", ""],
          ["무인 실행 상한: 승인 필요", "cap"],
          ["실제 적용: 승인 필요", "final"],
        ],
        selectedLevel: "auto",
        canClearProject: false,
      },
      unavailable: {
        badge: chip("확인 불가", "bad"),
        requested: "자동",
        requestedSrc: "마지막 선택값",
        effective: "확인 불가 (허용 추측 안 함)",
        effectiveTone: "bad",
        reason: "서버 단절 또는 구버전으로 정책 조회 결과를 받지 못했습니다. 설정 조회만으로 작업 시작·권한 확대·저장은 0건입니다.",
        chain: [
          ["마지막 선택: 자동", ""],
          ["정책 조회: 실패", "unknown"],
          ["실제 적용: 확인 불가", "unknown"],
        ],
        selectedLevel: "auto",
        canClearProject: false,
      },
    };

    const current = cases[state.permScenario] || cases.capped_session;

    const chainHtml = current.chain
      .map(
        ([label, cls], idx) =>
          `${idx > 0 ? `<span class="nla-chain-arrow" aria-hidden="true">${icon("r", 12)}</span>` : ""}` +
          `<span class="nla-chain-step${cls ? ` ${cls}` : ""}">${esc(label)}</span>`,
      )
      .join("");

    const levelsHtml = [
      ["read_only", "읽기 전용", "파일을 읽고 점검만 하며 수정하지 않습니다."],
      ["supervised", "승인 필요", "수정과 명령 실행 전에 사람 승인을 묻습니다."],
      ["auto", "자동", "작업 폴더 안 편집과 일반 명령을 허용합니다."],
      ["full", "전체 허용", "모든 확인을 건너뜁니다."],
    ]
      .map(([id, title, desc]) => {
        const active = current.selectedLevel === id;
        const isCapped = state.permScenario === "capped_session" && id === "full";
        const badgeHtml = isCapped ? chip("실제: 자동", "warn") : active ? chip("선택값", "muted") : "";
        return optionCard({
          interactive: false,
          selected: active,
          title,
          desc,
          badgeHtml,
          code: id,
        });
      })
      .join("");

    const projectActionHtml = current.canClearProject
      ? `<div class="nla-acts">${actionButton({
          label: "프로젝트 예외 지우기 (예시)",
          action: "clear_project",
          focusId: "action:clear_project",
        })}</div>`
      : state.permScenario === "project_override" && state.projectOverrideCleared
        ? `<div class="nla-acts">${actionButton({
            label: "예외 다시 보기",
            action: "restore_project",
            focusId: "action:restore_project",
          })}</div>`
        : "";

    const deviceScope = deviceScopeLabel();

    return `${bar}${renderToast()}
      <section class="nla-section" data-testid="permission-scope-policy">
        <div class="nla-section-head">
          <div class="nla-section-head-top">
            <h3>선택한 권한과 실제 허용 범위</h3>
            ${current.badge}
          </div>
          <p class="nla-section-desc">실행 직전 서버 정책 판정(POST /api/policy/evaluate)으로 요청값과 실제 적용값을 함께 보여 줍니다.</p>
        </div>
        <div class="nla-card">
          <div class="nla-row stacked">
            ${kvList([
              ["선택값 (요청)", `${current.requested} · ${current.requestedSrc}`, ""],
              ["실제 허용 범위", current.effective, current.effectiveTone],
              ["사유", current.reason, "muted"],
            ])}
            <div class="nla-chain" aria-label="권한 결정 경로">${chainHtml}</div>
            ${projectActionHtml}
          </div>
          <div class="nla-pick-grid" role="list" aria-label="권한 단계 참고">${levelsHtml}</div>
        </div>
      </section>
      <section class="nla-section" data-testid="permission-scope-table">
        <div class="nla-section-head">
          <div class="nla-section-head-top">
            <h3>설정이 적용되는 곳</h3>
          </div>
          <p class="nla-section-desc">항목마다 실제 적용 범위만 표시합니다. 새 범위나 저장 계층을 임의로 추가하지 않습니다.</p>
        </div>
        <div class="nla-card nla-tbl-wrap">
          <table class="nla-table">
            <thead>
              <tr>
                <th>설정 항목</th>
                <th>적용 범위</th>
                <th>설명</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td><b>소유자 · 무인 실행 권한 상한</b></td>
                <td>${chip("연결 서버")}</td>
                <td>같은 서버를 보는 Mac과 웹이 같은 상한을 공유합니다.</td>
              </tr>
              <tr>
                <td><b>새 대화 기본 권한</b></td>
                <td>${chip("연결 서버")}</td>
                <td>프로젝트 예외와 대화 명시값이 없을 때 상속합니다.</td>
              </tr>
              <tr>
                <td><b>프로젝트 권한 예외</b><small>예: 결제 API 개선 (합성)</small></td>
                <td>${chip("프로젝트", "needs")}</td>
                <td>예외를 지우면 이 프로젝트만 서버 기본 상속으로 돌아갑니다.</td>
              </tr>
              <tr>
                <td><b>이 대화의 요청 권한</b><small>예: 결제 API 리팩터링 (합성)</small></td>
                <td>${chip("대화", "muted")}</td>
                <td>대화별 요청값이 있어도 실행 직전 상한을 다시 적용합니다.</td>
              </tr>
              <tr>
                <td><b>알림 허용</b></td>
                <td>${chip(deviceScope, "warn")}</td>
                <td>서버와 공유하지 않고 현재 기기·브라우저 상태를 따릅니다.</td>
              </tr>
              <tr>
                <td><b>마이크 권한</b></td>
                <td>${chip(deviceScope, "warn")}</td>
                <td>서버와 공유하지 않고 현재 기기 OS·브라우저 상태를 따릅니다.</td>
              </tr>
            </tbody>
          </table>
        </div>
      </section>
      <p class="nla-foot">${icon("info", 14)}<span>조회 전용 예시입니다. 설정 조회만으로 작업 시작·권한 확대·정책 쓰기는 0건입니다.</span></p>`;
  };

  let rootEl = null;
  let hostEl = null;
  let fallbackCoverEl = null;

  const renderIntoRoot = (restoreFocusId = "") => {
    if (!rootEl) return;
    rootEl.innerHTML =
      review === "limitPolicy"
        ? state.limitView === "card"
          ? renderLimitCard()
          : renderLimitSettings()
        : renderPermissionScope();
    if (restoreFocusId) {
      const target = rootEl.querySelector(`[data-nla-focus="${CSS.escape(restoreFocusId)}"]`);
      if (target) target.focus({ preventScroll: true });
    }
  };

  const handleInteraction = (event) => {
    const details = event.target.closest(".nla-adv");
    if (event.type === "toggle" && details) {
      state.advancedOpen = details.open;
      return;
    }
    if (event.type !== "click") return;
    const btn = event.target.closest("button");
    if (!btn || !rootEl || !rootEl.contains(btn)) return;

    const focusId = btn.dataset.nlaFocus || "";
    const setKey = btn.dataset.nlaSet;
    const setVal = btn.dataset.nlaVal;
    const toggleKey = btn.dataset.nlaToggle;
    const actionKey = btn.dataset.nlaAction;

    if (setKey && setVal !== undefined) {
      if (setKey === "limitView") {
        state.limitView = setVal;
        state.cardLocalState = null;
        state.notice = "";
      } else if (setKey === "serverMode") {
        state.serverMode = setVal;
        state.notice = "";
      } else if (setKey === "installPreset") {
        state.installPreset = setVal;
        state.limitChoice = presetDefaultChoice[setVal] || "manual";
        state.notice = "";
      } else if (setKey === "limitChoice") {
        state.limitChoice = setVal;
        state.notice = "예시 선택만 변경했습니다. 실제 설정·예약·권한은 바뀌지 않았습니다.";
      } else if (setKey === "cardScenario") {
        state.cardScenario = setVal;
        state.cardLocalState = null;
        state.notice = "";
      } else if (setKey === "notifPermission") {
        state.notifPermission = setVal;
        state.notice = "";
      } else if (setKey === "permScenario") {
        state.permScenario = setVal;
        state.projectOverrideCleared = false;
        state.notice = "";
      }
      renderIntoRoot(focusId);
      return;
    }

    if (toggleKey === "legacy") {
      state.legacyAutoRetry = !state.legacyAutoRetry;
      state.notice = "구형 결합 스위치 예시 상태만 바꿨습니다. 실제 서버 저장은 0건입니다.";
      renderIntoRoot(focusId);
      return;
    }

    if (toggleKey === "transient") {
      state.transientRetry = !state.transientRetry;
      state.notice = "고급 일시 오류 재시도 예시 상태만 바꿨습니다. 한도 후 동작은 유지됩니다.";
      renderIntoRoot(focusId);
      return;
    }

    if (actionKey === "open_limit_settings") {
      state.limitView = "settings";
      state.cardLocalState = null;
      state.notice = "";
      renderIntoRoot("limitView:settings");
      return;
    }

    if (actionKey === "cancel_one" || actionKey === "cancel_notify") {
      state.cardLocalState = "cancelled";
      state.notice = "예시 취소입니다. 이 대화의 예약 1건만 취소된 모습으로 바꿨습니다(서버 변경 0건).";
      renderIntoRoot("action:manual_retry");
      return;
    }

    if (actionKey === "stop_turn") {
      state.notice = "이미 실행 중이므로 예약 취소 대신 중단 경로를 호출하는 예시입니다(실제 중단 0건).";
      renderIntoRoot(focusId);
      return;
    }

    if (actionKey === "recheck") {
      state.notice = "연결 복구 후 서버의 실제 예약 상태를 다시 조회합니다. 취소 성공으로 바꾸지 않았습니다.";
      renderIntoRoot(focusId);
      return;
    }

    if (actionKey === "manual_retry") {
      state.notice = "직접 다시 보내기 동작 예시입니다. 실제 모델 호출은 0건입니다.";
      renderIntoRoot(focusId);
      return;
    }

    if (actionKey === "clear_project") {
      state.projectOverrideCleared = true;
      state.notice = "프로젝트 예외를 지워 상속으로 돌아간 예시입니다(실제 정책 쓰기 0건).";
      renderIntoRoot("action:restore_project");
      return;
    }

    if (actionKey === "restore_project") {
      state.projectOverrideCleared = false;
      state.notice = "";
      renderIntoRoot("action:clear_project");
    }
  };

  const ensureRoot = () => {
    if (rootEl) return rootEl;
    rootEl = document.createElement("div");
    rootEl.className = "naraLimitAccessRoot";
    rootEl.dataset.testid = `settings-review-${review}`;
    rootEl.dataset.review = review;
    rootEl.dataset.surface = surface;
    rootEl.addEventListener("click", handleInteraction);
    rootEl.addEventListener("toggle", handleInteraction, true);
    return rootEl;
  };

  const detach = () => {
    if (hostEl) {
      hostEl.classList.remove("naraLimitReviewActive");
      hostEl = null;
    }
    if (rootEl && rootEl.isConnected) rootEl.remove();
    if (fallbackCoverEl && fallbackCoverEl.isConnected) fallbackCoverEl.remove();
  };

  const findHost = () => {
    const settingsContent = document.querySelector(`.config .setpage .setcontent.${targetContentClass}`);
    if (settingsContent) return { el: settingsContent, fallback: false };
    if (surface === "phone") {
      const phoneBody = document.querySelector(".phone .phonebody");
      if (phoneBody) return { el: phoneBody, fallback: false };
    }
    if (screenParam === review && !document.querySelector(".config") && document.querySelector(".app")) {
      return { el: document.body, fallback: true };
    }
    return null;
  };

  let syncing = false;
  const sync = () => {
    if (syncing) return;
    syncing = true;
    try {
      const found = findHost();
      if (!found) {
        detach();
        return;
      }
      const root = ensureRoot();
      if (found.fallback) {
        if (hostEl) {
          hostEl.classList.remove("naraLimitReviewActive");
          hostEl = null;
        }
        if (!fallbackCoverEl) {
          fallbackCoverEl = document.createElement("div");
          fallbackCoverEl.className = "nla-fallback-cover";
          fallbackCoverEl.setAttribute("role", "main");
        }
        if (!fallbackCoverEl.isConnected) document.body.append(fallbackCoverEl);
        if (root.parentElement !== fallbackCoverEl) {
          fallbackCoverEl.replaceChildren(root);
          renderIntoRoot();
        }
        return;
      }

      if (fallbackCoverEl && fallbackCoverEl.isConnected) fallbackCoverEl.remove();
      if (hostEl && hostEl !== found.el) {
        hostEl.classList.remove("naraLimitReviewActive");
      }
      hostEl = found.el;
      hostEl.classList.add("naraLimitReviewActive");
      if (root.parentElement !== hostEl) {
        hostEl.append(root);
        renderIntoRoot();
      }
    } finally {
      syncing = false;
    }
  };

  const start = () => {
    sync();
    const target = document.getElementById("root") || document.body;
    if (!target) return;
    const observer = new MutationObserver(sync);
    observer.observe(target, { childList: true, subtree: true });
  };

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", start, { once: true });
  } else {
    start();
  }
})();
