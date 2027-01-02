function mountAccessDetails(host, { review }) {
  const params = urlParams;
  const surface = params.get("phone") ? "phone" : params.get("web") ? "web" : "mac";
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

  const kvList = (rows) =>
    `<dl class="nla-kv">${rows
      .map(([k, v, cls = ""]) => `<dt>${esc(k)}</dt><dd${cls ? ` class="${cls}"` : ""}>${esc(v)}</dd>`)
      .join("")}</dl>`;

  const actionButton = ({ label, kind = "", action, focusId, iconName = "", danger = false }) => {
    const cls = `b sm${kind === "primary" ? " p" : kind === "text" ? " q" : ""}${danger ? " danger" : ""}`;
    const lead = iconName ? icon(iconName, 13) : "";
    return `<button type="button" class="${cls}" data-nla-action="${esc(action)}" data-nla-focus="${esc(focusId)}">${lead}<span>${esc(label)}</span></button>`;
  };

  const optionCard = ({ selected, title, desc, badgeHtml = "", code = "" }) => {
    const dot = `<span class="nla-radio" aria-hidden="true">${selected ? icon("ok", 12) : ""}</span>`;
    const body =
      `<span class="nla-pick-head">${dot}<span class="nla-pick-title">${esc(title)}</span>${badgeHtml}</span>` +
      `<span class="nla-pick-desc">${esc(desc)}</span>` +
      (code ? `<span class="nla-pick-code">${esc(code)}</span>` : "");
    return `<div class="nla-pick" role="listitem" data-selected="${String(Boolean(selected))}">${body}</div>`;
  };

  const state = {
    cardScenario: Object.hasOwn(SettingsCases.definitions.card[1], params.get("card")) ? params.get("card") : "auto_scheduled",
    notifPermission: params.get("notif") === "denied" ? "denied" : "granted",
    cardLocalState: null,
    permScenario: Object.hasOwn(SettingsCases.definitions.perm[1], params.get("perm")) ? params.get("perm") : "capped_session",
    projectOverrideCleared: false,
    notice: "",
  };

  const deviceScopeLabel = () => (surface === "web" ? "이 브라우저" : surface === "phone" ? "이 기기" : "이 Mac");
  const renderToast = () =>
    state.notice
      ? `<div class="nla-toast" role="status" data-testid="settings-review-toast">${icon("info", 14)}<span>${esc(state.notice)}</span></div>`
      : "";

  const renderLimitCard = () => {
    const scenario = state.cardLocalState || state.cardScenario;
    const notifBanner =
      state.notifPermission === "denied"
        ? `<div class="nla-inline-banner plain" role="status">${icon("bell", 16)}<span>${esc(deviceScopeLabel())}의 알림 권한이 거부되어도 이 한도 카드와 왼쪽 <strong>확인함</strong>에서 해제 시각과 예약 상태를 계속 볼 수 있습니다.</span></div>`
        : "";

    const cards = {
      auto_scheduled: {
        iconName: "cal",
        iconTone: "warn",
        title: "이 계정의 사용 한도에 도달했어요",
        badge: chip("자동 실행 예약됨", "warn"),
        desc: "해제 예상 시각과 실제 자동 실행 예정 시각이 다릅니다. Nara를 켜 두면 예약 시각에 이 대화를 이어서 실행합니다.",
        rows: [
          ["한도 해제 예상 시각", "오늘 14:00 (합성)", ""],
          ["실행 예정 시각", "오늘 14:02 (합성 · 2분 여유)", "warn"],
          ["대상 계정", "업무 계정", ""],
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
        title: "이 계정의 사용 한도에 도달했어요",
        badge: chip("알림만 예약됨", "needs"),
        desc: "한도가 풀리면 알려 줍니다. 직접 이어 갈 때까지 작업은 멈춰 있습니다.",
        rows: [
          ["한도 해제 예상 시각", "오늘 14:00 (합성)", ""],
          ["알림 예정 시각", "오늘 14:01 (합성)", ""],
          ["대상 계정", "업무 계정", ""],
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
          ["대상 계정", "업무 계정", ""],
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
          ["대상 계정", "업무 계정", ""],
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
          ["대상 계정", "업무 계정", ""],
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
          ["대상 계정", "업무 계정", ""],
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
        badge: chip("구형 서버", "muted"),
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

    return `${renderToast()}
      <div class="nla-chat-stack" data-testid="limit-card-preview">
        ${notifBanner}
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
      </div>`;
  };

  const renderPermissionScope = () => {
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

    return `${renderToast()}
      <section class="nla-section" data-testid="permission-scope-policy">
        <div class="nla-section-head">
          <div class="nla-section-head-top">
            <h3>선택한 권한과 실제 허용 범위</h3>
            ${current.badge}
          </div>
          <p class="nla-section-desc">선택한 권한과 실행할 때 적용되는 권한을 확인하세요.</p>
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
          <p class="nla-section-desc">여러 기기에 공유하는 설정과 이 기기에만 적용하는 설정을 구분해요.</p>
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

  const rootEl = document.createElement("div");
  const renderIntoRoot = (restoreFocusId = "") => {
    rootEl.innerHTML = review === "limitCard" ? renderLimitCard() : renderPermissionScope();
    if (restoreFocusId) {
      const target = rootEl.querySelector(`[data-nla-focus="${CSS.escape(restoreFocusId)}"]`);
      if (target) target.focus({ preventScroll: true });
    }
  };

  const handleInteraction = (event) => {
    const btn = event.target.closest("button");
    if (!btn || !rootEl || !rootEl.contains(btn)) return;

    const focusId = btn.dataset.nlaFocus || "";
    const actionKey = btn.dataset.nlaAction;

    if (actionKey === "open_limit_settings") {
      window.dispatchEvent(new CustomEvent("nara-limit-settings"));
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

  rootEl.className = "naraLimitAccessRoot";
  rootEl.dataset.review = review === "limitCard" ? "limitPolicy" : review;
  rootEl.dataset.testid = "settings-review-" + rootEl.dataset.review;
  rootEl.dataset.surface = surface;
  rootEl.addEventListener("click", handleInteraction);
  host.append(rootEl);
  renderIntoRoot();
}
