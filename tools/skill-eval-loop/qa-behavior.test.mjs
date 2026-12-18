import assert from "node:assert/strict";
import { appendFileSync, cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import { compareQa } from "./qa-behavior.mjs";
import { rollupQa } from "./qa-behavior-metrics.mjs";
import { procedureParts, replayQa } from "./qa-behavior-replay.mjs";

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
  agy: "mcp_receipt:resources/read" };
const requests = readFileSync(
  new URL("../../server-rs/crates/af-skill-bundle/tests/auto_resolve_and_verify.rs", import.meta.url), "utf8");

function replayCase(id, request, wantsQa) {
  assert.ok(requests.includes(`("${request}", ${wantsQa})`), request);
  const runs = Object.fromEntries(Object.entries(sources).map(([provider, source]) => {
    const base = run(`${id}-${provider}`, "1.1.0");
    const [receipt] = base.loadedReceipt;
    return [provider, { id: base.id, live: false, selected: wantsQa,
      loadedReceipt: wantsQa ? [{ ...receipt, source, version: provider === "claude" ? "1.1.0" : "" }] : [],
      delivered: wantsQa ? procedureParts("1.1.0").join("\n\n") : "",
      executions: [{ check: "focused", runId: base.id, build: "h1", command: "node --test", exit: 0, executed: 3,
        artifact: "focused.tap" }], reported: "green" }];
  }));
  return { id, request, wantsQa, head: "h1", required: ["focused"], runs };
}

test("three providers replay the same Korean requests to the same green verdict", () => {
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
  for (const [provider, other] of [["claude", "codex"], ["codex", "agy"], ["agy", "claude"]]) {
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
  const [{ agree, runs }] = replayQa([mixed]);
  assert.deepEqual([agree, ...Object.values(runs).map(r => r.verdict)], [false, "blocked", "blocked", "blocked"]);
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
  const green = ["green", "green", "green"];
  const live = { live: true, turn: doneTurn };
  assert.deepEqual(replayed({}), [true, ...green]);
  assert.deepEqual(replayed({ claude: live, codex: live, agy: live }), [true, ...green]);
  for (const provider of Object.keys(sources)) {
    assert.deepEqual(replayed({ [provider]: live }), [false, ...green]);
    assert.deepEqual(replayed({ claude: live, codex: live, agy: live, [provider]: { live: false } }), [false, ...green]);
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
