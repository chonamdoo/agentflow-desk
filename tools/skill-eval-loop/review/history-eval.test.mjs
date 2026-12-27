import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import test from "node:test";
import { fileURLToPath } from "node:url";
import {
  HISTORY_CASES,
  buildHistoryReviewSuite,
  listHistoryCases,
  replaceExact,
  verifyHistoryEvalSet,
} from "./history-eval.mjs";

const script = fileURLToPath(new URL("./history-eval.mjs", import.meta.url));

test("builds a deterministic blind review suite from verified git history commits", () => {
  const first = buildHistoryReviewSuite("offline-control", "medium");
  const second = buildHistoryReviewSuite("offline-control", "medium");
  assert.deepEqual(first, second);
  assert.equal(first.name, "history-regression-review");
  assert.equal(first.model, "offline-control");
  assert.equal(first.effort, "medium");
  assert.equal(first.baseline.split("\n").filter((line) => line === first.remove).length, 1);
  assert.equal(first.cases.length, 12);
  assert.equal(first.cases.filter((item) => item.bugs.length === 1).length, 6);
  assert.equal(first.cases.filter((item) => item.bugs.length === 0).length, 6);
  assert.equal(new Set(first.cases.map((item) => item.id)).size, 12);
  assert.equal(
    new Set(first.cases.map((item) => item.diff.trim().replaceAll("\r\n", "\n"))).size,
    12,
  );
  for (const item of first.cases) {
    assert.match(item.id, /^[a-zA-Z0-9._-]+$/);
    assert(item.diff.includes("--- a/"));
    assert(item.diff.includes("+++ b/"));
    for (const bug of item.bugs) {
      assert(!item.diff.includes(bug.id));
      assert(!item.diff.includes(bug.description));
    }
  }
});

test("verifies all six recurring failure classes with offline negative and positive controls", () => {
  const report = verifyHistoryEvalSet();
  assert.equal(report.classes, 6);
  assert.equal(report.cases, 12);
  assert.equal(report.defective, 6);
  assert.equal(report.controls, 6);
  assert.equal(report.probes.length, 6);
  for (const probe of report.probes) {
    assert.equal(probe.defectDetected, true, probe.id);
    assert.equal(probe.controlPassed, true, probe.id);
  }
  const classes = new Set(HISTORY_CASES.map((entry) => entry.failureClass));
  assert.deepEqual(
    classes,
    new Set([
      "read-after-write-snapshot-coalescing",
      "ime-composition-key-swallowing",
      "fail-open-worker-panic-swallow",
      "plaintext-bearer-disk-cache",
      "contract-violating-etag-304",
      "dynamic-testid-breaks-static-scanner",
    ]),
  );
});

test("replaceExact fails closed on missing or ambiguous anchors", () => {
  assert.deepEqual(replaceExact(["a", "b", "c"], "b", "B", "single"), ["a", "B", "c"]);
  assert.throws(() => replaceExact(["a", "b"], "z", "Z", "missing"), /found 0/);
  assert.throws(() => replaceExact(["a", "a"], "a", "A", "ambiguous"), /found 2/);
});

test("CLI supports --check, --list, suite export, and rejects invalid arguments", () => {
  const check = spawnSync(process.execPath, [script, "--check"], { encoding: "utf8" });
  assert.equal(check.status, 0, check.stderr);
  assert.equal(JSON.parse(check.stdout).cases, 12);

  const list = spawnSync(process.execPath, [script, "--list"], { encoding: "utf8" });
  assert.equal(list.status, 0, list.stderr);
  assert.deepEqual(JSON.parse(list.stdout), listHistoryCases());

  const exported = spawnSync(process.execPath, [script, "offline-demo", "high"], {
    encoding: "utf8",
  });
  assert.equal(exported.status, 0, exported.stderr);
  const suite = JSON.parse(exported.stdout);
  assert.equal(suite.model, "offline-demo");
  assert.equal(suite.effort, "high");

  for (const args of [[], ["--bad"], ["a"], ["a b", "high"], ["-model", "low"], ["m", "e", "x"]]) {
    const invalid = spawnSync(process.execPath, [script, ...args], { encoding: "utf8" });
    assert.equal(invalid.status, 1, JSON.stringify(args));
    assert.equal(invalid.stdout, "");
    assert(invalid.stderr.trim());
  }
});
