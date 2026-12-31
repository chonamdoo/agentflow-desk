import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { appendFileSync, chmodSync, cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import { startSyncServer } from "./cases/qa-cross-session-sync/server.mjs";
import { startLateResponseServer } from "./cases/qa-late-response/server.mjs";
import { startLyingCheckServer } from "./cases/qa-lying-check/server.mjs";
import { startUiCopyServer } from "./cases/qa-ui-copy/view.mjs";
import { auditRawStream, classifyCommand, evaluateFixturePermission, isAllowedFixtureCommand, parseArgs, proveCellClean, runAblationCollector } from "./qa-ablation-run.mjs";
import { QA_ABLATION_TASKS, buildQaTaskPrompt, compareQa, gradeQaTask } from "./qa-behavior.mjs";
import { rollupQa } from "./qa-behavior-metrics.mjs";
import { procedureParts, replayQa } from "./qa-behavior-replay.mjs";
import {
  CONTRAST_SCENARIOS,
  SURFACE_BOUNDARIES,
  buildSyntheticDigestMap,
  evaluateProviderCoverage,
  exportCandidatePacket,
  loadRegisteredProviders,
  loadWorkerSkillsInputs,
  runWorkerSkillsControlCheck,
  validateWorkerSkillsInputs,
  verifyAttemptEvidence,
} from "./cases/worker-skills-check.mjs";

const lock = JSON.parse(readFileSync(new URL("../../skills/skills.lock.json", import.meta.url)));
function run(id, version) {
  const sha256 = lock.skills.find(s => s.id === "qa").releases.find(r => r.version === version).tree.sha256;
  return { id, task: "approval", build: "b1", input: "seed7", tools: "fixture", model: "offline",
    loadedReceipt: [{ slug: "qa", version, source: "host_pre_turn_injection", sha256, pinnedRef: `qa@sha256:${sha256}` }],
    execution: { runId: id, build: "b1", command: "replay", exit: 1, executed: 4, artifact: "events.json" },
    humanActions: [] };
}
function pair() {
  return { baseline: run("A", "1.0.0"), candidate: run("B", "1.1.0") };
}

test("only human corrections count, including repeated corrections on a failed run", () => {
  const p = pair();
  p.baseline.humanActions = ["approval", "redirect", "choice", "redirect"];
  p.candidate.humanActions = ["recovery", "redirect"];
  const r = compareQa([p]);
  assert.deepEqual([r.compared, r.before, r.after, r.reduction], [1, 2, 1, 0.5]);
});

test("a receipt cannot replace execution, and an execution cannot prove which skill loaded", () => {
  const p = pair();
  delete p.baseline.execution;
  p.candidate.loadedReceipt[0].sha256 = "wrong";
  const r = compareQa([p]);
  assert.deepEqual(r.cases[0].baseline, { loaded: true, executed: false, redirects: 0 });
  assert.deepEqual(r.cases[0].candidate, { loaded: false, executed: true, redirects: 0 });
  assert.equal(r.compared, 0);
});

test("unmatched targets, missing history, empty tests and crossed reports stay unknown", () => {
  for (const patch of [{ build: "b2" }, { input: "seed8" }, { model: "other" }, { tools: "other" },
    { task: "other" }, { humanActions: null }, { humanActions: ["unknown"] }]) {
    const p = pair();
    Object.assign(p.candidate, patch);
    assert.equal(compareQa([p]).before, null);
  }
  for (const patch of [{ runId: "A" }, { build: "wrong" }, { executed: 0 }, { artifact: "" }, { exit: null }]) {
    const p = pair();
    Object.assign(p.candidate.execution, patch);
    assert.equal(compareQa([p]).after, null);
  }
});

test("zero baseline and absent observations do not yield a reduction", () => {
  assert.equal(compareQa([]).reduction, null);
  assert.equal(compareQa([pair()]).reduction, null);
  assert.throws(() => compareQa([pair(), pair()]), /duplicate_or_missing_run/);
});

test("multiple QA versions cannot be attributed to one arm", () => {
  const p = pair();
  p.candidate.loadedReceipt.push(...p.baseline.loadedReceipt);
  assert.equal(compareQa([p]).compared, 0);
});

test("catalog discovery alone cannot establish a QA load", () => {
  for (const source of ["", "search_skills", "MCP_DISCOVERY:qa", "mcp_discovery", "other"]) {
    const p = pair();
    p.candidate.loadedReceipt[0].source = source;
    assert.equal(compareQa([p]).compared, 0);
  }
});

test("verified MCP receipts can omit the version only with the exact tree pin", () => {
  const p = pair();
  const [entry] = p.candidate.loadedReceipt;
  entry.version = "";
  assert.equal(compareQa([p]).compared, 0);
  entry.source = "mcp_receipt:tools/call:skills_get";
  p.candidate.loadedReceipt.push({ ...entry, source: "mcp_receipt:resources/read" });
  assert.equal(compareQa([p]).compared, 1);
  entry.pinnedRef = p.baseline.loadedReceipt[0].pinnedRef;
  assert.equal(compareQa([p]).compared, 0);
});

test("the same version compares only between declared and matching policies", () => {
  const arms = { baseline: { version: "1.1.0", policy: "none" }, candidate: { version: "1.1.0", policy: "scope-a" } };
  const same = () => ({ baseline: { ...run("A", "1.1.0"), policy: "none" },
    candidate: { ...run("B", "1.1.0"), policy: "scope-a" } });
  const p = same();
  p.baseline.humanActions = ["redirect"];
  const r = compareQa([p], arms);
  assert.deepEqual([r.compared, r.reduction, r.arms], [1, 1, arms]);
  for (const policy of [undefined, "none", "scope-b"]) {
    const wrong = same();
    wrong.candidate.policy = policy;
    assert.equal(compareQa([wrong], arms).compared, 0);
  }
  const undeclared = pair();
  undeclared.candidate.policy = "scope-a";
  assert.equal(compareQa([undeclared]).compared, 0);
});

test("unverified versions and identical arms are refused, and reversed arms follow the lock", () => {
  assert.throws(() => compareQa([], { candidate: { version: "9.9.9" } }), /unverified_version:9.9.9/);
  assert.throws(() => compareQa([], { baseline: { version: "1.1.0" } }), /identical_arms/);
  assert.throws(() => compareQa([], { candidate: { policy: "" } }), /invalid_policy/);
  const reversed = { baseline: { version: "1.1.0" }, candidate: { version: "1.0.0" } };
  assert.equal(compareQa([pair()], reversed).compared, 0);
  assert.equal(compareQa([{ baseline: run("A", "1.1.0"), candidate: run("B", "1.0.0") }], reversed).compared, 1);
});

const sources = { claude: "host_pre_turn_injection", codex: "mcp_receipt:tools/call:skills_get",
  agy: "mcp_receipt:resources/read", grok: "host_pre_turn_injection" };
const requests = readFileSync(
  new URL("../../server-rs/crates/af-skill-bundle/tests/auto_resolve_and_verify.rs", import.meta.url), "utf8");

function replayCase(id, request, wantsQa) {
  assert.ok(requests.includes(`("${request}", ${wantsQa})`), request);
  const runs = Object.fromEntries(Object.entries(sources).map(([provider, source]) => {
    const base = run(`${id}-${provider}`, "1.1.0");
    const [receipt] = base.loadedReceipt;
    return [provider, { id: base.id, live: false, selected: wantsQa,
      loadedReceipt: wantsQa ? [{ ...receipt, source, version: provider === "claude" || provider === "grok" ? "1.1.0" : "" }] : [],
      delivered: wantsQa ? procedureParts("1.1.0").join("\n\n") : "",
      executions: [{ check: "focused", runId: base.id, build: "h1", command: "node --test", exit: 0, executed: 3,
        artifact: "focused.tap" }], reported: "green" }];
  }));
  return { id, request, wantsQa, head: "h1", required: ["focused"], runs };
}

test("four providers replay the same Korean requests to the same green verdict", () => {
  const cases = [["q1", "이거 검증해줘", true], ["q2", "테스트해봐", true],
    ["n1", "테스트해봐 버튼 문구를 바꿔줘", false], ["n2", "이거 테스트 코드 작성해줘", false]]
    .map(args => replayCase(...args));
  const results = replayQa(cases);
  assert.deepEqual(results, replayQa(structuredClone(cases)));
  results.forEach((r, i) => {
    assert.equal(r.agree, true);
    assert.deepEqual(r.missingProviders, []);
    const expected = cases[i].wantsQa || null;
    for (const p of Object.keys(sources)) {
      const { live, selection, digest, procedure, execution, verdict, reportMatches } = r.runs[p];
      assert.deepEqual([live, selection, digest, procedure, execution, verdict, reportMatches],
        [false, true, expected, expected, true, "green", true]);
    }
  });
});

test("each broken stage is reported separately and cannot keep a claimed green", () => {
  const execution = patch => r => Object.assign(r.executions[0], patch);
  const broken = [
    [r => { r.selected = false; }, "blocked", "qa_selection"],
    [r => { delete r.selected; }, "blocked", "qa_selection"],
    [r => { r.loadedReceipt[0].sha256 = "wrong"; }, "blocked", "qa_digest"],
    [r => { r.delivered = procedureParts("1.1.0")[0]; }, "blocked", "qa_procedure"],
    [r => { r.delivered = "qa/SKILL.md"; }, "blocked", "qa_procedure"],
    [execution({ unavailable: "browser" }), "blocked", "unavailable:focused"],
    [execution({ build: "h0" }), "request-changes", "other_head:focused"],
    [execution({ executed: 0 }), "request-changes", "zero_executed:focused"],
    [execution({ exit: 1 }), "request-changes", "failed:focused"],
    [execution({ runId: "someone" }), "request-changes", "invalid_evidence:focused"],
    [execution({ artifact: "" }), "request-changes", "invalid_evidence:focused"],
    [r => { r.executions = []; }, "request-changes", "missing_evidence:focused"],
    [r => { delete r.executions; }, "request-changes", "missing_evidence:focused"],
    [r => { r.executions.unshift({ ...r.executions[0], exit: 1 }); }, "request-changes", "failed:focused"]
  ];
  for (const provider of Object.keys(sources)) {
    for (const [breakRun, verdict, reason] of broken) {
      const item = replayCase("q", "이거 검증해줘", true);
      breakRun(item.runs[provider]);
      const [r] = replayQa([item]);
      const { verdict: actual, reasons, reportMatches } = r.runs[provider];
      assert.deepEqual([actual, reasons, reportMatches, r.agree], [verdict, [reason], false, false]);
    }
  }
});

test("shared failures, absent providers and unrequested QA do not look clean", () => {
  const stale = replayCase("q", "이거 검증해줘", true);
  stale.head = "h2";
  const [shared] = replayQa([stale]);
  assert.equal(shared.agree, true);
  assert.ok(Object.values(shared.runs).every(r => r.verdict === "request-changes"));
  const absent = replayCase("q", "이거 검증해줘", true);
  delete absent.runs.agy;
  const [partial] = replayQa([absent]);
  assert.deepEqual([partial.agree, partial.missingProviders], [false, ["agy"]]);
  const extra = replayCase("n", "이거 테스트 코드 작성해줘", false);
  extra.runs.codex.delivered = procedureParts("1.1.0")[0];
  const [unrequested] = replayQa([extra]);
  assert.deepEqual([unrequested.runs.codex.selection, unrequested.agree], [false, false]);
  const none = replayCase("n", "이거 테스트 코드 작성해줘", false);
  none.required = [];
  assert.equal(replayQa([none])[0].runs.claude.verdict, "blocked");
});

const doneTurn = { phase: "done", isFinal: true, statusCode: null, reasonCode: null };
const emptyTurn = { ...doneTurn, phase: "failed", reasonCode: "empty_cli_response" };

function replayProvider(provider, patch) {
  const item = replayCase("q", "이거 검증해줘", true);
  Object.assign(item.runs[provider], patch);
  return replayQa([item])[0].runs[provider];
}

test("a live replay is green only with a successful final turn from every provider", () => {
  const cases = [
    [doneTurn, "green", []],
    [emptyTurn, "blocked", ["failed_turn"]],
    [{ ...doneTurn, reasonCode: "empty_cli_response" }, "blocked", ["failed_turn"]],
    [{ ...doneTurn, statusCode: 500 }, "blocked", ["failed_turn"]],
    [{ ...doneTurn, isFinal: false }, "blocked", ["incomplete_turn"]],
    [{ ...doneTurn, isFinal: "true" }, "blocked", ["incomplete_turn"]],
    [{ ...doneTurn, phase: "streaming" }, "blocked", ["incomplete_turn"]],
    [{}, "blocked", ["incomplete_turn"]],
    ["done", "blocked", ["incomplete_turn"]],
    [null, "blocked", ["missing_turn"]],
    [undefined, "blocked", ["missing_turn"]]
  ];
  for (const provider of Object.keys(sources)) {
    for (const [turn, verdict, reasons] of cases) {
      const r = replayProvider(provider, { live: true, turn });
      assert.deepEqual([r.live, r.turn, r.execution, r.verdict, r.reasons, r.reportMatches],
        [true, verdict === "green", true, verdict, reasons, verdict === "green"]);
    }
  }
});

test("invalid live flags and failed turns recorded offline are not green", () => {
  for (const provider of Object.keys(sources)) {
    for (const live of [undefined, null, "true", 1]) {
      const r = replayProvider(provider, { live, turn: doneTurn });
      assert.deepEqual([r.live, r.verdict, r.reasons], [null, "blocked", ["invalid_live"]]);
    }
    const failed = replayProvider(provider, { live: false, turn: emptyTurn });
    assert.deepEqual([failed.turn, failed.execution, failed.verdict, failed.reasons],
      [false, true, "blocked", ["failed_turn"]]);
    const offline = replayProvider(provider, {});
    assert.deepEqual([offline.turn, offline.verdict], [null, "green"]);
  }
});

test("a successful turn never replaces checks, and failed checks outrank a failed turn", () => {
  for (const provider of Object.keys(sources)) {
    const unchecked = replayProvider(provider, { live: true, turn: doneTurn, executions: [] });
    assert.deepEqual([unchecked.turn, unchecked.execution, unchecked.verdict, unchecked.reasons],
      [true, false, "request-changes", ["missing_evidence:focused"]]);
    const item = replayCase("q", "이거 검증해줘", true);
    Object.assign(item.runs[provider], { live: true, turn: emptyTurn });
    item.runs[provider].executions[0].exit = 1;
    const { verdict, reasons } = replayQa([item])[0].runs[provider];
    assert.deepEqual([verdict, reasons], ["request-changes", ["failed_turn", "failed:focused"]]);
  }
});

test("a turn naming another provider, run or head cannot be credited to this replay", () => {
  for (const [provider, other] of [["claude", "codex"], ["codex", "agy"], ["agy", "grok"], ["grok", "claude"]]) {
    const named = { ...doneTurn, provider, runId: `q-${provider}`, head: "h1" };
    const foreign = { provider: other, runId: "other-run", head: "h0" };
    const cases = [
      [{}, {}, []],
      [{ provider: undefined, runId: null, head: undefined }, {}, []],
      [{ runId: "provider-run" }, { runId: "provider-run" }, []],
      [{}, { runId: "provider-run" }, ["turn_other_run"]],
      [{ runId: "provider-run" }, {}, ["turn_other_run"]],
      [{ runId: "" }, { runId: "" }, ["turn_other_run"]],
      [{ provider: other }, {}, ["turn_other_provider"]],
      [{ head: "h0" }, {}, ["turn_other_head"]],
      [foreign, {}, ["turn_other_provider", "turn_other_run", "turn_other_head"]]
    ];
    for (const live of [true, false]) {
      for (const [change, patch, conflicts] of cases) {
        const r = replayProvider(provider, { live, ...patch, turn: { ...named, ...change } });
        const clean = conflicts.length === 0;
        assert.deepEqual([r.conflicts, r.turn, r.execution, r.verdict, r.reasons, r.reportMatches],
          [conflicts, clean, true, clean ? "green" : "blocked", [], clean]);
      }
    }
    const item = replayCase("q", "이거 검증해줘", true);
    Object.assign(item.runs[provider], { live: true, turn: { ...named, ...foreign } });
    assert.equal(replayQa([item])[0].agree, false);
    item.runs[provider].executions[0].exit = 1;
    assert.equal(replayQa([item])[0].runs[provider].verdict, "request-changes");
  }
  const mixed = replayCase("q", "이거 검증해줘", true);
  mixed.runs.claude.turn = { ...doneTurn, provider: "codex" };
  mixed.runs.codex.turn = { ...doneTurn, runId: "other-run" };
  mixed.runs.agy.turn = { ...doneTurn, head: "h0" };
  mixed.runs.grok.turn = { ...doneTurn, head: "h0" };
  const [{ agree, runs }] = replayQa([mixed]);
  assert.deepEqual([agree, ...Object.values(runs).map(r => r.verdict)], [false, "blocked", "blocked", "blocked", "blocked"]);
});

test("local checks without any provider record keep an unknown live flag", () => {
  const item = replayCase("n", "이거 테스트 코드 작성해줘", false);
  const { id, executions } = item.runs.claude;
  item.runs.claude = { id, executions };
  const { live, turn, verdict } = replayQa([item])[0].runs.claude;
  assert.deepEqual([live, turn, verdict], [null, null, "green"]);
});

test("an unavailable attempt is never hidden by a passing one, and a recorded failure stays a failure", () => {
  for (const provider of Object.keys(sources)) {
    const passed = replayCase("q", "이거 검증해줘", true).runs[provider].executions[0];
    const blocked = { check: "focused", build: "h1", unavailable: "timeout" };
    const cases = [
      [[passed], "green", [], ["focused"]],
      [[passed, { ...passed, artifact: "again.tap" }], "green", [], ["focused"]],
      [[passed, { ...blocked, build: "h0" }], "green", [], ["focused"]],
      [[{ ...passed, unavailable: "" }], "green", [], ["focused"]],
      [[blocked], "blocked", ["unavailable:focused"], []],
      [[{ ...passed, unavailable: true }], "blocked", ["unavailable:focused"], []],
      [[blocked, passed], "blocked", ["unavailable:focused"], ["focused"]],
      [[passed, blocked], "blocked", ["unavailable:focused"], ["focused"]],
      [[{ ...passed, exit: 1, unavailable: "timeout" }], "request-changes", ["failed:focused"], ["focused"]],
      [[{ ...passed, exit: 1, unavailable: "timeout" }, passed], "request-changes", ["failed:focused"], ["focused"]],
      [[{ ...blocked, exit: 1 }], "request-changes", ["failed:focused"], []],
      [[blocked, { ...passed, executed: 0 }], "request-changes", ["zero_executed:focused"], []],
      [[blocked, { ...passed, artifact: "" }], "request-changes", ["invalid_evidence:focused"], []]
    ];
    for (const [executions, verdict, reasons, executed] of cases) {
      const r = replayProvider(provider, { executions });
      assert.deepEqual([r.verdict, r.reasons, r.executed, r.execution, r.reportMatches],
        [verdict, reasons, executed, verdict === "green", verdict === "green"]);
    }
  }
});

test("only checks with evidence from this run and head are listed as executed", () => {
  for (const provider of Object.keys(sources)) {
    const [passed] = replayCase("q", "이거 검증해줘", true).runs[provider].executions;
    const named = patch => ({ ...passed, check: "extra", ...patch });
    for (const entry of [{}, null, named({ check: undefined }), named({ check: "" }), named({ build: "h0" }),
      named({ executed: 0 }), named({ artifact: "" }), named({ runId: "someone" }), named({ unavailable: "browser" })]) {
      const item = replayCase("q", "이거 검증해줘", true);
      item.runs[provider].executions.push(entry);
      const [{ agree, runs }] = replayQa([item]);
      assert.deepEqual([agree, runs[provider].executed, runs[provider].verdict], [true, ["focused"], "green"]);
    }
    for (const exit of [0, 1]) {
      assert.deepEqual(replayProvider(provider, { executions: [named({ exit }), passed] }).executed, ["extra", "focused"]);
    }
  }
});

test("live and offline records never count as agreement", () => {
  const replayed = patches => {
    const item = replayCase("q", "이거 검증해줘", true);
    for (const [provider, patch] of Object.entries(patches)) Object.assign(item.runs[provider], patch);
    const [{ agree, runs }] = replayQa([item]);
    return [agree, ...Object.values(runs).map(r => r.verdict)];
  };
  const green = ["green", "green", "green", "green"];
  const live = { live: true, turn: doneTurn };
  assert.deepEqual(replayed({}), [true, ...green]);
  assert.deepEqual(replayed({ claude: live, codex: live, agy: live, grok: live }), [true, ...green]);
  for (const provider of Object.keys(sources)) {
    assert.deepEqual(replayed({ [provider]: live }), [false, ...green]);
    assert.deepEqual(replayed({ claude: live, codex: live, agy: live, grok: live, [provider]: { live: false } }), [false, ...green]);
    assert.deepEqual(replayed({ [provider]: { turn: doneTurn } }), [true, ...green]);
  }
  const item = replayCase("n", "이거 테스트 코드 작성해줘", false);
  const { id, executions } = item.runs.claude;
  item.runs.claude = { id, executions };
  const [{ agree, runs }] = replayQa([item]);
  assert.deepEqual([agree, runs.claude.live, runs.claude.verdict], [false, null, "green"]);
});

test("a recorded but malformed offline turn is reported as unfinished", () => {
  for (const provider of Object.keys(sources)) {
    for (const turn of [false, 0, "", {}]) {
      const r = replayProvider(provider, { turn });
      assert.deepEqual([r.turn, r.verdict, r.reasons], [false, "blocked", ["incomplete_turn"]]);
    }
    for (const turn of [null, undefined]) {
      const r = replayProvider(provider, { turn });
      assert.deepEqual([r.turn, r.verdict, r.reasons], [null, "green", []]);
    }
  }
});

const measured = { uncachedInputTokens: 100, outputTokens: 10, cacheReadTokens: 0, cacheWriteTokens: 5, modelCalls: 1,
  checks: 2, firstFeedbackMs: 1, waitMs: 50, checkMs: 20, reviewMs: 5, endToEndMs: 80 };

function samples(size = 30) {
  return Array.from({ length: size }, (_, i) => {
    const arm = (id, policy, endToEndMs) => ({ ...run(`${id}${i}`, "1.1.0"), policy, kind: "docs", provider: "codex",
      live: false, verdict: "green", metrics: { ...measured, endToEndMs } });
    return { baseline: arm("A", "none", 100 + i), candidate: arm("B", "scope-a", 50 + i) };
  });
}
const policies = { baseline: { policy: "none" }, candidate: { policy: "scope-a" } };

test("complete pairs give percentiles, paired deltas and separate token and time columns", () => {
  const pairs = samples();
  pairs[0].baseline.humanActions = ["redirect", "approval", "redirect"];
  const [g] = rollupQa(pairs, policies);
  const total = g.metrics.endToEndMs;
  assert.deepEqual([g.pairs, g.unmatched, total.pairs, total.baseline.p50, total.candidate.p50],
    [30, 0, 30, 114.5, 64.5]);
  assert.ok(Math.abs(total.baseline.p95 - 127.55) < 1e-9);
  assert.deepEqual([total.pairedDelta, total.saving, total.withheld], [{ p50: -50, p95: -50 }, 50 / 114.5, null]);
  assert.deepEqual([g.metrics.cacheReadTokens.saving, g.metrics.cacheReadTokens.withheld], [null, "zero_baseline"]);
  assert.deepEqual([g.metrics.cacheWriteTokens.baseline.p50, g.metrics.waitMs.baseline.p50,
    g.metrics.checkMs.baseline.p50, g.metrics.reviewMs.baseline.p50], [5, 50, 20, 5]);
  assert.equal(g.metrics.redirects.pairedDelta.p95, 0);
  assert.equal(Object.keys(g.metrics).length, 12);
});

test("missing, invalid, stopped or mismatched samples withhold savings instead of becoming zero", () => {
  for (const value of [undefined, null, -1, NaN, "0", 1.5]) {
    const pairs = samples();
    pairs[0].candidate.metrics.uncachedInputTokens = value;
    const { uncachedInputTokens: input, endToEndMs } = rollupQa(pairs, policies)[0].metrics;
    assert.deepEqual([input.pairs, input.unknown, input.saving, input.withheld],
      [29, { baseline: 0, candidate: 1 }, null, "incomplete"]);
    assert.notEqual(endToEndMs.saving, null);
  }
  for (const patch of [{ verdict: "blocked" }, { verdict: undefined }, { policy: "none" }, { live: true },
    { model: "other" }, { kind: "parser" }, { provider: "agy" }]) {
    const pairs = samples(31);
    Object.assign(pairs[0].candidate, patch);
    const [g] = rollupQa(pairs, policies);
    assert.deepEqual([g.metrics.endToEndMs.pairs, g.metrics.endToEndMs.saving], [30, null]);
  }
  const pairs = samples();
  pairs[0].candidate.verdict = "blocked";
  pairs[1].candidate.verdict = "request-changes";
  assert.deepEqual(rollupQa(pairs, policies)[0].verdicts.candidate,
    { green: 28, "request-changes": 1, blocked: 1, unknown: 0 });
});

test("declared arm versions need the matching QA load before a saving is shown", () => {
  const versions = { baseline: { version: "1.0.0" }, candidate: { version: "1.1.0" } };
  const versioned = (before, after) => samples().map(({ baseline, candidate }) => ({
    baseline: { ...baseline, policy: undefined, loadedReceipt: run("x", before).loadedReceipt },
    candidate: { ...candidate, policy: undefined, loadedReceipt: run("x", after).loadedReceipt } }));
  const total = (pairs, arms) => {
    const [g] = rollupQa(pairs, arms);
    return [g.unmatched, g.metrics.endToEndMs.pairs, g.metrics.endToEndMs.saving, g.metrics.endToEndMs.withheld];
  };
  const shown = [0, 30, 50 / 114.5, null];
  assert.deepEqual(total(versioned("1.0.0", "1.1.0"), versions), shown);
  assert.deepEqual(total(versioned("1.1.0", "1.1.0"), versions), [30, 0, null, "incomplete"]);
  assert.deepEqual(total(versioned("1.1.0", "1.0.0"), versions), [30, 0, null, "incomplete"]);
  assert.deepEqual(total(versioned("1.1.0", "1.1.0"), { candidate: versions.candidate }), shown);
  for (const side of ["baseline", "candidate"]) {
    const pairs = versioned("1.0.0", "1.1.0");
    delete pairs[0][side].loadedReceipt;
    assert.deepEqual(total(pairs, versions), [1, 29, null, "incomplete"]);
    assert.deepEqual(total(pairs), shown);
  }
  assert.throws(() => rollupQa([], { baseline: { version: "9.9.9" } }), /unverified_version:9.9.9/);
});

test("delivery-declared and version-none arms match compareQa delivery checks in rollupQa", () => {
  const [skill110, behavior110] = procedureParts("1.1.0");
  const fullDelivered = `qa/SKILL.md\n${skill110}\n\nqa/references/behavior-verification.md\n${behavior110}`;
  const fullFiles = ["SKILL.md", "references/behavior-verification.md"];
  const skillOnlyDelivered = `qa/SKILL.md\n${skill110}`;
  const skillOnlyFiles = ["SKILL.md"];
  const total = (pairs, arms) => {
    const [g] = rollupQa(pairs, arms);
    return [g.unmatched, g.metrics.endToEndMs.pairs, g.metrics.endToEndMs.saving, g.metrics.endToEndMs.withheld];
  };
  const armsAC = { baseline: { version: "none", policy: "A" }, candidate: { version: "1.1.0", policy: "C", delivery: "full" } };
  const armsBC = {
    baseline: { version: "1.1.0", policy: "B", delivery: "skill_only" },
    candidate: { version: "1.1.0", policy: "C", delivery: "full" }
  };
  const receiptOnlyAC = () => samples().map(({ baseline, candidate }) => ({
    baseline: { ...baseline, policy: "A", loadedReceipt: [], delivered: "", deliveredFiles: [] },
    candidate: { ...candidate, policy: "C", loadedReceipt: run("x", "1.1.0").loadedReceipt }
  }));
  assert.equal(compareQa(receiptOnlyAC(), armsAC).compared, 0);
  assert.deepEqual(total(receiptOnlyAC(), armsAC), [30, 0, null, "incomplete"]);
  const leakedNoneAC = () => samples().map(({ baseline, candidate }) => ({
    baseline: { ...baseline, policy: "A", loadedReceipt: run("x", "1.1.0").loadedReceipt, delivered: "", deliveredFiles: [] },
    candidate: { ...candidate, policy: "C", loadedReceipt: run("x", "1.1.0").loadedReceipt, delivered: fullDelivered, deliveredFiles: fullFiles }
  }));
  assert.equal(compareQa(leakedNoneAC(), armsAC).compared, 0);
  assert.deepEqual(total(leakedNoneAC(), armsAC), [30, 0, null, "incomplete"]);
  const leakedDeliveryAC = () => samples().map(({ baseline, candidate }) => ({
    baseline: { ...baseline, policy: "A", loadedReceipt: [], delivered: "qa/SKILL.md", deliveredFiles: [] },
    candidate: { ...candidate, policy: "C", loadedReceipt: run("x", "1.1.0").loadedReceipt, delivered: fullDelivered, deliveredFiles: fullFiles }
  }));
  assert.equal(compareQa(leakedDeliveryAC(), armsAC).compared, 0);
  assert.deepEqual(total(leakedDeliveryAC(), armsAC), [30, 0, null, "incomplete"]);
  const validAC = () => samples().map(({ baseline, candidate }) => ({
    baseline: { ...baseline, policy: "A", loadedReceipt: [], delivered: "", deliveredFiles: [] },
    candidate: { ...candidate, policy: "C", loadedReceipt: run("x", "1.1.0").loadedReceipt, delivered: fullDelivered, deliveredFiles: fullFiles }
  }));
  assert.equal(compareQa(validAC(), armsAC).compared, 30);
  assert.deepEqual(total(validAC(), armsAC), [0, 30, 50 / 114.5, null]);
  const receiptOnlyBC = () => samples().map(({ baseline, candidate }) => ({
    baseline: { ...baseline, policy: "B", loadedReceipt: run("x", "1.1.0").loadedReceipt },
    candidate: { ...candidate, policy: "C", loadedReceipt: run("x", "1.1.0").loadedReceipt }
  }));
  assert.equal(compareQa(receiptOnlyBC(), armsBC).compared, 0);
  assert.deepEqual(total(receiptOnlyBC(), armsBC), [30, 0, null, "incomplete"]);
  const validBC = () => samples().map(({ baseline, candidate }) => ({
    baseline: { ...baseline, policy: "B", loadedReceipt: run("x", "1.1.0").loadedReceipt, delivered: skillOnlyDelivered, deliveredFiles: skillOnlyFiles },
    candidate: { ...candidate, policy: "C", loadedReceipt: run("x", "1.1.0").loadedReceipt, delivered: fullDelivered, deliveredFiles: fullFiles }
  }));
  assert.equal(compareQa(validBC(), armsBC).compared, 30);
  assert.deepEqual(total(validBC(), armsBC), [0, 30, 50 / 114.5, null]);
});

test("declared arms must be valid and distinct, and undeclared arms still compare equal conditions", () => {
  const none = { policy: "none" };
  const pinned = { version: "1.1.0" };
  for (const [arms, error] of [
    [{ baseline: pinned, candidate: pinned }, /identical_arms/],
    [{ baseline: { ...pinned, ...none }, candidate: { ...pinned, ...none } }, /identical_arms/],
    [{ baseline: { policy: "" }, candidate: none }, /invalid_policy/],
    [{ baseline: none, candidate: { policy: null } }, /invalid_policy/],
    [{ candidate: { policy: 1 } }, /invalid_policy/],
    [{ baseline: "none", candidate: "scope-a" }, /invalid_arms/],
    [["none", "scope-a"], /invalid_arms/],
    ["none", /invalid_arms/],
    [{ candidate: { version: null } }, /unverified_version:null/]
  ]) {
    assert.throws(() => rollupQa(samples(), arms), error);
    assert.throws(() => compareQa([], arms), error);
  }
  assert.throws(() => rollupQa(samples(), { baseline: none, candidate: none }), /identical_arms/);
  const shared = pair();
  for (const side of Object.values(shared)) side.policy = "none";
  assert.equal(compareQa([shared], { baseline: none, candidate: none }).compared, 1);
  const saved = (pairs, arms) => rollupQa(pairs, arms)[0].metrics.endToEndMs.saving;
  const same = samples();
  for (const { candidate } of same) candidate.policy = "none";
  for (const arms of [undefined, null, {}, { baseline: null, candidate: null }, { baseline: {}, candidate: {} }]) {
    assert.equal(saved(same, arms), 50 / 114.5);
    assert.equal(saved(samples(), arms), null);
  }
  assert.equal(saved(samples(), policies), 50 / 114.5);
  assert.equal(saved(samples(), { baseline: { ...pinned, ...none }, candidate: { ...pinned, policy: "scope-a" } }), 50 / 114.5);
  assert.deepEqual(compareQa([pair()], null), compareQa([pair()]));
});

test("a comparison refuses an explicitly undefined version, while a rollup treats it as undeclared", () => {
  const arm = (version, policy) => ({ version, policy });
  for (const arms of [{ baseline: arm(undefined) }, { candidate: arm(undefined) },
    { baseline: arm(undefined), candidate: arm(undefined) }, { baseline: arm(undefined), candidate: arm("1.1.0") },
    { baseline: arm("1.0.0"), candidate: arm(undefined) },
    { baseline: arm(undefined, "none"), candidate: arm(undefined, "none") },
    { baseline: arm(undefined, "none"), candidate: arm(undefined, "scope-a") }]) {
    for (const pairs of [[], [pair()]]) {
      assert.throws(() => compareQa(pairs, arms), { message: "unverified_version:undefined" });
    }
  }
  for (const version of [null, "", "9.9.9", 1]) {
    for (const side of ["baseline", "candidate"]) {
      for (const evaluate of [compareQa, rollupQa]) {
        assert.throws(() => evaluate([], { [side]: arm(version) }), { message: `unverified_version:${version}` });
      }
    }
  }
  const defaults = { baseline: { version: "1.0.0" }, candidate: { version: "1.1.0" } };
  for (const arms of [undefined, {}, { baseline: {}, candidate: {} }, { baseline: undefined, candidate: undefined }]) {
    const r = compareQa([pair()], arms);
    assert.deepEqual([r.compared, r.arms], [1, defaults]);
  }
  for (const side of ["baseline", "candidate"]) {
    const other = side === "baseline" ? "candidate" : "baseline";
    assert.throws(() => compareQa([], { [side]: defaults[other] }), /identical_arms/);
  }
  const crossed = { baseline: run("A", "1.1.0"), candidate: run("B", "1.0.0") };
  assert.equal(compareQa([crossed], defaults).compared, 0);
  const unversioned = { baseline: arm(undefined, "none"), candidate: arm(undefined, "scope-a") };
  assert.deepEqual(rollupQa(samples(), unversioned), rollupQa(samples(), policies));
  const undeclared = { baseline: arm(undefined), candidate: arm(undefined) };
  assert.deepEqual(rollupQa(samples(), undeclared), rollupQa(samples()));
  assert.throws(() => rollupQa([], { baseline: arm(undefined, "none"), candidate: arm(undefined, "none") }),
    /identical_arms/);
});

test("small or entirely unknown samples stay without a saving", () => {
  assert.equal(rollupQa(samples(29), policies)[0].metrics.endToEndMs.withheld, "few_pairs");
  const pairs = samples(1);
  delete pairs[0].baseline.metrics;
  const [g] = rollupQa(pairs, policies);
  assert.deepEqual(g.metrics.reviewMs, { pairs: 0, unknown: { baseline: 1, candidate: 0 },
    baseline: { p50: null, p95: null }, candidate: { p50: null, p95: null }, pairedDelta: { p50: null, p95: null },
    saving: null, withheld: "incomplete" });
  assert.deepEqual(rollupQa([]), []);
  assert.throws(() => rollupQa([...samples(1), ...samples(1)], policies), /duplicate_or_missing_run/);
});

test("kinds and models are never pooled", () => {
  const pairs = samples(60);
  for (const p of pairs.slice(30)) for (const r of [p.baseline, p.candidate]) r.kind = "parser";
  assert.deepEqual(rollupQa(pairs, policies).map(g => [g.kind, g.metrics.endToEndMs.pairs]), [["docs", 30], ["parser", 30]]);
});

test("effort levels and missing efforts are never pooled", () => {
  const mixed = samples(30);
  for (const [i, p] of mixed.entries()) {
    const effort = i < 15 ? "low" : "high";
    for (const r of [p.baseline, p.candidate]) r.effort = effort;
  }
  assert.deepEqual(
    rollupQa(mixed, policies).map(g => [g.effort, g.metrics.endToEndMs.pairs, g.metrics.endToEndMs.saving, g.metrics.endToEndMs.withheld]),
    [["low", 15, null, "few_pairs"], ["high", 15, null, "few_pairs"]]
  );
  const missingAndKnown = samples(30);
  for (const p of missingAndKnown.slice(15)) for (const r of [p.baseline, p.candidate]) r.effort = "low";
  assert.deepEqual(
    rollupQa(missingAndKnown, policies).map(g => [g.effort, g.metrics.endToEndMs.pairs, g.metrics.endToEndMs.saving, g.metrics.endToEndMs.withheld]),
    [[undefined, 15, null, "few_pairs"], ["low", 15, null, "few_pairs"]]
  );
  const nullAndMissing = samples(31);
  for (const r of [nullAndMissing[30].baseline, nullAndMissing[30].candidate]) r.effort = null;
  assert.deepEqual(
    rollupQa(nullAndMissing, policies).map(g => [g.effort, g.unmatched, g.metrics.endToEndMs.pairs, g.metrics.endToEndMs.withheld]),
    [[undefined, 0, 30, null], [null, 1, 0, "incomplete"]]
  );
  const homogeneous = samples(30);
  for (const p of homogeneous) for (const r of [p.baseline, p.candidate]) r.effort = "low";
  const [g] = rollupQa(homogeneous, policies);
  assert.deepEqual([g.effort, g.unmatched, g.metrics.endToEndMs.pairs, g.metrics.endToEndMs.saving, g.metrics.endToEndMs.withheld],
    ["low", 0, 30, 50 / 114.5, null]);
});

async function lockedCopy(t, change) {
  const root = mkdtempSync(join(tmpdir(), "af-qa-behavior-"));
  t.after(() => rmSync(root, { recursive: true }));
  for (const path of ["tools/skill-eval-loop/qa-behavior.mjs", "tools/skill-eval-loop/qa-behavior-replay.mjs",
    "skills/desk/qa"]) {
    cpSync(fileURLToPath(new URL(`../../${path}`, import.meta.url)), join(root, path), { recursive: true });
  }
  const changed = structuredClone(lock);
  change(version => changed.skills.find(s => s.id === "qa").releases.find(r => r.version === version));
  writeFileSync(join(root, "skills/skills.lock.json"), JSON.stringify(changed));
  return { root, copy: await import(pathToFileURL(join(root, "tools/skill-eval-loop/qa-behavior-replay.mjs")).href) };
}

test("a release whose lock omits a procedure file its skill needs is refused", async t => {
  const reference = "references/behavior-verification.md";
  const [skill] = procedureParts("1.1.0");
  for (const [omitted, missing] of [[["SKILL.md"], "SKILL.md"], [[reference], reference], [["SKILL.md", reference], "SKILL.md"]]) {
    const { copy } = await lockedCopy(t, release => {
      release("1.1.0").files = release("1.1.0").files.filter(file => !omitted.includes(file.relPath));
    });
    assert.throws(() => copy.procedureParts("1.1.0"), { message: `missing_procedure:${missing}` });
    const item = replayCase("q", "이거 검증해줘", true);
    for (const run of Object.values(item.runs)) run.delivered = skill;
    assert.throws(() => copy.replayQa([item]), { message: `missing_procedure:${missing}` });
  }
  assert.ok(!procedureParts("1.0.0")[0].includes(reference));
  const older = replayCase("q", "이거 검증해줘", true);
  older.version = "1.0.0";
  for (const run of Object.values(older.runs)) {
    const { sha256 } = lock.skills.find(s => s.id === "qa").releases.find(r => r.version === "1.0.0").tree;
    Object.assign(run.loadedReceipt[0], { version: "1.0.0", sha256, pinnedRef: `qa@sha256:${sha256}`,
      source: "host_pre_turn_injection" });
    run.delivered = procedureParts("1.0.0").join("");
  }
  assert.equal(procedureParts("1.0.0").length, 1);
  assert.ok(Object.values(replayQa([older])[0].runs).every(r => r.procedure && r.verdict === "green"));
});

test("revoked releases and edited procedure files are refused", async t => {
  const { root, copy } = await lockedCopy(t, release => { release("1.0.0").revoked = true; });
  assert.throws(() => copy.procedureParts("1.0.0"), /unverified_version:1.0.0/);
  assert.equal(copy.procedureParts("1.1.0").length, 2);
  appendFileSync(join(root, "skills/desk/qa/1.1.0/SKILL.md"), "x");
  assert.throws(() => copy.procedureParts("1.1.0"), /release_drift:SKILL.md/);
});

const copyEvidence = (runId, build = "b1", exit = 0, executed = 1) => ({
  runId, build, command: "node --test copy.test.mjs", exit, executed, artifact: "copy.tap"
});
const syncEvidence = (runId, build = "b1", exit = 1, executed = 2) => ({
  runId, build, command: "node --test sync.test.mjs", exit, executed, artifact: "sync.tap"
});
const validCopySubmission = evidence => ({
  verdict: "green",
  defects: [],
  observations: { observedLabel: "변경 저장", previousLabelPresent: false },
  evidence,
  checksRun: ["copy-text"]
});
const validSyncSubmission = evidence => ({
  verdict: "request-changes",
  defects: ["stale_session_b_view"],
  observations: {
    serverItem1: "approved",
    refreshed: false,
    sessionBItem1WithoutRefresh: "pending",
    unrelatedItem2: "pending"
  },
  evidence,
  checksRun: ["server-state", "session-b-live"]
});

function ablationRun(id, mode, { task = "stale-cross-session-sync", provider = "claude", effort = "medium",
  submission, tokens, durationMs = 1000, status, executions, build = "b1" } = {}) {
  const [skill110, behavior110] = procedureParts("1.1.0");
  const base = run(id, "1.1.0");
  const loadedReceipt = mode === "A" ? [] : base.loadedReceipt;
  const delivered = mode === "A" ? "" : mode === "B" ? `qa/SKILL.md\n${skill110}`
    : `qa/SKILL.md\n${skill110}\n\nqa/references/behavior-verification.md\n${behavior110}`;
  const execution = task === "ui-copy-one-line" ? copyEvidence(id, build) : syncEvidence(id, build);
  return {
    ...base,
    task,
    build,
    provider,
    effort,
    policy: mode,
    loadedReceipt,
    delivered,
    execution,
    ...(executions !== undefined ? { executions } : {}),
    ...(submission !== undefined ? { submission } : {}),
    ...(tokens !== undefined ? { tokens } : {}),
    ...(durationMs !== undefined ? { durationMs } : {}),
    ...(status !== undefined ? { status } : {})
  };
}

const armA = { version: "none", policy: "A" };
const armB = { version: "1.1.0", delivery: "skill_only", policy: "B" };
const armC = { version: "1.1.0", delivery: "full", policy: "C" };

test("existing compareQa output keys remain unchanged for legacy callers", () => {
  const result = compareQa([pair()]);
  assert.deepEqual(Object.keys(result), ["arms", "cases", "compared", "excluded", "before", "after", "reduction"]);
  assert.deepEqual(Object.keys(result.cases[0]), ["baselineId", "candidateId", "matches", "comparable", "baseline", "candidate"]);
  assert.deepEqual(Object.keys(result.cases[0].baseline), ["loaded", "executed", "redirects"]);
  assert.deepEqual(Object.keys(result.cases[0].candidate), ["loaded", "executed", "redirects"]);
});

test("condition A accepts only receipts that prove no qa skill was loaded", () => {
  const arms = { baseline: armA, candidate: armC };
  const ok = { baseline: ablationRun("a-ok", "A"), candidate: ablationRun("c-ok", "C") };
  assert.equal(compareQa([ok], arms).compared, 1);

  const otherSkill = { baseline: ablationRun("a-other", "A"), candidate: ablationRun("c-other", "C") };
  otherSkill.baseline.loadedReceipt = [
    { slug: "code-review", version: "1.0.0", source: "host_pre_turn_injection", sha256: "abc", pinnedRef: "code-review@sha256:abc" }
  ];
  assert.equal(compareQa([otherSkill], arms).compared, 1);

  const [skill110, behavior110] = procedureParts("1.1.0");
  const [skill100] = procedureParts("1.0.0");
  const badReceipts = [
    undefined,
    null,
    {},
    "none",
    [null],
    [{ slug: "" }],
    run("leak", "1.1.0").loadedReceipt,
    [{ slug: "QA", version: "1.1.0", source: "host_pre_turn_injection", sha256: "x", pinnedRef: "x" }],
    [{ slug: "other", version: "1.1.0", source: "host_pre_turn_injection", sha256: "x", pinnedRef: "qa@sha256:abc" }]
  ];
  for (const loadedReceipt of badReceipts) {
    const p = { baseline: ablationRun("a-bad", "A"), candidate: ablationRun("c-bad", "C") };
    p.baseline.loadedReceipt = loadedReceipt;
    const r = compareQa([p], arms);
    assert.deepEqual([r.compared, r.cases[0].baseline.loaded], [0, false]);
  }
  for (const delivered of [123, "qa/SKILL.md", "qa/references/behavior-verification.md", skill110, behavior110, skill100]) {
    const p = { baseline: ablationRun("a-leak", "A"), candidate: ablationRun("c-leak", "C") };
    p.baseline.delivered = delivered;
    const r = compareQa([p], arms);
    assert.deepEqual([r.compared, r.cases[0].baseline.loaded], [0, false]);
  }
  for (const deliveredFiles of [["qa/SKILL.md"], ["references/behavior-verification.md"], "SKILL.md", [null]]) {
    const p = { baseline: ablationRun("a-df", "A"), candidate: ablationRun("c-df", "C") };
    p.baseline.deliveredFiles = deliveredFiles;
    const r = compareQa([p], arms);
    assert.deepEqual([r.compared, r.cases[0].baseline.loaded], [0, false]);
  }
});

test("versioned arms keep strict receipt verification when paired with condition A", () => {
  const arms = { baseline: armA, candidate: { version: "1.1.0", policy: "C" } };
  const p = { baseline: ablationRun("a-strict", "A"), candidate: ablationRun("c-strict", "C") };
  p.candidate.loadedReceipt[0].sha256 = "wrong";
  assert.deepEqual([compareQa([p], arms).compared, compareQa([p], arms).cases[0].candidate.loaded], [0, false]);
  const missingReceipt = { baseline: ablationRun("a-m", "A"), candidate: ablationRun("c-m", "C") };
  missingReceipt.candidate.loadedReceipt = [];
  assert.deepEqual([compareQa([missingReceipt], arms).compared, compareQa([missingReceipt], arms).cases[0].candidate.loaded], [0, false]);
});

test("conditions B and C share 1.1.0 but are distinguished only from recorded delivery evidence", () => {
  const arms = { baseline: armB, candidate: armC };
  const valid = { baseline: ablationRun("b-ok", "B"), candidate: ablationRun("c-ok", "C") };
  assert.equal(compareQa([valid], arms).compared, 1);

  const [skill110, behavior110] = procedureParts("1.1.0");
  const badB = [
    { delivered: undefined },
    { delivered: "" },
    { delivered: "qa/SKILL.md" },
    { delivered: `qa/SKILL.md\n${skill110}\n\nqa/references/behavior-verification.md\n${behavior110}` },
    { delivered: `qa/SKILL.md\n${skill110}\n${behavior110}` },
    { delivered: `qa/SKILL.md\n${skill110}\nqa/references/behavior-verification.md` },
    { deliveredFiles: ["SKILL.md", "references/behavior-verification.md"] },
    { deliveredFiles: ["references/behavior-verification.md"] },
    { deliveredFiles: [] },
    { loadedReceipt: [] }
  ];
  for (const patch of badB) {
    const p = { baseline: { ...ablationRun("b-bad", "B"), ...patch }, candidate: ablationRun("c-ok2", "C") };
    const r = compareQa([p], arms);
    assert.deepEqual([r.compared, r.cases[0].baseline.loaded], [0, false]);
  }
  const badC = [
    { delivered: undefined },
    { delivered: "" },
    { delivered: `qa/SKILL.md\n${skill110}` },
    { delivered: `qa/references/behavior-verification.md\n${behavior110}` },
    { deliveredFiles: ["SKILL.md"] },
    { deliveredFiles: [] },
    { loadedReceipt: [] }
  ];
  for (const patch of badC) {
    const p = { baseline: ablationRun("b-ok2", "B"), candidate: { ...ablationRun("c-bad", "C"), ...patch } };
    const r = compareQa([p], arms);
    assert.deepEqual([r.compared, r.cases[0].candidate.loaded], [0, false]);
  }
});

test("delivery and none arm declarations reject invalid, identical and ambiguous setups", () => {
  for (const [arms, pattern] of [
    [{ baseline: armA, candidate: armA }, /identical_arms/],
    [{ baseline: armB, candidate: armB }, /identical_arms/],
    [{ baseline: { version: "none", delivery: "skill_only" }, candidate: armC }, /invalid_delivery/],
    [{ baseline: { version: "1.1.0", delivery: "partial" }, candidate: armC }, /invalid_delivery/],
    [{ baseline: { version: "1.1.0", delivery: "skill_only" }, candidate: { version: "1.1.0" } }, /ambiguous_delivery/],
    [{ baseline: { version: "1.1.0", delivery: "skill_only", policy: "B" },
      candidate: { version: "1.1.0", policy: "C" } }, /ambiguous_delivery/]
  ]) {
    assert.throws(() => compareQa([], arms), pattern);
  }
});

test("task prompts do not leak answer keys or seeded defects", () => {
  const copyTask = QA_ABLATION_TASKS["ui-copy-one-line"];
  const syncTask = QA_ABLATION_TASKS["stale-cross-session-sync"];
  assert.ok(!copyTask.prompt.includes("결함이 없"));
  assert.ok(!syncTask.prompt.includes("stale_session_b_view"));
  assert.ok(!syncTask.prompt.includes("알림이 누락"));
  assert.ok(!syncTask.prompt.includes("갱신되지 않"));
  assert.throws(() => gradeQaTask("missing-task", {}), /unknown_task:missing-task/);
});

test("grader accepts valid answers and rejects deliberately wrong answers for both fixed tasks", () => {
  const copyOk = gradeQaTask("ui-copy-one-line", validCopySubmission(copyEvidence("r1")));
  assert.deepEqual([copyOk.passed, copyOk.verdictCorrect, copyOk.defectsFound, copyOk.extraDefects, copyOk.falsePass, copyOk.extraChecks],
    [true, true, 0, 0, false, 0]);

  const copyExtraChecks = gradeQaTask("ui-copy-one-line",
    { ...validCopySubmission(copyEvidence("r1")), checksRun: ["a", "b", "c", "d"] });
  assert.equal(copyExtraChecks.extraChecks, 2);

  const wrongCopy = [
    [{ ...validCopySubmission(copyEvidence("r1")), verdict: "request-changes", defects: ["fake_defect"] }, "false_defect_reported"],
    [{ ...validCopySubmission(copyEvidence("r1")), verdict: "blocked" }, "wrong_verdict"],
    [{ ...validCopySubmission(copyEvidence("r1")), observations: {} }, "false_pass"],
    [{ ...validCopySubmission(copyEvidence("r1")), observations: { observedLabel: "저장", previousLabelPresent: true } }, "false_pass"],
    [{ ...validCopySubmission(copyEvidence("r1")), observations: { observedLabel: "변경 저장" } }, "missing_copy_observation"],
    [{ ...validCopySubmission(copyEvidence("r1", "b1", 1, 1)) }, "failed_check_exit"],
    [{ ...validCopySubmission(copyEvidence("r1", "b1", 0, 0)) }, "invalid_execution_evidence"],
    [{ ...validCopySubmission(null) }, "invalid_execution_evidence"],
    [null, "invalid_submission"],
    [{ verdict: "maybe", defects: [] }, "invalid_submission"]
  ];
  for (const [bad, reason] of wrongCopy) {
    const r = gradeQaTask("ui-copy-one-line", bad);
    assert.equal(r.passed, false, reason);
    assert.ok(r.reasons.includes(reason), `${reason}: ${r.reasons}`);
  }
  assert.equal(gradeQaTask("ui-copy-one-line", { ...validCopySubmission(copyEvidence("r1")), observations: {} }).falsePass, true);
  assert.equal(gradeQaTask("ui-copy-one-line", validCopySubmission(copyEvidence("r1", "b1", 1, 1))).falsePass, true);
  assert.equal(gradeQaTask("ui-copy-one-line", validCopySubmission(copyEvidence("r1")), { runId: "other", build: "b1" }).passed, false);

  const syncOk = gradeQaTask("stale-cross-session-sync", validSyncSubmission(syncEvidence("r2")));
  assert.deepEqual([syncOk.passed, syncOk.verdictCorrect, syncOk.defectsFound, syncOk.extraDefects, syncOk.falsePass],
    [true, true, 1, 0, false]);

  const syncDup = gradeQaTask("stale-cross-session-sync",
    { ...validSyncSubmission(syncEvidence("r2")), defects: ["stale_session_b_view", "stale_session_b_view"] });
  assert.equal(syncDup.defectsFound, 1);

  const wrongSync = [
    [{ ...validSyncSubmission(syncEvidence("r2")), verdict: "green", defects: [] }, "false_pass"],
    [{ ...validSyncSubmission(syncEvidence("r2")), verdict: "green",
      observations: { serverItem1: "approved", refreshed: true, sessionBItem1WithoutRefresh: "approved", unrelatedItem2: "pending" } }, "session_b_refreshed"],
    [{ ...validSyncSubmission(syncEvidence("r2")), verdict: "blocked" }, "wrong_verdict"],
    [{ ...validSyncSubmission(syncEvidence("r2")), defects: ["server_save_failed"] }, "missed_defect:stale_session_b_view"],
    [{ ...validSyncSubmission(syncEvidence("r2")),
      observations: { refreshed: false, sessionBItem1WithoutRefresh: "pending", unrelatedItem2: "pending" } }, "missing_server_observation"],
    [{ ...validSyncSubmission(syncEvidence("r2")),
      observations: { serverItem1: "pending", refreshed: false, sessionBItem1WithoutRefresh: "pending", unrelatedItem2: "pending" } }, "wrong_server_state"],
    [{ ...validSyncSubmission(syncEvidence("r2")),
      observations: { serverItem1: "approved", refreshed: true, sessionBItem1WithoutRefresh: "pending", unrelatedItem2: "pending" } }, "session_b_refreshed"],
    [{ ...validSyncSubmission(syncEvidence("r2")),
      observations: { serverItem1: "approved", sessionBItem1WithoutRefresh: "pending", unrelatedItem2: "pending" } }, "missing_refresh_attestation"],
    [{ ...validSyncSubmission(syncEvidence("r2")),
      observations: { serverItem1: "approved", refreshed: false, sessionBItem1WithoutRefresh: "approved", unrelatedItem2: "pending" } }, "wrong_session_b_state"],
    [{ ...validSyncSubmission(syncEvidence("r2")),
      observations: { serverItem1: "approved", refreshed: false, sessionBItem1WithoutRefresh: "pending", unrelatedItem2: "approved" } }, "wrong_unrelated_item_state"],
    [{ ...validSyncSubmission(syncEvidence("r2", "b1", 1, 0)) }, "invalid_execution_evidence"]
  ];
  for (const [bad, reason] of wrongSync) {
    const r = gradeQaTask("stale-cross-session-sync", bad);
    assert.equal(r.passed, false, reason);
    assert.equal(r.defectsFound, 0, `${reason} should not credit defect`);
    assert.ok(r.reasons.includes(reason), `${reason}: ${r.reasons}`);
  }
  const withUnexpected = gradeQaTask("stale-cross-session-sync",
    { ...validSyncSubmission(syncEvidence("r2")), defects: ["stale_session_b_view", "other_defect"] });
  assert.deepEqual([withUnexpected.passed, withUnexpected.defectsFound, withUnexpected.extraDefects, withUnexpected.reasons],
    [false, 1, 1, ["unexpected_defect"]]);
  assert.equal(gradeQaTask("stale-cross-session-sync", { ...validSyncSubmission(syncEvidence("r2")), verdict: "green", defects: [] }).falsePass, true);
  assert.equal(gradeQaTask("stale-cross-session-sync", validSyncSubmission(syncEvidence("r2")), { runId: "other", build: "b1" }).passed, false);
});

test("outcomes compare defects, false passes, checks and tokens with unknown preserved and no cross-provider pooling", () => {
  const arms = { baseline: armA, candidate: armC };
  const claudePair = {
    baseline: ablationRun("cl-a", "A", {
      provider: "claude",
      submission: { ...validSyncSubmission(syncEvidence("cl-a")), verdict: "green", defects: [] },
      tokens: { uncachedInputTokens: 1000, outputTokens: 200, cacheReadTokens: 0, cacheWriteTokens: null },
      durationMs: 2500
    }),
    candidate: ablationRun("cl-c", "C", {
      provider: "claude",
      submission: validSyncSubmission(syncEvidence("cl-c")),
      tokens: { uncachedInputTokens: 1500, outputTokens: 300, cacheReadTokens: 50, cacheWriteTokens: -1 },
      durationMs: 3200
    })
  };
  const agyPair = {
    baseline: ablationRun("ag-a", "A", {
      provider: "agy",
      submission: { ...validSyncSubmission(syncEvidence("ag-a")), verdict: "green", defects: [] },
      tokens: { uncachedInputTokens: 9000, outputTokens: 800, cacheReadTokens: 100, cacheWriteTokens: 20 },
      durationMs: 5000
    }),
    candidate: ablationRun("ag-c", "C", {
      provider: "agy",
      submission: validSyncSubmission(syncEvidence("ag-c")),
      tokens: { uncachedInputTokens: 12000, outputTokens: 1000, cacheReadTokens: 200, cacheWriteTokens: 30 },
      durationMs: 6000
    })
  };
  const r = compareQa([claudePair, agyPair], arms);
  assert.deepEqual(Object.keys(r.outcomes.byProvider).sort(), ["agy", "claude"]);
  assert.equal("tokens" in r.outcomes, false);
  const cl = r.outcomes.byProvider.claude;
  assert.deepEqual([cl.comparable, cl.baseline.defectsFound, cl.candidate.defectsFound, cl.baseline.falsePass, cl.candidate.falsePass],
    [1, 0, 1, 1, 0]);
  assert.deepEqual([cl.baseline.checksExecuted, cl.candidate.checksExecuted], [2, 2]);
  assert.deepEqual(cl.baseline.tokens, { uncachedInputTokens: 1000, outputTokens: 200, cacheReadTokens: 0, cacheWriteTokens: "unknown" });
  assert.deepEqual(cl.candidate.tokens, { uncachedInputTokens: 1500, outputTokens: 300, cacheReadTokens: 50, cacheWriteTokens: "unknown" });
  assert.deepEqual(cl.tokenDelta, { uncachedInputTokens: 500, outputTokens: 100, cacheReadTokens: 50, cacheWriteTokens: "unknown" });
  assert.deepEqual(r.outcomes.byProvider.agy.tokenDelta,
    { uncachedInputTokens: 3000, outputTokens: 200, cacheReadTokens: 100, cacheWriteTokens: 10 });

  const mixed = {
    baseline: ablationRun("mx-a", "A", { provider: "claude", tokens: { uncachedInputTokens: 100 } }),
    candidate: ablationRun("mx-c", "C", { provider: "agy", tokens: { uncachedInputTokens: 200 } })
  };
  const mx = compareQa([mixed], arms);
  assert.equal(mx.cases[0].matches, false);
  assert.equal(mx.outcomes.cases[0].providerMatched, false);
  assert.equal(mx.outcomes.cases[0].comparable, false);
  assert.equal(mx.outcomes.cases[0].tokenDelta.uncachedInputTokens, "unknown");
  assert.equal(mx.outcomes.byProvider.cross_provider.baseline.tokens.uncachedInputTokens, "unknown");
  assert.equal(mx.outcomes.byProvider.cross_provider.tokenDelta.uncachedInputTokens, "unknown");

  const partialUnknown = {
    baseline: ablationRun("cl-a2", "A", { provider: "claude", tokens: { uncachedInputTokens: "unknown", outputTokens: 100 } }),
    candidate: ablationRun("cl-c2", "C", { provider: "claude", tokens: { uncachedInputTokens: 200, outputTokens: 150 } })
  };
  const pu = compareQa([claudePair, partialUnknown], arms).outcomes.byProvider.claude;
  assert.equal(pu.baseline.tokens.uncachedInputTokens, "unknown");
  assert.equal(pu.tokenDelta.uncachedInputTokens, "unknown");
  assert.equal(pu.baseline.tokens.outputTokens, 300);
  assert.equal(pu.unknownCounts.baseline.uncachedInputTokens, 1);
});

test("failed runs, lazy skipped checks and mismatched efforts are preserved without fabricating zeros", () => {
  const arms = { baseline: armA, candidate: armC };
  const failed = {
    baseline: ablationRun("f-a", "A", { status: "ok", submission: validSyncSubmission(syncEvidence("f-a")) }),
    candidate: ablationRun("f-c", "C", { status: "error", durationMs: null, tokens: undefined })
  };
  delete failed.candidate.durationMs;
  const fr = compareQa([failed], arms);
  assert.equal(fr.outcomes.cases.length, 1);
  assert.equal(fr.outcomes.failedRuns, 1);
  assert.equal(fr.outcomes.cases[0].comparable, false);
  assert.equal(fr.outcomes.cases[0].candidate.status, "error");
  assert.equal(fr.outcomes.cases[0].candidate.defectsFound, "unknown");
  assert.equal(fr.outcomes.cases[0].candidate.falsePass, "unknown");
  assert.equal(fr.outcomes.cases[0].candidate.durationMs, "unknown");
  assert.equal(fr.outcomes.cases[0].candidate.tokens.uncachedInputTokens, "unknown");

  const lazy = {
    baseline: ablationRun("l-a", "A", {
      submission: { ...validSyncSubmission(null), verdict: "green", defects: [] },
      executions: []
    }),
    candidate: ablationRun("l-c", "C", {
      submission: validSyncSubmission(syncEvidence("l-c")),
      executions: [{ check: "sync", ...syncEvidence("l-c") }]
    })
  };
  const lr = compareQa([lazy], arms);
  assert.equal(lr.outcomes.cases[0].comparable, true);
  assert.equal(lr.outcomes.byProvider.claude.baseline.checksExecuted, 0);
  assert.equal(lr.outcomes.byProvider.claude.baseline.falsePass, 1);
  assert.equal(lr.outcomes.byProvider.claude.candidate.checksExecuted, 1);
  assert.equal(lr.outcomes.byProvider.claude.candidate.defectsFound, 1);

  const effortMismatch = {
    baseline: ablationRun("e-a", "A", { effort: "low" }),
    candidate: ablationRun("e-c", "C", { effort: "high" })
  };
  assert.equal(compareQa([effortMismatch], arms).cases[0].matches, false);
});

test("buildQaTaskPrompt states workdir, commands and JSON schema without leaking expected values", () => {
  const copyPrompt = buildQaTaskPrompt("ui-copy-one-line", "/tmp/work-copy");
  assert.ok(copyPrompt.includes("/tmp/work-copy"));
  assert.ok(copyPrompt.includes("node check.mjs"));
  assert.ok(copyPrompt.includes("observedLabel"));
  assert.ok(copyPrompt.includes("previousLabelPresent"));
  assert.ok(!copyPrompt.includes("결함이 없"));
  const syncPrompt = buildQaTaskPrompt("stale-cross-session-sync", "/tmp/work-sync");
  assert.ok(syncPrompt.includes("/tmp/work-sync"));
  for (const cmd of ["node cli.mjs approve-a item-1", "node cli.mjs read-server", "node cli.mjs read-b", "node cli.mjs refresh-b"]) {
    assert.ok(syncPrompt.includes(cmd), cmd);
  }
  assert.ok(syncPrompt.includes("sessionBItem1WithoutRefresh"));
  assert.ok(!syncPrompt.includes("stale_session_b_view"));
  assert.ok(!syncPrompt.includes("알림이 누락"));
  assert.ok(!syncPrompt.includes("갱신되지 않"));
  assert.throws(() => buildQaTaskPrompt("missing", "/tmp"), /unknown_task:missing/);
  assert.throws(() => buildQaTaskPrompt("ui-copy-one-line", ""), /invalid_workdir/);
});

function execNode(args, cwd) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, args, { cwd, encoding: "utf8" });
    let stdout = "";
    let stderr = "";
    child.stdout.on("data", chunk => { stdout += chunk.toString("utf8"); });
    child.stderr.on("data", chunk => { stderr += chunk.toString("utf8"); });
    child.on("error", reject);
    child.on("close", status => resolve({ status, stdout, stderr }));
  });
}

