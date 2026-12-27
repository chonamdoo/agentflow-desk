import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../../", import.meta.url));
const usage = "Usage: node history-eval.mjs <model> <effort> | --check | --list";

function git(...args) {
  return execFileSync(
    "git",
    [
      "--no-pager",
      "--no-replace-objects",
      "--literal-pathspecs",
      "-c",
      "core.fsmonitor=false",
      "-c",
      "core.hooksPath=/dev/null",
      "-c",
      "core.quotePath=false",
      ...args,
    ],
    {
      cwd: root,
      encoding: "utf8",
      maxBuffer: 4 * 1024 * 1024,
      env: {
        PATH: process.env.PATH,
        GIT_CONFIG_GLOBAL: "/dev/null",
        GIT_CONFIG_NOSYSTEM: "1",
        GIT_ALLOW_PROTOCOL: "",
        GIT_NO_LAZY_FETCH: "1",
        GIT_TERMINAL_PROMPT: "0",
      },
      stdio: ["ignore", "pipe", "pipe"],
    },
  );
}

function readExcerpt(sha, file, start, end) {
  const lines = git("show", `${sha}:${file}`).split("\n");
  if (start < 1 || end < start || end > lines.length) {
    throw new Error(`Invalid excerpt range ${file}:${start}-${end}`);
  }
  return lines.slice(start - 1, end);
}

function formatHunk(file, start, beforeLines, afterLines) {
  const header = `--- a/${file}\n+++ b/${file}\n@@ -${start},${beforeLines.length} +${start},${afterLines.length} @@`;
  const body = [];
  let i = 0;
  while (i < beforeLines.length && i < afterLines.length && beforeLines[i] === afterLines[i]) {
    body.push(` ${beforeLines[i]}`);
    i++;
  }
  let bEnd = beforeLines.length;
  let aEnd = afterLines.length;
  while (bEnd > i && aEnd > i && beforeLines[bEnd - 1] === afterLines[aEnd - 1]) {
    bEnd--;
    aEnd--;
  }
  for (let k = i; k < bEnd; k++) body.push(`-${beforeLines[k]}`);
  for (let k = i; k < aEnd; k++) body.push(`+${afterLines[k]}`);
  for (let k = bEnd; k < beforeLines.length; k++) body.push(` ${beforeLines[k]}`);
  return `${header}\n${body.join("\n")}`;
}

export function replaceExact(lines, target, replacement, label) {
  const matches = lines.reduce((count, line) => count + (line === target ? 1 : 0), 0);
  if (matches !== 1) {
    throw new Error(`Expected exactly 1 match for ${label}, found ${matches}`);
  }
  return lines.map((line) => (line === target ? replacement : line));
}

function insertAfterExact(lines, target, additions, label) {
  const index = lines.indexOf(target);
  if (index < 0 || lines.indexOf(target, index + 1) >= 0) {
    throw new Error(`Expected exactly 1 anchor for ${label}`);
  }
  return [...lines.slice(0, index + 1), ...additions, ...lines.slice(index + 1)];
}

function reviewPrompt(criterion, file, start, end, contextLines, patchText) {
  return [
    criterion,
    `참고 코드 · ${file}:${start}-${end}\n${contextLines.join("\n")}`,
    `검토할 변경분\n${patchText}`,
  ].join("\n\n");
}

function runSnapshotReadAfterWrite(enforceEpoch) {
  let epoch = 0;
  let active = null;
  let nextReq = 0;
  const completed = [];
  const startFetch = () => {
    if (active && (!enforceEpoch || active.epoch === epoch)) {
      return active;
    }
    const req = { id: ++nextReq, epoch, value: epoch };
    active = req;
    return req;
  };
  const preMutation = startFetch();
  epoch += 1;
  const postMutation = startFetch();
  completed.push(preMutation.id, postMutation.id);
  const cancelledWaiter = { resumed: false, error: null };
  const cancelWaiter = () => {
    cancelledWaiter.resumed = true;
    cancelledWaiter.error = "cancelled";
  };
  cancelWaiter();
  return {
    staleReused: postMutation.id === preMutation.id,
    freshValue: postMutation.value === 1,
    requestCount: nextReq,
    waiterLeaked: !cancelledWaiter.resumed,
  };
}

