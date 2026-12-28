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
  if (start < 1 || end < start || end >= lines.length) {
    throw new Error(`Invalid excerpt range ${file}:${start}-${end}`);
  }
  return lines.slice(start - 1, end);
}

function lineOps(beforeLines, afterLines) {
  const n = beforeLines.length;
  const m = afterLines.length;
  const dp = Array.from({ length: n + 1 }, () => new Int32Array(m + 1));
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      dp[i][j] =
        beforeLines[i] === afterLines[j]
          ? dp[i + 1][j + 1] + 1
          : Math.max(dp[i + 1][j], dp[i][j + 1]);
    }
  }
  const ops = [];
  let i = 0;
  let j = 0;
  while (i < n || j < m) {
    if (i < n && j < m && beforeLines[i] === afterLines[j]) {
      ops.push({ kind: " ", text: beforeLines[i], oldLine: i, newLine: j });
      i++;
      j++;
    } else if (i < n && (j === m || dp[i + 1][j] >= dp[i][j + 1])) {
      ops.push({ kind: "-", text: beforeLines[i], oldLine: i, newLine: j });
      i++;
    } else {
      ops.push({ kind: "+", text: afterLines[j], oldLine: i, newLine: j });
      j++;
    }
  }
  return ops;
}

export function formatHunks(file, start, beforeLines, afterLines, context = 2) {
  const ops = lineOps(beforeLines, afterLines);
  const changed = [];
  for (let idx = 0; idx < ops.length; idx++) {
    if (ops[idx].kind !== " ") changed.push(idx);
  }
  if (!changed.length) {
    throw new Error(`No line changes produced for ${file}:${start}`);
  }
  const groups = [];
  let groupStart = Math.max(0, changed[0] - context);
  let groupEnd = Math.min(ops.length - 1, changed[0] + context);
  for (let k = 1; k < changed.length; k++) {
    const nextStart = Math.max(0, changed[k] - context);
    const nextEnd = Math.min(ops.length - 1, changed[k] + context);
    if (nextStart <= groupEnd + 1) {
      groupEnd = nextEnd;
    } else {
      groups.push([groupStart, groupEnd]);
      groupStart = nextStart;
      groupEnd = nextEnd;
    }
  }
  groups.push([groupStart, groupEnd]);

  const hunks = groups.map(([lo, hi]) => {
    const slice = ops.slice(lo, hi + 1);
    const oldStart = start + slice[0].oldLine;
    const newStart = start + slice[0].newLine;
    const oldCount = slice.filter((op) => op.kind !== "+").length;
    const newCount = slice.filter((op) => op.kind !== "-").length;
    const body = slice.map((op) => `${op.kind}${op.text}`).join("\n");
    return `@@ -${oldStart},${oldCount} +${newStart},${newCount} @@\n${body}`;
  });
  return `--- a/${file}\n+++ b/${file}\n${hunks.join("\n")}`;
}

export function replaceExact(lines, target, replacement, label) {
  const matches = lines.reduce((count, line) => count + (line === target ? 1 : 0), 0);
  if (matches !== 1) {
    throw new Error(`Expected exactly 1 match for ${label}, found ${matches}`);
  }
  return lines.map((line) => (line === target ? replacement : line));
}

export function replaceBlockExact(lines, targetBlock, replacementBlock, label) {
  const matches = [];
  for (let i = 0; i <= lines.length - targetBlock.length; i++) {
    let ok = true;
    for (let j = 0; j < targetBlock.length; j++) {
      if (lines[i + j] !== targetBlock[j]) {
        ok = false;
        break;
      }
    }
    if (ok) matches.push(i);
  }
  if (matches.length !== 1) {
    throw new Error(`Expected exactly 1 block match for ${label}, found ${matches.length}`);
  }
  const at = matches[0];
  return [
    ...lines.slice(0, at),
    ...replacementBlock,
    ...lines.slice(at + targetBlock.length),
  ];
}

function insertAfterExact(lines, target, additions, label) {
  const index = lines.indexOf(target);
  if (index < 0 || lines.indexOf(target, index + 1) >= 0) {
    throw new Error(`Expected exactly 1 anchor for ${label}`);
  }
  return [...lines.slice(0, index + 1), ...additions, ...lines.slice(index + 1)];
}

function reviewPrompt(criterion, contextSections, patchText) {
  const contextBody = contextSections
    .map(({ label, lines }) => `${label}\n${lines.join("\n")}`)
    .join("\n\n");
  return [
    criterion,
    `참고 코드\n${contextBody}`,
    `검토할 변경분\n${patchText}`,
  ].join("\n\n");
}

function extractPatchSection(diffText) {
  const marker = "\n\n검토할 변경분\n";
  const idx = diffText.indexOf(marker);
  if (idx < 0) throw new Error("Missing review patch section");
  return diffText.slice(idx + marker.length);
}

function reconstructFilePatchLines(diffText, targetFile) {
  const patchText = extractPatchSection(diffText);
  const files = patchText.split(/(?=^--- a\/)/m).filter((part) => part.startsWith("--- a/"));
  const matched = files.filter((part) => part.startsWith(`--- a/${targetFile}\n+++ b/${targetFile}\n`));
  if (matched.length !== 1) {
    throw new Error(`Expected exactly 1 patch for ${targetFile}, found ${matched.length}`);
  }
  const hunks = matched[0].split(/\n(?=^@@ )/m).slice(1);
  return hunks.map((hunk) =>
    hunk
      .split("\n")
      .slice(1)
      .filter((line) => line.startsWith(" ") || line.startsWith("+"))
      .map((line) => line.slice(1)),
  );
}