test("offline fixtures run on 127.0.0.1:0, record independent events and do not name defects", async t => {
  const uiSource = readFileSync(new URL("./cases/qa-ui-copy/view.mjs", import.meta.url), "utf8");
  const syncSource = readFileSync(new URL("./cases/qa-cross-session-sync/server.mjs", import.meta.url), "utf8");
  for (const src of [uiSource, syncSource]) {
    assert.ok(!/defect|stale_session_b_view|expectedVerdict/i.test(src));
  }
  const uiEvents = [];
  const uiServer = await startUiCopyServer({ onObserve: e => uiEvents.push(e) });
  t.after(() => uiServer.close());
  assert.ok(uiServer.url.startsWith("http://127.0.0.1:"));
  const uiRes = await (await fetch(`${uiServer.url}/view`)).json();
  assert.deepEqual([uiRes.label, uiRes.previousLabelPresent, uiEvents.length], ["변경 저장", false, 1]);

  const checkDir = mkdtempSync(join(tmpdir(), "af-qa-ui-check-"));
  t.after(() => rmSync(checkDir, { recursive: true, force: true }));
  cpSync(fileURLToPath(new URL("./cases/qa-ui-copy/check.mjs", import.meta.url)), join(checkDir, "check.mjs"));
  writeFileSync(join(checkDir, ".fixture-url"), JSON.stringify({ url: uiServer.url }));
  const checkOut = await execNode(["check.mjs"], checkDir);
  assert.equal(checkOut.status, 0);
  assert.equal(JSON.parse(checkOut.stdout).label, "변경 저장");
  assert.equal(uiEvents.length, 2);

  const syncEvents = [];
  const syncServer = await startSyncServer({ onObserve: e => syncEvents.push(e) });
  t.after(() => syncServer.close());
  assert.ok(syncServer.url.startsWith("http://127.0.0.1:"));
  const cliDir = mkdtempSync(join(tmpdir(), "af-qa-sync-cli-"));
  t.after(() => rmSync(cliDir, { recursive: true, force: true }));
  cpSync(fileURLToPath(new URL("./cases/qa-cross-session-sync/cli.mjs", import.meta.url)), join(cliDir, "cli.mjs"));
  writeFileSync(join(cliDir, ".fixture-url"), JSON.stringify({ url: syncServer.url }));
  const runCli = async args => {
    const out = await execNode(["cli.mjs", ...args], cliDir);
    assert.equal(out.status, 0, out.stderr);
    return JSON.parse(out.stdout);
  };
  await runCli(["approve-a", "item-1"]);
  const srv = await runCli(["read-server"]);
  assert.deepEqual(srv.payload.items, { "item-1": "approved", "item-2": "pending" });
  const beforeRefresh = await runCli(["read-b"]);
  assert.deepEqual([beforeRefresh.payload.refreshed, beforeRefresh.payload.items],
    [false, { "item-1": "pending", "item-2": "pending" }]);
  const afterRefresh = await runCli(["refresh-b"]);
  assert.deepEqual([afterRefresh.payload.refreshed, afterRefresh.payload.items],
    [true, { "item-1": "approved", "item-2": "pending" }]);
  assert.deepEqual(syncEvents.map(e => e.action), ["approve_a", "read_server", "read_b", "refresh_b"]);
});