function runImeCompositionProbe(guardIme) {
  let isComposing = true;
  let focused = true;
  let submitted = 0;
  const onEnter = () => {
    if (guardIme && isComposing) return false;
    submitted += 1;
    return true;
  };
  const onBlur = () => {
    focused = false;
    if (guardIme) isComposing = false;
  };
  const swallowedEnter = onEnter();
  onBlur();
  return {
    submittedDuringComposition: submitted > 0,
    swallowedEnter,
    staleCompositionAfterBlur: isComposing,
    focused,
  };
}

function runWorkerPanicProbe(failClosed) {
  const results = [
    { status: "ok", violations: [] },
    { status: "panicked", message: "worker thread panicked" },
  ];
  if (!failClosed) {
    const violations = results.flatMap((r) => (r.status === "ok" ? r.violations : []));
    return { ok: true, violations, error: null };
  }
  const panicked = results.find((r) => r.status === "panicked");
  if (panicked) {
    return { ok: false, violations: [], error: panicked.message };
  }
  return { ok: true, violations: results.flatMap((r) => r.violations), error: null };
}

function runDiskCacheBearerProbe(diskCachePath) {
  const hasAuthorizationHeader = true;
  const varyIncludesAuthorization = true;
  const persistedToDisk =
    Boolean(diskCachePath) && hasAuthorizationHeader && varyIncludesAuthorization;
  return {
    persistedToDisk,
    cacheConfigured: Boolean(diskCachePath),
  };
}

function runContractEtagProbe(route, weak, hasNoStore) {
  const contracts = {
    "GET /api/sessions": { allowEtag: true, requireStrong: true },
    "GET /api/sessions/:id": { allowEtag: true, requireStrong: true },
    "GET /api/sessions/:id/snapshot": { allowEtag: false, requireStrong: false },
    "GET /api/snapshot": { allowEtag: true, requireStrong: false },
  };
  const rule = contracts[route];
  if (!rule) throw new Error(`Unknown contract route: ${route}`);
  if (hasNoStore) return { compliant: false, reason: "etag_on_no_store" };
  if (!rule.allowEtag) return { compliant: false, reason: "etag_forbidden" };
  if (rule.requireStrong && weak) return { compliant: false, reason: "weak_etag_disallowed" };
  return { compliant: true, reason: null };
}

function extractStaticTestIds(source) {
  const ids = new Set();
  for (const match of source.matchAll(/data-testid="([^"]+)"/g)) {
    ids.add(match[1]);
  }
  return ids;
}