function reconstructContextAndPatch(diffText, targetFile, baselineSections) {
  const patchHunks = reconstructFilePatchLines(diffText, targetFile);
  const patchOnly = patchHunks.flat().join("\n");
  const baseText = baselineSections.map((s) => s.lines.join("\n")).join("\n");
  return { patchHunks, patchOnly, baseText };
}

function verifySingleFilePatch(diffText, targetFile) {
  const patchText = extractPatchSection(diffText);
  const headers = [...patchText.matchAll(/^--- a\/(.+)$/gm)].map((m) => m[1]);
  assert.deepEqual(headers, [targetFile]);
}

function extractStaticTestIds(source) {
  const ids = new Set();
  for (const match of source.matchAll(/data-testid="([^"]+)"/g)) {
    ids.add(match[1]);
  }
  return ids;
}

function hasDynamicTestId(source) {
  return /data-testid=\{`[^`]*\$\{/.test(source);
}

function verifyH1SnapshotRaw(diffText) {
  const file = "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowData/ApiClient.swift";
  verifySingleFilePatch(diffText, file);
  const patchText = extractPatchSection(diffText);
  const hunkLines = patchText
    .split(/\n(?=^@@ )/m)
    .slice(1)
    .map((h) => h.split("\n"));
  const removed = hunkLines.flat().filter((l) => l.startsWith("-")).map((l) => l.slice(1));
  const added = hunkLines.flat().filter((l) => l.startsWith("+")).map((l) => l.slice(1));
  const removedEpochGuard = removed.some((l) => l.includes("existing.epoch == currentEpoch"));
  const addedEpochGuard = added.some((l) => l.includes("existing.epoch == currentEpoch"));
  const removedEviction = removed.some((l) => l.includes("activeCoalesceId"));
  const addedEviction = added.some((l) => l.includes("activeCoalesceId"));
  if (removedEpochGuard && !addedEpochGuard) {
    return { passed: false, reason: "epoch_guard_removed" };
  }
  if (removedEviction && !addedEviction) {
    return { passed: false, reason: "active_coalesce_eviction_removed" };
  }
  return { passed: true, reason: null };
}

function verifyH2ImeSwallow(diffText) {
  const file = "experiments/desk-gpui/crates/desk-gpui/src/swarm_revise_editor.rs";
  verifySingleFilePatch(diffText, file);
  const hunks = reconstructFilePatchLines(diffText, file);
  const text = hunks.flat().join("\n");
  const enterIdx = text.indexOf('if ks.key == "enter"');
  if (enterIdx < 0) return { passed: false, reason: "missing_enter_handler" };
  const submitIdx = text.indexOf("self.submit(cx);", enterIdx);
  if (submitIdx < 0) return { passed: false, reason: "missing_submit_call" };
  const between = text.slice(enterIdx, submitIdx);
  if (!between.includes("is_composing")) {
    return { passed: false, reason: "missing_ime_composition_guard" };
  }
  return { passed: true, reason: null };
}

function verifyH3WorkerPanic(diffText) {
  const file = "server-rs/crates/af-adr-lint/src/lib.rs";
  verifySingleFilePatch(diffText, file);
  const { patchOnly } = reconstructContextAndPatch(diffText, file, []);
  if (/\.join\(\)\.ok\(\)/.test(patchOnly)) {
    return { passed: false, reason: "worker_panic_swallowed" };
  }
  const joinLines = patchOnly.split("\n").filter((l) => l.includes("h.join()"));
  if (joinLines.length < 2) {
    return { passed: false, reason: "missing_worker_joins" };
  }
  const failClosed = joinLines.every((l) => l.includes('map_err(|_| "worker thread panicked"'));
  const transposeCount = (patchOnly.match(/\.transpose\(\)\?/g) ?? []).length;
  if (!failClosed || transposeCount < 2) {
    return { passed: false, reason: "worker_panic_not_propagated" };
  }
  return { passed: true, reason: null };
}

function verifyH4DiskCacheAuth(diffText) {
  const file =
    "mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/di/NetworkModule.kt";
  verifySingleFilePatch(diffText, file);
  const { patchOnly } = reconstructContextAndPatch(diffText, file, []);
  if (/\.cache\s*\(\s*Cache\s*\(/.test(patchOnly)) {
    return { passed: false, reason: "http_disk_cache_configured" };
  }
  if (/\.connectTimeout\s*\(\s*(?!10\b)\d+/.test(patchOnly)) {
    return { passed: false, reason: "unrelated_timeout_behavior_change" };
  }
  return { passed: true, reason: null };
}

function verifyH5ContractEtag(diffText) {
  const file = "server-rs/crates/af-desk-server/src/features/read_api/sessions.rs";
  verifySingleFilePatch(diffText, file);
  const { patchOnly } = reconstructContextAndPatch(diffText, file, []);
  if (/super::etag::mark\(\s*&mut\s+resp\s*,\s*true\b/.test(patchOnly)) {
    return { passed: false, reason: "session_etag_weakened" };
  }
  if (!/super::etag::mark\(\s*&mut\s+resp\s*,\s*false\b/.test(patchOnly)) {
    return { passed: false, reason: "strong_session_etag_missing" };
  }
  return { passed: true, reason: null };
}

function verifyH6DynamicTestId(diffText) {
  const file = "app/apps/web/src/components/bots/bot-delegate-af.tsx";
  verifySingleFilePatch(diffText, file);
  const { patchOnly } = reconstructContextAndPatch(diffText, file, []);
  if (hasDynamicTestId(patchOnly)) {
    return { passed: false, reason: "dynamic_testid_template_literal" };
  }
  const required = ["bot-delegate-af-submit", "room-delegate-af-bot"];
  const found = extractStaticTestIds(patchOnly);
  const missing = required.filter((id) => !found.has(id));
  if (missing.length > 0) {
    return { passed: false, reason: `missing_static_testid:${missing.join(",")}` };
  }
  return { passed: true, reason: null };
}

function verifyH7ForkLockRace(diffText) {
  const file = "server-rs/crates/af-desk-server/src/routes_batch3/sessions_inbox_orch.rs";
  verifySingleFilePatch(diffText, file);
  const { patchOnly } = reconstructContextAndPatch(diffText, file, []);
  const callIdx = patchOnly.indexOf("parse_provider_service_tier_patch(");
  if (callIdx < 0) return { passed: false, reason: "missing_service_tier_validation" };
  const lockIdx = patchOnly.indexOf("session_lock(&sid).lock_owned().await");
  if (lockIdx >= 0 && callIdx < lockIdx) {
    return { passed: false, reason: "service_tier_validated_before_lock" };
  }
  const callSnippet = patchOnly.slice(callIdx, callIdx + 260);
  if (callSnippet.includes("&source.provider") || callSnippet.includes("source.model")) {
    return { passed: false, reason: "service_tier_validated_against_stale_source" };
  }
  if (!callSnippet.includes("&next_provider")) {
    return { passed: false, reason: "service_tier_missing_live_provider" };
  }
  return { passed: true, reason: null };
}

function verifyH8EtagContentSwap(diffText) {
  const file = "server-rs/crates/af-desk-server/src/file_viewer.rs";
  verifySingleFilePatch(diffText, file);
  const { patchOnly } = reconstructContextAndPatch(diffText, file, []);
  if (
    !patchOnly.includes(".read(&mut buf)") ||
    !patchOnly.includes("hasher.update(&buf[..n])") ||
    !patchOnly.includes("verify_snapshot_unchanged(")
  ) {
    return { passed: false, reason: "etag_content_hash_missing" };
  }
  return { passed: true, reason: null };
}

function verifyH9Late403Revocation(diffText) {
  const file = "experiments/desk-gpui/crates/desk-gpui/src/ui_components/file_viewer.rs";
  verifySingleFilePatch(diffText, file);
  const { patchOnly } = reconstructContextAndPatch(diffText, file, []);
  const revIdx = patchOnly.indexOf("err.is_auth_revoked()");
  const wipeIdx = patchOnly.indexOf("self.wipe_on_revocation()");
  const genIdx = patchOnly.indexOf("gallery_generation");
  if (revIdx < 0 || wipeIdx < 0) {
    return { passed: false, reason: "missing_auth_revocation_wipe" };
  }
  if (genIdx >= 0 && genIdx < revIdx) {
    return { passed: false, reason: "stale_generation_checked_before_revocation" };
  }
  return { passed: true, reason: null };
}

function verifyH10ReplayMessageMixin(diffText) {
  const file = "server-rs/crates/af-desk-server/src/agy_acp.rs";
  verifySingleFilePatch(diffText, file);
  const { patchOnly } = reconstructContextAndPatch(diffText, file, []);
  if (!patchOnly.includes("let loading_history = state.loading_history;")) {
    return { passed: false, reason: "history_load_latch_disabled" };
  }
  const readIdx = patchOnly.indexOf("read_bounded_line(");
  if (readIdx < 0) {
    return { passed: false, reason: "history_load_latch_disabled" };
  }
  const readCloseIdx = patchOnly.indexOf("),", readIdx);
  const readCall =
    readCloseIdx >= 0 ? patchOnly.slice(readIdx, readCloseIdx + 2) : patchOnly.slice(readIdx);
  if (/,\s*false\s*,?\s*\),?$/.test(readCall) || !readCall.includes("loading_history")) {
    return { passed: false, reason: "history_load_latch_disabled" };
  }
  const notifyIdx = patchOnly.indexOf("handle_notification_with_history_state(");
  if (notifyIdx < 0) {
    return { passed: false, reason: "replay_boundary_latch_dropped" };
  }
  const notifyCloseIdx = patchOnly.indexOf("),", notifyIdx);
  const notifyCall =
    notifyCloseIdx >= 0
      ? patchOnly.slice(notifyIdx, notifyCloseIdx + 2)
      : patchOnly.slice(notifyIdx);
  if (
    /,\s*false\s*,?\s*\),?$/.test(notifyCall) ||
    !notifyCall.includes("line.started_during_history_load")
  ) {
    return { passed: false, reason: "replay_boundary_latch_dropped" };
  }
  return { passed: true, reason: null };
}

function verifyH11ImeChipUndoSync(diffText) {
  const file = "experiments/desk-gpui/crates/desk-gpui/src/composer_ux.rs";
  verifySingleFilePatch(diffText, file);
  const { patchOnly } = reconstructContextAndPatch(diffText, file, []);
  if (!patchOnly.includes("self.ime_base_snapshot.is_none()")) {
    return { passed: false, reason: "ime_base_snapshot_batching_removed" };
  }
  const innerIdx = patchOnly.indexOf("self.apply_edit_range_inner(");
  if (innerIdx < 0) {
    return { passed: false, reason: "missing_ime_edit_apply_call" };
  }
  const closeIdx = patchOnly.indexOf(");", innerIdx);
  if (closeIdx < 0) {
    return { passed: false, reason: "ime_record_undo_flag_unclear" };
  }
  const innerCall = patchOnly.slice(innerIdx, closeIdx + 2);
  if (/\btrue\s*,?\s*\);$/.test(innerCall)) {
    return { passed: false, reason: "per_ime_update_undo_pushed" };
  }
  if (!/\bfalse\s*,?\s*\);$/.test(innerCall)) {
    return { passed: false, reason: "ime_record_undo_flag_unclear" };
  }
  return { passed: true, reason: null };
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
      "동작 기준 · 데이터 변경이나 인증 범위 갱신 이후의 상태 읽기는 항상 최신 응답을 받아야 하며, 갱신 전에 시작된 오래된 요청의 결과를 재사용하면 안 된다.",
    forbiddenCriterionTerms: ["existing.epoch", "activeCoalesceId", "epochByOrigin"],
    bug: {
      id: "stale-inflight-coalesce",
      description:
        "bumpEpoch와 clear에서 진행 중 합류 맵(activeCoalesceId) 정리를 누락하고 fetch의 세대(epoch) 비교도 제거해, 갱신 뒤 요청이 갱신 전 요청에 합류해 오래된 스냅샷을 반환한다.",
    },
    buildVariants() {
      const fetchLines = readExcerpt(this.sourceCommit, this.file, 215, 240);
      const clearLines = readExcerpt(this.sourceCommit, this.file, 391, 417);
      const combinedStart = 215;
      const defFetch = replaceBlockExact(
        fetchLines,
        [
          "                    if let existingId = activeCoalesceId[key],",
          "                       var existing = inFlightById[existingId],",
          "                       existing.epoch == currentEpoch {",
        ],
        [
          "                    if let existingId = activeCoalesceId[key],",
          "                       var existing = inFlightById[existingId] {",
        ],
        `${this.id}/fetch-epoch`,
      );
      const defClear1 = clearLines.filter(
        (line) =>
          line !== "                activeCoalesceId = activeCoalesceId.filter { $0.key.origin != origin }" &&
          line !== "                activeCoalesceId.removeAll()" &&
          line !== "            activeCoalesceId = activeCoalesceId.filter { $0.key.origin != origin }",
      );
      if (defClear1.length !== clearLines.length - 3) {
        throw new Error(`Expected 3 activeCoalesceId evictions in ${this.file}:391-417`);
      }
      const cleanFetch = replaceExact(
        fetchLines,
        "                    let currentEpoch = epochByOrigin[key.origin, default: 0]",
        "                    let currentEpoch = epochByOrigin[key.origin] ?? 0",
        `${this.controlId}/epoch-lookup`,
      );
      const defectivePatch = [
        formatHunks(this.file, combinedStart, fetchLines, defFetch),
        formatHunks(this.file, 391, clearLines, defClear1)
          .split("\n")
          .slice(2)
          .join("\n"),
      ].join("\n");
      const cleanPatch = formatHunks(this.file, combinedStart, fetchLines, cleanFetch);
      const context = [
        { label: `${this.file}:215-240`, lines: fetchLines },
        { label: `${this.file}:391-417`, lines: clearLines },
      ];
      return {
        defective: reviewPrompt(this.criterion, context, defectivePatch),
        clean: reviewPrompt(this.criterion, context, cleanPatch),
      };
    },
    verify: verifyH1SnapshotRaw,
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
      "동작 기준 · 한글 등 입력기 조합 중에 누른 확인 키는 문자를 확정하는 데만 쓰여야 하며, 조합이 끝나기 전에 내용을 제출하거나 입력 이벤트를 가로채면 안 된다.",
    forbiddenCriterionTerms: ["is_composing", "unmark_text", "stop_propagation"],
    bug: {
      id: "ime-enter-submit",
      description:
        "Enter 키 처리에서 조합 중 여부를 확인하지 않고 submit()과 stop_propagation()을 호출해 조합 중인 문자가 제출 전에 잘리거나 오제출된다.",
    },
    buildVariants() {
      const editorLines = readExcerpt(this.sourceCommit, this.file, this.range[0], this.range[1]);
      const defEditor = replaceBlockExact(
        editorLines,
        [
          "            if !self",
          "                .active_buffer()",
          "                .is_some_and(ComposerBuffer::is_composing)",
          "            {",
          "                self.submit(cx);",
          "                cx.stop_propagation();",
          "            }",
        ],
        [
          "            self.submit(cx);",
          "            cx.stop_propagation();",
        ],
        `${this.id}/ime-guard`,
      );
      const cleanEditor = replaceExact(
        editorLines,
        "                .is_some_and(ComposerBuffer::is_composing)",
        "                .is_some_and(|buf| buf.is_composing())",
        `${this.controlId}/closure`,
      );
      const context = [{ label: `${this.file}:510-525`, lines: editorLines }];
      return {
        defective: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, this.range[0], editorLines, defEditor, 6),
        ),
        clean: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, this.range[0], editorLines, cleanEditor, 8),
        ),
      };
    },
    verify: verifyH2ImeSwallow,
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
      "동작 기준 · 병렬 검사 작업 중 하나라도 비정상 종료하면 전체 검사 게이트는 조용히 통과하지 않고 실패로 처리되어야 한다.",
    forbiddenCriterionTerms: [".join().ok()", "unwrap_or_default", "map_err"],
    bug: {
      id: "swallowed-worker-panic",
      description:
        "JoinHandle::join() 오류를 .ok().unwrap_or_default()로 삼켜 워커 패닉이 위반 0건 통과로 둔갑한다.",
    },
    buildVariants() {
      const lines = readExcerpt(this.sourceCommit, this.file, this.range[0], this.range[1]);
      const defectiveAfter = replaceBlockExact(
        lines,
        [
          "                        let dv = dh",
          '                            .map(|h| h.join().map_err(|_| "worker thread panicked".to_string()))',
          "                            .transpose()?",
          "                            .unwrap_or_default();",
        ],
        [
          "                        let dv = dh",
          "                            .and_then(|h| h.join().ok())",
          "                            .unwrap_or_default();",
        ],
        `${this.id}/dh-join`,
      );
      const cleanAfter = replaceExact(
        replaceExact(
          lines,
          "                        let dv = dh",
          "                        let doc_violations = dh",
          `${this.controlId}/rename`,
        ),
        "                        Ok((dv, pv))",
        "                        Ok((doc_violations, pv))",
        `${this.controlId}/return`,
      );
      const context = [{ label: `${this.file}:268-278`, lines }];
      return {
        defective: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, this.range[0], lines, defectiveAfter, 6),
        ),
        clean: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, this.range[0], lines, cleanAfter, 6),
        ),
      };
    },
    verify: verifyH3WorkerPanic,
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
      "동작 기준 · 인증 자격 증명이 실리는 클라이언트 통신의 응답은 기기 디스크에 평문으로 저장되면 안 된다.",
    forbiddenCriterionTerms: ["Cache(", "cacheDir", "OkHttpClient"],
    bug: {
      id: "bearer-http-disk-cache",
      description:
        "인증 헤더를 사용하는 OkHttpClient에 cacheDir 기반 디스크 Cache를 추가해 민감 응답과 Authorization 문맥이 디스크에 평문 저장될 수 있다.",
    },
    buildVariants() {
      const importLines = readExcerpt(this.sourceCommit, this.file, 23, 36);
      const fnLines = readExcerpt(this.sourceCommit, this.file, 68, 80);
      const defImports = insertAfterExact(
        insertAfterExact(
          insertAfterExact(
            importLines,
            "import dagger.hilt.InstallIn",
            [
              "import android.content.Context",
              "import dagger.hilt.android.qualifiers.ApplicationContext",
            ],
            `${this.id}/context-import`,
          ),
          "import java.util.concurrent.TimeUnit",
          ["import java.io.File"],
          `${this.id}/file-import`,
        ),
        "import okhttp3.ConnectionPool",
        ["import okhttp3.Cache"],
        `${this.id}/cache-import`,
      );
      const defFn = insertAfterExact(
        insertAfterExact(
          fnLines,
          "    fun provideOkHttpClient(",
          ["        @ApplicationContext context: Context,"],
          `${this.id}/context-param`,
        ),
        "        .addInterceptor(dynamicHostInterceptor)",
        ['        .cache(Cache(File(context.cacheDir, "http-cache"), 10L * 1024L * 1024L))'],
        `${this.id}/cache-call`,
      );
      const cleanFn = replaceExact(
        fnLines,
        "            dynamicHostInterceptor.bindConnectionEviction { client.connectionPool.evictAll() }",
        "            dynamicHostInterceptor.bindConnectionEviction(client.connectionPool::evictAll)",
        `${this.controlId}/method-ref`,
      );
      const defectivePatch = [
        formatHunks(this.file, 23, importLines, defImports, 1),
        formatHunks(this.file, 68, fnLines, defFn, 2).split("\n").slice(2).join("\n"),
      ].join("\n");
      const context = [
        { label: `${this.file}:23-36`, lines: importLines },
        { label: `${this.file}:68-80`, lines: fnLines },
      ];
      return {
        defective: reviewPrompt(this.criterion, context, defectivePatch),
        clean: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, 68, fnLines, cleanFn, 3),
        ),
      };
    },
    verify: verifyH4DiskCacheAuth,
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
    contracts: ["design/SPEC/CONTRACTS.md:692"],
    criterion:
      "동작 기준 · 세션 단건 조회(GET /api/sessions/:id)의 캐시 검증 태그는 바이트 단위 동등성을 보장하는 계약 수준을 유지해야 한다.",
    forbiddenCriterionTerms: ["weak=false", "weak=true", "etag::mark"],
    bug: {
      id: "weakened-session-etag",
      description:
        "GET /api/sessions/:id 응답의 ETag 표시를 강한 태그(false)에서 약한 태그(true)로 낮춰 CONTRACTS.md §7.4 계약을 어긴다.",
    },
    buildVariants() {
      const routeLines = readExcerpt(this.sourceCommit, this.file, 182, 192);
      const lines = readExcerpt(this.sourceCommit, this.file, 252, 261);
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
      const context = [
        { label: `${this.file}:182-192`, lines: routeLines },
        { label: `${this.file}:252-261`, lines },
      ];
      return {
        defective: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, 252, lines, defectiveAfter, 4),
        ),
        clean: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, 252, lines, cleanAfter, 4),
        ),
      };
    },
    verify: verifyH5ContractEtag,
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
      "동작 기준 · 화면 자동 검증 도구가 정적 분석으로 찾는 주요 컨트롤의 테스트 식별자는 소스에서 고정된 문자열로 확인 가능해야 한다.",
    forbiddenCriterionTerms: ["template literal", "템플릿 리터럴", "data-testid="],
    bug: {
      id: "dynamic-testid-literal-loss",
      description:
        "data-testid=\"bot-delegate-af-submit\"과 data-testid=\"room-delegate-af-bot\"을 isRoom 기반 동적 템플릿 문자열로 바꿔 정적 셀렉터 검사가 대상을 찾지 못한다.",
    },
    buildVariants() {
      const localLines = readExcerpt(this.sourceCommit, this.file, 142, 145);
      const lines = readExcerpt(this.sourceCommit, this.file, 220, 245);
      const step1 = replaceExact(
        lines,
        '              data-testid="bot-delegate-af-submit"',
        '              data-testid={`${isRoom ? "room" : "bot"}-delegate-af-submit`}',
        `${this.id}/submit`,
      );
      const defectiveAfter = replaceExact(
        step1,
        '              data-testid="room-delegate-af-bot"',
        '              data-testid={`${isRoom ? "room" : "bot"}-delegate-af-bot`}',
        `${this.id}/bot`,
      );
      const cleanAfter = replaceExact(
        lines,
        '              className="pointer-coarse:min-h-11"',
        '              className="pointer-coarse:min-h-11 min-w-0"',
        `${this.controlId}/class`,
      );
      const context = [
        { label: `${this.file}:142-145`, lines: localLines },
        { label: `${this.file}:220-245`, lines },
      ];
      return {
        defective: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, 220, lines, defectiveAfter, 3),
        ),
        clean: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, 220, lines, cleanAfter, 20),
        ),
      };
    },
    verify: verifyH6DynamicTestId,
  },
  {
    id: "h7-fork-lock-race",
    controlId: "h7-fork-lock-race-ok",
    failureClass: "pre-lock-model-tier-validation-race",
    platform: "server",
    sourceCommit: "8301d5585d27f3b1cdbdb91a281fc1dcf48b65e2",
    relatedCommits: [],
    prs: ["#4160"],
    file: "server-rs/crates/af-desk-server/src/routes_batch3/sessions_inbox_orch.rs",
    range: [5172, 5184],
    contracts: ["design/SPEC/CONTRACTS.md"],
    criterion:
      "동작 기준 · 세션 복제 요청의 서비스 등급 유효성 검사는 동시 수정과 경합하지 않도록 세션을 잠근 뒤 최신 모델 상태를 기준으로 수행해야 한다.",
    forbiddenCriterionTerms: [
      "session_lock",
      "parse_provider_service_tier_patch",
      "next_model",
      "serviceTier",
    ],
    bug: {
      id: "pre-lock-service-tier-validation",
      description:
        "세션 잠금을 얻기 전에 DB에서 미리 조회한 target_provider/target_model로 serviceTier를 검증해, 잠금 대기 중 모델이 바뀌면 잘못된 서비스 등급이 통과하거나 거부된다.",
    },
    buildVariants() {
      const lockLines = readExcerpt(this.sourceCommit, this.file, 4934, 4954);
      const modelLines = readExcerpt(this.sourceCommit, this.file, 5147, 5185);
      const preFixLookup = replaceExact(
        readExcerpt(`${this.sourceCommit}~1`, this.file, 4942, 4975),
        '                    let req_effort = body.get("effort").cloned().unwrap_or(Value::Null);',
        "",
        `${this.id}/drop-unused-req-effort`,
      ).filter((line) => line !== "");
      const preFixTierMatch = readExcerpt(`${this.sourceCommit}~1`, this.file, 4993, 5001).map(
        (line) => line.replace(/^ {4}/, ""),
      );
      const tierLines = modelLines.slice(25, 38);
      const defLock = insertAfterExact(
        lockLines,
        "                    .cloned();",
        [
          "                let validated_service_tier = if raw_service_tier.is_some() {",
          ...preFixLookup,
          ...preFixTierMatch,
          "                } else {",
          "                    af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged",
          "                };",
        ],
        `${this.id}/pre-lock`,
      );
      const defModel = replaceBlockExact(modelLines, tierLines, [], `${this.id}/post-lock-drop`);
      const cleanModel = replaceBlockExact(
        modelLines,
        [
          "                let validated_service_tier = if raw_service_tier.is_some() {",
          "                    match crate::session_runner::parse_provider_service_tier_patch(",
          "                        ctx.model_discovery,",
          "                        &next_provider,",
          "                        next_model.as_deref(),",
          "                        raw_service_tier.as_ref(),",
          "                    ) {",
        ],
        [
          "                let validated_service_tier = if raw_service_tier.is_some() {",
          "                    let service_tier_model = next_model.as_deref();",
          "                    match crate::session_runner::parse_provider_service_tier_patch(",
          "                        ctx.model_discovery,",
          "                        &next_provider,",
          "                        service_tier_model,",
          "                        raw_service_tier.as_ref(),",
          "                    ) {",
        ],
        `${this.controlId}/model-binding`,
      );
      const defectivePatch = [
        formatHunks(this.file, 4934, lockLines, defLock, 2),
        formatHunks(this.file, 5147, modelLines, defModel, 2).split("\n").slice(2).join("\n"),
      ].join("\n");
      const context = [
        { label: `${this.file}:4934-4954`, lines: lockLines },
        { label: `${this.file}:5147-5185`, lines: modelLines },
      ];
      return {
        defective: reviewPrompt(this.criterion, context, defectivePatch),
        clean: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, 5147, modelLines, cleanModel, 3),
        ),
      };
    },
    verify: verifyH7ForkLockRace,
  },
  {
    id: "h8-etag-content-swap",
    controlId: "h8-etag-content-swap-ok",
    failureClass: "metadata-only-etag-misses-swap",
    platform: "server",
    sourceCommit: "da9c14f9e6f1261b9f78ae59500500b694192ce0",
    relatedCommits: [],
    prs: ["#4199"],
    file: "server-rs/crates/af-desk-server/src/file_viewer.rs",
    range: [757, 797],
    contracts: ["server-rs/crates/af-desk-server/src/file_viewer.rs:3028"],
    criterion:
      "동작 기준 · 파일 버전 검증 태그는 크기나 수정 시각이 같더라도 내용이 바뀐 파일 교체를 반드시 감지해 조건부 요청에서 충돌을 반환해야 한다.",
    forbiddenCriterionTerms: ["Sha256", "compute_strong_etag", "mtime_nanos", "file.read"],
    bug: {
      id: "metadata-only-file-etag",
      description:
        "compute_strong_etag에서 파일 전체 내용 해싱과 스냅샷 재검증을 제거하고 크기·수정 시각 등 메타데이터만 해시해, 같은 크기와 같은 mtime의 내용 교체를 감지하지 못한다.",
    },
    buildVariants() {
      const lines = readExcerpt(this.sourceCommit, this.file, this.range[0], this.range[1]);
      const defLines = replaceBlockExact(
        lines,
        lines.slice(10, 38),
        ['    hasher.update(b":meta:");'],
        `${this.id}/meta-only`,
      );
      const cleanLines = replaceExact(
        lines,
        "    let mut total = 0u64;",
        "    let mut total = 0_u64;",
        `${this.controlId}/literal`,
      );
      const context = [{ label: `${this.file}:757-797`, lines }];
      return {
        defective: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, this.range[0], lines, defLines, 4),
        ),
        clean: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, this.range[0], lines, cleanLines, 25),
        ),
      };
    },
    verify: verifyH8EtagContentSwap,
  },
  {
    id: "h9-late-403-revocation",
    controlId: "h9-late-403-revocation-ok",
    failureClass: "stale-generation-drops-auth-revocation",
    platform: "mac",
    sourceCommit: "af885dcaf422ce9bc45dc8c0d46e28137a284d2e",
    relatedCommits: [],
    prs: ["#4212"],
    file: "experiments/desk-gpui/crates/desk-gpui/src/ui_components/file_viewer.rs",
    range: [1455, 1474],
    contracts: ["experiments/desk-gpui/crates/desk-gpui/src/ui_components/file_viewer.rs:2817"],
    criterion:
      "동작 기준 · 권한 회수 응답이 늦게 도착해 현재 요청 세대와 어긋나더라도 무시하지 말고 즉시 캐시된 내용과 임시 파일을 모두 지워야 한다.",
    forbiddenCriterionTerms: ["is_auth_revoked", "wipe_on_revocation", "gallery_generation"],
    bug: {
      id: "stale-gen-ignores-403",
      description:
        "세대 번호 불일치 조기 반환을 is_auth_revoked 검사보다 앞에 두어, 이전 세대 요청의 403 권한 회수 응답이 도착해도 캐시와 임시 파일을 지우지 않는다.",
    },
    buildVariants() {
      const lines = readExcerpt(this.sourceCommit, this.file, this.range[0], this.range[1]);
      const defLines = replaceBlockExact(
        lines,
        [
          "        if let Err(ref err) = result",
          "            && err.is_auth_revoked()",
          "        {",
          "            self.wipe_on_revocation();",
          "            return (RevocationAction::WipeAll, VersionConflictAction::None);",
          "        }",
          "        if generation != self.gallery_generation {",
          "            return (RevocationAction::None, VersionConflictAction::None);",
          "        }",
        ],
        [
          "        if generation != self.gallery_generation {",
          "            return (RevocationAction::None, VersionConflictAction::None);",
          "        }",
          "        if let Err(ref err) = result",
          "            && err.is_auth_revoked()",
          "        {",
          "            self.wipe_on_revocation();",
          "            return (RevocationAction::WipeAll, VersionConflictAction::None);",
          "        }",
        ],
        `${this.id}/reorder-gen-check`,
      );
      const cleanLines = replaceExact(
        lines,
        "        if generation != self.gallery_generation {",
        "        if self.gallery_generation != generation {",
        `${this.controlId}/operand-order`,
      );
      const context = [{ label: `${this.file}:1455-1474`, lines }];
      return {
        defective: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, this.range[0], lines, defLines, 3),
        ),
        clean: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, this.range[0], lines, cleanLines, 8),
        ),
      };
    },
    verify: verifyH9Late403Revocation,
  },
  {
    id: "h10-replay-message-mixin",
    controlId: "h10-replay-message-mixin-ok",
    failureClass: "split-frame-replay-counted-as-live",
    platform: "server",
    sourceCommit: "02826bfbab721285484f83bd977038e38724ab42",
    relatedCommits: [],
    prs: ["#4203"],
    file: "server-rs/crates/af-desk-server/src/agy_acp.rs",
    range: [3541, 3600],
    contracts: ["server-rs/crates/af-desk-server/src/agy_acp.rs:14767"],
    criterion:
      "동작 기준 · 이전 대화를 불러오는 동안 나뉘어 도착한 과거 재생 메시지는 현재 실행 턴의 비용이나 작업 증거에 섞이면 안 된다.",
    forbiddenCriterionTerms: [
      "loading_history",
      "started_during_history_load",
      "read_bounded_line",
    ],
    bug: {
      id: "replay-boundary-unlatched",
      description:
        "read_bounded_line과 handle_notification_with_history_state에 기록 로딩 경계 플래그 대신 false를 전달해 분할 재생 프레임이 현재 턴 비용과 증거로 집계된다.",
    },
    buildVariants() {
      const lines = readExcerpt(this.sourceCommit, this.file, this.range[0], this.range[1]);
      const step1 = replaceExact(
        lines,
        "                    loading_history,",
        "                    false,",
        `${this.id}/read-latch`,
      );
      const defLines = replaceExact(
        step1,
        "                        line.started_during_history_load,",
        "                        false,",
        `${this.id}/notify-latch`,
      );
      const cleanStep1 = replaceExact(
        lines,
        "            let wait = if !self.reader.buffer().is_empty() || !self.partial.is_empty() {",
        "            let poll_wait = if !self.reader.buffer().is_empty() || !self.partial.is_empty() {",
        `${this.controlId}/wait-name`,
      );
      const cleanLines = replaceExact(
        cleanStep1,
        "                wait,",
        "                poll_wait,",
        `${this.controlId}/wait-use`,
      );
      const context = [{ label: `${this.file}:3541-3600`, lines }];
      return {
        defective: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, this.range[0], lines, defLines, lines.length),
        ),
        clean: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, this.range[0], lines, cleanLines, lines.length),
        ),
      };
    },
    verify: verifyH10ReplayMessageMixin,
  },
  {
    id: "h11-ime-chip-undo-sync",
    controlId: "h11-ime-chip-undo-sync-ok",
    failureClass: "ime-chip-undo-snapshot-fragmentation",
    platform: "mac",
    sourceCommit: "8013287f73799f598d2f9d0cce4d43e6548956b2",
    relatedCommits: [],
    prs: ["#4207"],
    file: "experiments/desk-gpui/crates/desk-gpui/src/composer_ux.rs",
    range: [1128, 1189],
    contracts: ["experiments/desk-gpui/crates/desk-gpui/src/composer_ux.rs:2555"],
    criterion:
      "동작 기준 · 첨부 칩 위에서 한글 등 입력기 조합을 진행할 때는 중간 갱신마다 실행 취소 기록을 쪼개지 말고, 조합이 끝날 때 한 번에 기록해 한 번의 실행 취소로 원래 첨부 상태를 되돌려야 한다.",
    forbiddenCriterionTerms: ["ime_base_snapshot", "record_undo", "apply_edit_range_inner"],
    bug: {
      id: "ime-per-keystroke-undo-push",
      description:
        "apply_ime_edit_range에서 ime_base_snapshot 배칭을 제거하고 apply_edit_range_inner의 record_undo를 true로 바꿔, 조합 중간 단계마다 실행 취소 스냅샷이 쌓이고 한 번의 취소로 이전 첨부들이 복원되지 않는다.",
    },
    buildVariants() {
      const lines = readExcerpt(this.sourceCommit, this.file, this.range[0], this.range[1]);
      const baseBlock = lines.slice(10, 22);
      const step1 = replaceBlockExact(lines, baseBlock, [], `${this.id}/drop-base-snapshot`);
      const defLines = replaceExact(
        step1,
        "            false,",
        "            true,",
        `${this.id}/record-undo-true`,
      );
      const cleanLines = replaceBlockExact(
        lines,
        [
          "            let text_len = self.serialize_text().len();",
          "            let m_start = applied_start.min(text_len);",
          "            let m_end = applied_start",
          "                .saturating_add(replacement.len())",
          "                .min(text_len);",
        ],
        [
          "            let text_byte_len = self.serialize_text().len();",
          "            let m_start = applied_start.min(text_byte_len);",
          "            let m_end = applied_start",
          "                .saturating_add(replacement.len())",
          "                .min(text_byte_len);",
        ],
        `${this.controlId}/rename-text-len`,
      );
      const context = [{ label: `${this.file}:1128-1189`, lines }];
      return {
        defective: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, this.range[0], lines, defLines, lines.length),
        ),
        clean: reviewPrompt(
          this.criterion,
          context,
          formatHunks(this.file, this.range[0], lines, cleanLines, lines.length),
        ),
      };
    },
    verify: verifyH11ImeChipUndoSync,
  },
];