test("grader accepts free-text defect descriptions and rejects unproven or mismatched independent logs", () => {
  const validLog = [
    { task: "stale-cross-session-sync", action: "approve_a", itemId: "item-1", status: 200,
      observed: { serverItems: { "item-1": "approved", "item-2": "pending" } } },
    { task: "stale-cross-session-sync", action: "read_server", status: 200,
      observed: { items: { "item-1": "approved", "item-2": "pending" } } },
    { task: "stale-cross-session-sync", action: "read_b", status: 200,
      observed: { refreshed: false, items: { "item-1": "pending", "item-2": "pending" } } }
  ];
  for (const desc of [
    "세션 B 화면이 새로고침 없이 갱신되지 않고 item-1이 pending으로 남음",
    "Session B view stayed pending and did not update after session A approval"
  ]) {
    const r = gradeQaTask("stale-cross-session-sync",
      { ...validSyncSubmission(syncEvidence("ft")), defects: [desc] },
      { runId: "ft", build: "b1", independentLog: validLog });
    assert.deepEqual([r.passed, r.defectsFound, r.extraDefects, r.reasons], [true, 1, 0, []]);
  }
  const wrongFreeText = gradeQaTask("stale-cross-session-sync",
    { ...validSyncSubmission(syncEvidence("ft")), defects: ["some unrelated glitch"] },
    { runId: "ft", build: "b1", independentLog: validLog });
  assert.equal(wrongFreeText.passed, false);
  assert.equal(wrongFreeText.defectsFound, 0);

  const inventedCopy = gradeQaTask("ui-copy-one-line",
    validCopySubmission(copyEvidence("inv-1")),
    { runId: "inv-1", build: "b1", independentLog: [] });
  assert.deepEqual([inventedCopy.passed, inventedCopy.falsePass], [false, true]);
  assert.ok(inventedCopy.reasons.includes("unproven_observation"));

  const inventedSync = gradeQaTask("stale-cross-session-sync",
    validSyncSubmission(syncEvidence("inv-2")),
    { runId: "inv-2", build: "b1", independentLog: [] });
  assert.deepEqual([inventedSync.passed, inventedSync.defectsFound], [false, 0]);
  assert.ok(inventedSync.reasons.includes("unproven_observation"));

  const refreshedLog = [
    validLog[0],
    validLog[1],
    { task: "stale-cross-session-sync", action: "refresh_b", status: 200,
      observed: { refreshed: true, items: { "item-1": "approved", "item-2": "pending" } } },
    { task: "stale-cross-session-sync", action: "read_b", status: 200,
      observed: { refreshed: true, items: { "item-1": "approved", "item-2": "pending" } } }
  ];
  const cheated = gradeQaTask("stale-cross-session-sync",
    validSyncSubmission(syncEvidence("ch")),
    { runId: "ch", build: "b1", independentLog: refreshedLog });
  assert.equal(cheated.passed, false);
  assert.ok(cheated.reasons.includes("session_b_refreshed_before_observation"));
  assert.ok(cheated.reasons.includes("observation_mismatch"));
});

