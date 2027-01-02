(() => {
  const params = new URLSearchParams(window.naraParams || "");
  if (params.get("desktopPreview") !== "1" || params.get("phone")) return;

  const ico = (name, size = 15) =>
    typeof NaraIcons !== "undefined" && typeof NaraIcons.icon === "function" && NaraIcons.paths && NaraIcons.paths[name]
      ? NaraIcons.icon(name, size)
      : "";

  const esc = str =>
    String(str)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");

  const CHANNELS = [
    { name: "동네 서점 QR", count: 78, share: "42.4%", copies: 94, approved: 76, canceled: 2, topPoster: "A2 리소그래프", pct: 100 },
    { name: "뉴스레터 링크", count: 52, share: "28.3%", copies: 61, approved: 50, canceled: 2, topPoster: "A2 리소그래프", pct: 67 },
    { name: "소셜 공유", count: 36, share: "19.6%", copies: 42, approved: 33, canceled: 3, topPoster: "A3 타이포그래피", pct: 46 },
    { name: "현장 예약", count: 18, share: "9.8%", copies: 21, approved: 18, canceled: 0, topPoster: "엽서 3종 세트", pct: 23 }
  ];

  const POSTERS = [
    { name: "A2 리소그래프 (민트·코랄)", copies: 112, share: "51.4%", colorVar: "--a1" },
    { name: "A3 타이포그래피 (먹색)", copies: 68, share: "31.2%", colorVar: "--green" },
    { name: "엽서 3종 세트", copies: 38, share: "17.4%", colorVar: "--a5" }
  ];

  const POSTER_SVG = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 420 560" role="img" aria-label="2026 봄 동네 서점 포스터전 A2 시안">
  <rect width="420" height="560" rx="16" fill="#F6F3EC"/>
  <rect x="18" y="18" width="384" height="524" rx="10" fill="none" stroke="#1E242B" stroke-width="1.5"/>
  <text x="38" y="56" font-family="-apple-system, Apple SD Gothic Neo, sans-serif" font-size="12" font-weight="600" fill="#525B66" letter-spacing="1.6">SPRING BOOKSHOP POSTER FAIR · ED. 300</text>
  <circle cx="298" cy="186" r="76" fill="#56DBCA" opacity="0.72"/>
  <circle cx="210" cy="238" r="88" fill="#EF8662" opacity="0.82"/>
  <rect x="52" y="146" width="144" height="144" rx="12" fill="#1E242B"/>
  <text x="72" y="206" font-family="-apple-system, Apple SD Gothic Neo, sans-serif" font-size="38" font-weight="700" fill="#F6F3EC">봄</text>
  <text x="72" y="252" font-family="-apple-system, Apple SD Gothic Neo, sans-serif" font-size="22" font-weight="600" fill="#56DBCA">포스터전</text>
  <text x="38" y="370" font-family="-apple-system, Apple SD Gothic Neo, sans-serif" font-size="30" font-weight="700" fill="#15181C">2026 봄 동네 서점</text>
  <text x="38" y="406" font-family="-apple-system, Apple SD Gothic Neo, sans-serif" font-size="30" font-weight="700" fill="#15181C">포스터 신청 안내</text>
  <line x1="38" y1="432" x2="382" y2="432" stroke="#1E242B" stroke-width="1" opacity="0.25"/>
  <text x="38" y="462" font-family="-apple-system, Apple SD Gothic Neo, sans-serif" font-size="14" font-weight="600" fill="#15181C">2026.05.16 (토) 11:00 – 19:00</text>
  <text x="38" y="486" font-family="-apple-system, Apple SD Gothic Neo, sans-serif" font-size="13" fill="#47505A">연남 생활문화센터 2층 · A2 리소그래프 / A3 / 엽서</text>
  <rect x="38" y="502" width="184" height="24" rx="12" fill="#1E242B"/>
  <text x="52" y="518" font-family="-apple-system, Apple SD Gothic Neo, sans-serif" font-size="11.5" font-weight="600" fill="#F6F3EC">사전 신청 184건 · 218/300부</text>
</svg>`;

  const NOTEBOOK_GRAPH = `<svg viewBox="0 0 420 56" width="100%" height="56" role="img" aria-label="저장된 노트북 수량 확인 막대">
            <rect x="0" y="6" width="420" height="14" rx="7" fill="var(--s3)"></rect>
            <rect x="0" y="6" width="305" height="14" rx="7" fill="var(--green)"></rect>
            <text x="0" y="40" font-size="11.5" fill="var(--fg2)" font-family="ui-monospace, SF Mono, Menlo, monospace">예약 218부 (72.7%)</text>
            <text x="420" y="40" text-anchor="end" font-size="11.5" fill="var(--fg3)" font-family="ui-monospace, SF Mono, Menlo, monospace">잔여 82부 / 초판 300부</text>
          </svg>`;

  const CSV_SOURCE = `채널,신청 건수,비중,예약 부수,승인 완료,취소,대표 포스터
동네 서점 QR,78,42.4%,94,76,2,A2 리소그래프
뉴스레터 링크,52,28.3%,61,50,2,A2 리소그래프
소셜 공유,36,19.6%,42,33,3,A3 타이포그래피
현장 예약,18,9.8%,21,18,0,엽서 3종 세트
합계,184,100.0%,218,177,7,=SUM(D2:D5) 218/300 (72.7%)`;

  const TSV_SOURCE = CSV_SOURCE.split("\n").map(line => line.split(",").join("\t")).join("\n");

  const parseDelimited = (raw, delim) => {
    const rows = raw.trim().split("\n").map(line => line.split(delim));
    return { headers: rows[0] || [], body: rows.slice(1, -1), footer: rows[rows.length - 1] || [] };
  };

  const FORMATS = [
    {
      id: "html",
      label: "HTML",
      fileName: "poster-apply.html",
      kindLabel: "HTML",
      icon: "code",
      notice: { tone: "warn", text: "스크립트와 외부 자료를 차단했어요." },
      source: `<section class="poster-apply">
  <header>
    <span>2026 봄 동네 서점 포스터전</span>
    <h1>포스터 사전 신청 페이지</h1>
    <p>2026.05.16(토) 11:00–19:00 · 연남 생활문화센터 2층</p>
  </header>

  <dl class="summary">
    <div><dt>총 사전 신청</dt><dd>184건 (확정 177 · 취소 7)</dd></div>
    <div><dt>예약 인쇄 부수</dt><dd>218부 / 300부 (72.7%)</dd></div>
  </dl>

  <form aria-label="포스터 신청 양식 (미리 보기)">
    <label>신청자 이름 <input type="text" value="김서연" readonly></label>
    <label>포스터 종류 <input type="text" value="A2 리소그래프 (민트·코랄)" readonly></label>
    <label>수령 방식 <input type="text" value="현장 수령 · 연남 생활문화센터 2층 안내 데스크" readonly></label>
    <label>신청 수량 <input type="text" value="1부 (잔여 82부)" readonly></label>
    <button type="button" disabled>사전 신청 접수 (미리 보기에서는 제출 안 됨)</button>
  </form>

  <table>
    <thead>
      <tr><th>유입 채널</th><th>신청 건수</th><th>예약 부수</th><th>확정</th></tr>
    </thead>
    <tbody>
      <tr><th>동네 서점 QR</th><td>78건</td><td>94부</td><td>76건</td></tr>
      <tr><th>뉴스레터 링크</th><td>52건</td><td>61부</td><td>50건</td></tr>
      <tr><th>소셜 공유</th><td>36건</td><td>42부</td><td>33건</td></tr>
      <tr><th>현장 예약</th><td>18건</td><td>21부</td><td>18건</td></tr>
    </tbody>
  </table>
</section>`
    },
    {
      id: "chart",
      label: "차트",
      fileName: "poster-channel-chart.json",
      kindLabel: "차트",
      icon: "chart",
      notice: { tone: "neutral", text: "저장된 집계 데이터로 그린 읽기 전용 차트예요" },
      source: `{
  "schema": "nara.report.v1",
  "title": "2026 봄 동네 서점 포스터전 신청 집계",
  "asOf": "2026-05-11 14:10 KST",
  "kpis": [
    { "label": "총 신청", "value": 184, "unit": "건", "delta": "+42건" },
    { "label": "예약 부수", "value": 218, "unit": "부", "baseline": "목표 300부" },
    { "label": "목표 달성률", "value": 72.7, "unit": "%", "note": "잔여 82부" }
  ],
  "channels": [
    { "name": "동네 서점 QR", "applications": 78, "copies": 94, "sharePct": 42.4 },
    { "name": "뉴스레터 링크", "applications": 52, "copies": 61, "sharePct": 28.3 },
    { "name": "소셜 공유", "applications": 36, "copies": 42, "sharePct": 19.6 },
    { "name": "현장 예약", "applications": 18, "copies": 21, "sharePct": 9.8 }
  ],
  "posterMix": [
    { "name": "A2 리소그래프 (민트·코랄)", "copies": 112, "sharePct": 51.4 },
    { "name": "A3 타이포그래피 (먹색)", "copies": 68, "sharePct": 31.2 },
    { "name": "엽서 3종 세트", "copies": 38, "sharePct": 17.4 }
  ]
}`
    },
    {
      id: "table",
      label: "표",
      fileName: "poster-registrations.csv",
      kindLabel: "표 (CSV/TSV)",
      icon: "grid",
      notice: { tone: "neutral", text: "수식은 실행하지 않고 문자로만 표시해요" },
      source: CSV_SOURCE
    },
    {
      id: "markdown",
      label: "마크다운",
      fileName: "poster-launch-brief.md",
      kindLabel: "마크다운",
      icon: "card",
      notice: { tone: "neutral", text: "원시 HTML과 외부 이미지 자동 로드를 껐어요" },
      source: `# 2026 봄 동네 서점 포스터전 신청 페이지 요약

> 5일간 사전 신청 **184건**이 모였고, 예약 부수는 **218부**(목표 300부 대비 **72.7%**)입니다.

## 핵심 확인 사항

- **가장 큰 유입 경로**: \`동네 서점 QR\`이 78건(42.4%)으로 1위입니다.
- **인쇄 수량 배분**: A2 리소그래프 112부, A3 타이포그래피 68부, 엽서 3종 세트 38부입니다.
- **남은 수량**: 초판 300부 기준 **82부** 여유가 있어 현장 수령분 50부를 따로 확보할 수 있습니다.

## 배포 전 체크리스트

- [x] 신청 페이지 정적 HTML(\`poster-apply.html\`) 접근성 대비 확인
- [x] 채널별 집계 CSV/TSV(\`poster-registrations.csv\`) 합계 대조 완료
- [ ] 인쇄소 최종 넘기기 전 A2 도련 3mm 재확인

\`\`\`txt
build_summary:
  total_applications = 184 (confirmed=177, canceled=7)
  reserved_copies    = 218 / 300 (72.7%, remaining=82)
  primary_poster     = A2 리소그래프 (51.4%)
\`\`\``
    },
    {
      id: "notebook",
      label: "노트북",
      fileName: "poster-analysis.ipynb",
      kindLabel: "노트북",
      icon: "book",
      notice: { tone: "neutral", text: "저장된 결과만 보여 줘요. 코드는 실행하지 않아요." },
      source: `{
  "nbformat": 4,
  "nbformat_minor": 5,
  "metadata": {
    "language_info": { "name": "python" },
    "read_only_snapshot": true
  },
  "cells": [
    {
      "cell_type": "markdown",
      "source": [
        "# 포스터 신청 집계 검증\\n",
        "저장된 CSV 스냅샷으로 채널별 신청 비중과 인쇄 여유 부수를 확인합니다."
      ]
    },
    {
      "cell_type": "code",
      "execution_count": 1,
      "source": [
        "rows = [\\n",
        "    ('동네 서점 QR', 78, 94, 76, 2),\\n",
        "    ('뉴스레터 링크', 52, 61, 50, 2),\\n",
        "    ('소셜 공유', 36, 42, 33, 3),\\n",
        "    ('현장 예약', 18, 21, 18, 0),\\n",
        "]\\n",
        "total_apps = sum(r[1] for r in rows)\\n",
        "total_copies = sum(r[2] for r in rows)\\n",
        "approved = sum(r[3] for r in rows)\\n",
        "canceled = sum(r[4] for r in rows)\\n",
        "print(f'총 신청 {total_apps}건 · 예약 {total_copies}부 · 달성률 {total_copies/300:.1%}')\\n",
        "print(f'승인 완료 {approved}건 · 취소 {canceled}건 (취소율 {canceled/total_apps:.1%})')"
      ],
      "outputs": [
        {
          "output_type": "stream",
          "name": "stdout",
          "text": [
            "총 신청 184건 · 예약 218부 · 달성률 72.7%\\n",
            "승인 완료 177건 · 취소 7건 (취소율 3.8%)"
          ]
        }
      ]
    },
    {
      "cell_type": "code",
      "execution_count": 2,
      "source": [
        "mix = {'A2 리소그래프': 112, 'A3 타이포그래피': 68, '엽서 3종 세트': 38}\\n",
        "remaining = 300 - sum(mix.values())\\n",
        "assert sum(mix.values()) == total_copies\\n",
        "print(f'OK: 품목 합계 {sum(mix.values())}부 · 초판 잔여 {remaining}부')"
      ],
      "outputs": [
        {
          "output_type": "stream",
          "name": "stdout",
          "text": ["OK: 품목 합계 218부 · 초판 잔여 82부"]
        },
        {
          "output_type": "display_data",
          "data": {
            "text/plain": ["저장된 노트북 수량 확인 막대 (예약 218부 72.7% · 잔여 82부 / 초판 300부)"],
            "image/svg+xml": [${JSON.stringify(NOTEBOOK_GRAPH)}]
          },
          "metadata": {}
        }
      ]
    }
  ]
}`
    },
    {
      id: "svg",
      label: "이미지/SVG",
      fileName: "poster-v2.svg",
      kindLabel: "SVG",
      icon: "img",
      notice: { tone: "neutral", text: "스크립트와 외부 참조를 차단했어요." },
      source: POSTER_SVG
    }
  ];

  const PRIOR_TURNS = [
    {
      q: "이번 포스터전 초판 인쇄 수량과 행사 장소 기준을 먼저 정리해 줘.",
      a: "초판 목표는 300부로 맞췄어요. 행사는 2026.05.16(토) 11:00–19:00 연남 생활문화센터 2층에서 현장 수령 기준으로 진행합니다."
    },
    {
      q: "채널별 유입 경로는 어떤 항목으로 집계할까?",
      a: "동네 서점 QR, 뉴스레터 링크, 소셜 공유, 현장 예약 4개 채널로 나누고 승인 완료·취소 건수를 함께 기록하도록 맞췄어요."
    },
    {
      q: "외부 스크립트나 원격 이미지 없이 읽기 전용 결과물로만 확인할 수 있게 준비해 줘.",
      a: "모든 결과물은 외부 요청과 코드 실행 없이 정적 구조와 저장된 출력만 표시하도록 정리했습니다."
    }
  ];

  const state = {
    formatId: FORMATS.find(item => item.id === params.get("fileKind"))?.id || "html",
    tableDialect: "csv",
    mode: "preview",
    panelOpen: true,
    expanded: false,
    svgZoom: 100,
    selectedChannelIdx: 0,
    findQuery: "",
    findIdx: 0,
    copied: false,
    savedChatScrollTop: null,
    draft: null
  };

  let appEl = null;
  let dockEl = null;
  let dockHostEl = null;
  let outListEl = null;
  let dialogEl = null;
  let toastEl = null;
  let lastExpandTrigger = null;
  let toastTimer = null;
  let copyTimer = null;
  let dockObserver = null;
  let dockAttrObserver = null;
  let listenersBound = false;
  let hasInitialScroll = false;
  let restoringScroll = false;
  let programmaticDockClick = false;
  const composingFindInputs = new WeakSet();
  let wasNarrow = window.innerWidth <= 680;

  const isNarrow = () => window.innerWidth <= 680;

  const getThreadBtn = () => appEl?.querySelector(".titlebar .threadButton") || null;

  const isDockOpen = () => {
    const btn = getThreadBtn();
    if (btn) return btn.getAttribute("aria-expanded") === "true";
    return Boolean(dockEl && !dockEl.hidden);
  };

  const setDockOpen = wantOpen => {
    const btn = getThreadBtn();
    if (!btn) return;
    const cur = btn.getAttribute("aria-expanded") === "true";
    if (cur === wantOpen) return;
    programmaticDockClick = true;
    try {
      btn.click();
    } finally {
      programmaticDockClick = false;
    }
  };

  const syncDockAttr = () => {
    if (!appEl) return;
    appEl.dataset.dockOpen = isDockOpen() ? "true" : "false";
  };

  const isChatVisible = log => Boolean(log && log.clientWidth > 0 && log.clientHeight > 0 && (!isNarrow() || !isDockOpen()));

  const captureChatScroll = () => {
    if (restoringScroll) return;
    const log = document.querySelector(".historyLog");
    if (isChatVisible(log)) {
      state.savedChatScrollTop = log.scrollTop;
    }
  };

  const captureDraft = () => {
    const ta = document.querySelector(".compose textarea");
    if (ta) state.draft = ta.value;
  };

  const setNativeTextareaValue = (textarea, value) => {
    const desc = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, "value");
    if (desc && typeof desc.set === "function") {
      desc.set.call(textarea, value);
    } else {
      textarea.value = value;
    }
    textarea.dispatchEvent(new Event("input", { bubbles: true }));
    textarea.dispatchEvent(new Event("change", { bubbles: true }));
  };

  const restoreOrInitChatScroll = onSettled => {
    const apply = () => {
      const log = appEl?.querySelector(".historyLog");
      if (!isChatVisible(log)) return false;
      restoringScroll = true;
      if (!hasInitialScroll && state.savedChatScrollTop === null) {
        log.scrollTop = log.scrollHeight;
        state.savedChatScrollTop = log.scrollTop;
        hasInitialScroll = true;
      } else if (state.savedChatScrollTop !== null) {
        log.scrollTop = state.savedChatScrollTop;
      }
      log.dispatchEvent(new Event("scroll"));
      restoringScroll = false;
      return true;
    };
    apply();
    requestAnimationFrame(() => {
      apply();
      requestAnimationFrame(() => {
        apply();
        if (typeof onSettled === "function") onSettled();
      });
    });
  };

  const getActiveFormat = () => FORMATS.find(f => f.id === state.formatId) || FORMATS[0];

  const getActiveFileName = () => {
    const f = getActiveFormat();
    if (f.id === "table" && state.tableDialect === "tsv") return "poster-registrations.tsv";
    return f.fileName;
  };

  const getActiveSource = () => {
    const f = getActiveFormat();
    if (f.id === "table" && state.tableDialect === "tsv") return TSV_SOURCE;
    return f.source;
  };

  const showToast = msg => {
    if (!toastEl) return;
    const host = dialogEl && dialogEl.isConnected && dialogEl.open ? dialogEl : appEl;
    if (host && toastEl.parentElement !== host) host.append(toastEl);
    toastEl.textContent = msg;
    toastEl.hidden = false;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      toastEl.hidden = true;
    }, 1800);
  };

  const updateCopyButtons = () => {
    const roots = [dockHostEl, dialogEl].filter(Boolean);
    for (const root of roots) {
      const btn = root.querySelector("[data-fv-copy]");
      if (!btn) continue;
      const next = state.copied ? "true" : "false";
      if (btn.dataset.copied !== next) {
        btn.dataset.copied = next;
        const iconSlot = btn.querySelector(".naraPreviewCopyIcon");
        const labelSlot = btn.querySelector(".naraPreviewCopyLabel");
        if (iconSlot) iconSlot.innerHTML = ico(state.copied ? "ok" : "copy", 14);
        if (labelSlot) labelSlot.textContent = state.copied ? "복사됨" : "복사";
      }
    }
  };

  const fallbackCopy = (text, onDone) => {
    const prevActive = document.activeElement;
    const host = dialogEl && dialogEl.isConnected && dialogEl.open ? dialogEl : document.body;
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.setAttribute("readonly", "");
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    host.appendChild(ta);
    ta.focus({ preventScroll: true });
    ta.select();
    let copied = false;
    try {
      copied = Boolean(document.execCommand("copy"));
    } catch (_) {
      copied = false;
    }
    ta.remove();
    if (prevActive && prevActive.isConnected && typeof prevActive.focus === "function") {
      prevActive.focus({ preventScroll: true });
    }
    if (copied) {
      onDone();
    } else {
      state.copied = false;
      updateCopyButtons();
      showToast("복사할 수 없어요. 원문에서 직접 선택해 주세요.");
    }
  };

  const copyText = (text, label) => {
    const finish = () => {
      if (label !== getActiveFileName()) return;
      state.copied = true;
      updateCopyButtons();
      showToast(`${label} 원문을 복사했어요`);
      clearTimeout(copyTimer);
      copyTimer = setTimeout(() => {
        if (label !== getActiveFileName()) return;
        state.copied = false;
        updateCopyButtons();
      }, 1500);
    };
    if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
      navigator.clipboard.writeText(text).then(finish).catch(() => fallbackCopy(text, finish));
    } else {
      fallbackCopy(text, finish);
    }
  };

  const renderHtmlPreview = () => `
    <div class="naraPreviewPad">
      <div class="naraPreviewHtmlPage">
        <div class="naraPreviewHtmlHero">
          <div class="naraPreviewEyebrow">
            <span class="naraPreviewPill">사전 신청 중</span>
            <span>2026.05.16(토) 11:00–19:00 · 연남 생활문화센터 2층</span>
          </div>
          <h2>2026 봄 동네 서점 포스터전 신청</h2>
          <p>현장 수령할 포스터 종류와 부수를 고르면 접수 번호를 안내해 드려요.</p>
        </div>

        <div class="naraPreviewMetaGrid">
          <div class="naraPreviewMetaBox">
            <small>총 사전 신청</small>
            <strong>184건 · 확정 177건</strong>
          </div>
          <div class="naraPreviewMetaBox">
            <small>예약 인쇄 수량</small>
            <strong>218 / 300부 (72.7%)</strong>
          </div>
        </div>

        <div class="naraPreviewFormBox">
          <div class="naraPreviewFormHead">
            <b>신청 양식 구성</b>
            <span>읽기 전용 미리 보기</span>
          </div>
          <div class="naraPreviewFieldGrid">
            <div class="naraPreviewField"><span>신청자 이름</span><strong>김서연</strong></div>
            <div class="naraPreviewField"><span>포스터 종류</span><strong>A2 리소그래프 (민트·코랄)</strong></div>
            <div class="naraPreviewField"><span>수령 방식</span><strong>현장 수령 · 연남 생활문화센터 2층 안내 데스크</strong></div>
            <div class="naraPreviewField"><span>신청 수량</span><strong>1부 (잔여 82부)</strong></div>
          </div>
          <div class="naraPreviewCtaRow">
            <span class="naraPreviewStaticBtn">사전 신청 접수</span>
            <small>미리 보기에서는 제출되지 않아요</small>
          </div>
        </div>

        <div class="naraPreviewSectionTable">
          <h3>채널별 신청 현황</h3>
          <div class="naraPreviewTableScroll">
            <table class="naraPreviewTable">
              <thead>
                <tr><th>유입 채널</th><th class="naraPreviewNum">신청</th><th class="naraPreviewNum">부수</th><th class="naraPreviewNum">확정</th></tr>
              </thead>
              <tbody>
                ${CHANNELS.map(c => `
                  <tr>
                    <th scope="row">${esc(c.name)}</th>
                    <td class="naraPreviewNum">${c.count}건</td>
                    <td class="naraPreviewNum">${c.copies}부</td>
                    <td class="naraPreviewNum">${c.approved}건</td>
                  </tr>
                `).join("")}
              </tbody>
            </table>
          </div>
        </div>
      </div>
    </div>
  `;

  const renderChartPreview = () => {
    const ch = CHANNELS[state.selectedChannelIdx] || CHANNELS[0];
    return `
      <div class="naraPreviewPad">
        <div class="naraPreviewKpiGrid">
          <div class="naraPreviewKpiCard">
            <small>총 신청</small>
            <strong>184건</strong>
            <span>전주 대비 +42건</span>
          </div>
          <div class="naraPreviewKpiCard">
            <small>예약 부수</small>
            <strong>218부</strong>
            <span>목표 300부 기준</span>
          </div>
          <div class="naraPreviewKpiCard">
            <small>목표 달성률</small>
            <strong>72.7%</strong>
            <span>초판 잔여 82부</span>
          </div>
        </div>

        <section class="naraPreviewReportBox" aria-label="채널별 신청 비교">
          <div class="naraPreviewBoxHead">
            <h3>유입 채널별 신청 건수</h3>
            <span>단위: 건 · 항목을 눌러 세부 수치 확인</span>
          </div>
          <ul class="naraPreviewBarList">
            ${CHANNELS.map((c, idx) => `
              <li>
                <button type="button" class="naraPreviewBarBtn" data-chart-ch="${idx}" aria-pressed="${state.selectedChannelIdx === idx}">
                  <div class="naraPreviewBarLabel">
                    <span>${esc(c.name)}</span>
                    <strong>${c.count}건 (${c.share})</strong>
                  </div>
                  <div class="naraPreviewBarTrack" aria-hidden="true">
                    <span class="naraPreviewBarTick" style="left:25%"></span>
                    <span class="naraPreviewBarTick" style="left:50%"></span>
                    <span class="naraPreviewBarTick" style="left:75%"></span>
                    <div class="naraPreviewBarFill" style="width:${c.pct}%"></div>
                  </div>
                </button>
              </li>
            `).join("")}
          </ul>
          <div class="naraPreviewChartNote">
            <span>선택: <strong>${esc(ch.name)}</strong> · 예약 ${ch.copies}부 · 승인 완료 ${ch.approved}건 · 취소 ${ch.canceled}건</span>
            <span>대표 선택: ${esc(ch.topPoster)}</span>
          </div>
        </section>

        <section class="naraPreviewReportBox" aria-label="포스터 종류별 예약 비율">
          <div class="naraPreviewBoxHead">
            <h3>포스터 종류별 예약 부수 (218부)</h3>
            <span>A2 51.4% · A3 31.2% · 엽서 17.4%</span>
          </div>
          <div class="naraPreviewSvgChart">
            <svg viewBox="0 0 460 116" role="img" aria-label="포스터 종류별 부수 막대 차트">
              <rect x="0" y="10" width="460" height="18" rx="9" fill="var(--s3)"/>
              <rect x="0" y="10" width="236" height="18" rx="9" fill="var(--a1)"/>
              <rect x="239" y="10" width="143" height="18" rx="4" fill="var(--green)"/>
              <rect x="385" y="10" width="75" height="18" rx="9" fill="var(--a5)"/>
              ${POSTERS.map((p, i) => {
                const y = 52 + i * 24;
                return `
                  <circle cx="8" cy="${y - 4}" r="5" fill="var(${p.colorVar})"/>
                  <text x="20" y="${y}" font-size="12.5" fill="var(--fg2)" font-family="-apple-system, Apple SD Gothic Neo, sans-serif">${esc(p.name)}</text>
                  <text x="456" y="${y}" text-anchor="end" font-size="12.5" font-weight="600" fill="var(--fg)" font-family="-apple-system, Apple SD Gothic Neo, sans-serif">${p.copies}부 (${p.share})</text>
                `;
              }).join("")}
            </svg>
          </div>
        </section>
      </div>
    `;
  };

  const renderTablePreview = () => {
    const isTsv = state.tableDialect === "tsv";
    const parsed = parseDelimited(isTsv ? TSV_SOURCE : CSV_SOURCE, isTsv ? "\t" : ",");
    return `
      <div class="naraPreviewPad">
        <div class="naraPreviewTableBar">
          <div class="naraPreviewBoxHead">
            <h3>채널별 포스터 사전 신청 표</h3>
            <span>${isTsv ? "TSV (탭 구분)" : "CSV (쉼표 구분)"} · 4개 채널</span>
          </div>
          <div class="naraPreviewModeGroup" role="group" aria-label="표 구분자">
            <button type="button" data-table-dialect="csv" aria-pressed="${!isTsv}">CSV</button>
            <button type="button" data-table-dialect="tsv" aria-pressed="${isTsv}">TSV</button>
          </div>
        </div>
        <div class="naraPreviewTableScroll">
          <table class="naraPreviewTable">
            <thead>
              <tr>
                ${parsed.headers.map((h, i) => `<th scope="col"${i >= 1 && i <= 5 ? ' class="naraPreviewNum"' : ""}>${esc(h)}</th>`).join("")}
              </tr>
            </thead>
            <tbody>
              ${parsed.body.map(row => `
                <tr>
                  ${row.map((cell, i) => i === 0
                    ? `<th scope="row">${esc(cell)}</th>`
                    : `<td${i >= 1 && i <= 5 ? ' class="naraPreviewNum"' : ""}>${esc(cell)}</td>`
                  ).join("")}
                </tr>
              `).join("")}
            </tbody>
            <tfoot>
              <tr>
                ${parsed.footer.map((cell, i) => i === 0
                  ? `<th scope="row">${esc(cell)}</th>`
                  : `<td${i >= 1 && i <= 5 ? ' class="naraPreviewNum"' : ""}>${esc(cell)}</td>`
                ).join("")}
              </tr>
            </tfoot>
          </table>
        </div>
      </div>
    `;
  };

  const renderMarkdownPreview = () => `
    <div class="naraPreviewPad">
      <div class="naraPreviewMd">
        <h1>2026 봄 동네 서점 포스터전 신청 페이지 요약</h1>
        <blockquote>5일간 사전 신청 <strong>184건</strong>이 모였고, 예약 부수는 <strong>218부</strong>(목표 300부 대비 <strong>72.7%</strong>)입니다.</blockquote>
        <h2>핵심 확인 사항</h2>
        <ul>
          <li><strong>가장 큰 유입 경로</strong>: <code>동네 서점 QR</code>이 78건(42.4%)으로 1위입니다.</li>
          <li><strong>인쇄 수량 배분</strong>: A2 리소그래프 112부, A3 타이포그래피 68부, 엽서 3종 세트 38부입니다.</li>
          <li><strong>남은 수량</strong>: 초판 300부 기준 <strong>82부</strong> 여유가 있어 현장 수령분 50부를 따로 확보할 수 있습니다.</li>
        </ul>
        <h2>배포 전 체크리스트</h2>
        <ul>
          <li>[x] 신청 페이지 정적 HTML(<code>poster-apply.html</code>) 접근성 대비 확인</li>
          <li>[x] 채널별 집계 CSV/TSV(<code>poster-registrations.csv</code>) 합계 대조 완료</li>
          <li>[ ] 인쇄소 최종 넘기기 전 A2 도련 3mm 재확인</li>
        </ul>
        <pre>build_summary:
  total_applications = 184 (confirmed=177, canceled=7)
  reserved_copies    = 218 / 300 (72.7%, remaining=82)
  primary_poster     = A2 리소그래프 (51.4%)</pre>
      </div>
    </div>
  `;

  const renderNotebookPreview = () => `
    <div class="naraPreviewPad">
      <div class="naraPreviewNbCell">
        <div class="naraPreviewNbHead">
          <span class="naraPreviewNbTag">Markdown</span>
          <span>셀 1 / 3 · 저장된 문서</span>
        </div>
        <div class="naraPreviewNbMd">
          <strong>포스터 신청 집계 검증</strong>
          저장된 CSV 스냅샷으로 채널별 신청 비중과 인쇄 여유 부수를 확인합니다.
        </div>
      </div>

      <div class="naraPreviewNbCell">
        <div class="naraPreviewNbHead">
          <span class="naraPreviewNbTag">In [1]</span>
          <span>Python · 저장된 셀 (실행 안 함)</span>
        </div>
        <pre class="naraPreviewNbCode">rows = [
    ('동네 서점 QR', 78, 94, 76, 2),
    ('뉴스레터 링크', 52, 61, 50, 2),
    ('소셜 공유', 36, 42, 33, 3),
    ('현장 예약', 18, 21, 18, 0),
]
total_apps = sum(r[1] for r in rows)
total_copies = sum(r[2] for r in rows)
approved = sum(r[3] for r in rows)
canceled = sum(r[4] for r in rows)
print(f'총 신청 {total_apps}건 · 예약 {total_copies}부 · 달성률 {total_copies/300:.1%}')
print(f'승인 완료 {approved}건 · 취소 {canceled}건 (취소율 {canceled/total_apps:.1%})')</pre>
        <div class="naraPreviewNbOut">
          <span class="naraPreviewNbOutLabel">Out [1] · 저장된 출력 (stdout)</span>
          <pre>총 신청 184건 · 예약 218부 · 달성률 72.7%
승인 완료 177건 · 취소 7건 (취소율 3.8%)</pre>
        </div>
      </div>

      <div class="naraPreviewNbCell">
        <div class="naraPreviewNbHead">
          <span class="naraPreviewNbTag">In [2]</span>
          <span>Python · 저장된 셀 (실행 안 함)</span>
        </div>
        <pre class="naraPreviewNbCode">mix = {'A2 리소그래프': 112, 'A3 타이포그래피': 68, '엽서 3종 세트': 38}
remaining = 300 - sum(mix.values())
assert sum(mix.values()) == total_copies
print(f'OK: 품목 합계 {sum(mix.values())}부 · 초판 잔여 {remaining}부')</pre>
        <div class="naraPreviewNbOut">
          <span class="naraPreviewNbOutLabel">Out [2] · 저장된 출력 (stdout + 정적 그림)</span>
          <pre>OK: 품목 합계 218부 · 초판 잔여 82부</pre>
          ${NOTEBOOK_GRAPH}
        </div>
      </div>
    </div>
  `;

  const renderSvgPreview = isExpanded => {
    const baseW = isExpanded ? 340 : 244;
    const widthPx = Math.round((baseW * state.svgZoom) / 100);
    return `
      <div class="naraPreviewSvgWrap">
        <div class="naraPreviewZoomBar">
          <span>A2 리소그래프 시안 · 420 × 560</span>
          <div class="naraPreviewZoomControls">
            <button type="button" data-svg-zoom="-25" aria-label="축소" title="축소">${ico("minus", 13)}</button>
            <button type="button" data-svg-zoom="reset" aria-label="화면에 맞추기" title="화면에 맞추기">${state.svgZoom}% · 맞춤</button>
            <button type="button" data-svg-zoom="25" aria-label="배율 확대" title="배율 확대">${ico("plus", 13)}</button>
          </div>
        </div>
        <div class="naraPreviewSvgStage">
          <div class="naraPreviewPosterCanvas" style="width:${widthPx}px">${POSTER_SVG}</div>
        </div>
      </div>
    `;
  };

  const renderTableScrollHtml = () => {
    const isTsv = state.tableDialect === "tsv";
    const parsed = parseDelimited(isTsv ? TSV_SOURCE : CSV_SOURCE, isTsv ? "\t" : ",");
    return `
      <table class="naraPreviewTable">
        <thead>
          <tr>
            ${parsed.headers.map((h, i) => `<th scope="col"${i >= 1 && i <= 5 ? ' class="naraPreviewNum"' : ""}>${esc(h)}</th>`).join("")}
          </tr>
        </thead>
        <tbody>
          ${parsed.body.map(row => `
            <tr>
              ${row.map((cell, i) => i === 0
                ? `<th scope="row">${esc(cell)}</th>`
                : `<td${i >= 1 && i <= 5 ? ' class="naraPreviewNum"' : ""}>${esc(cell)}</td>`
              ).join("")}
            </tr>
          `).join("")}
        </tbody>
        <tfoot>
          <tr>
            ${parsed.footer.map((cell, i) => i === 0
              ? `<th scope="row">${esc(cell)}</th>`
              : `<td${i >= 1 && i <= 5 ? ' class="naraPreviewNum"' : ""}>${esc(cell)}</td>`
            ).join("")}
          </tr>
        </tfoot>
      </table>
    `;
  };

  const renderSourceShellHtml = (sourceText, scopeKey) => {
    const lines = sourceText.split("\n");
    return `
      <div class="naraPreviewSourceWrap">
        <div class="naraPreviewSourceBar">
          <div class="naraPreviewFindBox">
            ${ico("search", 13)}
            <input type="search" data-testid="file-viewer-find-input" data-find-input="${scopeKey}" value="${esc(state.findQuery)}" placeholder="파일 안에서 찾기" aria-label="파일 안에서 찾기">
          </div>
          <span class="naraPreviewFindMeta" hidden>
            <span data-testid="file-viewer-find-count"></span>
            <button type="button" data-find-step="-1" disabled aria-label="이전 일치">${ico("up", 13)}</button>
            <button type="button" data-find-step="1" disabled aria-label="다음 일치">${ico("d", 13)}</button>
          </span>
          <span style="font-family:var(--dp-mono);font-size:12px;color:var(--fg4)">${lines.length}줄</span>
        </div>
        <pre class="naraPreviewSourcePre" tabindex="0"><table class="naraPreviewSourceTable"><tbody>${lines.map((line, i) => {
          const ln = i + 1;
          return `<tr data-line="${ln}" data-match="false"><td class="ln">${ln}</td><td class="lc">${esc(line || " ")}</td></tr>`;
        }).join("")}</tbody></table></pre>
      </div>
    `;
  };

  const updateSourceMatches = (viewer, { scrollToMatch = false } = {}) => {
    const wrap = viewer?.querySelector(".naraPreviewSourceWrap");
    if (!wrap) return;
    const lines = getActiveSource().split("\n");
    const q = state.findQuery.trim().toLowerCase();
    const matches = [];
    if (q) {
      lines.forEach((line, idx) => {
        if (line.toLowerCase().includes(q)) matches.push(idx + 1);
      });
    }
    const activeMatchLine = matches.length > 0 ? matches[state.findIdx % matches.length] : null;
    const meta = wrap.querySelector(".naraPreviewFindMeta");
    const countEl = wrap.querySelector('[data-testid="file-viewer-find-count"]');
    const stepBtns = wrap.querySelectorAll("[data-find-step]");
    if (meta) meta.hidden = !q;
    if (countEl) {
      countEl.textContent = !q ? "" : matches.length > 0 ? `${(state.findIdx % matches.length) + 1} / ${matches.length}` : "일치 항목 없음";
    }
    stepBtns.forEach(b => {
      b.disabled = matches.length === 0;
    });
    const prevMatched = wrap.querySelectorAll('tr[data-match="true"]');
    prevMatched.forEach(row => {
      if (Number(row.dataset.line) !== activeMatchLine) row.dataset.match = "false";
    });
    if (activeMatchLine !== null) {
      const activeRow = wrap.querySelector(`tr[data-line="${activeMatchLine}"]`);
      if (activeRow) {
        activeRow.dataset.match = "true";
        if (scrollToMatch) {
          const pre = wrap.querySelector(".naraPreviewSourcePre");
          if (pre) {
            const targetTop = Math.max(0, activeRow.offsetTop - Math.floor((pre.clientHeight - activeRow.offsetHeight) / 2));
            pre.scrollTop = Math.min(targetTop, Math.max(0, pre.scrollHeight - pre.clientHeight));
          }
        }
      }
    }
  };

  const ensureViewerShell = (container, { isExpanded }) => {
    let viewer = container.querySelector(".naraPreviewViewer");
    if (viewer) return viewer;
    container.innerHTML = `
      <section class="naraPreviewViewer htmlResult" data-testid="${isExpanded ? "desktop-preview-expanded" : "desktop-preview-viewer"}" data-format="${state.formatId}">
        <header class="naraPreviewHead">
          <div class="naraPreviewTitleGroup">
            <span class="naraPreviewTitleIcon"></span>
            <span class="naraPreviewFileName"></span>
          </div>
          <div class="naraPreviewActions">
            <div class="naraPreviewModeGroup" role="group" aria-label="보기 방식">
              <button type="button" data-testid="file-viewer-mode-preview" data-fv-mode="preview" aria-pressed="true">미리 보기</button>
              <button type="button" data-testid="file-viewer-mode-source" data-fv-mode="source" aria-pressed="false">원문</button>
            </div>
            <button type="button" class="naraPreviewActionBtn" data-testid="desktop-preview-copy" data-fv-copy="1" data-copied="false" aria-label="원문 복사">
              <span class="naraPreviewCopyIcon">${ico("copy", 14)}</span>
              <span class="naraPreviewCopyLabel">복사</span>
            </button>
            <button type="button" class="naraPreviewActionBtn" data-fv-save="1" aria-label="파일 내려받기">저장</button>
            ${isExpanded
              ? `<button type="button" class="naraPreviewActionBtn" data-testid="desktop-preview-restore" data-fv-close-expand="1" aria-label="복귀">${ico("x", 14)}<span>복귀</span></button>`
              : `<button type="button" class="naraPreviewActionBtn" data-testid="desktop-preview-expand" data-fv-expand="1" aria-label="확대" title="확대">${ico("big", 14)}<span>확대</span></button>`
            }
          </div>
        </header>
        <div class="naraPreviewNotice" data-tone="neutral" role="status">
          <span class="naraPreviewNoticeIcon"></span>
          <span class="naraPreviewNoticeText"></span>
        </div>
        <div class="naraPreviewBody"></div>
      </section>
    `;
    return container.querySelector(".naraPreviewViewer");
  };

  const syncViewerInContainer = (container, { scope, isExpanded, scrollToMatch = false }) => {
    if (!container) return;
    const viewer = ensureViewerShell(container, { isExpanded });
    const f = getActiveFormat();
    const fileName = getActiveFileName();
    const isSource = state.mode === "source";
    const noticeIcon = f.notice.tone === "warn" ? "warn" : "info";
    const expandLabel = f.id === "html" ? "HTML 확대" : `${f.label} 확대`;

    viewer.dataset.format = f.id;
    viewer.setAttribute("aria-label", `${fileName} 결과 보기`);

    const titleIcon = viewer.querySelector(".naraPreviewTitleIcon");
    if (titleIcon && titleIcon.dataset.icon !== f.icon) {
      titleIcon.dataset.icon = f.icon;
      titleIcon.innerHTML = ico(f.icon, 15);
    }
    const nameEl = viewer.querySelector(".naraPreviewFileName");
    if (nameEl) {
      nameEl.textContent = fileName;
      nameEl.title = fileName;
    }

    const previewBtn = viewer.querySelector('[data-fv-mode="preview"]');
    const sourceBtn = viewer.querySelector('[data-fv-mode="source"]');
    if (previewBtn) previewBtn.setAttribute("aria-pressed", String(!isSource));
    if (sourceBtn) sourceBtn.setAttribute("aria-pressed", String(isSource));

    if (!isExpanded) {
      const expandBtn = viewer.querySelector("[data-fv-expand]");
      if (expandBtn) expandBtn.setAttribute("aria-label", expandLabel);
    }

    const noticeEl = viewer.querySelector(".naraPreviewNotice");
    if (noticeEl) {
      noticeEl.hidden = isSource;
      noticeEl.dataset.tone = f.notice.tone;
      const nIcon = noticeEl.querySelector(".naraPreviewNoticeIcon");
      if (nIcon && nIcon.dataset.icon !== noticeIcon) {
        nIcon.dataset.icon = noticeIcon;
        nIcon.innerHTML = ico(noticeIcon, 14);
      }
      const nText = noticeEl.querySelector(".naraPreviewNoticeText");
      if (nText) nText.textContent = f.notice.text;
    }

    const body = viewer.querySelector(".naraPreviewBody");
    if (!body) return;

    const renderKey = isSource ? `source:${fileName}` : `preview:${f.id}`;
    const changed = body.dataset.renderKey !== renderKey;
    if (changed) {
      body.dataset.renderKey = renderKey;
      body.scrollTop = 0;
      body.scrollLeft = 0;
    }
    if (isSource) {
      if (changed) {
        body.innerHTML = renderSourceShellHtml(getActiveSource(), scope);
      }
      const inp = body.querySelector("[data-find-input]");
      if (inp && document.activeElement !== inp && inp.value !== state.findQuery) {
        inp.value = state.findQuery;
      }
      updateSourceMatches(viewer, { scrollToMatch });
    } else if (f.id === "chart") {
      if (changed) {
        body.innerHTML = renderChartPreview();
      } else {
        const ch = CHANNELS[state.selectedChannelIdx] || CHANNELS[0];
        body.querySelectorAll("[data-chart-ch]").forEach(btn => {
          btn.setAttribute("aria-pressed", String(Number(btn.getAttribute("data-chart-ch")) === state.selectedChannelIdx));
        });
        const note = body.querySelector(".naraPreviewChartNote");
        if (note) {
          note.innerHTML = `<span>선택: <strong>${esc(ch.name)}</strong> · 예약 ${ch.copies}부 · 승인 완료 ${ch.approved}건 · 취소 ${ch.canceled}건</span><span>대표 선택: ${esc(ch.topPoster)}</span>`;
        }
      }
    } else if (f.id === "table") {
      const isTsv = state.tableDialect === "tsv";
      if (changed) {
        body.innerHTML = renderTablePreview();
      } else {
        body.querySelectorAll("[data-table-dialect]").forEach(btn => {
          btn.setAttribute("aria-pressed", String(btn.getAttribute("data-table-dialect") === state.tableDialect));
        });
        const sub = body.querySelector(".naraPreviewTableBar .naraPreviewBoxHead span");
        if (sub) sub.textContent = `${isTsv ? "TSV (탭 구분)" : "CSV (쉼표 구분)"} · 4개 채널`;
        const scroll = body.querySelector(".naraPreviewTableScroll");
        if (scroll) scroll.innerHTML = renderTableScrollHtml();
      }
    } else if (f.id === "svg") {
      const baseW = isExpanded ? 340 : 244;
      const widthPx = Math.round((baseW * state.svgZoom) / 100);
      if (changed) {
        body.innerHTML = renderSvgPreview(isExpanded);
      } else {
        const resetBtn = body.querySelector('[data-svg-zoom="reset"]');
        if (resetBtn) resetBtn.textContent = `${state.svgZoom}% · 맞춤`;
        const canvas = body.querySelector(".naraPreviewPosterCanvas");
        if (canvas) canvas.style.width = `${widthPx}px`;
      }
      for (const btn of body.querySelectorAll("[data-svg-zoom]")) {
        const delta = Number(btn.dataset.svgZoom);
        btn.disabled = delta < 0 ? state.svgZoom <= 50 : delta > 0 && state.svgZoom >= 200;
      }
    } else {
      if (changed) {
        if (f.id === "html") body.innerHTML = renderHtmlPreview();
        else if (f.id === "markdown") body.innerHTML = renderMarkdownPreview();
        else if (f.id === "notebook") body.innerHTML = renderNotebookPreview();
      }
    }
  };

  const renderOutList = () => {
    if (!outListEl) return;
    if (!outListEl.children.length) {
      outListEl.innerHTML = FORMATS.map(f => `
        <button type="button" class="naraPreviewOutRow" data-select-format="${f.id}" aria-current="${state.formatId === f.id ? "true" : "false"}">
          <span class="naraPreviewOutIcon">${ico(f.icon, 16)}</span>
          <span class="naraPreviewOutName">${esc(f.fileName)}</span>
          <span class="naraPreviewOutKind">${esc(f.kindLabel)}</span>
        </button>
      `).join("");
      return;
    }
    outListEl.querySelectorAll("[data-select-format]").forEach(btn => {
      btn.setAttribute("aria-current", btn.getAttribute("data-select-format") === state.formatId ? "true" : "false");
    });
  };

  const renderStrip = () => {
    const picker = dockHostEl?.querySelector(".naraPreviewChooser");
    if (picker) picker.value = state.formatId;
    const strip = dockHostEl?.querySelector(".naraPreviewFileStrip");
    if (!strip) return;
    if (!strip.children.length) {
      strip.innerHTML = FORMATS.map(f => `
        <button type="button" class="naraPreviewStripBtn" data-select-format="${f.id}" aria-current="${state.formatId === f.id ? "true" : "false"}">
          ${ico(f.icon, 13)}<span>${esc(f.label)}</span>
        </button>
      `).join("");
      return;
    }
    strip.querySelectorAll("[data-select-format]").forEach(btn => {
      btn.setAttribute("aria-current", btn.getAttribute("data-select-format") === state.formatId ? "true" : "false");
    });
  };

  const renderViewer = ({ scrollToMatch = false } = {}) => {
    if (!dockHostEl) return;
    const mountEl = dockHostEl.querySelector(".naraPreviewViewerMount");
    syncViewerInContainer(mountEl, { scope: "dock", isExpanded: false, scrollToMatch });
    if (dialogEl && state.expanded) {
      syncViewerInContainer(dialogEl, { scope: "expanded", isExpanded: true, scrollToMatch });
      if (!dialogEl.open && typeof dialogEl.showModal === "function") {
        dialogEl.showModal();
        const closeBtn = dialogEl.querySelector("[data-fv-close-expand]");
        if (closeBtn) closeBtn.focus({ preventScroll: true });
      }
    }
    updateCopyButtons();
    renderOutList();
    renderStrip();
    syncDockAttr();
  };

  const reconcileDockWithState = () => {
    if (!appEl || !appEl.isConnected) return;
    if (isDockOpen() !== state.panelOpen) {
      setDockOpen(state.panelOpen);
    }
    syncDockAttr();
  };

  const openExpanded = triggerEl => {
    lastExpandTrigger = triggerEl || null;
    state.expanded = true;
    renderViewer();
    const closeBtn = dialogEl?.querySelector("[data-fv-close-expand]");
    if (closeBtn) closeBtn.focus({ preventScroll: true });
  };

  const closeExpanded = () => {
    if (!state.expanded) return;
    state.expanded = false;
    if (toastEl && appEl && toastEl.parentElement === dialogEl) appEl.append(toastEl);
    if (dialogEl?.open) dialogEl.close();
    if (dialogEl) dialogEl.innerHTML = "";
    renderViewer();
    const target =
      lastExpandTrigger && lastExpandTrigger.isConnected
        ? lastExpandTrigger
        : dockHostEl?.querySelector("[data-fv-expand]");
    if (target && typeof target.focus === "function") target.focus({ preventScroll: true });
    lastExpandTrigger = null;
  };

  const renameChromeText = () => {
    for (const root of document.querySelectorAll(".titlebar, .sidebar")) {
      const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
      let node = walker.nextNode();
      while (node) {
        if (node.nodeValue) {
          if (node.nodeValue.includes("대화 검색 속도 개선")) {
            node.nodeValue = node.nodeValue.replaceAll("대화 검색 속도 개선", "포스터 신청 페이지 결과 정리");
          }
          if (node.nodeValue.includes("agentflow-desk")) {
            node.nodeValue = node.nodeValue.replaceAll("agentflow-desk", "poster-site");
          }
        }
        node = walker.nextNode();
      }
    }
  };

  const buildChatTurns = article => {
    const frag = document.createDocumentFragment();
    PRIOR_TURNS.forEach((turn, idx) => {
      const pair = document.createElement("div");
      pair.className = "turnPair";
      pair.dataset.exchange = String(idx);
      SentMessage.mount(pair, turn.q, "14:" + String(9 + idx).padStart(2, "0"));
      const resp = document.createElement("div");
      resp.className = "response";
      const spk = document.createElement("div");
      spk.className = "speaker";
      spk.innerHTML = `<span>도우미</span><time>오후 2:${10 + idx}</time>`;
      const prose = document.createElement("div");
      prose.className = "naraPreviewTurnProse";
      const p = document.createElement("p");
      p.textContent = turn.a;
      prose.append(p);
      resp.append(spk, prose);
      pair.append(resp);
      frag.append(pair);
    });

    const mainPair = document.createElement("div");
    mainPair.className = "turnPair";
    mainPair.dataset.exchange = String(PRIOR_TURNS.length);
    SentMessage.mount(mainPair, "동네 서점 포스터전 신청 페이지와 지난 5일간의 신청 현황을 정리해 줘.", "14:13");
    const resp = document.createElement("div");
    resp.className = "response";
    const spk = document.createElement("div");
    spk.className = "speaker";
    spk.innerHTML = `<span>도우미</span><time>오후 2:14</time>`;
    const prose = document.createElement("div");
    prose.className = "naraPreviewTurnProse";
    const p = document.createElement("p");
    p.innerHTML = "신청 <strong>184건</strong>이 들어왔어요. 예약은 <strong>218부</strong>로, 목표 300부의 <strong>72.7%</strong>예요.";

    const group = document.createElement("div");
    group.className = "naraPreviewOutGroup";
    const head = document.createElement("div");
    head.className = "naraPreviewOutHead";
    head.textContent = "결과 6개";
    outListEl = document.createElement("div");
    outListEl.className = "naraPreviewOutList";
    outListEl.setAttribute("role", "list");
    outListEl.dataset.testid = "desktop-preview-file-list";
    group.append(head, outListEl);

    prose.append(p, group);
    resp.append(spk, prose);
    mainPair.append(resp);
    frag.append(mainPair);

    article.replaceChildren(frag);
  };

  const ensureDockMounted = () => {
    dockEl = document.querySelector(".threadDock");
    if (!dockEl) return false;
    if (!dockHostEl || !dockEl.contains(dockHostEl)) {
      dockHostEl = document.createElement("div");
      dockHostEl.className = "naraPreviewDockHost";
      dockHostEl.innerHTML = `
        <div class="naraPreviewNarrowBar">
          <button type="button" class="naraPreviewBackBtn" data-testid="nara-dock-back" data-dp-back="1" aria-label="대화로 돌아가기">
            ${ico("back", 15)}<span>대화로 돌아가기</span>
          </button>
          <select class="naraPreviewChooser" aria-label="결과 파일 선택"></select>
        </div>
        <div class="naraPreviewFileStrip" aria-label="결과 파일 목록"></div>
        <div class="naraPreviewViewerMount" style="display:flex;flex-direction:column;flex:1;min-height:0;min-width:0"></div>
      `;
      const picker = dockHostEl.querySelector(".naraPreviewChooser");
      for (const file of FORMATS) picker.add(new Option(file.label, file.id));
      picker.addEventListener("change", () => {
        const choices = dockHostEl.querySelectorAll("[data-select-format]");
        choices[picker.selectedIndex]?.click();
      });
      dockEl.append(dockHostEl);
    }
    return true;
  };

  const mount = () => {
    const currentApp = document.querySelector(".app");
    const article = currentApp?.querySelector(".historyLog article");
    if (!currentApp || !article) return;
    if (currentApp === appEl) {
      if (currentApp.querySelector(".threadDock") && (!dockHostEl || !currentApp.contains(dockHostEl))) {
        ensureDockMounted();
        renderViewer();
      }
      return;
    }
    if (!currentApp.querySelector(".threadDock")) return;
    if (dockObserver) {
      dockObserver.disconnect();
      dockObserver = null;
    }
    if (dockAttrObserver) {
      dockAttrObserver.disconnect();
      dockAttrObserver = null;
    }
    appEl = currentApp;
    dockHostEl = null;
    outListEl = null;
    renameChromeText();
    buildChatTurns(article);
    ensureDockMounted();

    appEl.querySelectorAll(".naraPreviewDialog, .naraPreviewToast").forEach(node => node.remove());

    dialogEl = document.createElement("dialog");
    dialogEl.className = "previewLarge naraPreviewDialog";
    dialogEl.setAttribute("aria-label", "결과 크게 보기");
    dialogEl.addEventListener("cancel", event => {
      event.preventDefault();
      closeExpanded();
    });
    dialogEl.addEventListener("click", event => {
      if (event.target === dialogEl) closeExpanded();
    });
    appEl.append(dialogEl);

    toastEl = document.createElement("div");
    toastEl.className = "naraPreviewToast";
    toastEl.dataset.testid = "desktop-preview-toast";
    toastEl.setAttribute("role", "status");
    toastEl.setAttribute("aria-live", "polite");
    toastEl.hidden = true;
    appEl.append(toastEl);

    const ta = appEl.querySelector(".compose textarea");
    if (ta) {
      ta.placeholder = "메시지 입력";
      if (state.draft !== null && ta.value !== state.draft) {
        setNativeTextareaValue(ta, state.draft);
      }
    }

    wasNarrow = isNarrow();
    reconcileDockWithState();
    renderViewer();
    requestAnimationFrame(() => {
      reconcileDockWithState();
      restoreOrInitChatScroll();
    });

    dockObserver = new MutationObserver(() => {
      if (!appEl || !appEl.isConnected) return;
      if (appEl.querySelector(".threadDock") && (!dockHostEl || !appEl.contains(dockHostEl))) {
        ensureDockMounted();
        renderViewer();
      }
    });
    dockObserver.observe(appEl, { childList: true, subtree: true });

    dockAttrObserver = new MutationObserver(() => {
      if (!appEl || !appEl.isConnected) return;
      syncDockAttr();
    });
    const threadBtn = getThreadBtn();
    if (threadBtn) dockAttrObserver.observe(threadBtn, { attributes: true, attributeFilter: ["aria-expanded"] });
    if (dockEl) dockAttrObserver.observe(dockEl, { attributes: true, attributeFilter: ["hidden"] });
  };

  const bindGlobalListeners = () => {
    if (listenersBound) return;
    listenersBound = true;

    window.addEventListener("resize", () => {
      captureDraft();
      const returningToWide = wasNarrow && !isNarrow();
      if (!returningToWide) captureChatScroll();
      wasNarrow = isNarrow();
      reconcileDockWithState();
      requestAnimationFrame(() => {
        reconcileDockWithState();
        if (returningToWide) restoreOrInitChatScroll();
      });
    });

    document.addEventListener(
      "scroll",
      event => {
        if (restoringScroll) return;
        const el = event.target;
        if (el && el.classList && el.classList.contains("historyLog") && isChatVisible(el)) {
          state.savedChatScrollTop = el.scrollTop;
        }
      },
      true
    );

    document.addEventListener(
      "click",
      event => {
        if (programmaticDockClick) return;
        const threadBtn = event.target.closest(".titlebar .threadButton");
        if (!threadBtn || !appEl || !appEl.contains(threadBtn)) return;
        const currentlyOpen = threadBtn.getAttribute("aria-expanded") === "true";
        if (isNarrow() && !currentlyOpen) {
          captureChatScroll();
        }
        state.panelOpen = !currentlyOpen;
        requestAnimationFrame(() => {
          syncDockAttr();
          if (isNarrow() && !isDockOpen()) {
            restoreOrInitChatScroll();
          }
        });
      },
      true
    );

    document.addEventListener("click", event => {
      const btn = event.target.closest("button");
      if (!btn) return;

      if (btn.hasAttribute("data-select-format")) {
        const log = document.querySelector(".historyLog");
        const visible = isChatVisible(log);
        const prevScrollTop = visible ? log.scrollTop : null;
        if (visible && prevScrollTop !== null) state.savedChatScrollTop = prevScrollTop;
        state.formatId = btn.getAttribute("data-select-format");
        state.svgZoom = 100;
        state.copied = false;
        state.mode = "preview";
        state.findQuery = "";
        state.findIdx = 0;
        state.panelOpen = true;
        setDockOpen(true);
        ensureDockMounted();
        renderViewer();
        if (!isNarrow() && visible && log && prevScrollTop !== null) {
          log.scrollTop = prevScrollTop;
        }
        if (btn.closest(".naraPreviewOutList") && !isNarrow()) {
          outListEl?.querySelector('[data-select-format][aria-current="true"]')?.focus({ preventScroll: true });
        }
        return;
      }

      if (btn.hasAttribute("data-dp-back")) {
        state.panelOpen = false;
        setDockOpen(false);
        syncDockAttr();
        restoreOrInitChatScroll(() => {
          outListEl?.querySelector('[data-select-format][aria-current="true"]')?.focus({ preventScroll: true });
        });
        return;
      }

      if (btn.hasAttribute("data-fv-mode")) {
        state.mode = btn.getAttribute("data-fv-mode");
        renderViewer({ scrollToMatch: state.mode === "source" && Boolean(state.findQuery.trim()) });
        return;
      }

      if (btn.hasAttribute("data-table-dialect")) {
        state.tableDialect = btn.getAttribute("data-table-dialect");
        state.copied = false;
        state.findQuery = "";
        state.findIdx = 0;
        renderViewer();
        return;
      }

      if (btn.hasAttribute("data-fv-save")) {
        const link = document.createElement("a");
        const file = new Blob([getActiveSource()], { type: "application/octet-stream" });
        const resource = URL.createObjectURL(file);
        link.href = resource;
        link.download = getActiveFileName();
        link.click();
        setTimeout(() => URL.revokeObjectURL(resource), 1000);
        return;
      }

      if (btn.hasAttribute("data-fv-copy")) {
        copyText(getActiveSource(), getActiveFileName());
        return;
      }

      if (btn.hasAttribute("data-fv-expand")) {
        openExpanded(btn);
        return;
      }

      if (btn.hasAttribute("data-fv-close-expand")) {
        closeExpanded();
        return;
      }

      if (btn.hasAttribute("data-chart-ch")) {
        state.selectedChannelIdx = Number(btn.getAttribute("data-chart-ch")) || 0;
        renderViewer();
        return;
      }

      if (btn.hasAttribute("data-svg-zoom")) {
        const val = btn.getAttribute("data-svg-zoom");
        state.svgZoom = val === "reset" ? 100 : Math.max(50, Math.min(200, state.svgZoom + Number(val)));
        renderViewer();
        return;
      }

      if (btn.hasAttribute("data-find-step")) {
        const step = Number(btn.getAttribute("data-find-step")) || 1;
        const q = state.findQuery.trim().toLowerCase();
        const lines = getActiveSource().split("\n");
        const total = q ? lines.filter(l => l.toLowerCase().includes(q)).length : 0;
        state.findIdx = total > 0 ? (state.findIdx + step + total) % total : 0;
        [dockHostEl, dialogEl].forEach(root => {
          const viewer = root?.querySelector(".naraPreviewViewer");
          if (viewer) updateSourceMatches(viewer, { scrollToMatch: true });
        });
      }
    });

    document.addEventListener("compositionstart", event => {
      if (event.target?.hasAttribute?.("data-find-input")) {
        composingFindInputs.add(event.target);
      }
    });

    document.addEventListener("compositionend", event => {
      const inp = event.target;
      if (inp?.hasAttribute?.("data-find-input")) {
        composingFindInputs.delete(inp);
        state.findQuery = inp.value;
        state.findIdx = 0;
        [dockHostEl, dialogEl].forEach(root => {
          const viewer = root?.querySelector(".naraPreviewViewer");
          if (!viewer) return;
          const other = viewer.querySelector("[data-find-input]");
          if (other && other !== inp) other.value = state.findQuery;
          updateSourceMatches(viewer, { scrollToMatch: true });
        });
      }
    });

    document.addEventListener("input", event => {
      const inp = event.target;
      if (inp && inp.matches && inp.matches(".compose textarea")) {
        state.draft = inp.value;
        return;
      }
      if (inp && inp.hasAttribute && inp.hasAttribute("data-find-input")) {
        if (event.isComposing || composingFindInputs.has(event.target)) return;
        state.findQuery = inp.value;
        state.findIdx = 0;
        [dockHostEl, dialogEl].forEach(root => {
          const viewer = root?.querySelector(".naraPreviewViewer");
          if (!viewer) return;
          const other = viewer.querySelector("[data-find-input]");
          if (other && other !== inp) other.value = state.findQuery;
          updateSourceMatches(viewer, { scrollToMatch: true });
        });
      }
    });

    window.addEventListener(
      "keydown",
      event => {
        if (event.key === "Escape" && state.expanded && dialogEl && dialogEl.isConnected && dialogEl.open) {
          event.preventDefault();
          event.stopImmediatePropagation();
          closeExpanded();
          return;
        }
        if (event.key === "Enter" && event.target?.hasAttribute?.("data-find-input") && !event.isComposing && !composingFindInputs.has(event.target)) {
          const q = state.findQuery.trim().toLowerCase();
          const lines = getActiveSource().split("\n");
          const total = q ? lines.filter(l => l.toLowerCase().includes(q)).length : 0;
          if (total > 0) {
            event.preventDefault();
            const step = event.shiftKey ? -1 : 1;
            state.findIdx = (state.findIdx + step + total) % total;
            [dockHostEl, dialogEl].forEach(root => {
              const viewer = root?.querySelector(".naraPreviewViewer");
              if (viewer) updateSourceMatches(viewer, { scrollToMatch: true });
            });
          }
        }
      },
      true
    );
  };

  const boot = () => {
    bindGlobalListeners();
    mount();
    const obs = new MutationObserver(() => {
      const nextApp = document.querySelector(".app");
      if (!nextApp) return;
      if (nextApp !== appEl) {
        mount();
      } else if (nextApp.querySelector(".threadDock") && (!dockHostEl || !nextApp.contains(dockHostEl))) {
        mount();
      }
    });
    obs.observe(document.documentElement, { childList: true, subtree: true });
  };

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", boot, { once: true });
  } else {
    boot();
  }
})();
