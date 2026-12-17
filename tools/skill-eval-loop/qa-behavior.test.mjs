import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { compareQa } from "./qa-behavior.mjs";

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