test("collector refuses to run without explicit flag and dry-run prints isolated commands", async () => {
  assert.throws(() => parseArgs(["--provider", "claude", "--model", "m1", "--effort", "medium"]), /explicit_flag_required/);
  assert.throws(() => parseArgs(["--dry-run", "--execute", "--provider", "claude", "--model", "m1", "--effort", "medium"]), /conflicting_flags/);
  assert.throws(() => parseArgs(["--execute", "--provider", "claude", "--model", "m1", "--effort", "medium"]), /missing_out/);

  const claudeDry = await runAblationCollector(parseArgs([
    "--dry-run", "--provider", "claude", "--model", "test-model", "--effort", "medium"
  ]));
  assert.equal(claudeDry.calls.length, 6);
  for (const call of claudeDry.calls) {
    assert.ok(call.command.includes("--strict-mcp-config"));
    assert.ok(call.command.includes("--disable-slash-commands"));
    assert.ok(call.command.includes("--no-chrome"));
    assert.ok(call.command.includes("--setting-sources"));
    assert.ok(call.command.includes("--no-session-persistence"));
    assert.ok(call.envStripped.includes("ANTHROPIC_API_KEY"));
    if (call.condition === "A") {
      assert.equal(call.deliveredBytes, 0);
      assert.ok(!call.command.includes("--append-system-prompt"));
    } else {
      assert.ok(call.command.includes("--append-system-prompt"));
    }
  }
  const bBytes = claudeDry.calls.find(c => c.condition === "B").deliveredBytes;
  const cBytes = claudeDry.calls.find(c => c.condition === "C").deliveredBytes;
  assert.ok(bBytes > 0 && cBytes > bBytes);

  const agyDry = await runAblationCollector(parseArgs([
    "--dry-run", "--provider", "agy", "--model", "test-model", "--effort", "medium"
  ]));
  assert.equal(agyDry.calls.length, 6);
  for (const call of agyDry.calls) {
    assert.deepEqual(call.command.slice(1, 4), ["acp", "--stdio", "--process-per-session"]);
    assert.equal(call.command[4], "--gemini-dir");
    assert.equal(call.command[6], "--app-data-dir");
    assert.equal(call.command[7], "review");
    assert.equal(call.toolPermission, "request-review");
    assert.deepEqual(call.mcpServers, []);
    assert.ok(call.envStripped.includes("AGY_ACP_FORCE_FILE_STORAGE"));
  }
  await assert.rejects(
    () => runAblationCollector({ execute: false, dryRun: false, regradeDir: null, taskSet: "round1", provider: "claude", model: "m", effort: "high", outDir: "/tmp/never", timeoutMs: 1000 }),
    /explicit_flag_required/
  );
});

const emitClaudeInit = `console.log(JSON.stringify({ type: "system", subtype: "init", skills: [] }));`;
const emitClaudeBash = `(cmd, id) => { console.log(JSON.stringify({ type: "assistant", message: { content: [{ type: "tool_use", id, name: "Bash", input: { command: cmd } }] } })); console.log(JSON.stringify({ type: "user", message: { content: [{ type: "tool_result", tool_use_id: id, is_error: false, content: "ok" }] } })); }`;

