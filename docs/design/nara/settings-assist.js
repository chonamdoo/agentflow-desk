(() => {
  const params = new URLSearchParams(window.naraParams || location.search || "");
  const screenParam = params.get("screen") || "";
  const review = params.get("settingsReview") || (screenParam === "suggestFollowup" || screenParam === "readReply" ? screenParam : "");
  if (review !== "suggestFollowup" && review !== "readReply") return;

  const phoneParam = params.get("phone") || "";
  const isPhone = Boolean(phoneParam);
  const surface = params.get("web") === "1"
    ? "web"
    : phoneParam === "web"
      ? "mobileWeb"
      : phoneParam === "ios"
        ? "ios"
        : phoneParam === "android"
          ? "android"
          : "mac";
  const isWebSurface = surface === "web" || surface === "mobileWeb";
  const edge = params.get("state") === "edge";

  const SAMPLE_SHORT = "방금 보고서 초안을 저장했습니다. 다음으로 표지 문구를 확인해 주세요.";
  const SAMPLE_LONG_MD = [
    "# 주간 정리 결과",
    "",
    "이번 주에 요청하신 안내 문구 세 건을 모두 고쳤습니다. 각 화면의 여백과 글자 크기도 승인한 기준에 맞게 다시 확인했습니다. 특히 입력창 위 제안 버튼과 글자 사이 간격을 좁은 화면과 넓은 화면에서 모두 점검했고 잘림이나 가로 넘침이 없음을 확인했습니다.",
    "",
    "```",
    "예시 코드는 읽기에서 제외됩니다.",
    "```",
    "",
    "남은 일은 배포 전 마지막 확인 한 건입니다. 바꾼 문구에 어색한 표현이나 어려운 용어가 없는지 한 번 더 살펴봐 주세요. 설정의 켜짐과 꺼짐 안내가 실제 동작과 일치하는지 확인되면 바로 다음 단계로 넘길 수 있습니다."
  ].join("\n");
  const SAMPLE_LONG_BODY = "이번 주에 요청하신 안내 문구 세 건을 모두 고쳤습니다. 각 화면의 여백과 글자 크기도 승인한 기준에 맞게 다시 확인했습니다. 특히 입력창 위 제안 버튼과 글자 사이 간격을 좁은 화면과 넓은 화면에서 모두 점검했고 잘림이나 가로 넘침이 없음을 확인했습니다. 남은 일은 배포 전 마지막 확인 한 건입니다. 바꾼 문구에 어색한 표현이나 어려운 용어가 없는지 한 번 더 살펴봐 주세요.";
  const FOLLOWUP_SAMPLES = [
    "바뀐 문구만 표로 다시 정리해 주세요",
    "배포 전에 확인할 항목 세 개만 알려 주세요",
    "요약을 두 문장으로 더 줄여 주세요"
  ];

  const state = {
    view: review === "readReply"
      ? "voice46"
      : params.get("assistView") === "chat"
        ? "chat45"
        : "settings45",
    followupsEnabled: true,
    utilityJobFollowups: true,
    utilityJobTitles: true,
    sendOnClick: false,
    providerMode: edge ? "unsupported" : "supported",
    draft: "",
    followupIdx: 0,
    sessionTitle: "주간 안내 문구 정리",
    titleNotice: "",
    counts: {
      utilityCalls: 0,
      suggestionsMade: 2,
      sentTurns: 0
    },
    autoRead: false,
    readContent: "summary",
    readEngine: "browser",
    quietActive: false,
    windowFocused: true,
    longText: true,
    readStatus: edge ? "failed" : "idle",
    menuOpen: false,
    voiceCounts: {
      extractCalls: 0,
      synthCalls: 0,
      playCount: 0
    }
  };

  const esc = v => String(v ?? "").replace(/[&<>"]/g, m => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", "\"": "&quot;" }[m]));
  const icon = (name, size = 18) => (typeof NaraIcons !== "undefined" && typeof NaraIcons.icon === "function" ? NaraIcons.icon(name, size) : "");

  const renderNote = ({ title, sub, kind = "" }) => {
    if (kind === "warn") {
      return `<div class="note0 warn" role="status"><i class="ld warn">${icon("warn", 20)}</i><div><b>${esc(title)}</b><p>${esc(sub)}</p></div></div>`;
    }
    if (typeof NaraParts !== "undefined" && typeof NaraParts.note === "function") {
      return NaraParts.note({ title, sub, kind });
    }
    const ic = { bad: "warn", ok: "ok", off: "cloud" }[kind] || "info";
    const role = kind === "bad" ? "alert" : "status";
    return `<div class="note0 ${kind}" role="${role}"><i class="ld ${kind}">${icon(ic, 20)}</i><div><b>${esc(title)}</b><p>${esc(sub)}</p></div></div>`;
  };

  const renderButton = ({ label, kind = "", size = "", iconName = "", act, testId, disabled }) => {
    const cls = ["b", kind === "primary" ? "p" : kind === "text" ? "q" : "", size === "sm" ? "sm" : ""].filter(Boolean).join(" ");
    const attrs = [
      `type="button"`,
      `class="${cls}"`,
      act ? `data-act="${esc(act)}"` : "",
      testId ? `data-testid="${esc(testId)}"` : "",
      kind === "tonal" ? `data-kind="tonal"` : "",
      disabled ? "disabled" : ""
    ].filter(Boolean).join(" ");
    return `<button ${attrs}>${iconName ? icon(iconName, 14) : ""}<span>${esc(label)}</span></button>`;
  };

  const computeFollowupStatus = (mode = state.providerMode, show = state.followupsEnabled, job = state.utilityJobFollowups) => {
    if (!show) {
      return { badge: "꺼짐", tone: "off", label: "다음 질문 표시 꺼짐", desc: "제안 버튼이 보이지 않으며 새 요청을 보내지 않습니다. 이미 만들어진 제안이 있어도 숨깁니다." };
    }
    if (!job) {
      return { badge: "꺼짐", tone: "off", label: "보조 작업 꺼짐", desc: "표시는 켜져 있지만 보조 작업 허용이 꺼져 있습니다. 새 제안을 만들기 위한 추가 요청은 0건입니다." };
    }
    if (mode === "auto") {
      return { badge: "자동", tone: "info", label: "자동 (모델 호출 없음)", desc: "자동 상태에서는 외부 보조 모델을 부르지 않습니다. 제목은 첫 답변 글에서 만들고, 다음 질문은 새로 만들지 않습니다." };
    }
    if (mode === "unsupported") {
      return { badge: "준비 필요", tone: "warn", label: "미지원 공급자 · 준비 필요", desc: "선택한 공급자는 짧은 한 번 요청을 지원하지 않습니다. 본문 모델로 몰래 바꾸지 않고 멈춥니다." };
    }
    return { badge: "켜짐", tone: "ok", label: "지원 · 사용 가능", desc: "답변이 끝날 때 보조 모델을 따로 불러 최대 4개의 제안을 만듭니다. 공급자에 답변 내용이 추가 전달될 수 있습니다." };
  };

  const stripForSpeechPlain = md => md
    .replace(/```[\s\S]*?```/g, " ")
    .replace(/^#{1,6}\s+/gm, "")
    .replace(/\s+/g, " ")
    .trim();

  const extractSentences220 = plain => {
    const sents = plain.match(/[^.!?]+[.!?]+(\s|$)|[^.!?]+$/g) || [];
    let out = "";
    let count = 0;
    for (const raw of sents) {
      const s = raw.trim();
      if (!s) continue;
      const next = out ? `${out} ${s}` : s;
      if (next.length > 220 || count >= 2) break;
      out = next;
      count += 1;
    }
    return out || `${plain.slice(0, 217)}...`;
  };

  const getSpeechTexts = () => {
    const raw = state.longText ? SAMPLE_LONG_MD : SAMPLE_SHORT;
    const plain = stripForSpeechPlain(raw);
    const isLong = plain.length > 220;
    const extracted = state.readContent === "summary" && isLong ? extractSentences220(plain) : plain;
    const serverExtractText = state.readContent === "summary" && isLong ? raw : "긴 글이 아니므로 서버 문장 추출 요청 없음";
    const externalText = state.readEngine === "external" ? extracted : "브라우저 음성 선택: 외부 음성 합성으로 보내지 않음";
    return { raw, plain, isLong, extracted, serverExtractText, externalText };
  };

  const surfaceLabel = () => {
    if (surface === "mac") return "Mac";
    if (surface === "web") return "웹";
    if (surface === "mobileWeb") return "모바일 웹";
    if (surface === "ios") return "iPhone";
    return "Android";
  };

  const settingsSubtitle = () => {
    if (surface === "mac") return "Mac 앱 설정";
    if (isWebSurface) return "웹 콘솔 설정";
    return "모바일 설정";
  };

  const renderSidebar = () => {
    const item = (id, ic, label, sub) => `
      <button type="button" class="nsa-rw" aria-current="${state.view === id}" data-act="view:${id}" data-testid="assist-nav-${id}">
        <i class="ld">${icon(ic, 18)}</i>
        <span class="nsa-tx"><b>${esc(label)}</b><small>${esc(sub)}</small></span>
      </button>`;
    return `
      <aside class="nsa-side" aria-label="시안 메뉴">
        <div class="nsa-brand">
          ${surface === "mac" ? `<div class="lights" aria-hidden="true"><i></i><i></i><i></i></div>` : `<i class="ld">${icon("globe", 18)}</i>`}
          <span>Nara · ${esc(surfaceLabel())}</span>
        </div>
        <div class="nsa-lab">다음 질문과 보조 작업</div>
        ${item("settings45", "gear", "설정 화면", "상태와 안내 문구")}
        ${item("chat45", "spark", "대화 입력창", "초안 기본 · 8px 간격")}
        <div class="nsa-lab">답변 읽기 (웹 전용)</div>
        ${item("voice46", "say", "답변 메뉴 읽기", isWebSurface ? "한 번 읽기 · 정지" : "웹 전용 범위 안내")}
        <div class="grow"></div>
        <div class="note0 nsa-side-note">
          <i class="ld">${icon("shield", 18)}</i>
          <div>
            <b>합성 데이터</b>
            <p>실제 소리·전송 없이 동작하는 승인 시안입니다.</p>
          </div>
        </div>
      </aside>`;
  };

  const renderSubnav = () => `
    <nav class="nsa-subnav" aria-label="화면 전환">
      <div class="segment" role="group" aria-label="시안 화면 선택">
        <button type="button" class="${state.view === "settings45" ? "on" : ""}" aria-pressed="${state.view === "settings45"}" data-act="view:settings45" data-testid="assist-tab-settings45">다음 질문</button>
        <button type="button" class="${state.view === "chat45" ? "on" : ""}" aria-pressed="${state.view === "chat45"}" data-act="view:chat45" data-testid="assist-tab-chat45">입력창</button>
        <button type="button" class="${state.view === "voice46" ? "on" : ""}" aria-pressed="${state.view === "voice46"}" data-act="view:voice46" data-testid="assist-tab-voice46">답변 읽기</button>
      </div>
    </nav>`;

  const renderSettings45 = () => {
    const st = computeFollowupStatus();
    const provLabel = state.providerMode === "auto"
      ? "자동 (모델 없음)"
      : state.providerMode === "supported"
        ? "기본 공급자 A (지원)"
        : "기본 공급자 B (미지원)";
    const comboRows = [
      ["auto", "자동 (모델 없음)"],
      ["supported", "지원 공급자"],
      ["unsupported", "미지원 공급자"]
    ];
    return `
      <header class="nsa-head">
        <div class="nsa-ti">
          <h1 tabindex="-1">설정 · 다음 질문과 보조 작업</h1>
          <small>${esc(settingsSubtitle())}</small>
        </div>
        <span class="nsa-pill ${st.tone}" data-testid="assist-status-pill">${esc(st.badge)}</span>
      </header>
      ${renderSubnav()}
      <div class="nsa-body"><div class="nsa-log" data-testid="assist-settings-log">
        ${renderNote({
          title: "본문 모델과 보조 작업은 따로 동작합니다",
          sub: "제목 만들기와 다음 질문 제안은 본문 대화 모델·전송과 별개입니다. 보조 모델을 직접 고르면 답변 내용이 선택한 공급자에 추가 전달될 수 있습니다. 자동에서는 외부 보조 모델을 부르지 않습니다.",
          kind: state.providerMode === "unsupported" ? "warn" : ""
        })}
        <section class="nsa-ss">
          <div class="nsa-sh3">
            <h2>다음 질문 제안</h2>
            <p>두 가지 선택과 지원 여부를 함께 확인합니다.</p>
          </div>
          <div class="nsa-card">
            <div class="nsa-fr">
              <div class="nsa-fr-txt">
                <b>다음 질문 버튼 표시</b>
                <small>꺼두면 제안 버튼을 숨기고 새 제안 요청도 보내지 않습니다.</small>
              </div>
              <div class="nsa-fv">
                <span class="nsa-pill ${state.followupsEnabled ? "ok" : "off"}">${state.followupsEnabled ? "켜짐" : "꺼짐"}</span>
                <button type="button" role="switch" aria-label="다음 질문 버튼 표시" aria-checked="${state.followupsEnabled}" class="switch" data-act="toggle:followupsEnabled" data-testid="assist-toggle-followups"><i></i></button>
              </div>
            </div>
            <div class="nsa-fr">
              <div class="nsa-fr-txt">
                <b>누르면 바로 보내기</b>
                <small>${state.sendOnClick ? "켜짐: 제안을 누르면 확인 없이 바로 다음 메시지로 보냅니다." : "꺼짐(기본): 제안을 누르면 입력창에 초안으로만 넣습니다. 직접 수정 뒤 보낼 수 있습니다."}</small>
              </div>
              <div class="nsa-fv">
                <span class="nsa-pill ${state.sendOnClick ? "warn" : "off"}" data-testid="assist-send-mode-pill">${state.sendOnClick ? "즉시 전송" : "초안 기본"}</span>
                <button type="button" role="switch" aria-label="누르면 바로 보내기" aria-checked="${state.sendOnClick}" class="switch" data-act="toggle:sendOnClick" data-testid="assist-toggle-send"><i></i></button>
              </div>
            </div>
          </div>
        </section>

        <section class="nsa-ss">
          <div class="nsa-sh3">
            <h2>보조 작업 (제목 · 제안)</h2>
            <p>현재 상태: ${esc(st.label)}</p>
          </div>
          <div class="nsa-card">
            <div class="nsa-fr">
              <div class="nsa-fr-txt">
                <b>보조 공급자</b>
                <small>${esc(st.desc)}</small>
              </div>
              <div class="nsa-fv">
                <div class="segment" role="group" aria-label="보조 공급자 선택">
                  <button type="button" class="${state.providerMode === "auto" ? "on" : ""}" aria-pressed="${state.providerMode === "auto"}" data-act="prov:auto" data-testid="assist-prov-auto">자동</button>
                  <button type="button" class="${state.providerMode === "supported" ? "on" : ""}" aria-pressed="${state.providerMode === "supported"}" data-act="prov:supported" data-testid="assist-prov-supported">지원</button>
                  <button type="button" class="${state.providerMode === "unsupported" ? "on" : ""}" aria-pressed="${state.providerMode === "unsupported"}" data-act="prov:unsupported" data-testid="assist-prov-unsupported">미지원</button>
                </div>
              </div>
            </div>
            <div class="nsa-fr">
              <div class="nsa-fr-txt">
                <b>다음 질문 만들기 허용</b>
                <small>이미 제안이 있는지는 저장할 때만 확인합니다. 조건이 맞으면 답이 끝날 때마다 추가 요청이 생길 수 있습니다.</small>
              </div>
              <div class="nsa-fv">
                <span class="nsa-pill ${state.utilityJobFollowups ? "ok" : "off"}">${state.utilityJobFollowups ? "켜짐" : "꺼짐"}</span>
                <button type="button" role="switch" aria-label="다음 질문 만들기 허용" aria-checked="${state.utilityJobFollowups}" class="switch" data-act="toggle:utilityJobFollowups" data-testid="assist-toggle-job-followups"><i></i></button>
              </div>
            </div>
            <div class="nsa-fr">
              <div class="nsa-fr-txt">
                <b>대화 제목 자동 만들기 허용</b>
                <small>첫 답변 뒤 제목이 비어 있거나 첫 질문 자동 제목이면 짧게 바꿉니다. 직접 고친 제목은 덮지 않으며 자동에서는 외부 호출이 없습니다.</small>
              </div>
              <div class="nsa-fv">
                <span class="nsa-pill ${state.utilityJobTitles ? "ok" : "off"}">${state.utilityJobTitles ? "켜짐" : "꺼짐"}</span>
                <button type="button" role="switch" aria-label="대화 제목 자동 만들기 허용" aria-checked="${state.utilityJobTitles}" class="switch" data-act="toggle:utilityJobTitles" data-testid="assist-toggle-job-titles"><i></i></button>
              </div>
            </div>
          </div>
          ${state.providerMode === "unsupported" ? renderNote({
            title: "미지원 공급자는 본문 모델로 몰래 바꾸지 않습니다",
            sub: "단발 글 요청을 지원하지 않는 공급자입니다. 다른 지원 공급자를 고르거나 자동으로 두면 외부 보조 요청이 발생하지 않습니다.",
            kind: "warn"
          }) : ""}
        </section>

        <section class="nsa-ss">
          <div class="nsa-sh3">
            <h2>제목 직접 수정 보호</h2>
            <p>늦은 자동 제목 결과가 사람이 고친 제목을 덮어쓰지 않습니다.</p>
          </div>
          <div class="nsa-card nsa-card-pad">
            <div class="nsa-title-row">
              <input class="nsa-title-input" id="nsaTitleInput" aria-label="대화 제목" value="${esc(state.sessionTitle)}" data-testid="assist-title-input">
              ${renderButton({ label: "자동 제목 지연 도착 모의", size: "sm", act: "sim:titleRace", testId: "assist-title-race-btn" })}
            </div>
            ${state.titleNotice ? `<p class="nsa-title-notice" data-testid="assist-title-notice">${esc(state.titleNotice)}</p>` : ""}
          </div>
        </section>

        <section class="nsa-ss">
          <div class="nsa-sh3">
            <h2>기록 분리 (요청 수와 요금은 다릅니다)</h2>
            <p>현재 공급자: ${esc(provLabel)}</p>
          </div>
          <div class="nsa-sim-row">
            ${renderButton({ label: "답변 완료", size: "sm", act: "sim:turn", testId: "assist-sim-turn" })}
            ${renderButton({ label: "제목 수정", size: "sm", act: "sim:titleRace", testId: "assist-sim-title" })}
            ${renderButton({ label: "숫자 초기화", kind: "text", size: "sm", act: "sim:reset45", testId: "assist-sim-reset" })}
            ${renderButton({ label: "입력창 미리 보기", kind: "tonal", size: "sm", iconName: "spark", act: "view:chat45", testId: "assist-open-chat" })}
          </div>
          <div class="nsa-nums">
            <div class="nsa-num-box"><small>지원 여부</small><b>${state.providerMode === "supported" ? "지원" : state.providerMode === "auto" ? "자동" : "미지원"}</b><em>새 확인 요청 없음</em></div>
            <div class="nsa-num-box"><small>보조 호출 수</small><b class="nsa-num" data-testid="assist-count-utility">${state.counts.utilityCalls}건</b><em>본문 전송과 별도</em></div>
            <div class="nsa-num-box"><small>만든 제안 수</small><b class="nsa-num" data-testid="assist-count-suggestions">${state.counts.suggestionsMade}개</b><em>요청 수와 무관</em></div>
            <div class="nsa-num-box"><small>실제 전송 수</small><b class="nsa-num" data-testid="assist-count-sent">${state.counts.sentTurns}건</b><em>초안 클릭은 0건</em></div>
          </div>
        </section>

        <section class="nsa-ss">
          <div class="nsa-sh3">
            <h2>조합별 결과 미리 보기</h2>
            <p>칸을 누르면 위 설정으로 바로 전환됩니다.</p>
          </div>
          <div class="nsa-ft-wrap">
            <table class="nsa-ft">
              <thead>
                <tr><th>공급자 경로</th><th>표시 켜짐 · 보조 켜짐</th><th>표시 켜짐 · 보조 꺼짐</th><th>표시 꺼짐 · 보조 켜짐</th><th>표시 꺼짐 · 보조 꺼짐</th></tr>
              </thead>
              <tbody>
                ${comboRows.map(([m, label]) => `
                  <tr class="${state.providerMode === m ? "active-row" : ""}">
                    <th>${esc(label)}</th>
                    ${[[true, true], [true, false], [false, true], [false, false]].map(([sh, jb]) => {
                      const cs = computeFollowupStatus(m, sh, jb);
                      return `<td><button type="button" class="nsa-pick-cell" data-act="preset:${m}:${sh ? 1 : 0}:${jb ? 1 : 0}" data-testid="assist-preset-${m}-${sh ? 1 : 0}-${jb ? 1 : 0}"><span class="nsa-pill ${cs.tone}">${esc(cs.badge)}</span></button></td>`;
                    }).join("")}
                  </tr>`).join("")}
              </tbody>
            </table>
          </div>
        </section>
      </div></div>`;
  };

  const renderChat45 = () => {
    const st = computeFollowupStatus();
    const prompt = FOLLOWUP_SAMPLES[state.followupIdx % FOLLOWUP_SAMPLES.length];
    const showChip = state.followupsEnabled && state.counts.suggestionsMade > 0;
    return `
      <header class="nsa-head">
        <div class="nsa-ti">
          <h1 tabindex="-1">${esc(state.sessionTitle)}</h1>
          <small>제안 클릭은 초안이 기본입니다</small>
        </div>
        <span class="nsa-pill ${st.tone}" data-testid="assist-chat-status-pill">${esc(st.badge)}</span>
      </header>
      ${renderSubnav()}
      <div class="nsa-body">
        <div class="nsa-log chat" data-testid="assist-chat-log">
          <div class="nsa-me">이번 주 안내 문구에서 고친 내용을 요약해 줘.</div>
          <div class="nsa-say0">
            <div class="nsa-say0-av" aria-hidden="true">N</div>
            <div>
              <div class="nsa-say0-head"><span class="nsa-say0-nm">도우미</span><span class="nsa-pill ok">완료</span></div>
              <p>${esc(SAMPLE_SHORT)}</p>
            </div>
          </div>
          ${renderNote({
            title: state.sendOnClick ? "주의: 즉시 전송이 켜져 있습니다" : "기본 동작: 클릭하면 초안만 넣습니다",
            sub: state.sendOnClick
              ? "아래 제안을 누르면 확인 없이 바로 1건 전송됩니다. 설정에서 언제든 초안 기본으로 돌릴 수 있습니다."
              : "아래 제안을 눌러도 전송되지 않습니다. 입력창에 채워진 글을 고친 뒤 직접 보내기 버튼을 누르세요.",
            kind: state.sendOnClick ? "warn" : ""
          })}
          <div class="nsa-nums">
            <div class="nsa-num-box"><small>보조 호출 수</small><b class="nsa-num">${state.counts.utilityCalls}건</b><em>본문과 별도</em></div>
            <div class="nsa-num-box"><small>만든 제안 수</small><b class="nsa-num">${state.counts.suggestionsMade}개</b><em>기존 제안 재표시</em></div>
            <div class="nsa-num-box"><small>실제 전송 수</small><b class="nsa-num" data-testid="assist-chat-sent-count">${state.counts.sentTurns}건</b><em>초안 입력은 0건</em></div>
            <div class="nsa-num-box"><small>버튼과 입력 간격</small><b class="nsa-num">8px</b><em>승인 기준 유지</em></div>
          </div>
        </div>
        <div class="nsa-foot">
          <div class="nsa-message-dock">
            <div class="nsa-message-box" data-testid="assist-composer-box">
              ${showChip ? `
                <div class="nsa-message-suggestion" data-testid="assist-followup-wrap">
                  <button type="button" class="nsa-followup-btn" data-act="followup:apply" data-testid="assist-followup-btn">
                    <span>${esc(prompt)}</span>
                    <span class="nsa-followup-mode ${state.sendOnClick ? "instant" : ""}">${state.sendOnClick ? "즉시 전송" : "초안 넣기"}</span>
                  </button>
                </div>` : ""}
              <textarea id="nsaDraftTa" class="nsa-comp-ta" rows="2" aria-label="메시지" placeholder="메시지를 입력하세요" data-testid="assist-draft-input">${esc(state.draft)}</textarea>
              <div class="nsa-bar">
                <button type="button" class="nsa-ib" aria-label="첨부" data-act="noop:attach">${icon("plus", 18)}</button>
                <button type="button" class="nsa-to" data-act="followup:next" data-testid="assist-followup-next">${icon("spark", 15)}<span>다른 제안 보기 (${(state.followupIdx % FOLLOWUP_SAMPLES.length) + 1}/${FOLLOWUP_SAMPLES.length})</span></button>
                <span class="grow"></span>
                <button type="button" class="nsa-ib" aria-label="설정 열기" data-act="view:settings45" data-testid="assist-chat-settings-btn">${icon("gear", 18)}</button>
                <button type="button" class="nsa-send" aria-label="보내기" ${state.draft.trim() ? "" : "disabled"} data-act="chat:send" data-testid="assist-send-btn">${icon("up", 18)}</button>
              </div>
            </div>
            <div class="nsa-spec-row">
              <span>경계 간격: <b>8px</b></span>
              <span>버튼 높이: <b>44px 이상</b></span>
              <span>글자 시작점 차이: <b>8px (기준 일치)</b></span>
            </div>
          </div>
        </div>
      </div>`;
  };

  const renderVoice46Native = () => {
    const scopeName = surface === "mac" ? "Mac" : surfaceLabel();
    const isMac = surface === "mac";
    return `
      <header class="nsa-head">
        <div class="nsa-ti">
          <h1 tabindex="-1">답변 읽기 · ${esc(scopeName)} 범위 안내</h1>
          <small>${isMac ? "Mac 음성 기능 확대 없음" : "웹 전용 기능 · 모바일 앱 확대 없음"}</small>
        </div>
        <span class="nsa-pill off" data-testid="assist-voice-scope-pill">웹 전용</span>
      </header>
      ${renderSubnav()}
      <div class="nsa-body"><div class="nsa-log" data-testid="assist-voice-native-log">
        ${renderNote({
          title: `${scopeName} 앱에서는 답변 읽어주기를 새로 추가하지 않습니다`,
          sub: isMac
            ? "이번 시안(#4746)의 수동 한 번 읽기와 정지 메뉴는 웹 전용입니다. Mac 설정의 기존 안내와 같게 웹 콘솔·서버 저장값만 유지합니다."
            : "이번 시안(#4746)의 수동 한 번 읽기와 정지 메뉴는 웹 전용입니다. 기존 서버 저장값만 유지하며 앱 음성 기능은 확대하지 않습니다.",
          kind: "off"
        })}
        <div class="nsa-say0">
          <div class="nsa-say0-av" aria-hidden="true">N</div>
          <div class="nsa-say0-card">
            <div class="nsa-say0-head"><span class="nsa-say0-nm">도우미</span><span class="nsa-pill off">${esc(scopeName)} 기본 답변</span></div>
            <p>${esc(SAMPLE_SHORT)}</p>
            <div class="nsa-say0-actions">
              <button type="button" class="naraMenuTrigger" aria-label="답변 더 보기" aria-haspopup="menu" aria-expanded="${state.menuOpen}" data-act="voice:menu" data-testid="assist-voice-menu-trigger">${icon("dots", 18)}</button>
              <small class="nsa-say0-hint">${esc(scopeName)} 답변 메뉴에는 읽기 항목을 추가하지 않습니다.</small>
            </div>
          </div>
        </div>
        <div class="nsa-card">
          <div class="nsa-fr">
            <div class="nsa-fr-txt">
              <b>응답 읽어주기 (웹 전용)</b>
              <small>${esc(scopeName)} 앱은 음성 읽어주기를 지원하지 않습니다. 자동 읽기는 기본 꺼짐입니다.</small>
            </div>
            <span class="nsa-pill off">자동 꺼짐</span>
          </div>
        </div>
      </div></div>`;
  };

  const renderVoice46Web = () => {
    const texts = getSpeechTexts();
    const autoBlockedReason = !state.autoRead
      ? "자동 읽기가 꺼져 있습니다(기본)."
      : state.quietActive
        ? "조용한 시간이라 자동 재생하지 않습니다."
        : state.windowFocused
          ? "지금 창을 보고 있어 자동 재생 조건과 맞지 않습니다."
          : "조건 충족 시 다음 완료 답변부터 자동 재생됩니다.";
    const statusPill = {
      idle: ["대기", "off"],
      playing: ["한 건 읽는 중", "info"],
      stopped: ["정지됨", "off"],
      failed: ["합성 실패", "bad"]
    }[state.readStatus];

    return `
      <header class="nsa-head">
        <div class="nsa-ti">
          <h1 tabindex="-1">답변 메뉴 · 한 번 읽기 / 정지</h1>
          <small>웹 전용 · 자동 읽기 기본 꺼짐</small>
        </div>
        <span class="nsa-pill ${statusPill[1]}" data-testid="assist-voice-status-pill">${esc(statusPill[0])}</span>
      </header>
      ${renderSubnav()}
      <div class="nsa-body"><div class="nsa-log" data-testid="assist-voice-web-log">
        ${state.readStatus === "failed" ? renderNote({
          title: "음성을 만들지 못했습니다",
          sub: "다른 외부 음성 경로로 자동으로 넘기지 않았습니다. 작성 중인 글과 받아쓰기 내용은 그대로 남아 있습니다.",
          kind: "bad"
        }) : ""}

        <div class="nsa-cond-bar" role="region" aria-label="읽기 조건 예시">
          <div class="nsa-cond-group">
            <span>글 길이</span>
            <div class="segment" role="group" aria-label="글 길이">
              <button type="button" class="${!state.longText ? "on" : ""}" aria-pressed="${!state.longText}" data-act="long:0" data-testid="assist-long-0">짧은 글</button>
              <button type="button" class="${state.longText ? "on" : ""}" aria-pressed="${state.longText}" data-act="long:1" data-testid="assist-long-1">긴 글</button>
            </div>
          </div>
          <div class="nsa-cond-group">
            <span>조용한 시간</span>
            <div class="segment" role="group" aria-label="조용한 시간">
              <button type="button" class="${!state.quietActive ? "on" : ""}" aria-pressed="${!state.quietActive}" data-act="quiet:0" data-testid="assist-quiet-0">아님</button>
              <button type="button" class="${state.quietActive ? "on" : ""}" aria-pressed="${state.quietActive}" data-act="quiet:1" data-testid="assist-quiet-1">적용 중</button>
            </div>
          </div>
          <div class="nsa-cond-group">
            <span>창 상태</span>
            <div class="segment" role="group" aria-label="창 상태">
              <button type="button" class="${state.windowFocused ? "on" : ""}" aria-pressed="${state.windowFocused}" data-act="focus:1" data-testid="assist-focus-1">보는 중</button>
              <button type="button" class="${!state.windowFocused ? "on" : ""}" aria-pressed="${!state.windowFocused}" data-act="focus:0" data-testid="assist-focus-0">다른 창</button>
            </div>
          </div>
        </div>

        <div class="nsa-say0">
          <div class="nsa-say0-av" aria-hidden="true">N</div>
          <div class="nsa-say0-card">
            <div class="nsa-say0-head">
              <span class="nsa-say0-nm">도우미</span>
              <span class="nsa-pill off">${texts.isLong ? "긴 글" : "짧은 글"}</span>
              ${state.readStatus === "playing" ? `<span class="nsa-pill info" data-testid="assist-voice-playing-badge"><span class="nsa-wave" aria-hidden="true"><i></i><i></i><i></i><i></i></span>이 답변 1건만 재생 중(모의)</span>` : ""}
            </div>
            <p>${esc(state.longText ? SAMPLE_LONG_BODY : SAMPLE_SHORT)}</p>
            <div class="nsa-say0-actions">
              <button type="button" class="naraMenuTrigger" aria-label="답변 더 보기" aria-haspopup="menu" aria-expanded="${state.menuOpen}" data-act="voice:menu" data-testid="assist-voice-menu-trigger">${icon("dots", 18)}</button>
              ${state.readStatus === "playing"
                ? renderButton({ label: "읽기 정지", size: "sm", iconName: "stop", act: "voice:stop", testId: "assist-voice-stop-btn" })
                : renderButton({ label: "이 답변 한 번 읽기", size: "sm", iconName: "play", act: "voice:playOne", testId: "assist-voice-play-btn" })}
              ${renderButton({ label: "합성 실패 보기", kind: "text", size: "sm", iconName: "warn", act: "voice:fail", testId: "assist-voice-fail-btn" })}
            </div>
          </div>
        </div>

        <section class="nsa-ss">
          <div class="nsa-sh3">
            <h2>읽기와 전송 범위 확인</h2>
            <p>두 단계의 텍스트를 서로 구분해서 보여 줍니다.</p>
          </div>
          <div class="nsa-split-grid">
            <div class="nsa-payload-box">
              <div class="nsa-payload-head">
                <b>1. 긴 글 서버 문장 추출</b>
                <span class="nsa-pill ${texts.isLong && state.readContent === "summary" ? "warn" : "off"}">${texts.isLong && state.readContent === "summary" ? "서버 전송 대상" : "전송 없음"}</span>
              </div>
              <small>연결 서버가 마크다운·코드를 빼고 앞 2문장(220자 이내)을 추립니다. AI 모델 호출은 0건입니다.</small>
              <p data-testid="assist-extract-text">${esc(texts.serverExtractText)}</p>
            </div>
            <div class="nsa-payload-box">
              <div class="nsa-payload-head">
                <b>2. 외부 합성에 실제 보내는 글</b>
                <span class="nsa-pill ${state.readEngine === "external" ? "warn" : "ok"}">${state.readEngine === "external" ? "외부 전송 대상" : "외부 전송 없음"}</span>
              </div>
              <small>${state.readEngine === "external" ? "외부 음성 합성을 직접 고른 경우에만 아래 텍스트를 보냅니다." : "브라우저 음성을 고르면 외부 합성으로 보내지 않습니다."}</small>
              <p data-testid="assist-external-text">${esc(texts.externalText)}</p>
            </div>
          </div>
        </section>

        <section class="nsa-ss">
          <div class="nsa-sh3">
            <h2>자동 읽기 조건 (기본 꺼짐)</h2>
            <p data-testid="assist-auto-reason">${esc(autoBlockedReason)}</p>
          </div>
          <div class="nsa-card">
            <div class="nsa-fr">
              <div class="nsa-fr-txt">
                <b>자동 읽기 (답변 완료 시)</b>
                <small>수동으로 '지금 한 번 읽기'를 눌러도 이 값은 바뀌지 않습니다.</small>
              </div>
              <div class="nsa-fv">
                <span class="nsa-pill ${state.autoRead ? "ok" : "off"}" data-testid="assist-auto-read-pill">${state.autoRead ? "켜짐" : "꺼짐(기본)"}</span>
                <button type="button" role="switch" aria-label="자동 읽기" aria-checked="${state.autoRead}" class="switch" data-act="toggle:autoRead" data-testid="assist-toggle-auto-read"><i></i></button>
              </div>
            </div>
            <div class="nsa-fr">
              <div class="nsa-fr-txt">
                <b>조용한 시간과 창 상태</b>
                <small>자동 읽기는 조용한 시간·다른 창 조건을 지킵니다. 사용자가 직접 누른 '한 번 읽기'만 예외로 1건 재생합니다.</small>
              </div>
              <div class="nsa-fv">
                <span class="nsa-pill ${state.quietActive ? "warn" : "off"}">${icon("bell", 13)}<span>${state.quietActive ? "조용한 시간 중" : "조용한 시간 아님"}</span></span>
                <span class="nsa-pill ${state.windowFocused ? "off" : "info"}">${icon("pc", 13)}<span>${state.windowFocused ? "창 보는 중" : "다른 창 보는 중"}</span></span>
              </div>
            </div>
            <div class="nsa-fr">
              <div class="nsa-fr-txt">
                <b>읽을 분량 · 음성 경로</b>
                <small>합성이 실패해도 다른 외부 경로로 자동 전환하지 않습니다.</small>
              </div>
              <div class="nsa-fv">
                <div class="segment" role="group" aria-label="읽을 분량">
                  <button type="button" class="${state.readContent === "summary" ? "on" : ""}" aria-pressed="${state.readContent === "summary"}" data-act="rcontent:summary" data-testid="assist-rcontent-summary">요약(220자)</button>
                  <button type="button" class="${state.readContent === "full" ? "on" : ""}" aria-pressed="${state.readContent === "full"}" data-act="rcontent:full" data-testid="assist-rcontent-full">전체</button>
                </div>
                <div class="segment" role="group" aria-label="음성 경로">
                  <button type="button" class="${state.readEngine === "browser" ? "on" : ""}" aria-pressed="${state.readEngine === "browser"}" data-act="rengine:browser" data-testid="assist-rengine-browser">브라우저 음성</button>
                  <button type="button" class="${state.readEngine === "external" ? "on" : ""}" aria-pressed="${state.readEngine === "external"}" data-act="rengine:external" data-testid="assist-rengine-external">외부 합성</button>
                </div>
              </div>
            </div>
          </div>
        </section>

        <div class="nsa-nums three">
          <div class="nsa-num-box"><small>문장 추출 요청</small><b class="nsa-num" data-testid="assist-voice-extract-count">${state.voiceCounts.extractCalls}건</b><em>AI 모델 호출 0건</em></div>
          <div class="nsa-num-box"><small>외부 합성 요청</small><b class="nsa-num" data-testid="assist-voice-synth-count">${state.voiceCounts.synthCalls}건</b><em>실패 시 대체 전송 0건</em></div>
          <div class="nsa-num-box"><small>수동 재생 횟수</small><b class="nsa-num" data-testid="assist-voice-play-count">${state.voiceCounts.playCount}회</b><em>자동 읽기 상태 불변</em></div>
        </div>
      </div></div>`;
  };

  const renderPopupMarkup = () => {
    if (!state.menuOpen || state.view !== "voice46") return "";
    if (!isWebSurface) {
      return `
        <div class="naraPopupBackdrop" data-act="voice:closeMenu"></div>
        <div class="naraPopupMenu" role="menu" aria-label="답변 메뉴" data-testid="assist-voice-menu">
          <div class="naraPopupGroup">계속하기</div>
          <button type="button" class="naraPopupItem" role="menuitem" data-act="noop:quote"><span class="nsa-popup-left">${icon("say", 15)}<span>인용해서 묻기</span></span></button>
          <hr class="naraPopupSep">
          <div class="naraPopupGroup">복사하기</div>
          <button type="button" class="naraPopupItem" role="menuitem" data-act="noop:copy"><span class="nsa-popup-left">${icon("copy", 15)}<span>이 답변 복사</span></span></button>
        </div>`;
    }
    return `
      <div class="naraPopupBackdrop" data-act="voice:closeMenu"></div>
      <div class="naraPopupMenu" role="menu" aria-label="답변 메뉴" data-testid="assist-voice-menu">
        <div class="naraPopupGroup">계속하기</div>
        <button type="button" class="naraPopupItem" role="menuitem" data-act="noop:quote"><span class="nsa-popup-left">${icon("say", 15)}<span>인용해서 묻기</span></span></button>
        <hr class="naraPopupSep">
        <div class="naraPopupGroup">이 답변 읽기 (수동 · 자동 안 바뀜)</div>
        <button type="button" class="naraPopupItem" role="menuitem" data-act="voice:playOne" data-testid="assist-menu-play-one">
          <span class="nsa-popup-left">${icon("play", 15)}<span>지금 한 번 읽기</span></span>
          <small>${state.readEngine === "external" ? "외부 전송" : "기기 내"}</small>
        </button>
        <button type="button" class="naraPopupItem" role="menuitem" ${state.readStatus === "playing" ? "" : "disabled"} data-act="voice:stop" data-testid="assist-menu-stop">
          <span class="nsa-popup-left">${icon("stop", 15)}<span>읽기 정지</span></span>
        </button>
        <hr class="naraPopupSep">
        <div class="naraPopupGroup">복사하기</div>
        <button type="button" class="naraPopupItem" role="menuitem" data-act="noop:copy"><span class="nsa-popup-left">${icon("copy", 15)}<span>이 답변 복사</span></span></button>
      </div>`;
  };

  let root = null;
  let toastEl = null;
  let liveEl = null;
  let toastTimer = null;

  const showToast = msg => {
    if (liveEl) liveEl.textContent = msg;
    if (!toastEl) return;
    toastEl.textContent = msg;
    toastEl.hidden = false;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      if (toastEl) toastEl.hidden = true;
    }, 2600);
  };

  const positionPopup = () => {
    if (!root || !state.menuOpen) return;
    const menu = root.querySelector(".naraPopupMenu");
    const trigger = root.querySelector("[data-act='voice:menu']");
    if (!menu || !trigger) return;
    const pad = 8;
    const tr = trigger.getBoundingClientRect();
    const mr = menu.getBoundingClientRect();
    const maxW = Math.max(160, window.innerWidth - pad * 2);
    const w = Math.min(mr.width || 256, maxW);
    const left = Math.max(pad, Math.min(tr.left, window.innerWidth - w - pad));
    const spaceBelow = window.innerHeight - tr.bottom - pad - 4;
    const spaceAbove = tr.top - pad - 4;
    let top = tr.bottom + 4;
    if (mr.height > spaceBelow && spaceAbove > spaceBelow) {
      top = Math.max(pad, tr.top - mr.height - 4);
    } else if (top + mr.height > window.innerHeight - pad) {
      top = Math.max(pad, window.innerHeight - mr.height - pad);
    }
    menu.style.left = `${Math.round(left)}px`;
    menu.style.top = `${Math.round(top)}px`;
    menu.style.width = `${Math.round(w)}px`;
  };

  const render = (focusMode = "keep", resetScroll = false) => {
    if (!root) return;
    const prevAct = document.activeElement?.dataset?.act || "";
    const prevScroll = resetScroll ? 0 : (root.querySelector(".nsa-log")?.scrollTop || 0);
    let main = "";
    if (state.view === "settings45") main = renderSettings45();
    else if (state.view === "chat45") main = renderChat45();
    else main = isWebSurface ? renderVoice46Web() : renderVoice46Native();
    root.innerHTML = `${renderSidebar()}<main class="nsa-mid">${main}</main>${renderPopupMarkup()}`;
    const log = root.querySelector(".nsa-log");
    if (log && prevScroll > 0) log.scrollTop = prevScroll;
    if (state.menuOpen) positionPopup();

    const ti = root.querySelector("#nsaTitleInput");
    if (ti) {
      ti.addEventListener("input", event => {
        state.sessionTitle = event.target.value;
        state.titleNotice = "";
        const notice = root.querySelector("[data-testid='assist-title-notice']");
        if (notice) notice.remove();
      });
    }
    const ta = root.querySelector("#nsaDraftTa");
    if (ta) {
      ta.addEventListener("input", event => {
        state.draft = event.target.value;
        const sendBtn = root.querySelector("[data-act='chat:send']");
        if (sendBtn) sendBtn.disabled = !state.draft.trim();
      });
    }

    if (focusMode === "title") {
      root.querySelector("h1")?.focus({ preventScroll: true });
    } else if (focusMode === "menu") {
      root.querySelector(".naraPopupMenu [role='menuitem']:not(:disabled)")?.focus({ preventScroll: true });
    } else if (focusMode === "trigger") {
      root.querySelector("[data-act='voice:menu']")?.focus({ preventScroll: true });
    } else if (focusMode === "draft") {
      const field = root.querySelector("#nsaDraftTa");
      if (field) {
        field.focus({ preventScroll: true });
        field.selectionStart = field.selectionEnd = field.value.length;
      }
    } else if (focusMode === "keep" && prevAct) {
      root.querySelector(`[data-act="${CSS.escape(prevAct)}"]`)?.focus({ preventScroll: true });
    }
  };

  const handleAction = act => {
    let focusMode = "keep";
    let resetScroll = false;
    if (act.startsWith("view:")) {
      const nextView = act.slice(5);
      resetScroll = nextView !== state.view;
      state.view = nextView;
      state.menuOpen = false;
      focusMode = "title";
    } else if (act.startsWith("prov:")) {
      state.providerMode = act.slice(5);
    } else if (act.startsWith("quiet:")) {
      state.quietActive = act.slice(6) === "1";
    } else if (act.startsWith("focus:")) {
      state.windowFocused = act.slice(6) === "1";
    } else if (act.startsWith("long:")) {
      state.longText = act.slice(5) === "1";
    } else if (act.startsWith("rcontent:")) {
      state.readContent = act.slice(9);
    } else if (act.startsWith("rengine:")) {
      state.readEngine = act.slice(8);
    } else if (act.startsWith("toggle:")) {
      const key = act.slice(7);
      state[key] = !state[key];
      if (key === "autoRead") {
        showToast(state.autoRead ? "자동 읽기를 켰습니다 (예시)." : "자동 읽기를 껐습니다.");
      }
    } else if (act.startsWith("preset:")) {
      const [, m, sh, jb] = act.split(":");
      state.providerMode = m;
      state.followupsEnabled = sh === "1";
      state.utilityJobFollowups = jb === "1";
      showToast("선택한 조합으로 바꿨습니다.");
    } else if (act === "sim:turn") {
      if (state.followupsEnabled && state.utilityJobFollowups && state.providerMode === "supported") {
        state.counts.utilityCalls += 1;
        state.counts.suggestionsMade += 3;
        showToast("지원 공급자에 보조 요청 1건(모의)을 기록했습니다.");
      } else {
        showToast("조건상 보조 모델 호출 0건입니다.");
      }
    } else if (act === "sim:titleRace") {
      state.titleNotice = `늦게 도착한 자동 제목을 버리고 "${state.sessionTitle || "(직접 입력)"}"을(를) 지켰습니다.`;
      showToast("직접 고친 제목을 보호했습니다.");
    } else if (act === "sim:reset45") {
      state.counts = { utilityCalls: 0, suggestionsMade: 2, sentTurns: 0 };
      state.titleNotice = "";
      showToast("예시 숫자를 초기화했습니다.");
    } else if (act === "followup:next") {
      state.followupIdx = (state.followupIdx + 1) % FOLLOWUP_SAMPLES.length;
    } else if (act === "followup:apply") {
      const prompt = FOLLOWUP_SAMPLES[state.followupIdx % FOLLOWUP_SAMPLES.length];
      if (state.sendOnClick) {
        state.counts.sentTurns += 1;
        state.draft = "";
        showToast("명시적 즉시 전송 설정으로 1건 전송했습니다 (모의).");
      } else {
        state.draft = prompt;
        focusMode = "draft";
        showToast("입력창에 초안으로 넣었습니다. 전송 수는 0건 증가입니다.");
      }
    } else if (act === "chat:send") {
      if (!state.draft.trim()) return;
      state.counts.sentTurns += 1;
      state.draft = "";
      focusMode = "draft";
      showToast("작성한 글을 1건 전송했습니다 (모의).");
    } else if (act === "voice:menu") {
      state.menuOpen = !state.menuOpen;
      focusMode = state.menuOpen ? "menu" : "trigger";
    } else if (act === "voice:closeMenu") {
      state.menuOpen = false;
      focusMode = "trigger";
    } else if (act === "voice:playOne") {
      state.menuOpen = false;
      state.readStatus = "playing";
      const t = getSpeechTexts();
      if (t.isLong && state.readContent === "summary") state.voiceCounts.extractCalls += 1;
      if (state.readEngine === "external") state.voiceCounts.synthCalls += 1;
      state.voiceCounts.playCount += 1;
      focusMode = "trigger";
      showToast("모의 재생: 실제 소리와 외부 전송 없이 상태만 바꿨습니다.");
    } else if (act === "voice:stop") {
      state.menuOpen = false;
      state.readStatus = "stopped";
      focusMode = "trigger";
      showToast("읽기를 멈췄습니다. 늦은 응답은 재생하지 않습니다.");
    } else if (act === "voice:fail") {
      state.menuOpen = false;
      state.readStatus = "failed";
      showToast("합성 실패: 다른 외부 경로로 보내지 않았습니다.");
    } else if (act.startsWith("noop:")) {
      state.menuOpen = false;
      focusMode = state.view === "voice46" ? "trigger" : "keep";
      showToast("시안 예시 동작입니다.");
    }
    render(focusMode, resetScroll);
  };

  const ensureStylesheet = () => {
    const exists = [...document.querySelectorAll('link[rel="stylesheet"]')].some(link =>
      (link.getAttribute("href") || "").includes("settings-assist.css")
    );
    if (exists) return;
    const link = document.createElement("link");
    link.rel = "stylesheet";
    link.href = "settings-assist.css";
    document.head.append(link);
  };

  const boot = () => {
    ensureStylesheet();
    const shell = document.getElementById("root");
    if (shell) {
      shell.inert = true;
      shell.style.visibility = "hidden";
      shell.querySelectorAll("dialog:modal").forEach(dialog => dialog.close());
    }
    const origShowModal = HTMLDialogElement.prototype.showModal;
    HTMLDialogElement.prototype.showModal = function () {
      if (root && root.isConnected && !root.contains(this)) return;
      origShowModal.call(this);
    };

    root = document.createElement("div");
    root.className = "nsa-root";
    root.dataset.testid = "settings-assist-root";
    root.dataset.review = review;
    root.dataset.surface = surface;
    if (isPhone) root.dataset.touch = "";

    toastEl = document.createElement("div");
    toastEl.className = "nsa-toast";
    toastEl.setAttribute("role", "status");
    toastEl.setAttribute("aria-live", "polite");
    toastEl.dataset.testid = "assist-toast";
    toastEl.hidden = true;

    liveEl = document.createElement("p");
    liveEl.className = "nlive";
    liveEl.setAttribute("role", "status");
    liveEl.setAttribute("aria-live", "polite");
    liveEl.dataset.testid = "assist-live";

    root.addEventListener("click", event => {
      const target = event.target.closest("[data-act]");
      if (!target || target.disabled) return;
      handleAction(target.dataset.act);
    });

    window.addEventListener("keydown", event => {
      if (!root || !root.isConnected) return;
      if (event.key === "Escape" && state.menuOpen) {
        event.preventDefault();
        event.stopImmediatePropagation();
        state.menuOpen = false;
        render("trigger");
        return;
      }
      if (state.menuOpen && ["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
        const items = [...root.querySelectorAll(".naraPopupMenu [role='menuitem']:not(:disabled)")];
        if (!items.length) return;
        event.preventDefault();
        const cur = items.indexOf(document.activeElement);
        let next = 0;
        if (event.key === "ArrowDown") next = cur < 0 ? 0 : (cur + 1) % items.length;
        else if (event.key === "ArrowUp") next = cur <= 0 ? items.length - 1 : cur - 1;
        else if (event.key === "End") next = items.length - 1;
        items[next].focus({ preventScroll: true });
      }
    }, true);

    window.addEventListener("resize", () => {
      if (state.menuOpen) positionPopup();
    });

    document.body.append(root, toastEl, liveEl);
    render("title", true);
  };

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", boot, { once: true });
  } else {
    boot();
  }
})();