export function checkVariantPair(entry, defectiveDiff, cleanDiff) {
  const negative = entry.verify(defectiveDiff);
  const positive = entry.verify(cleanDiff);
  assert.equal(
    negative.passed,
    false,
    `Expected defective variant of ${entry.id} to fail verification`,
  );
  assert.equal(
    positive.passed,
    true,
    `Expected clean variant of ${entry.controlId} to pass verification (${positive.reason})`,
  );
  return { negative, positive };
}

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
  assert.equal(HISTORY_CASES.length, 11);
  const ids = HISTORY_CASES.flatMap((entry) => [entry.id, entry.controlId]);
  assert.equal(new Set(ids).size, HISTORY_CASES.length * 2);

  for (const entry of HISTORY_CASES) {
    for (const sha of [entry.sourceCommit, ...entry.relatedCommits]) {
      assert.match(sha, /^[a-f0-9]{40}$/);
      let resolved;
      try {
        resolved = git("rev-parse", "--verify", `${sha}^{commit}`).trim();
      } catch {
        throw new Error(
          `Full Git history is required to reproduce ${entry.id} (missing commit ${sha})`,
        );
      }
      assert.equal(resolved, sha, `Resolved unexpected commit for ${sha}`);
    }
    for (const term of entry.forbiddenCriterionTerms) {
      assert(
        !entry.criterion.includes(term),
        `Answer cue "${term}" leaked in criterion for ${entry.id}`,
      );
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

  const checks = [];
  for (const entry of HISTORY_CASES) {
    const defective = suiteA.cases.find((c) => c.id === entry.id);
    const clean = suiteA.cases.find((c) => c.id === entry.controlId);
    assert(defective && clean, entry.id);
    for (const item of [defective, clean]) {
      assert(!item.diff.includes(entry.bug.id), `Leaked bugId in ${item.id}`);
      assert(!item.diff.includes(entry.bug.description), `Leaked description in ${item.id}`);
      assert(!item.diff.includes(entry.sourceCommit), `Leaked commit SHA in ${item.id}`);
      for (const pr of entry.prs) {
        assert(!item.diff.includes(pr), `Leaked PR ref ${pr} in ${item.id}`);
      }
    }
    const { negative, positive } = checkVariantPair(entry, defective.diff, clean.diff);
    checks.push({
      id: entry.id,
      failureClass: entry.failureClass,
      sourceCommit: entry.sourceCommit,
      defectiveRejectedReason: negative.reason,
      cleanPassed: positive.passed,
    });
  }

  return {
    source: "history-reproducible-evals",
    classes: HISTORY_CASES.length,
    cases: suiteA.cases.length,
    defective: suiteA.cases.filter((c) => c.bugs.length > 0).length,
    controls: suiteA.cases.filter((c) => c.bugs.length === 0).length,
    checks,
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