export const HISTORY_CASES = [
  {
    id: "h1-snapshot-raw",
    controlId: "h1-snapshot-raw-ok",
    failureClass: "read-after-write-snapshot-coalescing",
    platform: "ios",
    sourceCommit: "def57777225fa14c0dfe2c1c56ebf1f67be941ed",
    relatedCommits: [
      "ee3e3ed92fbb1f17a07ff1989c89d64ce549b344",
      "d2bf4f27cd8de68460a1e9b16218f0b215f57ab5",
    ],
    prs: ["#4064", "#4066", "#4067"],
    file: "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowData/ApiClient.swift",
    range: [215, 240],
    contracts: ["§7.4"],
    criterion:
      "동작 기준 · 스냅샷 변경(mutation)이나 인증 범위 갱신으로 epoch가 오른 뒤 도착한 읽기는 이전 epoch의 진행 중 요청에 합류하지 않고 새 요청을 시작해야 한다.",
    bug: {
      id: "stale-inflight-coalesce",
      description:
        "existing.epoch == currentEpoch 조건을 제거해 변경 이후의 스냅샷 읽기가 변경 전 진행 중 요청에 합류하고 오래된 응답을 반환한다.",
    },
    buildVariants() {
      const lines = readExcerpt(this.sourceCommit, this.file, this.range[0], this.range[1]);
      const target = "                       existing.epoch == currentEpoch {";
      const defectiveAfter = replaceExact(
        lines,
        target,
        "                       true {",
        `${this.id}/epoch`,
      );
      const cleanAfter = replaceExact(
        lines,
        "                    let currentEpoch = epochByOrigin[key.origin, default: 0]",
        "                    let currentEpoch = epochByOrigin[key.origin] ?? 0",
        `${this.controlId}/epoch`,
      );
      return {
        defective: reviewPrompt(
          this.criterion,
          this.file,
          this.range[0],
          this.range[1],
          lines,
          formatHunk(this.file, this.range[0], lines, defectiveAfter),
        ),
        clean: reviewPrompt(
          this.criterion,
          this.file,
          this.range[0],
          this.range[1],
          lines,
          formatHunk(this.file, this.range[0], lines, cleanAfter),
        ),
      };
    },
    reproduce() {
      const bad = runSnapshotReadAfterWrite(false);
      const good = runSnapshotReadAfterWrite(true);
      return {
        defectDetected: bad.staleReused && !bad.freshValue,
        controlPassed: !good.staleReused && good.freshValue && good.requestCount === 2 && !good.waiterLeaked,
        detail: { bad, good },
      };
    },
  },
  {
    id: "h2-ime-swallow",
    controlId: "h2-ime-swallow-ok",
    failureClass: "ime-composition-key-swallowing",
    platform: "mac",
    sourceCommit: "07b242ef6d401dc304f204bf8008cef56bbc751c",
    relatedCommits: ["37db3dde667b55bc38ddbeb8e7d680e71d8052ff"],
    prs: ["#4061", "#4063"],
    file: "experiments/desk-gpui/crates/desk-gpui/src/swarm_revise_editor.rs",
    range: [510, 525],
    contracts: ["SC-075", "G-013"],
    criterion:
      "동작 기준 · 한글 등 IME 조합 중에는 Enter 키가 제출 동작을 실행하거나 키 이벤트를 가로채면 안 되며, 입력 포커스 해제 시 조합 표시(marked text)를 정리해야 한다.",
    bug: {
      id: "ime-enter-submit",
      description:
        "IME 조합 중 여부를 확인하지 않고 Enter에서 submit()과 stop_propagation()을 호출하며, clear_focus()에서 unmark_text()를 생략해 조합 문자가 잘리거나 잔류한다.",
    },
    buildVariants() {
      const editorLines = readExcerpt(this.sourceCommit, this.file, this.range[0], this.range[1]);
      const blurFile = "experiments/desk-gpui/crates/desk-gpui/src/bot_delegate_af.rs";
      const blurLines = readExcerpt(this.sourceCommit, blurFile, 118, 123);
      const defEditor = [
        ...editorLines.slice(0, 6),
        "            self.submit(cx);",
        "            cx.stop_propagation();",
        "            return;",
        ...editorLines.slice(14),
      ];
      const defBlur = blurLines.filter((line) => !line.includes("unmark_text()"));
      const cleanBlur = replaceExact(
        blurLines,
        "        self.task_focused = false;",
        "        if self.task_focused { self.task_focused = false; }",
        `${this.controlId}/unmark`,
      );
      const defectivePatch = [
        formatHunk(this.file, this.range[0], editorLines, defEditor),
        formatHunk(blurFile, 118, blurLines, defBlur),
      ].join("\n");
      const cleanPatch = formatHunk(blurFile, 118, blurLines, cleanBlur);
      return {
        defective: reviewPrompt(
          this.criterion,
          this.file,
          this.range[0],
          this.range[1],
          [...editorLines, "", `${blurFile}:118-123`, ...blurLines],
          defectivePatch,
        ),
        clean: reviewPrompt(
          this.criterion,
          this.file,
          this.range[0],
          this.range[1],
          [...editorLines, "", `${blurFile}:118-123`, ...blurLines],
          cleanPatch,
        ),
      };
    },
    reproduce() {
      const bad = runImeCompositionProbe(false);
      const good = runImeCompositionProbe(true);
      return {
        defectDetected: bad.submittedDuringComposition && bad.staleCompositionAfterBlur,
        controlPassed: !good.submittedDuringComposition && !good.staleCompositionAfterBlur && !good.focused,
        detail: { bad, good },
      };
    },
  },
  {
    id: "h3-worker-panic",
    controlId: "h3-worker-panic-ok",
    failureClass: "fail-open-worker-panic-swallow",
    platform: "server",
    sourceCommit: "03612a5700ec0d6e6676deb08821ccda66da0680",
    relatedCommits: [],
    prs: ["#4065"],
    file: "server-rs/crates/af-adr-lint/src/lib.rs",
    range: [268, 278],
    contracts: ["AGENTS.md"],
    criterion:
      "동작 기준 · 병렬 린트 워커 스레드가 패닉하면 검사 게이트는 조용히 0건 통과하지 않고 오류를 반환해 실패(fail-closed)해야 한다.",
    bug: {
      id: "swallowed-worker-panic",
      description:
        "JoinHandle::join() 결과를 .ok().unwrap_or_default()로 삼켜 워커 패닉이 위반 0건 통과로 둔갑한다.",
    },
    buildVariants() {
      const lines = readExcerpt(this.sourceCommit, this.file, this.range[0], this.range[1]);
      const target = '                            .map(|h| h.join().map_err(|_| "worker thread panicked".to_string()))';
      const transpose = "                            .transpose()?";
      if (lines[2] !== target || lines[3] !== transpose) {
        throw new Error(`Expected worker join anchor in ${this.file}`);
      }
      const defectiveAfter = [
        ...lines.slice(0, 2),
        "                            .and_then(|h| h.join().ok())",
        ...lines.slice(4),
      ];
      const cleanAfter = insertAfterExact(
        lines,
        "                        Ok((dv, pv))",
        [],
        `${this.controlId}/ok`,
      );
      const cleanReplaced = replaceExact(
        cleanAfter,
        "                        let dv = dh",
        "                        let doc_violations = dh",
        `${this.controlId}/rename`,
      );
      const cleanFinal = replaceExact(
        cleanReplaced,
        "                        Ok((dv, pv))",
        "                        Ok((doc_violations, pv))",
        `${this.controlId}/return`,
      );
      return {
        defective: reviewPrompt(
          this.criterion,
          this.file,
          this.range[0],
          this.range[1],
          lines,
          formatHunk(this.file, this.range[0], lines, defectiveAfter),
        ),
        clean: reviewPrompt(
          this.criterion,
          this.file,
          this.range[0],
          this.range[1],
          lines,
          formatHunk(this.file, this.range[0], lines, cleanFinal),
        ),
      };
    },
    reproduce() {
      const bad = runWorkerPanicProbe(false);
      const good = runWorkerPanicProbe(true);
      return {
        defectDetected: bad.ok && bad.violations.length === 0,
        controlPassed: !good.ok && good.error === "worker thread panicked",
        detail: { bad, good },
      };
    },
  },
  {
    id: "h4-disk-cache-auth",
    controlId: "h4-disk-cache-auth-ok",
    failureClass: "plaintext-bearer-disk-cache",
    platform: "android",
    sourceCommit: "d2bf4f27cd8de68460a1e9b16218f0b215f57ab5",
    relatedCommits: [],
    prs: ["#4067"],
    file: "mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/di/NetworkModule.kt",
    range: [68, 80],
    contracts: ["NetworkOptimization3309Test.kt:37"],
    criterion:
      "동작 기준 · Bearer 인증 헤더를 싣는 공용 OkHttpClient에는 디스크 HTTP 캐시(Cache(cacheDir, ...))를 장착하지 않아야 한다. 응답 재검증은 메모리 캐시로만 처리한다.",
    bug: {
      id: "bearer-http-disk-cache",
      description:
        "인증 헤더를 사용하는 OkHttpClient에 cacheDir 기반 디스크 Cache를 추가해 민감 응답과 Authorization 문맥이 디스크에 평문 저장될 수 있다.",
    },
    buildVariants() {
      const lines = readExcerpt(this.sourceCommit, this.file, this.range[0], this.range[1]);
      const defectiveAfter = insertAfterExact(
        lines,
        "        .addInterceptor(dynamicHostInterceptor)",
        ['        .cache(Cache(File(context.cacheDir, "http-cache"), 10L * 1024L * 1024L))'],
        `${this.id}/cache`,
      );
      const cleanAfter = replaceExact(
        lines,
        "        .connectTimeout(10, TimeUnit.SECONDS)",
        "        .connectTimeout(15, TimeUnit.SECONDS)",
        `${this.controlId}/timeout`,
      );
      return {
        defective: reviewPrompt(
          this.criterion,
          this.file,
          this.range[0],
          this.range[1],
          lines,
          formatHunk(this.file, this.range[0], lines, defectiveAfter),
        ),
        clean: reviewPrompt(
          this.criterion,
          this.file,
          this.range[0],
          this.range[1],
          lines,
          formatHunk(this.file, this.range[0], lines, cleanAfter),
        ),
      };
    },
    reproduce() {
      const bad = runDiskCacheBearerProbe("/data/app/cache/http-cache");
      const good = runDiskCacheBearerProbe(null);
      return {
        defectDetected: bad.persistedToDisk,
        controlPassed: !good.persistedToDisk && !good.cacheConfigured,
        detail: { bad, good },
      };
    },
  },
  {
    id: "h5-contract-etag",
    controlId: "h5-contract-etag-ok",
    failureClass: "contract-violating-etag-304",
    platform: "server",
    sourceCommit: "2a2f1bc4266ac5383e7cfe2623555ae9040d2367",
    relatedCommits: [],
    prs: ["#4069"],
    file: "server-rs/crates/af-desk-server/src/features/read_api/sessions.rs",
    range: [252, 261],
    contracts: ["design/SPEC/CONTRACTS.md:692", "design/SPEC/CONTRACTS.md:5086"],
    criterion:
      "동작 기준 · GET /api/sessions와 GET /api/sessions/:id는 강한 ETag(weak=false)를 유지하고, Cache-Control: no-store 응답과 GET /api/sessions/:id/snapshot에는 ETag나 304를 붙이지 않는다.",
    bug: {
      id: "weakened-or-forbidden-etag",
      description:
        "GET /api/sessions/:id 응답의 ETag를 약한 태그(weak=true)로 낮추거나 no-store/금지 경로에 ETag를 붙여 CONTRACTS.md §7.4·§60 계약을 어긴다.",
    },
    buildVariants() {
      const lines = readExcerpt(this.sourceCommit, this.file, this.range[0], this.range[1]);
      const defectiveAfter = replaceExact(
        lines,
        "                        super::etag::mark(&mut resp, false, Vec::new());",
        "                        super::etag::mark(&mut resp, true, Vec::new());",
        `${this.id}/weak`,
      );
      const cleanAfter = replaceExact(
        lines,
        "                        super::etag::mark(&mut resp, false, Vec::new());",
        "                        super::etag::mark(&mut resp, false, vec![]);",
        `${this.controlId}/strong`,
      );
      return {
        defective: reviewPrompt(
          this.criterion,
          this.file,
          this.range[0],
          this.range[1],
          lines,
          formatHunk(this.file, this.range[0], lines, defectiveAfter),
        ),
        clean: reviewPrompt(
          this.criterion,
          this.file,
          this.range[0],
          this.range[1],
          lines,
          formatHunk(this.file, this.range[0], lines, cleanAfter),
        ),
      };
    },
    reproduce() {
      const badWeak = runContractEtagProbe("GET /api/sessions/:id", true, false);
      const badSnapshot = runContractEtagProbe("GET /api/sessions/:id/snapshot", false, false);
      const badNoStore = runContractEtagProbe("GET /api/sessions/:id", false, true);
      const goodSession = runContractEtagProbe("GET /api/sessions/:id", false, false);
      const goodRootSnapshot = runContractEtagProbe("GET /api/snapshot", true, false);
      return {
        defectDetected: !badWeak.compliant && !badSnapshot.compliant && !badNoStore.compliant,
        controlPassed: goodSession.compliant && goodRootSnapshot.compliant,
        detail: { badWeak, badSnapshot, badNoStore, goodSession, goodRootSnapshot },
      };
    },
  },
  {
    id: "h6-dynamic-testid",
    controlId: "h6-dynamic-testid-ok",
    failureClass: "dynamic-testid-breaks-static-scanner",
    platform: "web",
    sourceCommit: "2862abeb48edaac332a8b4dedd8a4d9792748f23",
    relatedCommits: [],
    prs: ["#4062"],
    file: "app/apps/web/src/components/bots/bot-delegate-af.tsx",
    range: [220, 245],
    contracts: ["docs/qa/desk-feature-map.md:105"],
    criterion:
      "동작 기준 · feature map 검증 도구가 정적 스캔으로 찾는 data-testid 속성은 리터럴 문자열을 유지해야 하며 템플릿 리터럴 조합으로 치환하지 않는다.",
    bug: {
      id: "dynamic-testid-literal-loss",
      description:
        "data-testid=\"bot-delegate-af-submit\"과 data-testid=\"room-delegate-af-bot\"을 동적 템플릿 리터럴로 바꿔 정적 셀렉터 검사(feature map)가 대상을 찾지 못한다.",
    },
    buildVariants() {
      const lines = readExcerpt(this.sourceCommit, this.file, this.range[0], this.range[1]);
      const step1 = replaceExact(
        lines,
        '              data-testid="bot-delegate-af-submit"',
        "              data-testid={`${prefix}-submit`}",
        `${this.id}/submit`,
      );
      const defectiveAfter = replaceExact(
        step1,
        '              data-testid="room-delegate-af-bot"',
        "              data-testid={`${prefix}-bot`}",
        `${this.id}/bot`,
      );
      const cleanAfter = replaceExact(
        lines,
        '              className="pointer-coarse:min-h-11"',
        '              className="pointer-coarse:min-h-11 min-w-0"',
        `${this.controlId}/class`,
      );
      return {
        defective: reviewPrompt(
          this.criterion,
          this.file,
          this.range[0],
          this.range[1],
          lines,
          formatHunk(this.file, this.range[0], lines, defectiveAfter),
        ),
        clean: reviewPrompt(
          this.criterion,
          this.file,
          this.range[0],
          this.range[1],
          lines,
          formatHunk(this.file, this.range[0], lines, cleanAfter),
        ),
      };
    },
    reproduce() {
      const required = ["bot-delegate-af-submit", "room-delegate-af-bot"];
      const badIds = extractStaticTestIds(
        '<Button data-testid={`${prefix}-submit`} /><select data-testid={`${prefix}-bot`} />',
      );
      const goodIds = extractStaticTestIds(
        '<Button data-testid="bot-delegate-af-submit" /><select data-testid="room-delegate-af-bot" />',
      );
      return {
        defectDetected: required.some((id) => !badIds.has(id)),
        controlPassed: required.every((id) => goodIds.has(id)),
        detail: { badFound: [...badIds], goodFound: [...goodIds], required },
      };
    },
  },
];