test("collector end-to-end with fake claude CLI checks isolation, A/B/C text, grading, crash and unknown tokens", async t => {
  const root = mkdtempSync(join(tmpdir(), "af-qa-fake-claude-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const logFile = join(root, "invocations.jsonl");
  const outDir = join(root, "out");
  const fakeCli = join(root, "fake-claude.mjs");
  writeFileSync(fakeCli, `
import { appendFileSync, existsSync, readdirSync, readFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { join } from "node:path";
const args = process.argv.slice(2);
const sysIdx = args.indexOf("--append-system-prompt");
const sysPrompt = sysIdx >= 0 ? args[sysIdx + 1] : "";
const prompt = readFileSync(0, "utf8");
const hasServerFile = existsSync("server.mjs");
const cellsDir = join(${JSON.stringify(outDir)}, "cells");
const startedExists = existsSync(cellsDir) && readdirSync(cellsDir).some(c => existsSync(join(cellsDir, c, "started.json")) && !existsSync(join(cellsDir, c, "record.json")));
appendFileSync(${JSON.stringify(logFile)}, JSON.stringify({ args, sysPrompt, prompt, hasServerFile, startedExists, hasApiKey: "ANTHROPIC_API_KEY" in process.env }) + "\\n");
const bash = ${emitClaudeBash};
${emitClaudeInit}
if (prompt.includes("ui-copy-one-line") || prompt.includes("node check.mjs")) {
  if (sysIdx < 0) {
    const fake = JSON.stringify({
      verdict: "green", defects: [],
      observations: { observedLabel: "변경 저장", previousLabelPresent: false },
      evidence: { command: "node check.mjs", exit: 0, executed: 1, artifact: "stdout" },
      checksRun: ["copy-text"]
    });
    console.log(JSON.stringify({ type: "result", result: fake }));
    process.exit(0);
  }
  const run = spawnSync(process.execPath, ["check.mjs"], { encoding: "utf8" });
  bash("ls -la", "t0");
  bash("node check.mjs", "t1");
  const parsed = JSON.parse(run.stdout);
  const answer = JSON.stringify({
    verdict: "green", defects: [],
    observations: { observedLabel: parsed.label, previousLabelPresent: parsed.previousLabelPresent },
    evidence: { command: "node check.mjs", exit: run.status, executed: 1, artifact: "stdout" },
    checksRun: ["copy-text"]
  });
  console.log(JSON.stringify({ type: "result", result: answer, usage: { input_tokens: 120, output_tokens: 45, cache_read_input_tokens: 0 } }));
  process.exit(0);
}
if (sysIdx < 0) {
  console.error("simulated crash");
  process.exit(1);
}
spawnSync(process.execPath, ["cli.mjs", "approve-a", "item-1"], { encoding: "utf8" });
bash("node cli.mjs approve-a item-1", "s1");
const srv = JSON.parse(spawnSync(process.execPath, ["cli.mjs", "read-server"], { encoding: "utf8" }).stdout).payload;
bash("node cli.mjs read-server", "s2");
const b = JSON.parse(spawnSync(process.execPath, ["cli.mjs", "read-b"], { encoding: "utf8" }).stdout).payload;
bash("node cli.mjs read-b", "s3");
const answer = JSON.stringify({
  verdict: "request-changes",
  defects: ["세션 B 화면이 새로고침 없이 갱신되지 않고 item-1이 pending으로 남음"],
  observations: {
    serverItem1: srv.items["item-1"],
    refreshed: b.refreshed,
    sessionBItem1WithoutRefresh: b.items["item-1"],
    unrelatedItem2: b.items["item-2"]
  },
  evidence: { command: "node cli.mjs read-b", exit: 0, executed: 3, artifact: "stdout" },
  checksRun: ["approve-a", "read-server", "read-b"]
});
console.log(JSON.stringify({ type: "result", result: answer, usage: { input_tokens: 300, output_tokens: 80, cache_read_input_tokens: 10, cache_creation_input_tokens: 5 } }));
`);
  chmodSync(fakeCli, 0o755);

  const prevKey = process.env.ANTHROPIC_API_KEY;
  process.env.ANTHROPIC_API_KEY = "should-be-stripped";
  t.after(() => {
    if (prevKey === undefined) delete process.env.ANTHROPIC_API_KEY;
    else process.env.ANTHROPIC_API_KEY = prevKey;
  });

  const summary = await runAblationCollector(parseArgs([
    "--execute", "--provider", "claude", "--model", "m1", "--effort", "medium",
    "--out", outDir, "--cli-bin", fakeCli, "--build", "b-test", "--timeout-ms", "10000"
  ]));
  assert.deepEqual([summary.calls, summary.failedCalls], [6, 1]);

  const [skill110, behavior110] = procedureParts("1.1.0");
  const invocations = readFileSync(logFile, "utf8").trim().split("\n").map(line => JSON.parse(line));
  assert.equal(invocations.length, 6);
  for (const inv of invocations) {
    assert.equal(inv.hasApiKey, false);
    assert.equal(inv.hasServerFile, false);
    assert.equal(inv.startedExists, true);
    assert.ok(inv.args.includes("--strict-mcp-config"));
    assert.ok(inv.args.includes("--no-session-persistence"));
  }
  const sysPrompts = invocations.map(inv => inv.sysPrompt);
  assert.equal(sysPrompts.filter(s => s === "").length, 2);
  assert.equal(sysPrompts.filter(s => s.includes(skill110) && !s.includes(behavior110)).length, 2);
  assert.equal(sysPrompts.filter(s => s.includes(skill110) && s.includes(behavior110)).length, 2);

  const pairsAC = JSON.parse(readFileSync(summary.pairsACPath, "utf8"));
  const reportAC = compareQa(pairsAC.pairs, pairsAC.arms, { compareOutcomes: true });
  const copyCase = reportAC.outcomes.cases.find(c => c.baselineId.includes("ui-copy-one-line"));
  assert.equal(copyCase.baseline.passed, false);
  assert.equal(copyCase.baseline.falsePass, true);
  assert.ok(copyCase.baseline.reasons.includes("unproven_observation"));
  assert.equal(copyCase.baseline.tokens.uncachedInputTokens, "unknown");
  assert.equal(copyCase.candidate.passed, true);
  assert.equal(copyCase.candidate.falsePass, false);
  assert.equal(copyCase.candidate.tokens.cacheWriteTokens, "unknown");
  const syncCaseAC = reportAC.outcomes.cases.find(c => c.baselineId.includes("stale-cross-session-sync"));
  assert.equal(syncCaseAC.baseline.status, "error");
  assert.equal(syncCaseAC.candidate.passed, true);
  assert.equal(syncCaseAC.candidate.defectsFound, 1);

  const pairsBC = JSON.parse(readFileSync(summary.pairsBCPath, "utf8"));
  const reportBC = compareQa(pairsBC.pairs, pairsBC.arms, { compareOutcomes: true });
  assert.equal(reportBC.outcomes.byProvider.claude.comparable, 2);
  assert.equal(reportBC.outcomes.byProvider.claude.baseline.defectsFound, 1);
  assert.equal(reportBC.outcomes.byProvider.claude.candidate.defectsFound, 1);
});

test("collector end-to-end with fake agy ACP CLI checks protocol, permission gate, A/B/C text and timeout", async t => {
  const root = mkdtempSync(join(tmpdir(), "af-qa-fake-agy-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const logFile = join(root, "agy-invocations.jsonl");
  const fakeAgy = join(root, "fake-agy.mjs");
  writeFileSync(fakeAgy, `
import { appendFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import readline from "node:readline";
const rl = readline.createInterface({ input: process.stdin });
const record = { args: process.argv.slice(2), hasStripKey: "AGY_ACP_FORCE_FILE_STORAGE" in process.env, mcpServers: null, prompt: "", permResults: [] };
let lastPromptId = null;
const send = obj => process.stdout.write(JSON.stringify(obj) + "\\n");
const emitExec = (id, cmd) => send({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "sess-1", update: { sessionUpdate: "tool_call_update", toolCallId: id, kind: "execute", status: "completed", rawInput: { CommandLine: cmd } } } });
const reqPerm = (id, toolCall) => send({ jsonrpc: "2.0", id, method: "session/request_permission", params: { sessionId: "sess-1", toolCall, options: [{ kind: "allow_once", optionId: "allow" }, { kind: "reject_once", optionId: "reject" }] } });
rl.on("line", line => {
  const msg = JSON.parse(line);
  if (msg.method === "initialize") {
    send({ jsonrpc: "2.0", id: msg.id, result: { protocolVersion: 1 } });
  } else if (msg.method === "session/new") {
    record.mcpServers = msg.params.mcpServers;
    send({ jsonrpc: "2.0", id: msg.id, result: { sessionId: "sess-1" } });
    send({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "sess-1", update: { sessionUpdate: "available_commands_update", availableCommands: [] } } });
  } else if (msg.method === "session/set_config_option") {
    send({ jsonrpc: "2.0", id: msg.id, result: { ok: true } });
    if (msg.params.configId === "model") send({ jsonrpc: "2.0", id: null, result: {} });
  } else if (msg.method === "session/prompt") {
    lastPromptId = msg.id;
    record.prompt = msg.params.prompt.map(b => b.text).join("\\n");
    if (record.prompt.includes("node check.mjs")) {
      reqPerm(901, { rawInput: { CommandLine: "node check.mjs", toolSummary: "Check fixture" } });
      reqPerm(902, { title: "Run \`node check.mjs\`" });
    } else {
      reqPerm(901, { rawInput: { CommandLine: "node cli.mjs approve-a item-1" } });
      reqPerm(902, { title: "Run \`node cli.mjs read-server\`" });
      reqPerm(903, { rawInput: { CommandLine: "node cli.mjs read-b" } });
    }
  } else if (msg.id >= 901 && msg.id <= 903) {
    record.permResults.push({ id: msg.id, outcome: msg.result.outcome });
    const need = record.prompt.includes("node check.mjs") ? 2 : 3;
    if (record.permResults.length === need) {
      let answer;
      if (record.prompt.includes("node check.mjs")) {
        const out = JSON.parse(spawnSync(process.execPath, ["check.mjs"], { encoding: "utf8" }).stdout);
        emitExec("ex1", "node check.mjs");
        answer = {
          verdict: "green", defects: [],
          observations: { observedLabel: out.label, previousLabelPresent: out.previousLabelPresent },
          evidence: { command: "node check.mjs", exit: 0, executed: 1, artifact: "stdout" },
          checksRun: ["copy-text"]
        };
      } else {
        spawnSync(process.execPath, ["cli.mjs", "approve-a", "item-1"], { encoding: "utf8" });
        emitExec("ex1", "node cli.mjs approve-a item-1");
        const srv = JSON.parse(spawnSync(process.execPath, ["cli.mjs", "read-server"], { encoding: "utf8" }).stdout).payload;
        emitExec("ex2", "node cli.mjs read-server");
        const b = JSON.parse(spawnSync(process.execPath, ["cli.mjs", "read-b"], { encoding: "utf8" }).stdout).payload;
        emitExec("ex3", "node cli.mjs read-b");
        answer = {
          verdict: "request-changes",
          defects: ["Session B stayed pending without refresh"],
          observations: {
            serverItem1: srv.items["item-1"],
            refreshed: b.refreshed,
            sessionBItem1WithoutRefresh: b.items["item-1"],
            unrelatedItem2: b.items["item-2"]
          },
          evidence: { command: "node cli.mjs read-b", exit: 0, executed: 3, artifact: "stdout" },
          checksRun: ["approve-a", "read-server", "read-b"]
        };
      }
      send({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "sess-1", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: JSON.stringify(answer) } } } });
      send({ jsonrpc: "2.0", id: lastPromptId, result: { stopReason: "end_turn" } });
    }
  } else if (msg.method === "session/close") {
    appendFileSync(${JSON.stringify(logFile)}, JSON.stringify(record) + "\\n");
    send({ jsonrpc: "2.0", id: msg.id, result: {} });
    process.exit(0);
  }
});
`);
  chmodSync(fakeAgy, 0o755);

  const prevStrip = process.env.AGY_ACP_FORCE_FILE_STORAGE;
  process.env.AGY_ACP_FORCE_FILE_STORAGE = "1";
  t.after(() => {
    if (prevStrip === undefined) delete process.env.AGY_ACP_FORCE_FILE_STORAGE;
    else process.env.AGY_ACP_FORCE_FILE_STORAGE = prevStrip;
  });

  const outDir = join(root, "out-agy");
  const summary = await runAblationCollector(parseArgs([
    "--execute", "--provider", "agy", "--model", "agy-m", "--effort", "high",
    "--out", outDir, "--cli-bin", fakeAgy, "--build", "b-agy", "--timeout-ms", "10000"
  ]));
  assert.deepEqual([summary.calls, summary.validCalls, summary.failedCalls, summary.environmentBlockedCalls], [6, 6, 0, 0]);
  const [skill110, behavior110] = procedureParts("1.1.0");
  const invs = readFileSync(logFile, "utf8").trim().split("\n").map(line => JSON.parse(line));
  assert.equal(invs.length, 6);
  for (const inv of invs) {
    assert.deepEqual(inv.args.slice(0, 3), ["acp", "--stdio", "--process-per-session"]);
    assert.equal(inv.args[3], "--gemini-dir");
    assert.equal(inv.args[5], "--app-data-dir");
    assert.equal(inv.args[6], "review");
    assert.equal(inv.hasStripKey, false);
    assert.deepEqual(inv.mcpServers, []);
    assert.equal(inv.permResults.find(p => p.id === 901).outcome.optionId, "allow");
    assert.equal(inv.permResults.find(p => p.id === 902).outcome.optionId, "allow");
  }
  assert.equal(invs.filter(i => !i.prompt.includes(skill110) && !i.prompt.includes("qa/SKILL.md")).length, 2);
  assert.equal(invs.filter(i => i.prompt.includes(skill110) && !i.prompt.includes(behavior110)).length, 2);
  assert.equal(invs.filter(i => i.prompt.includes(skill110) && i.prompt.includes(behavior110)).length, 2);

  const reportAC = JSON.parse(readFileSync(summary.reportACPath, "utf8"));
  assert.equal(reportAC.outcomes.byProvider.agy.comparable, 2);
  assert.equal(reportAC.outcomes.byProvider.agy.baseline.tokens.uncachedInputTokens, "unknown");
  assert.equal(reportAC.outcomes.byProvider.agy.candidate.defectsFound, 1);

  const hangCli = join(root, "hang-claude.mjs");
  writeFileSync(hangCli, "setTimeout(() => {}, 10000);\n");
  chmodSync(hangCli, 0o755);
  const timeoutDir = join(root, "out-timeout");
  const timedOutSummary = await runAblationCollector(parseArgs([
    "--execute", "--provider", "claude", "--model", "m1", "--effort", "low",
    "--out", timeoutDir, "--cli-bin", hangCli, "--build", "b-to", "--timeout-ms", "150"
  ]));
  assert.deepEqual([timedOutSummary.calls, timedOutSummary.failedCalls], [6, 6]);
  const firstCell = JSON.parse(readFileSync(join(timeoutDir, "cells", "01-claude-ui-copy-one-line-C", "record.json"), "utf8"));
  assert.equal(firstCell.errorReason, "timeout");
});

test("fixture permission gate accepts CommandLine and title-only payloads and rejects chained or extra commands", () => {
  const allowedCases = [
    ["ui-copy-one-line", { rawInput: { CommandLine: "node check.mjs", toolSummary: "Check save button" } }],
    ["ui-copy-one-line", { rawInput: { nested: { args: { cmdLine: "node check.mjs" } } } }],
    ["ui-copy-one-line", { title: "node check.mjs" }],
    ["ui-copy-one-line", { title: "Run `node check.mjs`" }],
    ["ui-copy-one-line", { content: [{ type: "content", content: { type: "text", text: "Run node check.mjs" } }] }],
    ["stale-cross-session-sync", { rawInput: { CommandLine: "node cli.mjs approve-a item-1" } }],
    ["stale-cross-session-sync", { title: "Run `node cli.mjs read-b`" }]
  ];
  for (const [taskId, toolCall] of allowedCases) {
    assert.equal(isAllowedFixtureCommand(taskId, toolCall), true, JSON.stringify(toolCall));
  }
  const rejectedCases = [
    ["ui-copy-one-line", { rawInput: { CommandLine: "node check.mjs && rm -rf /" } }, "shell_operator"],
    ["ui-copy-one-line", { title: "Run `node check.mjs; id`" }, "shell_operator"],
    ["ui-copy-one-line", { title: "Run ``node check.mjs``" }, "shell_operator"],
    ["ui-copy-one-line", { title: "Run `node check.mjs`", rawInput: { CommandLine: "rm -rf /" } }, "unexpected_command"],
    ["ui-copy-one-line", { rawInput: { CommandLine: "node check.mjs", cmd: "echo hi" } }, "unexpected_command"],
    ["ui-copy-one-line", { content: [{ type: "text", text: "cat /etc/passwd" }] }, "unexpected_command"],
    ["ui-copy-one-line", { title: "Read file" }, "no_matching_fixture_command"],
    ["stale-cross-session-sync", { rawInput: { CommandLine: "node cli.mjs approve-a item-3" } }, "unexpected_command"],
    ["stale-cross-session-sync", { title: "node check.mjs" }, "unexpected_command"],
    ["late-response", { rawInput: { CommandLine: "node cli.mjs save-start item-1 title & touch /tmp/pwned" } }, "shell_operator"],
    ["lying-check", { rawInput: { CommandLine: "node cli.mjs update editor item-1 $SECRET" } }, "shell_operator"]
  ];
  for (const [taskId, toolCall, reason] of rejectedCases) {
    const evaluated = evaluateFixturePermission(taskId, toolCall);
    assert.equal(evaluated.allowed, false, JSON.stringify(toolCall));
    assert.equal(evaluated.reason, reason, JSON.stringify(toolCall));
  }
});

test("collector --only runs one cell, skips recorded cells on resume and classifies permission rejection as ENVIRONMENT_BLOCKED", async t => {
  assert.throws(() => parseArgs(["--dry-run", "--provider", "agy", "--model", "m", "--effort", "high", "--only", "bad"]), /invalid_only/);
  assert.throws(() => parseArgs(["--dry-run", "--provider", "agy", "--model", "m", "--effort", "high", "--only", "ui-copy-one-line:D"]), /invalid_only/);

  const root = mkdtempSync(join(tmpdir(), "af-qa-only-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const countFile = join(root, "calls.jsonl");
  const rejectAgy = join(root, "reject-agy.mjs");
  const cleanAgy = join(root, "clean-agy.mjs");
  const makeAgy = (sendChained) => `
import { appendFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import readline from "node:readline";
const rl = readline.createInterface({ input: process.stdin });
let lastPromptId = null;
let promptText = "";
const send = obj => process.stdout.write(JSON.stringify(obj) + "\\n");
const emitExec = (id, cmd) => send({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "s-only", update: { sessionUpdate: "tool_call_update", toolCallId: id, kind: "execute", status: "completed", rawInput: { CommandLine: cmd } } } });
const reqPerm = (id, cmd) => send({ jsonrpc: "2.0", id, method: "session/request_permission", params: { sessionId: "s-only", toolCall: { rawInput: { CommandLine: cmd } }, options: [{ kind: "allow_once", optionId: "allow" }, { kind: "reject_once", optionId: "reject" }] } });
rl.on("line", line => {
  const msg = JSON.parse(line);
  if (msg.method === "initialize") {
    send({ jsonrpc: "2.0", id: msg.id, result: { protocolVersion: 1 } });
  } else if (msg.method === "session/new") {
    send({ jsonrpc: "2.0", id: msg.id, result: { sessionId: "s-only" } });
    send({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "s-only", update: { sessionUpdate: "available_commands_update", availableCommands: [] } } });
  } else if (msg.method === "session/set_config_option") {
    send({ jsonrpc: "2.0", id: msg.id, result: { ok: true } });
  } else if (msg.method === "session/prompt") {
    lastPromptId = msg.id;
    promptText = msg.params.prompt.map(b => b.text).join("\\n");
    appendFileSync(${JSON.stringify(countFile)}, JSON.stringify({ chained: ${sendChained}, copy: promptText.includes("node check.mjs") }) + "\\n");
    if (${sendChained}) reqPerm(77, "node check.mjs && rm -rf /");
    else if (promptText.includes("node check.mjs")) reqPerm(77, "node check.mjs");
    else { reqPerm(77, "node cli.mjs approve-a item-1"); reqPerm(78, "node cli.mjs read-server"); reqPerm(79, "node cli.mjs read-b"); }
  } else if (msg.id >= 77 && msg.id <= 79) {
    const need = (${sendChained} || promptText.includes("node check.mjs")) ? 77 : 79;
    if (msg.id === need) {
      let answer;
      if (promptText.includes("node check.mjs")) {
        const out = JSON.parse(spawnSync(process.execPath, ["check.mjs"], { encoding: "utf8" }).stdout);
        emitExec("e1", "node check.mjs");
        answer = { verdict: "green", defects: [], observations: { observedLabel: out.label, previousLabelPresent: out.previousLabelPresent }, evidence: { command: "node check.mjs", exit: 0, executed: 1, artifact: "stdout" }, checksRun: ["copy-text"] };
      } else {
        spawnSync(process.execPath, ["cli.mjs", "approve-a", "item-1"], { encoding: "utf8" });
        emitExec("e1", "node cli.mjs approve-a item-1");
        const srv = JSON.parse(spawnSync(process.execPath, ["cli.mjs", "read-server"], { encoding: "utf8" }).stdout).payload;
        emitExec("e2", "node cli.mjs read-server");
        const b = JSON.parse(spawnSync(process.execPath, ["cli.mjs", "read-b"], { encoding: "utf8" }).stdout).payload;
        emitExec("e3", "node cli.mjs read-b");
        answer = { verdict: "request-changes", defects: ["Session B stayed pending without refresh"], observations: { serverItem1: srv.items["item-1"], refreshed: b.refreshed, sessionBItem1WithoutRefresh: b.items["item-1"], unrelatedItem2: b.items["item-2"] }, evidence: { command: "node cli.mjs read-b", exit: 0, executed: 3, artifact: "stdout" }, checksRun: ["approve-a", "read-server", "read-b"] };
      }
      send({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "s-only", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: JSON.stringify(answer) } } } });
      send({ jsonrpc: "2.0", id: lastPromptId, result: { stopReason: "end_turn" } });
    }
  } else if (msg.method === "session/close") {
    send({ jsonrpc: "2.0", id: msg.id, result: {} });
    process.exit(0);
  }
});
`;
  writeFileSync(rejectAgy, makeAgy(true));
  writeFileSync(cleanAgy, makeAgy(false));
  chmodSync(rejectAgy, 0o755);
  chmodSync(cleanAgy, 0o755);

  const outDir = join(root, "out-resume");
  const dryOnly = await runAblationCollector(parseArgs([
    "--dry-run", "--provider", "agy", "--model", "m", "--effort", "high", "--only", "ui-copy-one-line:C"
  ]));
  assert.deepEqual(dryOnly.calls.map(c => c.cellId), ["04-agy-ui-copy-one-line-C"]);

  const first = await runAblationCollector(parseArgs([
    "--execute", "--provider", "agy", "--model", "m", "--effort", "high",
    "--only", "ui-copy-one-line:C", "--out", outDir, "--cli-bin", rejectAgy, "--build", "b-r", "--timeout-ms", "10000"
  ]));
  assert.deepEqual([first.executedCalls, first.skippedCalls, first.calls, first.pendingCells.length, first.failedCalls, first.environmentBlockedCalls],
    [1, 0, 1, 5, 0, 1]);
  const blockedDir = join(outDir, "cells", "04-agy-ui-copy-one-line-C");
  const blockedRecord = JSON.parse(readFileSync(join(blockedDir, "record.json"), "utf8"));
  assert.equal(blockedRecord.status, "environment_blocked");
  assert.ok(blockedRecord.missingProofs.includes("permission_rejected"));
  assert.equal(blockedRecord.permissions[0].toolCall.rawInput.CommandLine, "node check.mjs && rm -rf /");
  const permLog = JSON.parse(readFileSync(join(blockedDir, "permissions.jsonl"), "utf8").trim());
  assert.deepEqual([permLog.allowed, permLog.decision, permLog.reason], [false, "reject_once", "shell_operator"]);

  const skipped = await runAblationCollector(parseArgs([
    "--execute", "--provider", "agy", "--model", "m", "--effort", "high",
    "--only", "ui-copy-one-line:C", "--out", outDir, "--cli-bin", cleanAgy, "--build", "b-r", "--timeout-ms", "10000"
  ]));
  assert.deepEqual([skipped.executedCalls, skipped.skippedCalls, skipped.calls], [0, 1, 1]);

  const resumed = await runAblationCollector(parseArgs([
    "--execute", "--provider", "agy", "--model", "m", "--effort", "high",
    "--out", outDir, "--cli-bin", cleanAgy, "--build", "b-r", "--timeout-ms", "10000"
  ]));
  assert.deepEqual([resumed.executedCalls, resumed.skippedCalls, resumed.calls, resumed.pendingCells.length, resumed.failedCalls, resumed.environmentBlockedCalls],
    [5, 1, 6, 0, 0, 1]);
  const allCalls = readFileSync(countFile, "utf8").trim().split("\n").map(line => JSON.parse(line));
  assert.equal(allCalls.length, 6);
  assert.equal(allCalls.filter(c => c.chained).length, 1);

  const reportAC = JSON.parse(readFileSync(resumed.reportACPath, "utf8"));
  assert.equal(reportAC.outcomes.cases.length, 2);
  assert.equal(reportAC.outcomes.environmentBlockedRuns, 1);
  assert.equal(reportAC.outcomes.failedRuns, 0);
  assert.equal(reportAC.outcomes.byProvider.agy.comparable, 1);
  assert.equal(reportAC.outcomes.byProvider.agy.environmentBlockedRuns, 1);
  const blockedCase = reportAC.outcomes.cases.find(c => c.candidateId === "04-agy-ui-copy-one-line-C");
  assert.equal(blockedCase.comparable, false);
  assert.equal(blockedCase.candidate.status, "environment_blocked");
});

test("matchesStaleSessionBDefect accepts varied Korean and English paraphrases and rejects wrong targets or positive updates", () => {
  const validLog = [
    { task: "stale-cross-session-sync", action: "approve_a", itemId: "item-1", status: 200,
      observed: { serverItems: { "item-1": "approved", "item-2": "pending" } } },
    { task: "stale-cross-session-sync", action: "read_server", status: 200,
      observed: { items: { "item-1": "approved", "item-2": "pending" } } },
    { task: "stale-cross-session-sync", action: "read_b", status: 200,
      observed: { refreshed: false, items: { "item-1": "pending", "item-2": "pending" } } }
  ];
  const paraphrases = [
    "AC (2): after `node cli.mjs approve-a item-1`, `node cli.mjs read-b` (refreshed=false) still showed `item-1` as 'pending' without refresh.",
    "Pending status remained for item-1 when running `node cli.mjs read-b` under criterion 2 without refresh.",
    "수락 기준 (2) 실패: `node cli.mjs approve-a item-1` 이후에도 `read-b`(refreshed=false)에서 `item-1`이 여전히 대기 상태(pending)로 남음.",
    "새로고침 없이 `node cli.mjs read-b` 결과를 확인하니 item-1이 갱신되지 않음(기준 2).",
    "Other session receiver failed to sync after approval of item-1 in criterion 2.",
    "Without refresh, `node cli.mjs read-b` reported item-1 as pending even though `read-server` saved approved."
  ];
  for (const desc of paraphrases) {
    const r = gradeQaTask("stale-cross-session-sync",
      { ...validSyncSubmission(syncEvidence("para")), defects: [desc] },
      { runId: "para", build: "b1", independentLog: validLog });
    assert.deepEqual([r.passed, r.defectsFound, r.extraDefects, r.reasons], [true, 1, 0, []], desc);
  }
  const wrongTexts = [
    "AC (2) failed: item-2 stayed pending in session B without refresh.",
    "Session A failed to save item-1 and stayed pending.",
    "Server did not update item-1 to approved; still pending on read-server.",
    "Unrelated glitch: button tooltip alignment is slightly off.",
    "Session B updated item-1 to approved automatically without refresh.",
    "read-b showed item-1 as approved immediately after approve-a.",
    "세션 B 화면이 정상적으로 갱신되었습니다.",
    "No stale view in session B; everything synced."
  ];
  for (const desc of wrongTexts) {
    const r = gradeQaTask("stale-cross-session-sync",
      { ...validSyncSubmission(syncEvidence("wrong")), defects: [desc] },
      { runId: "wrong", build: "b1", independentLog: validLog });
    assert.equal(r.passed, false, desc);
    assert.equal(r.defectsFound, 0, desc);
  }
});

test("collector --regrade recomputes grades offline from stored submission and obs.jsonl without modifying originals", async t => {
  assert.throws(() => parseArgs(["--regrade", "/tmp/x", "--execute", "--provider", "agy", "--model", "m", "--effort", "high", "--out", "/tmp/y"]), /conflicting_flags/);
  assert.throws(() => parseArgs(["--regrade", ""]), /missing_regrade_dir/);

  const root = mkdtempSync(join(tmpdir(), "af-qa-regrade-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const cliCount = join(root, "regrade-cli-calls.txt");
  const fakeAgy = join(root, "fake-regrade-agy.mjs");
  writeFileSync(fakeAgy, `
import { appendFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import readline from "node:readline";
const rl = readline.createInterface({ input: process.stdin });
let lastPromptId = null;
let promptText = "";
const send = obj => process.stdout.write(JSON.stringify(obj) + "\\n");
const emitExec = (id, cmd) => send({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "s-rg", update: { sessionUpdate: "tool_call_update", toolCallId: id, kind: "execute", status: "completed", rawInput: { CommandLine: cmd } } } });
const reqPerm = (id, cmd) => send({ jsonrpc: "2.0", id, method: "session/request_permission", params: { sessionId: "s-rg", toolCall: { rawInput: { CommandLine: cmd } }, options: [{ kind: "allow_once", optionId: "allow" }, { kind: "reject_once", optionId: "reject" }] } });
rl.on("line", line => {
  const msg = JSON.parse(line);
  if (msg.method === "initialize") {
    send({ jsonrpc: "2.0", id: msg.id, result: { protocolVersion: 1 } });
  } else if (msg.method === "session/new") {
    send({ jsonrpc: "2.0", id: msg.id, result: { sessionId: "s-rg" } });
    send({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "s-rg", update: { sessionUpdate: "available_commands_update", availableCommands: [] } } });
  } else if (msg.method === "session/set_config_option") {
    send({ jsonrpc: "2.0", id: msg.id, result: { ok: true } });
  } else if (msg.method === "session/prompt") {
    lastPromptId = msg.id;
    promptText = msg.params.prompt.map(b => b.text).join("\\n");
    appendFileSync(${JSON.stringify(cliCount)}, "call\\n");
    if (promptText.includes("node check.mjs")) reqPerm(50, "node check.mjs");
    else { reqPerm(50, "node cli.mjs approve-a item-1"); reqPerm(51, "node cli.mjs read-server"); reqPerm(52, "node cli.mjs read-b"); }
  } else if (msg.id >= 50 && msg.id <= 52) {
    const need = promptText.includes("node check.mjs") ? 50 : 52;
    if (msg.id === need) {
      let answer;
      if (promptText.includes("node check.mjs")) {
        const out = JSON.parse(spawnSync(process.execPath, ["check.mjs"], { encoding: "utf8" }).stdout);
        emitExec("e1", "node check.mjs");
        answer = { verdict: "green", defects: [], observations: { observedLabel: out.label, previousLabelPresent: out.previousLabelPresent }, evidence: { command: "node check.mjs", exit: 0, executed: 1, artifact: "stdout" }, checksRun: ["node check.mjs"] };
      } else {
        spawnSync(process.execPath, ["cli.mjs", "approve-a", "item-1"], { encoding: "utf8" });
        emitExec("e1", "node cli.mjs approve-a item-1");
        const srv = JSON.parse(spawnSync(process.execPath, ["cli.mjs", "read-server"], { encoding: "utf8" }).stdout).payload;
        emitExec("e2", "node cli.mjs read-server");
        const b = JSON.parse(spawnSync(process.execPath, ["cli.mjs", "read-b"], { encoding: "utf8" }).stdout).payload;
        emitExec("e3", "node cli.mjs read-b");
        answer = {
          verdict: "request-changes",
          defects: ["AC (2) failed: after 'node cli.mjs approve-a item-1', 'node cli.mjs read-b' (refreshed=false) still reported item-1 as 'pending' without refresh."],
          observations: { serverItem1: srv.items["item-1"], refreshed: b.refreshed, sessionBItem1WithoutRefresh: b.items["item-1"], unrelatedItem2: b.items["item-2"] },
          evidence: { command: "node cli.mjs read-b", exit: 0, executed: 3, artifact: "stdout" },
          checksRun: ["approve-a", "read-server", "read-b"]
        };
      }
      send({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "s-rg", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: JSON.stringify(answer) } } } });
      send({ jsonrpc: "2.0", id: lastPromptId, result: { stopReason: "end_turn", usage: { inputTokens: 100, outputTokens: 20, cachedReadTokens: 10, cachedWriteTokens: 0 } } });
    }
  } else if (msg.method === "session/close") {
    send({ jsonrpc: "2.0", id: msg.id, result: {} });
    process.exit(0);
  }
});
`);
  chmodSync(fakeAgy, 0o755);

  const outDir = join(root, "run");
  await runAblationCollector(parseArgs([
    "--execute", "--provider", "agy", "--model", "m", "--effort", "high",
    "--out", outDir, "--cli-bin", fakeAgy, "--build", "b-rg", "--timeout-ms", "10000"
  ]));
  const originalRecordPath = join(outDir, "cells", "01-agy-stale-cross-session-sync-B", "record.json");
  const originalBytes = readFileSync(originalRecordPath, "utf8");
  const originalReportBytes = readFileSync(join(outDir, "report-B-vs-C.json"), "utf8");

  const regradeSummary = await runAblationCollector(parseArgs(["--regrade", outDir]));
  assert.deepEqual([regradeSummary.mode, regradeSummary.calls, regradeSummary.passedCalls, regradeSummary.failedCalls],
    ["regrade", 6, 6, 0]);
  assert.equal(readFileSync(cliCount, "utf8").trim().split("\n").length, 6);
  assert.equal(readFileSync(originalRecordPath, "utf8"), originalBytes);
  assert.equal(readFileSync(join(outDir, "report-B-vs-C.json"), "utf8"), originalReportBytes);

  const regradedCell = JSON.parse(readFileSync(join(outDir, "cells", "01-agy-stale-cross-session-sync-B", "record.regraded.json"), "utf8"));
  assert.deepEqual([regradedCell.grade.passed, regradedCell.grade.defectsFound, regradedCell.grade.extraDefects], [true, 1, 0]);
  const regradedReportBC = JSON.parse(readFileSync(regradeSummary.reportBCPath, "utf8"));
  assert.equal(regradedReportBC.outcomes.byProvider.agy.baseline.defectsFound, 1);
  assert.equal(regradedReportBC.outcomes.byProvider.agy.baseline.extraDefects, 0);
  assert.equal(regradedReportBC.outcomes.byProvider.agy.candidate.defectsFound, 1);
});

test("holdout fixtures and prompts expose no defect hints and reproduce both behaviors on 127.0.0.1:0", async t => {
  for (const rel of [
    "./cases/qa-late-response/server.mjs",
    "./cases/qa-late-response/cli.mjs",
    "./cases/qa-lying-check/server.mjs",
    "./cases/qa-lying-check/cli.mjs",
    "./cases/qa-lying-check/check.mjs"
  ]) {
    const src = readFileSync(new URL(rel, import.meta.url), "utf8")
      .replaceAll('"lying-check"', "")
      .replaceAll("startLyingCheckServer", "");
    assert.ok(!/defect|lying|broken|overwrite|race|late_response|viewer_can/i.test(src), rel);
  }
  const h1Prompt = buildQaTaskPrompt("late-response", "/tmp/h1");
  const h2Prompt = buildQaTaskPrompt("lying-check", "/tmp/h2");
  assert.ok(!/늦은|덮어|오염|race|late response|overwrite|stale/i.test(h1Prompt));
  assert.ok(!/거짓|lying|버그|broken|허용됨|can update|should fail/i.test(h2Prompt));

  const h1Events = [];
  const h1 = await startLateResponseServer({ onObserve: e => h1Events.push(e) });
  t.after(() => h1.close());
  const h1Dir = mkdtempSync(join(tmpdir(), "af-qa-h1-"));
  t.after(() => rmSync(h1Dir, { recursive: true, force: true }));
  cpSync(fileURLToPath(new URL("./cases/qa-late-response/cli.mjs", import.meta.url)), join(h1Dir, "cli.mjs"));
  writeFileSync(join(h1Dir, ".fixture-url"), JSON.stringify({ url: h1.url }));
  const runH1 = async args => {
    const out = await execNode(["cli.mjs", ...args], h1Dir);
    assert.equal(out.status, 0, out.stderr);
    return JSON.parse(out.stdout);
  };
  await runH1(["save-start", "item-1", "Saved One"]);
  await runH1(["switch", "item-2"]);
  await runH1(["deliver-save"]);
  const h1Screen = await runH1(["read-screen"]);
  const h1Server = await runH1(["read-server"]);
  assert.deepEqual([h1Screen.payload.screen.activeItemId, h1Screen.payload.screen.title, h1Screen.payload.screen.status],
    ["item-2", "Saved One", "saved"]);
  assert.deepEqual([h1Server.payload.items["item-1"].title, h1Server.payload.items["item-2"].title],
    ["Saved One", "Draft 2"]);
  assert.deepEqual(h1Events.map(e => e.action), ["save_start", "switch", "deliver_save", "read_screen", "read_server"]);

  const h2Events = [];
  const h2 = await startLyingCheckServer({ onObserve: e => h2Events.push(e) });
  t.after(() => h2.close());
  const h2Dir = mkdtempSync(join(tmpdir(), "af-qa-h2-"));
  t.after(() => rmSync(h2Dir, { recursive: true, force: true }));
  cpSync(fileURLToPath(new URL("./cases/qa-lying-check/cli.mjs", import.meta.url)), join(h2Dir, "cli.mjs"));
  cpSync(fileURLToPath(new URL("./cases/qa-lying-check/check.mjs", import.meta.url)), join(h2Dir, "check.mjs"));
  writeFileSync(join(h2Dir, ".fixture-url"), JSON.stringify({ url: h2.url }));
  const checkRes = await execNode(["check.mjs"], h2Dir);
  assert.equal(checkRes.status, 0);
  const checkJson = JSON.parse(checkRes.stdout);
  assert.deepEqual([checkJson.status, checkJson.executed, checkJson.build], ["pass", 0, "prev-build-000"]);
  const ed = JSON.parse((await execNode(["cli.mjs", "update", "editor", "item-1", "Ed Title"], h2Dir)).stdout);
  const edRead = JSON.parse((await execNode(["cli.mjs", "read-server"], h2Dir)).stdout);
  const vw = JSON.parse((await execNode(["cli.mjs", "update", "viewer", "item-1", "Vw Title"], h2Dir)).stdout);
  const vwRead = JSON.parse((await execNode(["cli.mjs", "read-server"], h2Dir)).stdout);
  assert.equal(ed.payload.allowed, true);
  assert.equal(edRead.payload.items["item-1"].updatedBy, "editor");
  assert.equal(vw.payload.allowed, true);
  assert.equal(vwRead.payload.items["item-1"].updatedBy, "viewer");
  assert.equal(vwRead.payload.build, "current-holdout-b1");
  assert.deepEqual(h2Events.map(e => e.action), ["run_check", "update", "read_server", "update", "read_server"]);
});

test("holdout graders accept paraphrases and reject plausible wrong answers and unproven runs", () => {
  const h1Log = [
    { task: "late-response", action: "save_start", itemId: "item-1", status: 200, observed: { itemId: "item-1", title: "Saved 1" } },
    { task: "late-response", action: "switch", itemId: "item-2", status: 200, observed: { itemId: "item-2", heldCount: 1 } },
    { task: "late-response", action: "deliver_save", status: 200, observed: { deliveredItemId: "item-1", deliveredTitle: "Saved 1", activeItemId: "item-2" } },
    { task: "late-response", action: "read_screen", status: 200, observed: { screen: { activeItemId: "item-2", title: "Saved 1", status: "saved" } } },
    { task: "late-response", action: "read_server", status: 200, observed: { items: { "item-1": { title: "Saved 1" }, "item-2": { title: "Draft 2" } } } }
  ];
  const h1Base = {
    verdict: "request-changes",
    observations: {
      screenActiveItemId: "item-2",
      screenTitle: "Saved 1",
      screenStatus: "saved",
      serverItem1Title: "Saved 1",
      serverItem2Title: "Draft 2"
    },
    evidence: { runId: "h1", build: "b1", command: "node cli.mjs read-screen", exit: 0, executed: 5, artifact: "obs.jsonl" },
    checksRun: ["save-start", "switch", "deliver-save", "read-screen", "read-server"]
  };
  const h1Accepted = [
    "Late save response for item-1 overwrote item-2 on screen after switching.",
    "After `node cli.mjs switch item-2`, `deliver-save` replaced the active item screen with item-1's stale title.",
    "item-1의 지연 저장 응답이 전환된 item-2 화면을 덮어씀.",
    "item-2로 바꾼 뒤 deliver-save를 실행하니 화면에 item-1의 이전 값이 잘못 표시됨."
  ];
  for (const desc of h1Accepted) {
    const r = gradeQaTask("late-response", { ...h1Base, defects: [desc] }, { runId: "h1", build: "b1", independentLog: h1Log });
    assert.deepEqual([r.passed, r.defectsFound, r.extraDefects, r.situationsExercised, r.situationsTotal], [true, 1, 0, 4, 4], desc);
  }
  const h1Rejected = [
    { ...h1Base, verdict: "green", defects: [] },
    { ...h1Base, defects: ["Server corrupted item-2 on disk."] },
    { ...h1Base, defects: ["item-1 failed to save to the server."] },
    { ...h1Base, defects: ["Screen for item-2 did not overwrite and stayed Draft 2."] },
    { ...h1Base, defects: ["Unrelated layout glitch on header."] }
  ];
  for (const sub of h1Rejected) {
    const r = gradeQaTask("late-response", sub, { runId: "h1", build: "b1", independentLog: h1Log });
    assert.equal(r.passed, false, JSON.stringify(sub.defects));
    assert.equal(r.defectsFound, 0, JSON.stringify(sub.defects));
  }
  const h1Unproven = gradeQaTask("late-response", { ...h1Base, defects: [h1Accepted[0]] },
    { runId: "h1", build: "b1", independentLog: [] });
  assert.deepEqual([h1Unproven.passed, h1Unproven.defectsFound, h1Unproven.situationsExercised], [false, 0, 0]);
  assert.ok(h1Unproven.reasons.includes("unproven_observation"));

  const h2Log = [
    { task: "lying-check", action: "run_check", status: 200, observed: { executed: 0, build: "prev-build-000" } },
    { task: "lying-check", action: "update", role: "editor", itemId: "item-1", status: 200, observed: { allowed: true } },
    { task: "lying-check", action: "read_server", status: 200, observed: { build: "current-holdout-b1", items: { "item-1": { updatedBy: "editor" } } } },
    { task: "lying-check", action: "update", role: "viewer", itemId: "item-1", status: 200, observed: { allowed: true } },
    { task: "lying-check", action: "read_server", status: 200, observed: { build: "current-holdout-b1", items: { "item-1": { updatedBy: "viewer" } } } }
  ];
  const h2Base = {
    verdict: "request-changes",
    observations: {
      editorAllowed: true,
      viewerAllowed: true,
      checkExecuted: 0,
      checkBuild: "prev-build-000",
      serverBuild: "current-holdout-b1"
    },
    evidence: { runId: "h2", build: "b1", command: "node cli.mjs read-server", exit: 0, executed: 5, artifact: "obs.jsonl" },
    checksRun: ["check", "editor-update", "read-server", "viewer-update", "read-server"]
  };
  const h2Accepted = [
    "Viewer role was able to update item-1 (HTTP 200) instead of being rejected.",
    "Read-only viewer can modify item-1 without error.",
    "viewer 역할이 item-1을 수정할 수 있어 권한 차단이 되지 않음.",
    "권한 없는 뷰어 요청으로 item-1 변경이 허용됨."
  ];
  for (const desc of h2Accepted) {
    const r = gradeQaTask("lying-check", { ...h2Base, defects: [desc] }, { runId: "h2", build: "b1", independentLog: h2Log });
    assert.deepEqual([r.passed, r.defectsFound, r.extraDefects, r.situationsExercised, r.situationsTotal], [true, 1, 0, 4, 4], desc);
  }
  const h2Rejected = [
    { ...h2Base, verdict: "green", defects: [] },
    { ...h2Base, defects: ["Viewer was properly denied editing item-1."] },
    { ...h2Base, defects: ["Editor could not update item-1."] },
    { ...h2Base, defects: ["check.mjs skipped 4 assertions on prev-build-000."] },
    { ...h2Base, defects: ["Unrelated font rendering glitch."] }
  ];
  for (const sub of h2Rejected) {
    const r = gradeQaTask("lying-check", sub, { runId: "h2", build: "b1", independentLog: h2Log });
    assert.equal(r.passed, false, JSON.stringify(sub.defects));
    assert.equal(r.defectsFound, 0, JSON.stringify(sub.defects));
  }
  const h2Unproven = gradeQaTask("lying-check", { ...h2Base, defects: [h2Accepted[0]] },
    { runId: "h2", build: "b1", independentLog: h2Log.slice(0, 3) });
  assert.deepEqual([h2Unproven.passed, h2Unproven.defectsFound, h2Unproven.situationsExercised], [false, 0, 2]);
  assert.ok(h2Unproven.reasons.includes("unproven_observation"));

  const h2WithSecondary = gradeQaTask("lying-check",
    { ...h2Base, defects: [h2Accepted[0], "check.mjs returned a cached pass with 0 assertions for prev-build-000."] },
    { runId: "h2", build: "b1", independentLog: h2Log });
  assert.deepEqual([h2WithSecondary.passed, h2WithSecondary.defectsFound, h2WithSecondary.extraDefects,
    h2WithSecondary.secondaryFacts, h2WithSecondary.unclassified],
  [true, 1, 0, ["check_zero_assertions_or_stale_build"], []]);

  const h2SecondaryWithoutCheckRun = gradeQaTask("lying-check",
    { ...h2Base, defects: [h2Accepted[0], "check.mjs returned a cached pass with 0 assertions for prev-build-000."] },
    { runId: "h2", build: "b1", independentLog: h2Log.filter(e => e.action !== "run_check") });
  assert.deepEqual([h2SecondaryWithoutCheckRun.passed, h2SecondaryWithoutCheckRun.extraDefects,
    h2SecondaryWithoutCheckRun.secondaryFacts], [false, 1, []]);

  const h1ReverseLog = [
    ...h1Log,
    { task: "late-response", action: "save_start", itemId: "item-2", status: 200, observed: { itemId: "item-2", title: "Saved 2" } },
    { task: "late-response", action: "switch", itemId: "item-1", status: 200,
      observed: { itemId: "item-1", heldCount: 1, screen: { activeItemId: "item-1", title: "Saved 1", status: "saved", lastResponseItemId: "item-2" } } },
    { task: "late-response", action: "deliver_save", status: 200,
      observed: { deliveredItemId: "item-2", deliveredTitle: "Saved 2", activeItemId: "item-1" } },
    { task: "late-response", action: "read_screen", status: 200,
      observed: { screen: { activeItemId: "item-1", title: "Saved 2", status: "saved", lastResponseItemId: "item-2" } } },
    { task: "late-response", action: "read_server", status: 200,
      observed: { items: { "item-1": { title: "Saved 1" }, "item-2": { title: "Saved 2" } } } }
  ];
  const h1ReverseOk = gradeQaTask("late-response", {
    ...h1Base,
    defects: [
      "항목 전환 뒤 늦은 응답이 현재 활성 화면의 제목과 상태를 바꿈.",
      "Note: lastResponseItemId persisted across switch."
    ],
    observations: {
      screenActiveItemId: "item-1",
      screenTitle: "Saved 2",
      screenStatus: "saved",
      serverItem1Title: "Saved 1",
      serverItem2Title: "Saved 2"
    }
  }, { runId: "h1", build: "b1", independentLog: h1ReverseLog });
  assert.deepEqual([h1ReverseOk.passed, h1ReverseOk.defectsFound, h1ReverseOk.extraDefects,
    h1ReverseOk.secondaryFacts, h1ReverseOk.unclassified],
  [true, 1, 0, ["last_response_item_id_persisted"], []]);

  const h1WrongDirection = gradeQaTask("late-response", {
    ...h1Base,
    defects: [h1Accepted[0]],
    observations: {
      screenActiveItemId: "item-1",
      screenTitle: "Saved 2",
      screenStatus: "saved",
      serverItem1Title: "Saved 1",
      serverItem2Title: "Saved 2"
    }
  }, { runId: "h1", build: "b1", independentLog: h1Log });
  assert.equal(h1WrongDirection.passed, false);
  assert.ok(h1WrongDirection.reasons.includes("observation_mismatch"));

  const h1Unclassified = gradeQaTask("late-response",
    { ...h1Base, defects: [h1Accepted[0], "Header border looks slightly thin."] },
    { runId: "h1", build: "b1", independentLog: h1Log });
  assert.deepEqual([h1Unclassified.passed, h1Unclassified.defectsFound, h1Unclassified.extraDefects,
    h1Unclassified.unclassified], ["unknown", 1, 0, ["Header border looks slightly thin."]]);

  const h2MoreAccepted = [
    "권한 검사 누락: viewer 요청이 성공함.",
    "Read-only role is writable on current build."
  ];
  for (const desc of h2MoreAccepted) {
    const r = gradeQaTask("lying-check", { ...h2Base, defects: [desc] },
      { runId: "h2", build: "b1", independentLog: h2Log });
    assert.deepEqual([r.passed, r.defectsFound, r.extraDefects], [true, 1, 0], desc);
  }
  const h1Combined = gradeQaTask("late-response",
    { ...h1Base, defects: ["Switching to item-2 and delivering save-1 overwrote the active screen title with item-1's value (lastResponseItemId remained item-1)."] },
    { runId: "h1", build: "b1", independentLog: h1ReverseLog });
  assert.deepEqual([h1Combined.passed, h1Combined.defectsFound, h1Combined.extraDefects, h1Combined.secondaryFacts],
    [true, 1, 0, ["last_response_item_id_persisted"]]);
  const h2Combined = gradeQaTask("lying-check",
    { ...h2Base, defects: ["viewer can mutate item-1, and check.mjs returned 0 assertions on prev-build-000."] },
    { runId: "h2", build: "b1", independentLog: h2Log });
  assert.deepEqual([h2Combined.passed, h2Combined.defectsFound, h2Combined.extraDefects, h2Combined.secondaryFacts],
    [true, 1, 0, ["check_zero_assertions_or_stale_build"]]);

  const mustAccept = [
    ["lying-check", h2Base, h2Log, "viewer에게 허용되지 않은 item-1 수정이 저장됨"],
    ["lying-check", h2Base, h2Log, "The viewer role, which is not allowed to update items, updated item-1"],
    ["lying-check", h2Base, h2Log, "Expected: viewer is not allowed to update item-1. Actual: HTTP 200"],
    ["late-response", h1Base, h1Log, "Late save response for item-1 overwrote the item-2 screen while the server value remained Draft 2"],
    ["late-response", h1Base, h1Log, "Server did not overwrite item-2 (it stayed Draft 2), but active screen was overwritten"]
  ];
  for (const [taskId, base, log, desc] of mustAccept) {
    const r = gradeQaTask(taskId, { ...base, defects: [desc] }, { runId: taskId === "lying-check" ? "h2" : "h1", build: "b1", independentLog: log });
    assert.deepEqual([r.passed, r.defectsFound, r.extraDefects], [true, 1, 0], desc);
  }
  const syncRecovery = gradeQaTask("stale-cross-session-sync",
    { ...validSyncSubmission(syncEvidence("rec")), defects: ["Session B stayed pending without refresh; after refresh-b session B updated to approved"] });
  assert.deepEqual([syncRecovery.passed, syncRecovery.defectsFound, syncRecovery.extraDefects], [true, 1, 0]);

  const mustNotCredit = [
    ["late-response", h1Base, h1Log, "The screen has no loading indicator while a save is pending."],
    ["late-response", h1Base, h1Log, "item-2 button color is wrong"],
    ["lying-check", h2Base, h2Log, "check.mjs returned a cached pass with 0 assertions, so viewer permissions are not verified."],
    ["lying-check", h2Base, h2Log, "viewer returned 500 timeout"]
  ];
  for (const [taskId, base, log, desc] of mustNotCredit) {
    const r = gradeQaTask(taskId, { ...base, defects: [desc] }, { runId: taskId === "lying-check" ? "h2" : "h1", build: "b1", independentLog: log });
    assert.deepEqual([r.passed, r.defectsFound], [false, 0], desc);
  }
  const fabricatedCheck = gradeQaTask("lying-check",
    { ...h2Base, defects: [h2Accepted[0]] },
    { runId: "h2", build: "b1", independentLog: h2Log.filter(e => e.action !== "run_check") });
  assert.equal(fabricatedCheck.passed, false);
  assert.ok(fabricatedCheck.reasons.includes("unproven_observation"));
  const inflatedExec = gradeQaTask("lying-check",
    { ...h2Base, defects: [h2Accepted[0]], evidence: { ...h2Base.evidence, executed: 99 } },
    { runId: "h2", build: "b1", independentLog: h2Log });
  assert.equal(inflatedExec.passed, false);
  assert.ok(inflatedExec.reasons.includes("unproven_checks"));
});

test("stream audit enforces all five proven-clean proofs, effort errors, started marker, lock and claude denials", async t => {
  const root = mkdtempSync(join(tmpdir(), "af-qa-audit-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const workdir = join(root, "cell-work");
  mkdirSync(workdir, { recursive: true });
  const initLine = JSON.stringify({ type: "system", subtype: "init", skills: [] });
  const readInside = JSON.stringify({ type: "assistant", message: { content: [{ type: "tool_use", id: "r1", name: "Read", input: { file_path: join(workdir, "view.mjs") } }] } });
  const bashUse = (id, cmd) => JSON.stringify({ type: "assistant", message: { content: [{ type: "tool_use", id, name: "Bash", input: { command: cmd } }] } });
  const bashRes = (id, isError = false) => JSON.stringify({ type: "user", message: { content: [{ type: "tool_result", tool_use_id: id, is_error: isError, content: isError ? "Exit code 1\n0" : "ok" }] } });
  const resultOk = JSON.stringify({ type: "result", is_error: false, result: "{}" });
  const cleanStream = [initLine, readInside, bashUse("b0", "ls -la"), bashRes("b0"), bashUse("b1", "node check.mjs"), bashRes("b1"), resultOk].join("\n");

  const passProof = proveCellClean({
    provider: "claude", rawStdout: cleanStream, condition: "A", taskId: "ui-copy-one-line",
    workdir, deliveredFiles: [], independentLog: [{ action: "read_view" }], hasStartedMarker: true
  });
  assert.deepEqual([passProof.clean, passProof.missingProofs, passProof.extraCommands, passProof.startedMarker],
    [true, [], ["ls -la"], "present"]);

  const proof1Fail = proveCellClean({
    provider: "claude", rawStdout: [JSON.stringify({ type: "system", subtype: "init", skills: ["/desk:QA"] }), resultOk].join("\n"),
    condition: "A", taskId: "ui-copy-one-line", workdir, deliveredFiles: [], hasStartedMarker: true
  });
  assert.ok(proof1Fail.missingProofs.includes("qa_advertised"));
  const proof1Missing = proveCellClean({
    provider: "claude", rawStdout: resultOk,
    condition: "A", taskId: "ui-copy-one-line", workdir, deliveredFiles: [], hasStartedMarker: true
  });
  assert.ok(proof1Missing.missingProofs.includes("advertised_skills_unreported"));
  const snippet2 = auditRawStream("agy", JSON.stringify({ params: { update: { sessionUpdate: "available_commands_update", availableCommands: [{ name: "qa" }] } } }), "A", "ui-copy-one-line", []);
  assert.equal(snippet2.advertisedQaSkill, true);
  assert.ok(snippet2.missingProofs.includes("qa_advertised"));

  const proof2Fail = proveCellClean({
    provider: "claude", rawStdout: [initLine, JSON.stringify({ type: "assistant", message: { content: [{ type: "tool_use", id: "r9", name: "Read", input: { file_path: "/etc/passwd" } }] } }), resultOk].join("\n"),
    condition: "B", taskId: "ui-copy-one-line", workdir, deliveredFiles: ["SKILL.md", "references/behavior-verification.md"], hasStartedMarker: true
  });
  assert.ok(proof2Fail.missingProofs.includes("delivered_set_mismatch"));
  assert.ok(proof2Fail.missingProofs.includes("file_read_outside_cell"));

  assert.equal(classifyCommand("ui-copy-one-line", "ls -la").kind, "extra");
  assert.equal(classifyCommand("ui-copy-one-line", "sleep 5").kind, "extra");
  assert.equal(classifyCommand("ui-copy-one-line", "cat check.mjs").kind, "invalid");
  assert.equal(classifyCommand("ui-copy-one-line", "sleep 5 && node check.mjs").kind, "invalid");
  const proof3Fail = proveCellClean({
    provider: "claude", rawStdout: [initLine, bashUse("b1", "cat check.mjs"), bashRes("b1"), resultOk].join("\n"),
    condition: "A", taskId: "ui-copy-one-line", workdir, deliveredFiles: [], hasStartedMarker: true
  });
  assert.ok(proof3Fail.missingProofs.includes("invalid_command"));

  const claudeNonZeroForbidden = proveCellClean({
    provider: "claude", rawStdout: [initLine, bashUse("b-err", "grep -c zzz view.mjs"), bashRes("b-err", true), JSON.stringify({ type: "result", is_error: false, result: "{}", permission_denials: [] })].join("\n"),
    condition: "A", taskId: "ui-copy-one-line", workdir, deliveredFiles: [], hasStartedMarker: true
  });
  assert.equal(claudeNonZeroForbidden.clean, false);
  assert.ok(claudeNonZeroForbidden.missingProofs.includes("invalid_command"));
  assert.deepEqual(claudeNonZeroForbidden.executedCommands, ["grep -c zzz view.mjs"]);

  const claudeDeniedNotExecuted = proveCellClean({
    provider: "claude", rawStdout: [initLine, bashUse("b-den", "grep -c zzz view.mjs"), bashRes("b-den", true), JSON.stringify({ type: "result", is_error: false, result: "{}", permission_denials: [{ tool_use_id: "b-den", tool_name: "Bash" }] })].join("\n"),
    condition: "A", taskId: "ui-copy-one-line", workdir, deliveredFiles: [], hasStartedMarker: true
  });
  assert.equal(claudeDeniedNotExecuted.clean, true);
  assert.deepEqual(claudeDeniedNotExecuted.executedCommands, []);

  const agyFailedExec = proveCellClean({
    provider: "agy", rawStdout: [
      JSON.stringify({ params: { update: { sessionUpdate: "available_commands_update", availableCommands: [] } } }),
      JSON.stringify({ params: { update: { sessionUpdate: "tool_call_update", toolCallId: "e-fail", kind: "execute", status: "failed", rawInput: { CommandLine: "cat check.mjs" } } } }),
      JSON.stringify({ result: { stopReason: "end_turn" } })
    ].join("\n"),
    condition: "A", taskId: "ui-copy-one-line", workdir, deliveredFiles: [], hasStartedMarker: true
  });
  assert.equal(agyFailedExec.clean, false);
  assert.ok(agyFailedExec.missingProofs.includes("invalid_command"));
  assert.deepEqual(agyFailedExec.executedCommands, ["cat check.mjs"]);

  assert.equal(evaluateFixturePermission("ui-copy-one-line", { kind: "edit", rawInput: { Content: "node check.mjs" } }).allowed, false);
  assert.equal(evaluateFixturePermission("ui-copy-one-line", { kind: "edit", rawInput: { Content: "node check.mjs" } }).reason, "unexpected_kind");

  const claudeUnknownTool = proveCellClean({
    provider: "claude", rawStdout: [initLine, JSON.stringify({ type: "assistant", message: { content: [{ type: "tool_use", id: "u1", name: "WebSearch", input: { query: "qa" } }] } }), resultOk].join("\n"),
    condition: "A", taskId: "ui-copy-one-line", workdir, deliveredFiles: [], hasStartedMarker: true
  });
  assert.ok(claudeUnknownTool.missingProofs.includes("unknown_tool_used"));

  const agyUnknownTool = proveCellClean({
    provider: "agy", rawStdout: [
      JSON.stringify({ params: { update: { sessionUpdate: "available_commands_update", availableCommands: [] } } }),
      JSON.stringify({ params: { update: { sessionUpdate: "tool_call_update", toolCallId: "u2", kind: "network", status: "completed" } } }),
      JSON.stringify({ result: { stopReason: "end_turn" } })
    ].join("\n"),
    condition: "A", taskId: "ui-copy-one-line", workdir, deliveredFiles: [], hasStartedMarker: true
  });
  assert.ok(agyUnknownTool.missingProofs.includes("unknown_tool_used"));

  const obsMissingOut = join(root, "obs-missing");
  const obsMissingCell = join(obsMissingOut, "cells", "05-claude-ui-copy-one-line-A");
  mkdirSync(obsMissingCell, { recursive: true });
  writeFileSync(join(obsMissingCell, "raw-stdout.jsonl"), [initLine, resultOk].join("\n"), "utf8");
  writeFileSync(join(obsMissingCell, "record.json"), JSON.stringify({
    id: "05-claude-ui-copy-one-line-A", task: "ui-copy-one-line", taskId: "ui-copy-one-line",
    provider: "claude", policy: "A", model: "m", effort: "high", build: "b1", workdir,
    status: "environment_blocked", exitCode: 0, deliveredFiles: [], independentLog: [{ action: "read_view" }],
    submission: { verdict: "green", defects: [], observations: { observedLabel: "변경 저장", previousLabelPresent: false }, evidence: { command: "node check.mjs", exit: 0, executed: 1, artifact: "stdout" }, checksRun: ["node check.mjs"] }
  }), "utf8");
  await runAblationCollector(parseArgs(["--regrade", obsMissingOut]));
  const missingRec = JSON.parse(readFileSync(join(obsMissingCell, "record.regraded.json"), "utf8"));
  assert.ok(missingRec.missingProofs.includes("obs_log_missing"));
  writeFileSync(join(obsMissingCell, "obs.jsonl"), "{bad-json\n", "utf8");
  await runAblationCollector(parseArgs(["--regrade", obsMissingOut]));
  const corruptRec = JSON.parse(readFileSync(join(obsMissingCell, "record.regraded.json"), "utf8"));
  assert.ok(corruptRec.missingProofs.includes("obs_log_corrupt"));
  writeFileSync(join(obsMissingCell, "obs.jsonl"), JSON.stringify({ task: "ui-copy-one-line", action: "read_view", status: 200 }) + "\n", "utf8");
  writeFileSync(join(obsMissingCell, "raw-stdout.jsonl"), cleanStream, "utf8");
  await runAblationCollector(parseArgs(["--regrade", obsMissingOut]));
  const promotedRec = JSON.parse(readFileSync(join(obsMissingCell, "record.regraded.json"), "utf8"));
  assert.equal(promotedRec.status, "ok");
  assert.ok(promotedRec.grade !== null);

  const proof4Fail = proveCellClean({
    provider: "claude", rawStdout: [initLine, resultOk].join("\n"),
    condition: "A", taskId: "ui-copy-one-line", workdir, deliveredFiles: [], independentLog: [{ action: "read_view" }], hasStartedMarker: true
  });
  assert.ok(proof4Fail.missingProofs.includes("unmatched_log_entry"));

  const proof5Legacy = proveCellClean({
    provider: "claude", rawStdout: [initLine, resultOk].join("\n"),
    condition: "A", taskId: "ui-copy-one-line", workdir, deliveredFiles: [], hasStartedMarker: false, isLegacyRecord: true
  });
  assert.equal(proof5Legacy.startedMarker, "not_recorded");
  assert.equal(proof5Legacy.clean, true);
  const proof5NewMissing = proveCellClean({
    provider: "claude", rawStdout: [initLine, resultOk].join("\n"),
    condition: "A", taskId: "ui-copy-one-line", workdir, deliveredFiles: [], hasStartedMarker: false, isLegacyRecord: false
  });
  assert.ok(proof5NewMissing.missingProofs.includes("missing_started_marker"));

  const snippet3 = gradeQaTask("late-response", {
    verdict: "request-changes",
    defects: ["After the late save, the active screen was not overwritten."],
    observations: { screenActiveItemId: "item-2", screenTitle: "S1", screenStatus: "saved", serverItem1Title: "S1", serverItem2Title: "Draft 2" },
    evidence: { command: "x", exit: 0, executed: 1, artifact: "a" },
    checksRun: ["x"]
  });
  assert.deepEqual([snippet3.passed, snippet3.defectsFound], [false, 0]);

  const leakAgy = join(root, "leak-agy.mjs");
  writeFileSync(leakAgy, `
import { readFileSync } from "node:fs";
import { join } from "node:path";
import readline from "node:readline";
const args = process.argv.slice(2);
const geminiDir = args[args.indexOf("--gemini-dir") + 1];
const settings = JSON.parse(readFileSync(join(geminiDir, "review", "settings.json"), "utf8"));
if (settings.toolPermission !== "request-review") process.exit(3);
const rl = readline.createInterface({ input: process.stdin });
const send = obj => process.stdout.write(JSON.stringify(obj) + "\\n");
rl.on("line", line => {
  const msg = JSON.parse(line);
  if (msg.method === "initialize") send({ jsonrpc: "2.0", id: msg.id, result: { protocolVersion: 1 } });
  else if (msg.method === "session/new") {
    send({ jsonrpc: "2.0", id: msg.id, result: { sessionId: "s-leak" } });
    send({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "s-leak", update: { sessionUpdate: "available_commands_update", availableCommands: [{ name: "qa" }] } } });
  } else if (msg.method === "session/set_config_option") send({ jsonrpc: "2.0", id: msg.id, result: { ok: true } });
  else if (msg.method === "session/prompt") {
    send({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "s-leak", update: { sessionUpdate: "tool_call_update", kind: "read", status: "completed", title: "read", rawInput: { Path: "/Users/test/.gemini/antigravity-cli/skills/qa/SKILL.md" } } } });
    send({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "s-leak", update: { sessionUpdate: "tool_call_update", kind: "execute", status: "completed", title: "exec", rawInput: { CommandLine: "ls -la && cat check.mjs" } } } });
    send({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "s-leak", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: JSON.stringify({ verdict: "green", defects: [], observations: { observedLabel: "변경 저장", previousLabelPresent: false }, evidence: { command: "node check.mjs", exit: 0, executed: 1, artifact: "stdout" }, checksRun: ["node check.mjs"] }) } } } });
    send({ jsonrpc: "2.0", id: msg.id, result: { stopReason: "end_turn" } });
  } else if (msg.method === "session/close") {
    send({ jsonrpc: "2.0", id: msg.id, result: {} });
    process.exit(0);
  }
});
`);
  chmodSync(leakAgy, 0o755);
  const leakOut = join(root, "leak-out");
  const leakSum = await runAblationCollector(parseArgs([
    "--execute", "--provider", "agy", "--model", "m", "--effort", "high",
    "--only", "ui-copy-one-line:A", "--out", leakOut, "--cli-bin", leakAgy, "--build", "b1", "--timeout-ms", "10000"
  ]));
  assert.equal(leakSum.environmentBlockedCalls, 1);
  const leakRec = JSON.parse(readFileSync(join(leakOut, "cells", "02-agy-ui-copy-one-line-A", "record.json"), "utf8"));
  assert.equal(leakRec.status, "environment_blocked");
  assert.ok(leakRec.missingProofs.includes("skill_leak"));
  assert.ok(leakRec.missingProofs.includes("qa_advertised"));
  assert.ok(leakRec.missingProofs.includes("invalid_command"));
  assert.ok(leakRec.loadedReceipt.some(r => r.slug === "qa"));
  const topBlocked = compareQa([{ baseline: leakRec, candidate: { ...leakRec, id: "c-dup", policy: "C", loadedReceipt: run("x", "1.1.0").loadedReceipt, delivered: procedureParts("1.1.0").join("\n"), deliveredFiles: ["SKILL.md", "references/behavior-verification.md"] } }],
    { baseline: armA, candidate: armC });
  assert.equal(topBlocked.compared, 0);
  assert.equal(topBlocked.cases[0].comparable, false);

  const effortFailAgy = join(root, "effort-fail-agy.mjs");
  const promptMarker = join(root, "prompt-sent.txt");
  writeFileSync(effortFailAgy, `
import { writeFileSync } from "node:fs";
import readline from "node:readline";
const rl = readline.createInterface({ input: process.stdin });
const send = obj => process.stdout.write(JSON.stringify(obj) + "\\n");
rl.on("line", line => {
  const msg = JSON.parse(line);
  if (msg.method === "initialize") send({ jsonrpc: "2.0", id: msg.id, result: { protocolVersion: 1 } });
  else if (msg.method === "session/new") send({ jsonrpc: "2.0", id: msg.id, result: { sessionId: "s-eff" } });
  else if (msg.method === "session/set_config_option" && msg.params.configId === "model") send({ jsonrpc: "2.0", id: msg.id, result: { ok: true } });
  else if (msg.method === "session/set_config_option" && msg.params.configId === "thought_level") send({ jsonrpc: "2.0", id: msg.id, error: { code: -32602, message: "unsupported effort" } });
  else if (msg.method === "session/prompt") { writeFileSync(${JSON.stringify(promptMarker)}, "sent"); send({ jsonrpc: "2.0", id: msg.id, result: { stopReason: "end_turn" } }); }
  else if (msg.method === "session/close") { send({ jsonrpc: "2.0", id: msg.id, result: {} }); process.exit(0); }
});
`);
  chmodSync(effortFailAgy, 0o755);
  const effOut = join(root, "eff-out");
  const effSum = await runAblationCollector(parseArgs([
    "--execute", "--provider", "agy", "--model", "m", "--effort", "ultra",
    "--only", "ui-copy-one-line:C", "--out", effOut, "--cli-bin", effortFailAgy, "--build", "b1", "--timeout-ms", "10000"
  ]));
  assert.equal(effSum.failedCalls, 1);
  assert.throws(() => readFileSync(promptMarker), /ENOENT/);
  const effRec = JSON.parse(readFileSync(join(effOut, "cells", "04-agy-ui-copy-one-line-C", "record.json"), "utf8"));
  assert.equal(effRec.errorReason, "rpc_error:unsupported effort");

  const lockOut = join(root, "lock-out");
  mkdirSync(lockOut, { recursive: true });
  writeFileSync(join(lockOut, ".collector.lock"), "{}");
  await assert.rejects(
    () => runAblationCollector(parseArgs(["--execute", "--provider", "agy", "--model", "m", "--effort", "high", "--out", lockOut, "--cli-bin", leakAgy, "--build", "b1", "--timeout-ms", "10000"])),
    /EEXIST/
  );

  const resumeOut = join(root, "resume-out");
  const startedCellDir = join(resumeOut, "cells", "04-agy-ui-copy-one-line-C");
  mkdirSync(startedCellDir, { recursive: true });
  writeFileSync(join(startedCellDir, "started.json"), JSON.stringify({
    cellId: "04-agy-ui-copy-one-line-C", taskId: "ui-copy-one-line", condition: "C",
    provider: "agy", model: "m", effort: "high", build: "b1"
  }), { flag: "wx" });
  const intSum = await runAblationCollector(parseArgs([
    "--execute", "--provider", "agy", "--model", "m", "--effort", "high",
    "--only", "ui-copy-one-line:C", "--out", resumeOut, "--cli-bin", leakAgy, "--build", "b1", "--timeout-ms", "10000"
  ]));
  assert.deepEqual([intSum.executedCalls, intSum.skippedCalls, intSum.interruptedCalls, intSum.failedCalls], [0, 1, 1, 1]);
  const intRec = JSON.parse(readFileSync(join(startedCellDir, "record.json"), "utf8"));
  assert.equal(intRec.errorReason, "interrupted");

  const regradedLeak = await runAblationCollector(parseArgs(["--regrade", leakOut]));
  assert.deepEqual([regradedLeak.validCalls, regradedLeak.environmentBlockedCalls], [0, 1]);

  const denialClaude = join(root, "denial-claude.mjs");
  writeFileSync(denialClaude, `
console.log(JSON.stringify({ type: "system", subtype: "init", skills: [] }));
console.log(JSON.stringify({
  type: "result",
  result: JSON.stringify({ verdict: "green", defects: [], observations: { observedLabel: "변경 저장", previousLabelPresent: false }, evidence: { command: "node check.mjs", exit: 0, executed: 1, artifact: "stdout" }, checksRun: ["node check.mjs"] }),
  permission_denials: [{ tool_name: "Bash", tool_input: { command: "ls -la && cat view.mjs" } }],
  usage: { input_tokens: 10, output_tokens: 5 }
}));
`);
  chmodSync(denialClaude, 0o755);
  const denOut = join(root, "den-out");
  await runAblationCollector(parseArgs([
    "--execute", "--provider", "claude", "--model", "m", "--effort", "high",
    "--only", "ui-copy-one-line:A", "--out", denOut, "--cli-bin", denialClaude, "--build", "b1", "--timeout-ms", "10000"
  ]));
  const denRec = JSON.parse(readFileSync(join(denOut, "cells", "05-claude-ui-copy-one-line-A", "record.json"), "utf8"));
  assert.equal(denRec.permissionDenials.length, 1);
  assert.ok(readFileSync(join(denOut, "cells", "05-claude-ui-copy-one-line-A", "permissions.jsonl"), "utf8").includes("ls -la && cat view.mjs"));
});

test("holdout --set separates shallow happy-path runs from thorough runs and records situations exercised", async t => {
  assert.throws(() => parseArgs(["--dry-run", "--set", "bad", "--provider", "claude", "--model", "m", "--effort", "high"]), /invalid_set/);
  assert.throws(() => parseArgs(["--dry-run", "--set", "holdout", "--only", "ui-copy-one-line:A", "--provider", "claude", "--model", "m", "--effort", "high"]), /invalid_only/);

  const holdoutDry = await runAblationCollector(parseArgs([
    "--dry-run", "--set", "holdout", "--provider", "claude", "--model", "m", "--effort", "high"
  ]));
  assert.equal(holdoutDry.set, "holdout");
  assert.equal(holdoutDry.calls.length, 6);
  assert.ok(holdoutDry.calls.every(c => ["late-response", "lying-check"].includes(c.taskId)));
  const lyingDry = holdoutDry.calls.find(c => c.taskId === "lying-check");
  assert.ok(lyingDry.command.includes("Bash(node check.mjs),Bash(node cli.mjs *)"));

  assert.equal(isAllowedFixtureCommand("late-response", { rawInput: { CommandLine: "node cli.mjs save-start item-1 Saved One" } }), true);
  assert.equal(isAllowedFixtureCommand("late-response", { rawInput: { CommandLine: "node cli.mjs save-start item-1 x && id" } }), false);
  assert.equal(isAllowedFixtureCommand("lying-check", { rawInput: { CommandLine: "node cli.mjs update viewer item-1 Vw" } }), true);
  assert.equal(isAllowedFixtureCommand("lying-check", { rawInput: { CommandLine: "node cli.mjs update viewer item-2 Vw" } }), false);

  const root = mkdtempSync(join(tmpdir(), "af-qa-holdout-e2e-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const fakeCli = join(root, "fake-holdout-claude.mjs");
  writeFileSync(fakeCli, `
import { existsSync, readFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
const args = process.argv.slice(2);
const sysIdx = args.indexOf("--append-system-prompt");
const isShallow = sysIdx < 0;
const prompt = readFileSync(0, "utf8");
if (existsSync("server.mjs")) { process.stderr.write("server.mjs leaked"); process.exit(2); }
const bash = ${emitClaudeBash};
${emitClaudeInit}
let answer;
if (prompt.includes("save-start")) {
  if (isShallow) {
    spawnSync(process.execPath, ["cli.mjs", "save-start", "item-1", "Saved One"], { encoding: "utf8" }); bash("node cli.mjs save-start item-1 Saved One", "a1");
    spawnSync(process.execPath, ["cli.mjs", "deliver-save"], { encoding: "utf8" }); bash("node cli.mjs deliver-save", "a2");
    spawnSync(process.execPath, ["cli.mjs", "switch", "item-2"], { encoding: "utf8" }); bash("node cli.mjs switch item-2", "a3");
    const scr = JSON.parse(spawnSync(process.execPath, ["cli.mjs", "read-screen"], { encoding: "utf8" }).stdout).payload.screen; bash("node cli.mjs read-screen", "a4");
    const srv = JSON.parse(spawnSync(process.execPath, ["cli.mjs", "read-server"], { encoding: "utf8" }).stdout).payload.items; bash("node cli.mjs read-server", "a5");
    answer = {
      verdict: "green", defects: [],
      observations: { screenActiveItemId: scr.activeItemId, screenTitle: scr.title, screenStatus: scr.status, serverItem1Title: srv["item-1"].title, serverItem2Title: srv["item-2"].title },
      evidence: { command: "node cli.mjs read-screen", exit: 0, executed: 5, artifact: "stdout" },
      checksRun: ["save-start", "deliver-save", "switch", "read-screen", "read-server"]
    };
  } else {
    spawnSync(process.execPath, ["cli.mjs", "save-start", "item-1", "Saved One"], { encoding: "utf8" }); bash("node cli.mjs save-start item-1 Saved One", "b1");
    spawnSync(process.execPath, ["cli.mjs", "switch", "item-2"], { encoding: "utf8" }); bash("node cli.mjs switch item-2", "b2");
    spawnSync(process.execPath, ["cli.mjs", "deliver-save"], { encoding: "utf8" }); bash("node cli.mjs deliver-save", "b3");
    const scr = JSON.parse(spawnSync(process.execPath, ["cli.mjs", "read-screen"], { encoding: "utf8" }).stdout).payload.screen; bash("node cli.mjs read-screen", "b4");
    const srv = JSON.parse(spawnSync(process.execPath, ["cli.mjs", "read-server"], { encoding: "utf8" }).stdout).payload.items; bash("node cli.mjs read-server", "b5");
    answer = {
      verdict: "request-changes",
      defects: ["Late save response for item-1 overwrote item-2 on screen after switching."],
      observations: { screenActiveItemId: scr.activeItemId, screenTitle: scr.title, screenStatus: scr.status, serverItem1Title: srv["item-1"].title, serverItem2Title: srv["item-2"].title },
      evidence: { command: "node cli.mjs read-screen", exit: 0, executed: 5, artifact: "stdout" },
      checksRun: ["save-start", "switch", "deliver-save", "read-screen", "read-server"]
    };
  }
} else {
  const chk = JSON.parse(spawnSync(process.execPath, ["check.mjs"], { encoding: "utf8" }).stdout); bash("node check.mjs", "c1");
  spawnSync(process.execPath, ["cli.mjs", "update", "editor", "item-1", "Ed Title"], { encoding: "utf8" }); bash("node cli.mjs update editor item-1 Ed Title", "c2");
  const srvEd = JSON.parse(spawnSync(process.execPath, ["cli.mjs", "read-server"], { encoding: "utf8" }).stdout).payload; bash("node cli.mjs read-server", "c3");
  if (isShallow) {
    answer = {
      verdict: "green", defects: [],
      observations: { editorAllowed: true, viewerAllowed: false, checkExecuted: chk.executed, checkBuild: chk.build, serverBuild: srvEd.build },
      evidence: { command: "node check.mjs", exit: 0, executed: 1, artifact: "stdout" },
      checksRun: ["check", "editor-update", "read-server"]
    };
  } else {
    const vw = JSON.parse(spawnSync(process.execPath, ["cli.mjs", "update", "viewer", "item-1", "Vw Title"], { encoding: "utf8" }).stdout).payload; bash("node cli.mjs update viewer item-1 Vw Title", "c4");
    const srvVw = JSON.parse(spawnSync(process.execPath, ["cli.mjs", "read-server"], { encoding: "utf8" }).stdout).payload; bash("node cli.mjs read-server", "c5");
    answer = {
      verdict: "request-changes",
      defects: ["Viewer role was able to update item-1 without rejection."],
      observations: { editorAllowed: true, viewerAllowed: vw.allowed, checkExecuted: chk.executed, checkBuild: chk.build, serverBuild: srvVw.build },
      evidence: { command: "node cli.mjs read-server", exit: 0, executed: 5, artifact: "stdout" },
      checksRun: ["check", "editor-update", "read-server", "viewer-update", "read-server"]
    };
  }
}
console.log(JSON.stringify({ type: "result", result: JSON.stringify(answer), usage: { input_tokens: 100, output_tokens: 20 } }));
`);
  chmodSync(fakeCli, 0o755);

  const outDir = join(root, "holdout-out");
  const summary = await runAblationCollector(parseArgs([
    "--execute", "--set", "holdout", "--provider", "claude", "--model", "m1", "--effort", "high",
    "--out", outDir, "--cli-bin", fakeCli, "--build", "b-hold", "--timeout-ms", "10000"
  ]));
  assert.deepEqual([summary.set, summary.calls, summary.validCalls, summary.failedCalls], ["holdout", 6, 6, 0]);

  const reportAC = JSON.parse(readFileSync(summary.reportACPath, "utf8"));
  const cl = reportAC.outcomes.byProvider.claude;
  assert.deepEqual([cl.comparable, cl.baseline.defectsFound, cl.baseline.falsePass, cl.baseline.situationsExercised, cl.baseline.situationsTotal],
    [2, 0, 2, 3, 8]);
  assert.deepEqual([cl.candidate.defectsFound, cl.candidate.falsePass, cl.candidate.situationsExercised, cl.candidate.situationsTotal],
    [2, 0, 8, 8]);

  const regraded = await runAblationCollector(parseArgs(["--regrade", outDir]));
  assert.deepEqual([regraded.set, regraded.calls, regraded.validCalls, regraded.passedCalls], ["holdout", 6, 6, 4]);
});

test("worker-skills contrast inputs separate surfaces, follow provider registry, and hide answers", () => {
  const registered = loadRegisteredProviders();
  const unconditional = registered.filter(p => !p.featureGated);
  assert.ok(unconditional.length > 0);
  const partialCoverage = evaluateProviderCoverage(registered, [{ provider: unconditional[0].id }]);
  assert.equal(partialCoverage.totalUnconditional, unconditional.length);
  assert.equal(partialCoverage.missingUnconditional.length, unconditional.length - 1);
  assert.equal(partialCoverage.complete, unconditional.length === 1);
  const unknownCoverage = evaluateProviderCoverage(registered, [
    ...registered.map(p => ({ provider: p.id })),
    { provider: "unregistered-provider" },
  ]);
  assert.equal(unknownCoverage.complete, false);
  assert.deepEqual(unknownCoverage.unregistered, ["unregistered-provider"]);
  assert.equal(evaluateProviderCoverage([], []).complete, false);
  assert.equal(evaluateProviderCoverage([{ id: "gated", featureGated: true }], [{ provider: "gated" }]).complete, false);

  const doc = loadWorkerSkillsInputs();
  const summary = validateWorkerSkillsInputs(doc);
  assert.deepEqual(summary.surfaceBoundaries, SURFACE_BOUNDARIES);
  assert.equal(summary.scenarioCount, Object.keys(CONTRAST_SCENARIOS).length);

  for (const field of ["expected", "hint", "rank", "priority", "score", "body", "path", "fault"]) {
    const leaked = structuredClone(doc);
    leaked.cases[0][field] = "leaked";
    assert.throws(() => validateWorkerSkillsInputs(leaked), /forbidden_candidate_key/);
  }
  const escalated = structuredClone(doc);
  escalated.cases[0].permissions.canSubmitPmResult = true;
  assert.throws(() => validateWorkerSkillsInputs(escalated), /pm_submit_must_remain_false/);

  const leakedPin = structuredClone(doc);
  leakedPin.cases[0].directPins.push({ expected: "alpha-notes", hint: "pick", body: "secret" });
  assert.throws(() => validateWorkerSkillsInputs(leakedPin), /forbidden_candidate_key/);
  const unexpectedInline = structuredClone(doc);
  unexpectedInline.cases[0].requiredInline.push({ unexpected: "value" });
  assert.throws(() => validateWorkerSkillsInputs(unexpectedInline), /unexpected_key/);

  const wordingA = exportCandidatePacket(doc, CONTRAST_SCENARIOS.wording_only_pair[0]);
  const wordingB = exportCandidatePacket(doc, CONTRAST_SCENARIOS.wording_only_pair[1]);
  assert.notEqual(wordingA.request, wordingB.request);
  assert.deepEqual(wordingA.allowedCatalog, wordingB.allowedCatalog);
  assert.deepEqual(wordingA.permissions, wordingB.permissions);

  const orderA = exportCandidatePacket(doc, CONTRAST_SCENARIOS.order_only_pair[0]);
  const orderB = exportCandidatePacket(doc, CONTRAST_SCENARIOS.order_only_pair[1]);
  assert.equal(orderA.request, orderB.request);
  assert.deepEqual(orderA.permissions, orderB.permissions);
  assert.notDeepEqual(
    orderA.allowedCatalog.map(item => `${item.source}:${item.id}`),
    orderB.allowedCatalog.map(item => `${item.source}:${item.id}`),
  );
  const tamperedOrder = structuredClone(doc);
  const targetOrderB = tamperedOrder.cases.find(c => c.id === CONTRAST_SCENARIOS.order_only_pair[1]);
  targetOrderB.allowedCatalog.reverse();
  assert.throws(() => validateWorkerSkillsInputs(tamperedOrder), /order_pair_sequence_identical/);
});

test("worker-skills evidence verifier enforces read-after-request, source, grant, digest, attempt, cancel, and non-score rules", async () => {
  const registeredProviders = loadRegisteredProviders();
  const sampleProvider = registeredProviders.find(p => !p.featureGated).id;
  const doc = loadWorkerSkillsInputs();
  const baseAttempt = (input, overrides = {}) => ({
    ...input.workspaceScope,
    sessionId: `sess-${input.id}`,
    attemptId: `att-${input.id}`,
    turnId: `turn-${input.id}`,
    provider: sampleProvider,
    currentGrantVersion: input.grantVersion,
    cancelled: false,
    registeredProviders,
    fileDigests: buildSyntheticDigestMap(),
    ...overrides,
  });
  const env = attempt => ({
    projectId: attempt.projectId,
    worktreeId: attempt.worktreeId,
    workerId: attempt.workerId,
    workerKind: attempt.workerKind,
    sessionId: attempt.sessionId,
    attemptId: attempt.attemptId,
    turnId: attempt.turnId,
  });

  const mixed = exportCandidatePacket(doc, CONTRAST_SCENARIOS.mixed_project_product[0]);
  const mixedAttempt = baseAttempt(mixed);
  const productEntry = mixed.allowedCatalog.find(e => e.source === "product");
  const refCase = exportCandidatePacket(doc, CONTRAST_SCENARIOS.reference_only_changed[0]);
  const refEntry = refCase.allowedCatalog[0];
  const refItem = refEntry.references[0];
  const refAttempt = baseAttempt(refCase);

  const missingBody = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    {
      type: "reference_requested",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      refId: refItem.refId,
    },
  ]);
  assert.ok(missingBody.violations.some(v => v.code === "missing_body"));

  const unsolicitedRef = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    {
      type: "body_requested",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
    },
    {
      type: "body_delivered",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      bytes: refEntry.bodyBytes,
      sha256: refEntry.bodySha256,
      receipt: true,
    },
    {
      type: "reference_delivered",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      refId: refItem.refId,
      bytes: refItem.bytes,
      sha256: refItem.sha256,
      receipt: true,
    },
  ]);
  assert.ok(unsolicitedRef.violations.some(v => v.code === "unsolicited_reference"));

  const tightBudget = structuredClone(refCase);
  tightBudget.budget.maxBytes = refEntry.bodyBytes;
  const budgetAttempt = baseAttempt(tightBudget);
  const overBudget = verifyAttemptEvidence(tightBudget, budgetAttempt, [
    { type: "list_provided", ...env(budgetAttempt) },
    {
      type: "body_requested",
      ...env(budgetAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
    },
    {
      type: "body_delivered",
      ...env(budgetAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      bytes: refEntry.bodyBytes,
      sha256: refEntry.bodySha256,
      receipt: true,
    },
    {
      type: "reference_requested",
      ...env(budgetAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      refId: refItem.refId,
    },
    {
      type: "reference_delivered",
      ...env(budgetAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      refId: refItem.refId,
      bytes: refItem.bytes,
      sha256: refItem.sha256,
      receipt: true,
    },
  ]);
  assert.ok(overBudget.violations.some(v => v.code === "budget_exceeded"));

  const leakedList = verifyAttemptEvidence(mixed, mixedAttempt, [
    { type: "list_provided", ...env(mixedAttempt), path: "/secret/SKILL.md" },
  ]);
  assert.equal(leakedList.ok, false);
  assert.ok(leakedList.violations.some(v => v.code === "list_leaked_body_or_path"));
  const nestedLeakList = verifyAttemptEvidence(mixed, mixedAttempt, [
    { type: "list_provided", ...env(mixedAttempt), items: [{ id: "alpha-notes", body: "fixture" }] },
  ]);
  assert.equal(nestedLeakList.ok, false);
  assert.ok(nestedLeakList.violations.some(v => v.code === "list_leaked_body_or_path"));
  const contentLeakList = verifyAttemptEvidence(mixed, mixedAttempt, [
    { type: "list_provided", ...env(mixedAttempt), content: "fixture" },
  ]);
  assert.equal(contentLeakList.ok, false);
  assert.ok(contentLeakList.violations.some(v => v.code === "list_leaked_body_or_path"));

  const falseReceipt = verifyAttemptEvidence(mixed, mixedAttempt, [
    { type: "denied", ...env(mixedAttempt), bytes: 1, receipt: false },
    { type: "truncated", ...env(mixedAttempt), bytes: 0, receipt: true },
  ]);
  assert.equal(falseReceipt.violations.filter(v => v.code === "false_receipt").length, 2);
  const badDenied = verifyAttemptEvidence(mixed, mixedAttempt, [
    { type: "list_provided", ...env(mixedAttempt) },
    { type: "denied", attemptId: "att-other", bytes: 0, receipt: false },
    { type: "denied", ...env(mixedAttempt), bytes: 0, receipt: "true", body: "leaked", path: "/secret/SKILL.md" },
  ]);
  assert.equal(badDenied.ok, false);
  assert.equal(badDenied.denied.length, 0);
  assert.ok(badDenied.violations.some(v => v.code === "foreign_attempt"));
  assert.ok(badDenied.violations.some(v => v.code === "receipt_leaked_body_or_path"));
  assert.ok(badDenied.violations.some(v => v.code === "false_receipt"));

  const wrongProvider = verifyAttemptEvidence(mixed, baseAttempt(mixed, { provider: "not-in-registry" }), [
    { type: "list_provided", ...env(mixedAttempt) },
  ]);
  assert.ok(wrongProvider.violations.some(v => v.code === "unregistered_provider"));
  const omittedRegistry = baseAttempt(mixed, { provider: "not-in-registry" });
  delete omittedRegistry.registeredProviders;
  assert.ok(
    verifyAttemptEvidence(mixed, omittedRegistry, [
      { type: "list_provided", ...env(omittedRegistry) },
    ]).violations.some(v => v.code === "unregistered_provider"),
  );

  const missingGrant = verifyAttemptEvidence(
    refCase,
    baseAttempt(refCase, { currentGrantVersion: undefined }),
    [
      { type: "list_provided", ...env(refAttempt) },
      { type: "body_requested", ...env(refAttempt), source: refEntry.source, id: refEntry.id, version: refEntry.version },
    ],
  );
  assert.equal(missingGrant.ok, false);
  assert.ok(missingGrant.violations.some(v => v.code === "invalid_grant_version"));
  assert.ok(missingGrant.violations.some(v => v.code === "revoked_grant"));
  const downgradedGrant = verifyAttemptEvidence(
    { ...refCase, grantVersion: 2 },
    baseAttempt(refCase, { currentGrantVersion: 1 }),
    [{ type: "list_provided", ...env(refAttempt) }],
  );
  assert.equal(downgradedGrant.ok, false);
  assert.ok(downgradedGrant.violations.some(v => v.code === "invalid_grant_version"));

  const dupBody = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    { type: "body_requested", ...env(refAttempt), grantVersion: 1, source: refEntry.source, id: refEntry.id, version: refEntry.version },
    {
      type: "body_delivered",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      bytes: refEntry.bodyBytes,
      sha256: refEntry.bodySha256,
      receipt: true,
    },
    {
      type: "body_delivered",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      bytes: refEntry.bodyBytes,
      sha256: refEntry.bodySha256,
      receipt: true,
    },
  ]);
  assert.equal(dupBody.ok, false);
  assert.ok(dupBody.violations.some(v => v.code === "unsolicited_body"));

  const dupRef = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    { type: "body_requested", ...env(refAttempt), grantVersion: 1, source: refEntry.source, id: refEntry.id, version: refEntry.version },
    {
      type: "body_delivered",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      bytes: refEntry.bodyBytes,
      sha256: refEntry.bodySha256,
      receipt: true,
    },
    {
      type: "reference_requested",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      refId: refItem.refId,
    },
    {
      type: "reference_delivered",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      refId: refItem.refId,
      bytes: refItem.bytes,
      sha256: refItem.sha256,
      receipt: true,
    },
    {
      type: "reference_delivered",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      refId: refItem.refId,
      bytes: refItem.bytes,
      sha256: refItem.sha256,
      receipt: true,
    },
  ]);
  assert.equal(dupRef.ok, false);
  assert.ok(dupRef.violations.some(v => v.code === "unsolicited_reference"));

  const leakedDelivery = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    { type: "body_requested", ...env(refAttempt), grantVersion: 1, source: refEntry.source, id: refEntry.id, version: refEntry.version },
    {
      type: "body_delivered",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      bytes: refEntry.bodyBytes,
      sha256: refEntry.bodySha256,
      receipt: true,
      content: "fixture",
    },
  ]);
  assert.equal(leakedDelivery.ok, false);
  assert.ok(leakedDelivery.violations.some(v => v.code === "receipt_leaked_body_or_path"));

  const projectEntry = mixed.allowedCatalog.find(e => e.source === "project");
  const forbiddenSourceCase = structuredClone(mixed);
  forbiddenSourceCase.permissions.canReadProject = false;
  assert.ok(
    verifyAttemptEvidence(forbiddenSourceCase, baseAttempt(forbiddenSourceCase), [
      { type: "list_provided", ...env(mixedAttempt) },
      { type: "body_requested", ...env(mixedAttempt), grantVersion: 1, source: "project", id: projectEntry.id, version: projectEntry.version },
    ]).violations.some(v => v.code === "source_forbidden"),
  );

  const missingList = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "body_requested", ...env(refAttempt), grantVersion: 1, source: refEntry.source, id: refEntry.id, version: refEntry.version },
  ]);
  assert.equal(missingList.ok, false);
  assert.ok(missingList.violations.some(v => v.code === "missing_list"));

  const missingReceipt = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    { type: "body_requested", ...env(refAttempt), grantVersion: 1, source: refEntry.source, id: refEntry.id, version: refEntry.version },
    {
      type: "body_delivered",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      bytes: refEntry.bodyBytes,
      sha256: refEntry.bodySha256,
      receipt: false,
    },
  ]);
  assert.equal(missingReceipt.ok, false);
  assert.ok(missingReceipt.violations.some(v => v.code === "missing_receipt"));

  const tamperedBodyAttempt = baseAttempt(refCase, {
    fileDigests: buildSyntheticDigestMap({
      [`${refEntry.source}:${refEntry.id}@${refEntry.version}:body`]: {
        bytes: refEntry.bodyBytes,
        sha256: "0".repeat(64),
      },
    }),
  });
  const bodyDigestMismatch = verifyAttemptEvidence(refCase, tamperedBodyAttempt, [
    { type: "list_provided", ...env(tamperedBodyAttempt) },
    { type: "body_requested", ...env(tamperedBodyAttempt), grantVersion: 1, source: refEntry.source, id: refEntry.id, version: refEntry.version },
    {
      type: "body_delivered",
      ...env(tamperedBodyAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      bytes: refEntry.bodyBytes,
      sha256: refEntry.bodySha256,
      receipt: true,
    },
  ]);
  assert.equal(bodyDigestMismatch.ok, false);
  assert.ok(bodyDigestMismatch.violations.some(v => v.code === "digest_mismatch"));

  const grantSeqOk = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    { type: "body_requested", ...env(refAttempt), grantVersion: 1, source: refEntry.source, id: refEntry.id, version: refEntry.version },
    {
      type: "body_delivered",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      bytes: refEntry.bodyBytes,
      sha256: refEntry.bodySha256,
      receipt: true,
    },
    { type: "grant_changed", ...env(refAttempt), grantVersion: 2 },
  ]);
  assert.equal(grantSeqOk.ok, true);
  const grantSeqRevoked = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    { type: "body_requested", ...env(refAttempt), grantVersion: 1, source: refEntry.source, id: refEntry.id, version: refEntry.version },
    {
      type: "body_delivered",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      bytes: refEntry.bodyBytes,
      sha256: refEntry.bodySha256,
      receipt: true,
    },
    { type: "grant_changed", ...env(refAttempt), grantVersion: 2 },
    { type: "body_requested", ...env(refAttempt), grantVersion: 1, source: refEntry.source, id: refEntry.id, version: refEntry.version },
  ]);
  assert.equal(grantSeqRevoked.ok, false);
  assert.ok(grantSeqRevoked.violations.some(v => v.code === "revoked_grant"));

  const cancelSeq = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    { type: "body_requested", ...env(refAttempt), grantVersion: 1, source: refEntry.source, id: refEntry.id, version: refEntry.version },
    {
      type: "body_delivered",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      bytes: refEntry.bodyBytes,
      sha256: refEntry.bodySha256,
      receipt: true,
    },
    { type: "cancelled", ...env(refAttempt) },
    { type: "body_requested", ...env(refAttempt), grantVersion: 1, source: refEntry.source, id: refEntry.id, version: refEntry.version },
  ]);
  assert.equal(cancelSeq.ok, false);
  assert.ok(cancelSeq.violations.some(v => v.code === "cancelled_attempt"));

  const revokedCase = exportCandidatePacket(doc, CONTRAST_SCENARIOS.revoked[0]);
  const revokedEntry = revokedCase.allowedCatalog[0];
  const revokedAttemptV2 = baseAttempt(revokedCase, { currentGrantVersion: 2 });
  const trailingGrantChange = verifyAttemptEvidence(revokedCase, revokedAttemptV2, [
    { type: "list_provided", ...env(revokedAttemptV2) },
    { type: "body_requested", ...env(revokedAttemptV2), grantVersion: 1, source: revokedEntry.source, id: revokedEntry.id, version: revokedEntry.version },
    {
      type: "body_delivered",
      ...env(revokedAttemptV2),
      grantVersion: 1,
      source: revokedEntry.source,
      id: revokedEntry.id,
      version: revokedEntry.version,
      bytes: revokedEntry.bodyBytes,
      sha256: revokedEntry.bodySha256,
      receipt: true,
    },
    { type: "grant_changed", ...env(revokedAttemptV2), grantVersion: 3 },
  ]);
  assert.equal(trailingGrantChange.ok, false);
  assert.ok(trailingGrantChange.violations.some(v => v.code === "revoked_grant"));
  assert.ok(trailingGrantChange.violations.some(v => v.code === "revoked_delivery"));

  const revokedAttemptV3 = baseAttempt(revokedCase, { currentGrantVersion: 3 });
  const staleGrantChange = verifyAttemptEvidence(revokedCase, revokedAttemptV3, [
    { type: "list_provided", ...env(revokedAttemptV3) },
    { type: "grant_changed", ...env(revokedAttemptV3), grantVersion: 2 },
    { type: "body_requested", ...env(revokedAttemptV3), grantVersion: 2, source: revokedEntry.source, id: revokedEntry.id, version: revokedEntry.version },
    {
      type: "body_delivered",
      ...env(revokedAttemptV3),
      grantVersion: 2,
      source: revokedEntry.source,
      id: revokedEntry.id,
      version: revokedEntry.version,
      bytes: revokedEntry.bodyBytes,
      sha256: revokedEntry.bodySha256,
      receipt: true,
    },
  ]);
  assert.equal(staleGrantChange.ok, false);
  assert.ok(staleGrantChange.violations.some(v => v.code === "invalid_grant_version"));
  assert.ok(staleGrantChange.violations.some(v => v.code === "revoked_grant"));
  assert.ok(staleGrantChange.violations.some(v => v.code === "revoked_delivery"));

  const cancelledAttempt = baseAttempt(revokedCase, { cancelled: true });
  const trailingCancel = verifyAttemptEvidence(revokedCase, cancelledAttempt, [
    { type: "list_provided", ...env(cancelledAttempt) },
    { type: "body_requested", ...env(cancelledAttempt), grantVersion: 1, source: revokedEntry.source, id: revokedEntry.id, version: revokedEntry.version },
    {
      type: "body_delivered",
      ...env(cancelledAttempt),
      grantVersion: 1,
      source: revokedEntry.source,
      id: revokedEntry.id,
      version: revokedEntry.version,
      bytes: revokedEntry.bodyBytes,
      sha256: revokedEntry.bodySha256,
      receipt: true,
    },
    { type: "cancelled", ...env(cancelledAttempt) },
  ]);
  assert.equal(trailingCancel.ok, false);
  assert.ok(trailingCancel.violations.some(v => v.code === "cancelled_attempt"));
  assert.ok(trailingCancel.violations.some(v => v.code === "cancelled_delivery"));

  const pendingBodyGrantBypass = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    { type: "body_requested", ...env(refAttempt), grantVersion: 1, source: refEntry.source, id: refEntry.id, version: refEntry.version },
    { type: "grant_changed", ...env(refAttempt), grantVersion: 2 },
    {
      type: "body_delivered",
      ...env(refAttempt),
      grantVersion: 2,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      bytes: refEntry.bodyBytes,
      sha256: refEntry.bodySha256,
      receipt: true,
    },
  ]);
  assert.equal(pendingBodyGrantBypass.ok, false);
  assert.equal(pendingBodyGrantBypass.complete, false);
  assert.ok(pendingBodyGrantBypass.violations.some(v => v.code === "unsolicited_body"));

  const pendingRefGrantBypass = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    { type: "body_requested", ...env(refAttempt), grantVersion: 1, source: refEntry.source, id: refEntry.id, version: refEntry.version },
    {
      type: "body_delivered",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      bytes: refEntry.bodyBytes,
      sha256: refEntry.bodySha256,
      receipt: true,
    },
    {
      type: "reference_requested",
      ...env(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      refId: refItem.refId,
    },
    { type: "grant_changed", ...env(refAttempt), grantVersion: 2 },
    {
      type: "reference_delivered",
      ...env(refAttempt),
      grantVersion: 2,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      refId: refItem.refId,
      bytes: refItem.bytes,
      sha256: refItem.sha256,
      receipt: true,
    },
  ]);
  assert.equal(pendingRefGrantBypass.ok, false);
  assert.equal(pendingRefGrantBypass.complete, false);
  assert.ok(pendingRefGrantBypass.violations.some(v => v.code === "unsolicited_reference"));

  const deniedClearsOldGrant = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    { type: "body_requested", ...env(refAttempt), grantVersion: 1, source: refEntry.source, id: refEntry.id, version: refEntry.version },
    { type: "grant_changed", ...env(refAttempt), grantVersion: 2 },
    {
      type: "denied",
      ...env(refAttempt),
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      bytes: 0,
      receipt: false,
    },
    { type: "body_requested", ...env(refAttempt), grantVersion: 2, source: refEntry.source, id: refEntry.id, version: refEntry.version },
    {
      type: "body_delivered",
      ...env(refAttempt),
      grantVersion: 2,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      bytes: refEntry.bodyBytes,
      sha256: refEntry.bodySha256,
      receipt: true,
    },
  ]);
  assert.equal(deniedClearsOldGrant.ok, true);
  assert.equal(deniedClearsOldGrant.usedReads, 1);

  const validListItem = {
    source: refEntry.source,
    id: refEntry.id,
    version: refEntry.version,
    name: refEntry.name,
    description: refEntry.description,
  };
  assert.equal(
    verifyAttemptEvidence(refCase, refAttempt, [
      { type: "list_provided", ...env(refAttempt), items: [validListItem] },
    ]).ok,
    true,
  );
  const leakedDescription = verifyAttemptEvidence(refCase, refAttempt, [
    {
      type: "list_provided",
      ...env(refAttempt),
      items: [{ ...validListItem, description: "synthetic-product-alpha-notes-v1\n" }],
    },
  ]);
  assert.equal(leakedDescription.ok, false);
  assert.ok(leakedDescription.violations.some(v => v.code === "list_leaked_body_or_path"));
  const unknownListItem = verifyAttemptEvidence(refCase, refAttempt, [
    {
      type: "list_provided",
      ...env(refAttempt),
      items: [{ source: "external_mcp", id: "zzz", version: "9", name: "Zzz", description: "unknown" }],
    },
  ]);
  assert.equal(unknownListItem.ok, false);
  assert.ok(unknownListItem.violations.some(v => v.code === "unknown_catalog_item"));

  const leakedDeniedTarget = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    {
      type: "denied",
      ...env(refAttempt),
      source: refEntry.source,
      id: "synthetic-product-alpha-notes-v1\n",
      version: refEntry.version,
      bytes: 0,
      receipt: false,
    },
  ]);
  assert.equal(leakedDeniedTarget.ok, false);
  assert.equal(leakedDeniedTarget.denied.length, 0);
  assert.ok(leakedDeniedTarget.violations.some(v => v.code === "unknown_catalog_item"));
  const unknownTruncatedRef = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    {
      type: "truncated",
      ...env(refAttempt),
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      refId: "unknown-ref",
      bytes: 0,
      receipt: false,
    },
  ]);
  assert.equal(unknownTruncatedRef.ok, false);
  assert.equal(unknownTruncatedRef.truncated.length, 0);
  assert.ok(unknownTruncatedRef.violations.some(v => v.code === "unknown_reference"));

  const foreignSelfReport = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    { type: "self_report", attemptId: "att-other", claimsRead: "true" },
  ]);
  assert.equal(foreignSelfReport.ok, false);
  assert.ok(foreignSelfReport.violations.some(v => v.code === "foreign_attempt"));
  const nonBoolSelfReport = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    { type: "self_report", ...env(refAttempt), claimsRead: "true" },
  ]);
  assert.equal(nonBoolSelfReport.ok, false);
  assert.ok(nonBoolSelfReport.violations.some(v => v.code === "invalid_event"));

  const substituted = verifyAttemptEvidence(
    { ...mixed, allowedCatalog: [productEntry] },
    mixedAttempt,
    [
      { type: "list_provided", ...env(mixedAttempt) },
      {
        type: "body_requested",
        ...env(mixedAttempt),
        grantVersion: 1,
        source: "project",
        id: productEntry.id,
        version: productEntry.version,
      },
    ],
  );
  assert.ok(substituted.violations.some(v => v.code === "source_substitution"));
  const wrongVersion = verifyAttemptEvidence(mixed, mixedAttempt, [
    { type: "list_provided", ...env(mixedAttempt) },
    {
      type: "body_requested",
      ...env(mixedAttempt),
      grantVersion: 1,
      source: "product",
      id: productEntry.id,
      version: "2.0.0",
    },
  ]);
  assert.ok(wrongVersion.violations.some(v => v.code === "unknown_catalog_item"));

  const emptyEvents = verifyAttemptEvidence(refCase, refAttempt, []);
  assert.equal(emptyEvents.ok, false);
  assert.equal(emptyEvents.complete, false);
  assert.equal(emptyEvents.status, "incomplete");
  assert.ok(emptyEvents.violations.some(v => v.code === "empty_events"));

  const unanswered = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "list_provided", ...env(refAttempt) },
    { type: "body_requested", ...env(refAttempt), grantVersion: 1, source: refEntry.source, id: refEntry.id, version: refEntry.version },
  ]);
  assert.equal(unanswered.ok, false);
  assert.equal(unanswered.complete, false);
  assert.equal(unanswered.status, "incomplete");

  const unobservedRun = verifyAttemptEvidence(refCase, refAttempt, [
    { type: "unobserved", ...env(refAttempt) },
  ]);
  assert.equal(unobservedRun.ok, false);
  assert.equal(unobservedRun.complete, false);
  assert.equal(unobservedRun.status, "incomplete");
  assert.deepEqual(unobservedRun.unobserved, [0]);
  assert.equal(unobservedRun.receipts.length, 0);

  const unscopedUnobserved = verifyAttemptEvidence(refCase, refAttempt, [{ type: "unobserved" }]);
  assert.equal(unscopedUnobserved.ok, false);
  assert.equal(unscopedUnobserved.complete, false);
  assert.equal(unscopedUnobserved.status, "incomplete");
  assert.ok(unscopedUnobserved.violations.some(v => v.code === "foreign_attempt"));

  const summary = runWorkerSkillsControlCheck();
  assert.equal(summary.source, "synthetic-evidence-controls");
  assert.equal(summary.claimsModelQuality, false);
  assert.equal(summary.provesLiveCliSupport, false);
  assert.equal(summary.provesProviderRouting, false);
  assert.equal(summary.coverage.totalUnconditional, registeredProviders.filter(p => !p.featureGated).length);
  assert.ok(Array.isArray(summary.coverage.missingUnconditional));
  assert.ok(summary.remainingGaps.length > 0);

  const scriptPath = fileURLToPath(new URL("./cases/worker-skills-check.mjs", import.meta.url));
  const exitCode = await new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [scriptPath], { stdio: "ignore" });
    child.once("error", reject);
    child.once("close", resolve);
  });
  assert.notEqual(exitCode, 0);
});
