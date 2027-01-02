const NaraViewerFrame = (() => {
  const h = (...args) => React.createElement(...args);
  const viewerNames = ["HTML", "Markdown", "코드 · 파일", "Diff", "노트북", "CSV · TSV", "JSON", "이미지 · SVG", "PDF · 미디어", "터미널 · 로그"];
  const viewerKinds = ["image", "svg", "markdown", "html", "code", "json", "csv", "pdf", "audio", "video", "binary", "executable"];
  const displayStates = ["정상", "Binary", "Executable", "미귀속 HTML", "크기 초과", "로딩", "빈 상태", "오류"];
  const a2uiCatalog = [
    ["컨테이너", ["Row", "Column", "List", "Card"]],
    ["입력", ["TextField", "CheckBox", "Slider", "ChoicePicker", "DateTimeInput"]],
    ["동작", ["Button"]],
    ["표시", ["Text", "Image", "Icon", "Video", "AudioPlayer", "Divider"]],
    ["확장", ["ProgressBar"]],
    ["금지", ["Tabs", "Modal", "Map", "Favicon", "LinkCard", "Citation"]],
  ];
  const variantsByType = {
    5: ["CSV", "TSV"],
    7: ["이미지", "SVG"],
    8: ["PDF", "오디오", "비디오"],
    9: ["터미널", "로그"],
  };
  const metrics = [
    ["측정값", "개선 전", "개선 후"],
    ["중앙값", "420 ms", "86 ms"],
    ["가장 느린 5%", "810 ms", "154 ms"],
  ];
  const sampleSrc = "fn search(query: &str) -> Result {\n    let index = load_index()?;\n    index.find(query)\n}";
  const sampleMd = "## 대화 검색 속도\n\n메시지 저장 시 색인을 갱신합니다.\n\n- 중앙값 **86 ms**\n- 검색 테스트 8개 통과";
  const sampleLog = "13:09:01  search_index    OK\n13:09:03  compatibility   OK\n13:09:08  results         8 passed\n13:09:09  median          86 ms";
  const sampleJson = JSON.stringify({ query: "대화 검색", samples: 20, median_ms: 86, p95_ms: 154, passed: true }, null, 2);
  const sampleNb = JSON.stringify({
    cells: [
      { cell_type: "markdown", source: ["## 대화 검색 속도"] },
      { cell_type: "code", execution_count: 3, source: ["median([82, 86, 91])"], outputs: [{ output_type: "execute_result", data: { "text/plain": ["86"] } }] },
    ],
    nbformat: 4,
    nbformat_minor: 5,
  }, null, 2);

  function Glyph({ name, size = 16 }) {
    return h("svg", {
      width: size, height: size, viewBox: "0 0 24 24", fill: "none", stroke: "currentColor",
      strokeWidth: 1.7, strokeLinecap: "round", strokeLinejoin: "round", "aria-hidden": true,
    }, h("path", { d: NaraIcons.paths[name] || NaraIcons.paths.code }));
  }

  function MetricTable() {
    return h("table", { className: "vfTable" },
      h("thead", null, h("tr", null, metrics[0].map(cell => h("th", { key: cell }, cell)))),
      h("tbody", null, metrics.slice(1).map(row =>
        h("tr", { key: row[0] }, row.map((cell, idx) => h("td", { key: idx }, idx === 2 ? h("b", null, cell) : cell))))));
  }

  function describePayload(type, variant) {
    const sep = variant ? "\t" : ",";
    const filenames = ["search.html", "report.md", "search.rs", "search.diff", "latency.ipynb",
      variant ? "latency.tsv" : "latency.csv", "search.json", variant ? "nara.svg" : "nara.png",
      ["report.pdf", "review.wav", "search.mp4"][variant] || "report.pdf", variant ? "search.log" : "터미널"];
    const kinds = ["html", "markdown", "code", "변경 검토", "code", "csv", "json",
      variant ? "svg" : "image", ["pdf", "audio", "video"][variant] || "pdf", variant ? "code" : "터미널"];
    const rawValues = [
      "<h2>대화 검색 속도</h2>\n<p>중앙값 420 → 86 ms · 가장 느린 5% 810 → 154 ms</p>",
      sampleMd,
      sampleSrc,
      "--- a/search.rs\n+++ b/search.rs\n@@ -43,1 +43,2 @@\n- scan_all_messages(query)\n+ let index = load_index()?;\n+ index.find(query)",
      sampleNb,
      metrics.map(row => row.join(sep)).join("\n"),
      sampleJson,
      variant ? '<svg viewBox="0 0 128 128">Nara</svg>' : null,
      null,
      (variant ? "" : "$ cargo test search\n") + sampleLog,
    ];
    let body;
    if (type === 0) {
      body = h("div", { className: "vfStack" }, h("b", null, "대화 검색 속도"), h(MetricTable), h("small", null, "대화 1만 건 · 같은 검색어로 20회 측정"));
    } else if (type === 1) {
      body = h("div", { className: "vfStack" }, h("h4", null, "대화 검색 속도"), h("p", null, "메시지 저장 시 색인을 갱신합니다."),
        h("ul", { className: "vfList" }, h("li", null, "중앙값 ", h("b", null, "86 ms")), h("li", null, "검색 테스트 8개 통과")));
    } else if (type === 2) {
      body = h("div", { className: "vfStack" }, h("pre", { className: "vfCode" }, sampleSrc), h("small", null, "Rust · 읽기 전용"));
    } else if (type === 3) {
      body = h("div", { className: "vfStack" },
        h("div", { className: "vfBetween" }, h("b", null, "변경 파일 2개"), h("span", null, h("span", { className: "positive" }, "+38"), " ", h("span", { className: "negative" }, "−12"))),
        h("pre", { className: "vfCode" },
          h("span", { className: "vfDel" }, "− scan_all_messages(query)\n"),
          h("span", { className: "vfAdd" }, "+ let index = load_index()?;\n+ index.find(query)")),
        h("small", null, "search.rs · messages.rs · 읽기 전용"));
    } else if (type === 4) {
      body = h("div", { className: "vfStack" },
        h("small", { className: "vfInline" }, h(Glyph, { name: "lock", size: 14 }), "저장된 셀과 출력 · 읽기 전용"),
        h("pre", { className: "vfWell" }, "In [3]   median([82, 86, 91])"),
        h("pre", { className: "vfCode" }, "Out [3]  86"));
    } else if (type === 5) {
      body = h("div", { className: "vfStack" }, h(MetricTable), h("small", null, "데이터 2행 · 3열 · " + (variant ? "탭" : "쉼표") + " 구분"));
    } else if (type === 6) {
      body = h("pre", { className: "vfWell" }, sampleJson);
    } else if (type === 7) {
      body = h("div", { className: "vfAsset" }, h("img", { src: appLogoSrc, width: 72, height: 72, alt: "Nara" }),
        h("small", null, variant ? "SVG · 정적 미리 보기" : "PNG · 128 × 128"));
    } else if (type === 8) {
      body = variant === 0
        ? h("div", { className: "vfDocPage" }, h("small", null, "Nara · 검색 보고서"), h("b", null, "대화 검색 속도"), h(MetricTable), h("small", null, "1 / 1"))
        : h("div", { className: "vfAsset" },
            h("b", null, variant === 1 ? "review.wav · 00:12 / 00:48" : "search.mp4 · 00:12 / 00:48"),
            h("small", null, (variant === 1 ? "오디오" : "비디오") + " 재생 화면 예시"));
    } else {
      body = h("div", { className: "vfStack" }, h("pre", { className: "vfWell" }, rawValues[9]),
        h("small", null, (variant ? "로그 파일" : "터미널 기록") + " · 읽기 전용"));
    }
    return { name: filenames[type], kind: kinds[type], raw: rawValues[type], body, variants: variantsByType[type] || null };
  }

  function Viewer({ type = 0, variant = 0, state = 0, mode, onMode, onRetry, className, expandLabel, rawOverride, bodyOverride, titleOverride, hideDock = false }) {
    const [rawMode, setRaw] = React.useState(false);
    const [copied, setCopied] = React.useState(false);
    const [localMode, setLocalMode] = React.useState(0);
    const activeMode = onMode ? (mode ?? 0) : localMode;
    const setMode = next => (onMode ? onMode(next) : setLocalMode(next));
    const dialogRef = React.useRef(null);
    const zoomBtnRef = React.useRef(null);
    const payload = describePayload(type, variant);
    const rawValue = rawOverride ?? payload.raw;
    const displayName = titleOverride || payload.name;
    const errorInfo = [
      null,
      ["archive.bin", "바이너리 파일", "내용을 미리 볼 수 없어요."],
      ["tool.exe", "실행 파일 차단", "실행 파일은 자동으로 열지 않아요."],
      ["unlinked.html", "HTML 출처를 확인할 수 없음", "현재 대화에 연결된 결과만 열 수 있어요."],
      ["events.log", "크기 초과", "미리 보기 크기 제한을 넘었어요."],
      [displayName, "불러오는 중", "파일 내용을 확인하고 있어요."],
      ["empty.md", "빈 파일", "표시할 내용이 없어요."],
      [displayName, "파일을 열 수 없음", "연결 상태를 확인한 뒤 다시 시도하세요."],
    ][state];
    React.useEffect(() => { setRaw(false); setCopied(false); }, [type, variant, state]);
    React.useEffect(() => {
      if (activeMode !== 2) return;
      const dialog = dialogRef.current;
      if (dialog && !dialog.open) dialog.showModal();
      const onKeyDown = event => {
        if (event.key === "Escape") {
          event.preventDefault();
          event.stopImmediatePropagation();
          dialog?.close();
        }
      };
      window.addEventListener("keydown", onKeyDown, true);
      return () => window.removeEventListener("keydown", onKeyDown, true);
    }, [activeMode]);
    const canRaw = !state && rawValue !== null;
    const copy = async () => {
      if (!canRaw) return;
      const res = await SentMessage.copy(rawValue);
      if (res.ok) setCopied(true);
    };
    const modeName = ["inline", "dock", "expand"][activeMode];
    const renderFrame = (inModal) =>
      h("div", {
        className: joinClasses("vfFrame", className, inModal && "isExpand", activeMode === 1 && !inModal && "isDock"),
        "data-part": "viewer-frame",
        "data-kind": payload.kind,
        "data-state": displayStates[state],
        "data-mode": inModal ? "expand" : modeName,
      },
      h("header", { className: "vfHead" },
        h("div", { className: "vfTitle" }, h(Glyph, { name: state > 0 && state < 4 ? "lock" : "code", size: 16 }), h("b", null, errorInfo ? errorInfo[0] : displayName)),
        h("div", { className: "vfTools" },
          h(Button, { active: !rawMode, "aria-pressed": !rawMode, onClick: () => setRaw(false) }, "미리 보기"),
          h(Button, { active: rawMode, "aria-pressed": rawMode, disabled: !canRaw, onClick: () => setRaw(true) }, "원문"),
          h(Button, { disabled: !canRaw, onClick: copy }, copied ? "복사됨" : "복사"),
          h(NaraControls.Button, {
            type: "button",
            ref: inModal ? null : zoomBtnRef,
            className: "icon fileZoom",
            "aria-label": inModal ? "미리 보기 닫기" : (expandLabel || "확대"),
            title: inModal ? "확대 닫기" : "확대",
            onClick: () => (inModal ? dialogRef.current?.close() : setMode(2)),
          }, h(Glyph, { name: inModal ? "x" : "big" })),
          !hideDock && !inModal && h(NaraControls.Button, {
            type: "button",
            className: "icon",
            "aria-label": activeMode === 1 ? "옆 칸 닫기" : "옆 칸 열기",
            title: activeMode === 1 ? "옆 칸 닫기" : "옆 칸 열기",
            onClick: () => setMode(activeMode === 1 ? 0 : 1),
          }, h(Glyph, { name: activeMode === 1 ? "x" : "panel" })))),
      h("div", { className: "vfBody" },
        errorInfo
          ? h("div", { className: "vfEmpty", role: state === 7 ? "alert" : "status" },
              h(Glyph, { name: ["", "lock", "shield", "shield", "warn", "refresh", "card", "warn"][state], size: 22 }),
              h("b", null, errorInfo[1]),
              h("small", null, errorInfo[2]),
              state === 7 && onRetry && h(Button, { className: "textAction", "data-priority": "primary", onClick: onRetry }, "다시 시도"))
          : rawMode ? h("pre", { className: "vfCode", tabIndex: 0 }, rawValue) : (bodyOverride || payload.body)));
    const mainView = activeMode === 1
      ? h("div", { className: "vfWorkspace", "data-mode": "dock" },
          h("div", { className: "vfChatContext" },
            h("small", null, "대화 본문"),
            h("p", null, "옆 칸에서 결과를 열어 둔 채 대화를 계속 읽고 답장할 수 있어요."),
            h("div", { className: "vfContextChip" }, h(Glyph, { name: "code", size: 14 }), h("span", null, displayName), h("small", null, "옆 칸 열림"))),
          h("div", { className: "vfDockPane" }, renderFrame(false)))
      : renderFrame(false);
    return h(React.Fragment, null,
      mainView,
      activeMode === 2 && h(NaraControls.Dialog, {
        className: "vfModalDialog previewLarge",
        ref: dialogRef,
        "aria-label": displayName + " 크게 보기",
        onClick: event => { if (event.target === dialogRef.current) dialogRef.current.close(); },
        onClose: () => {
          setMode(0);
          zoomBtnRef.current?.focus({ preventScroll: true });
        },
      }, renderFrame(true)));
  }

  function Showcase() {
    const [type, setType] = React.useState(0);
    const [variant, setVariant] = React.useState(0);
    const [state, setState] = React.useState(0);
    const [mode, setMode] = React.useState(0);
    const [choice, setChoice] = React.useState(0);
    const [answered, setAnswered] = React.useState("");
    const [approval, setApproval] = React.useState(0);
    const [decision, setDecision] = React.useState("");
    const [secretState, setSecretState] = React.useState(0);
    const [runState, setRunState] = React.useState(0);
    const variants = variantsByType[type];
    const approvalLabels = ["파일 쓰기", "명령", "외부 발송"];
    const approvalCopy = [
      ["검색 보고서를 저장할까요?", "reports/search.html", "파일 1개를 덮어써요. 백업이 있는지 확인하지 못했어요."],
      ["검색 테스트를 실행할까요?", "cargo test search", "로컬 작업 공간에 빌드 파일이 생길 수 있어요."],
      ["개발팀에 보고서를 보낼까요?", "개발팀 3명 · 주간 보고서", "발송 뒤에는 회수할 수 없어요."],
    ][approval];
    return h("div", { className: "vfShowcase", "data-part": "a2ui-viewer-showcase" },
      h("section", { className: "vfSection" },
        h("div", { className: "vfBetween" }, h("h3", null, "10종 대화 뷰어 공통 프레임"), h("code", null, "view · out")),
        h("div", { className: "vfPills" }, viewerNames.map((label, idx) =>
          h(Button, { key: label, active: type === idx, "aria-pressed": type === idx, onClick: () => { setType(idx); setVariant(0); setState(0); } }, (idx + 1) + " · " + label))),
        variants && !state && h("div", { className: "vfPills" }, variants.map((label, idx) =>
          h(Button, { key: label, active: variant === idx, "aria-pressed": variant === idx, onClick: () => setVariant(idx) }, label))),
        h(Viewer, { type, variant, state, mode, onMode: setMode, onRetry: () => setState(0) }),
        h("div", { className: "vfPills" }, displayStates.map((label, idx) =>
          h(Button, { key: label, active: state === idx, "aria-pressed": state === idx, onClick: () => setState(idx) }, label)))),
      h("section", { className: "vfSection" },
        h("div", { className: "vfBetween" }, h("h3", null, "대화 카드 경계"), h("code", null, "ask · run · secret")),
        h("p", { className: "vfHint" }, "질문(ChoicePicker)은 선택 결과를 답변으로 보냅니다. 승인(앱 전용)과 비밀값 요청(서버 생성)은 모델 생성 카드에 넣지 않습니다."),
        h("div", { className: "vfCards" },
          h("div", { className: "vfCard" },
            h("div", { className: "vfBetween" }, h("b", null, "질문 카드"), h("code", null, "ChoicePicker · choice.submit")),
            answered
              ? h("div", { className: "vfStack" }, h("p", null, "선택한 답변 · ", h("b", null, answered)),
                  h(Button, { className: "textAction", onClick: () => setAnswered("") }, "다시 선택"))
              : h("div", { className: "vfStack" }, h("span", null, "어떤 값을 비교할까요?"),
                  ["중앙값", "가장 느린 5%", "기타"].map((item, idx) =>
                    h(NaraControls.Label, { key: item, className: "vfOpt" },
                      h(NaraControls.Input, { type: "radio", name: "vfChoice", checked: choice === idx, onChange: () => setChoice(idx) }), item)),
                  h(Button, { className: "primary", onClick: () => setAnswered(["중앙값", "가장 느린 5%", "기타"][choice]) }, "답변 보내기"))),
          h("div", { className: "vfCard" },
            h("div", { className: "vfBetween" }, h("b", null, "앱 승인 카드"), h("code", null, "앱 전용")),
            h(SegmentControl, { labels: approvalLabels, active: approval, set: i => { setApproval(i); setDecision(""); } }),
            decision
              ? h("div", { className: "vfStack" }, h("p", null, approvalLabels[approval] + " · " + decision),
                  h(Button, { className: "textAction", onClick: () => setDecision("") }, "다시 보기"))
              : h("div", { className: "vfStack" }, h("b", null, approvalCopy[0]), h("code", { className: "vfWell" }, approvalCopy[1]), h("small", null, approvalCopy[2]),
                  h("div", { className: "vfBetween" },
                    h(Button, { className: "textAction", onClick: () => setDecision("거절") }, "거절"),
                    h(Button, { className: "primary", onClick: () => setDecision("한 번 승인") }, "한 번 승인")))),
          h("div", { className: "vfCard" },
            h("div", { className: "vfBetween" }, h("b", null, "비밀값 요청 카드"), h("code", null, "secret")),
            secretState
              ? h("div", { className: "vfStack" }, h("p", null, ["", "저장 예시 · 입력 종료", "요청을 거절했어요.", "요청 시간이 만료됐어요."][secretState]),
                  h(Button, { className: "textAction", onClick: () => setSecretState(0) }, "요청 다시 보기"))
              : h("div", { className: "vfStack" }, h("small", null, "받는 곳 · reports.example.invalid · 5분 뒤 만료"),
                  h("div", { className: "vfWell vfBetween" }, "접근 키 · ••••••••", h(Glyph, { name: "lock", size: 15 })),
                  h("div", { className: "vfBetween" },
                    h(Button, { className: "textAction", onClick: () => setSecretState(2) }, "거절"),
                    h(Button, { className: "primary", onClick: () => setSecretState(1) }, "저장")))),
          h("div", { className: "vfCard" },
            h("div", { className: "vfBetween" }, h("b", null, "진행 줄 카드"), h("code", null, "run · ProgressBar")),
            h(SegmentControl, { labels: ["진행 중", "완료", "실패"], active: runState, set: setRunState }),
            h("div", { className: "vfBetween" }, h("span", null, ["호환성 확인 중", "테스트 통과", "시간 초과"][runState]), h("small", null, ["6 / 8", "8 / 8", "6 / 8"][runState])),
            h("pre", { className: "vfWell" }, "cargo test search\n" + ["6 passed · 2 running", "8 passed", "6 passed · timeout"][runState])))),
      h("section", { className: "vfSection" },
        h("div", { className: "vfBetween" }, h("h3", null, "A2UI Express v1.0 카탈로그"), h("code", null, "표준 16 · 확장 1 · 금지 6")),
        h("div", { className: "vfCatalog" }, a2uiCatalog.map(([group, items]) =>
          h("div", { key: group, className: "vfCatalogRow", "data-forbidden": group === "금지" ? "1" : undefined },
            h("b", null, group), h("code", null, items.join(" · "))))),
        h("small", { className: "vfHint" }, "ViewerKind 12종: " + viewerKinds.join(" · "))));
  }

  return { viewerNames, viewerKinds, displayStates, a2uiCatalog, Viewer, Showcase };
})();