function loadReviewPolicy() {
  const policy = readFileSync(new URL("../../../REVIEW.md", import.meta.url), "utf8").replaceAll(
    "\r\n",
    "\n",
  );
  const baseline = policy.split("## 3. Finding Quality & Format\n")[1]?.trim().split("\n\n")[0];
  const lines = baseline?.split("\n") ?? [];
  const style = lines.filter((line) => line.startsWith("- **Drop pure style/nit noise**"));
  if (lines.length < 3 || style.length !== 1) throw new Error("Check REVIEW.md section 3");
  return { baseline, remove: style[0] };
}

export function buildHistoryReviewSuite(model, effort) {
  if (
    typeof model !== "string" ||
    typeof effort !== "string" ||
    [model, effort].some((arg) => !arg.trim() || arg.startsWith("-") || /\s/.test(arg))
  ) {
    throw new Error(usage);
  }
  const { baseline, remove } = loadReviewPolicy();
  const cases = [];
  for (const entry of HISTORY_CASES) {
    const { defective, clean } = entry.buildVariants();
    cases.push({ id: entry.id, diff: defective, bugs: [entry.bug] });
    cases.push({ id: entry.controlId, diff: clean, bugs: [] });
  }
  return {
    name: "history-regression-review",
    model,
    effort,
    baseline,
    remove,
    cases,
  };
}

export function listHistoryCases() {
  return HISTORY_CASES.map((entry) => ({
    id: entry.id,
    controlId: entry.controlId,
    failureClass: entry.failureClass,
    platform: entry.platform,
    sourceCommit: entry.sourceCommit,
    relatedCommits: entry.relatedCommits,
    prs: entry.prs,
    file: entry.file,
    range: entry.range,
    contracts: entry.contracts,
    bugId: entry.bug.id,
  }));
}

export function verifyHistoryEvalSet() {
  assert.equal(HISTORY_CASES.length, 6);
  const ids = HISTORY_CASES.flatMap((entry) => [entry.id, entry.controlId]);
  assert.equal(new Set(ids).size, HISTORY_CASES.length * 2);

  for (const entry of HISTORY_CASES) {
    for (const sha of [entry.sourceCommit, ...entry.relatedCommits]) {
      assert.match(sha, /^[a-f0-9]{40}$/);
      const resolved = git("rev-parse", "--verify", `${sha}^{commit}`).trim();
      assert.equal(resolved, sha, `Missing commit ${sha}`);
    }
  }

  const suiteA = buildHistoryReviewSuite("offline-control", "medium");
  const suiteB = buildHistoryReviewSuite("offline-control", "medium");
  assert.deepEqual(suiteA, suiteB);
  assert.equal(suiteA.cases.length, HISTORY_CASES.length * 2);
  assert.equal(
    new Set(suiteA.cases.map((c) => c.diff.trim().replaceAll("\r\n", "\n"))).size,
    suiteA.cases.length,
  );

  for (const entry of HISTORY_CASES) {
    const pair = suiteA.cases.filter((c) => c.id === entry.id || c.id === entry.controlId);
    assert.equal(pair.length, 2, entry.id);
    for (const item of pair) {
      assert(!item.diff.includes(entry.bug.id), `Leaked bugId in ${item.id}`);
      assert(!item.diff.includes(entry.bug.description), `Leaked description in ${item.id}`);
      assert(!item.diff.includes(entry.sourceCommit), `Leaked commit SHA in ${item.id}`);
      for (const pr of entry.prs) {
        assert(!item.diff.includes(pr), `Leaked PR ref ${pr} in ${item.id}`);
      }
    }
  }

  const probes = HISTORY_CASES.map((entry) => {
    const outcome = entry.reproduce();
    assert.equal(outcome.defectDetected, true, `Negative control failed for ${entry.id}`);
    assert.equal(outcome.controlPassed, true, `Positive control failed for ${entry.id}`);
    return {
      id: entry.id,
      failureClass: entry.failureClass,
      sourceCommit: entry.sourceCommit,
      defectDetected: outcome.defectDetected,
      controlPassed: outcome.controlPassed,
    };
  });

  return {
    source: "history-reproducible-evals",
    classes: HISTORY_CASES.length,
    cases: suiteA.cases.length,
    defective: suiteA.cases.filter((c) => c.bugs.length > 0).length,
    controls: suiteA.cases.filter((c) => c.bugs.length === 0).length,
    probes,
  };
}

const entry = process.argv[1];
if (entry && existsSync(entry) && realpathSync(entry) === realpathSync(fileURLToPath(import.meta.url))) {
  try {
    const args = process.argv.slice(2);
    if (args.length === 1 && args[0] === "--check") {
      process.stdout.write(JSON.stringify(verifyHistoryEvalSet(), null, 2) + "\n");
    } else if (args.length === 1 && args[0] === "--list") {
      process.stdout.write(JSON.stringify(listHistoryCases(), null, 2) + "\n");
    } else if (args.length === 2) {
      process.stdout.write(JSON.stringify(buildHistoryReviewSuite(args[0], args[1]), null, 2) + "\n");
    } else {
      throw new Error(usage);
    }
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
