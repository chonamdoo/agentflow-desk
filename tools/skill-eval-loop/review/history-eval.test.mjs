import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import test from "node:test";
import { fileURLToPath } from "node:url";
import {
  HISTORY_CASES,
  buildHistoryReviewSuite,
  checkVariantPair,
  formatHunks,
  listHistoryCases,
  replaceBlockExact,
  replaceExact,
  verifyHistoryEvalSet,
} from "./history-eval.mjs";

const script = fileURLToPath(new URL("./history-eval.mjs", import.meta.url));

test("builds a deterministic single-file blind review suite without cue leaks", () => {
  const first = buildHistoryReviewSuite("offline-control", "medium");
  const second = buildHistoryReviewSuite("offline-control", "medium");
  assert.deepEqual(first, second);
  assert.equal(first.name, "history-regression-review");
  assert.equal(first.model, "offline-control");
  assert.equal(first.effort, "medium");
  assert.equal(first.baseline.split("\n").filter((line) => line === first.remove).length, 1);
  assert.equal(first.cases.length, 22);
  assert.equal(first.cases.filter((item) => item.bugs.length === 1).length, 11);
  assert.equal(first.cases.filter((item) => item.bugs.length === 0).length, 11);
  assert.equal(new Set(first.cases.map((item) => item.id)).size, 22);
  assert.equal(
    new Set(first.cases.map((item) => item.diff.trim().replaceAll("\r\n", "\n"))).size,
    22,
  );
  for (const item of first.cases) {
    assert.match(item.id, /^[a-zA-Z0-9._-]+$/);
    const patch = item.diff.split("\n\n검토할 변경분\n")[1] ?? "";
    const fileHeaders = [...patch.matchAll(/^--- a\/(.+)$/gm)].map((m) => m[1]);
    assert.equal(fileHeaders.length, 1, item.id);
    for (const bug of item.bugs) {
      assert(!item.diff.includes(bug.id));
      assert(!item.diff.includes(bug.description));
    }
  }
});

test("variant-bound verifiers reject every defective patch, pass every clean control, and fail closed when swapped", () => {
  const report = verifyHistoryEvalSet();
  assert.equal(report.classes, 11);
  assert.equal(report.cases, 22);
  assert.equal(report.defective, 11);
  assert.equal(report.controls, 11);
  assert.equal(report.checks.length, 11);
  for (const entry of HISTORY_CASES) {
    const { defective, clean } = entry.buildVariants();
    assert.throws(() => checkVariantPair(entry, clean, defective));
    assert.throws(() => checkVariantPair(entry, clean, clean));
    assert.throws(() => checkVariantPair(entry, defective, defective));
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
      "pre-lock-model-tier-validation-race",
      "metadata-only-etag-misses-swap",
      "stale-generation-drops-auth-revocation",
      "split-frame-replay-counted-as-live",
      "ime-chip-undo-snapshot-fragmentation",
    ]),
  );
});

test("formatHunks splits non-adjacent edits without marking unchanged interior lines", () => {
  const before = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
  const after = ["a", "B", "c", "d", "e", "f", "g", "h", "I", "j"];
  const diff = formatHunks("sample.txt", 10, before, after, 1);
  assert.equal((diff.match(/^@@ /gm) ?? []).length, 2);
  assert(!diff.includes("-d"));
  assert(!diff.includes("+d"));
  assert(diff.includes("-b\n+B"));
  assert(diff.includes("-i\n+I"));
});

test("replaceExact and replaceBlockExact fail closed on missing or ambiguous anchors", () => {
  assert.deepEqual(replaceExact(["a", "b", "c"], "b", "B", "single"), ["a", "B", "c"]);
  assert.throws(() => replaceExact(["a", "b"], "z", "Z", "missing"), /found 0/);
  assert.throws(() => replaceExact(["a", "a"], "a", "A", "ambiguous"), /found 2/);
  assert.deepEqual(replaceBlockExact(["x", "a", "b", "y"], ["a", "b"], ["A"], "block"), [
    "x",
    "A",
    "y",
  ]);
  assert.throws(() => replaceBlockExact(["a", "b", "a", "b"], ["a", "b"], ["A"], "dup"), /found 2/);
});

test("CLI supports --check, --list, suite export, and rejects invalid arguments", () => {
  const check = spawnSync(process.execPath, [script, "--check"], { encoding: "utf8" });
  assert.equal(check.status, 0, check.stderr);
  assert.equal(JSON.parse(check.stdout).cases, 22);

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

test("H7, H10, and H11 expose symmetric full context and verify real arguments", () => {
  const replaceInPatch = (diff, from, to) => {
    const marker = "\n\n검토할 변경분\n";
    const idx = diff.indexOf(marker);
    assert(idx >= 0);
    const patch = diff.slice(idx + marker.length);
    assert(patch.includes(from), `Missing target in patch: ${from.trim()}`);
    return diff.slice(0, idx + marker.length) + patch.replace(from, to);
  };

  const h7 = HISTORY_CASES.find((entry) => entry.id === "h7-fork-lock-race");
  const h7Patch = h7.buildVariants().defective.split("\n\n검토할 변경분\n")[1];
  const h7LockIdx = h7Patch.indexOf("session_lock(&sid).lock_owned().await");
  const h7LookupIdx = h7Patch.indexOf("let (target_provider, target_model) =");
  const h7CallIdx = h7Patch.indexOf("parse_provider_service_tier_patch(");
  assert(h7LookupIdx >= 0 && h7LookupIdx < h7CallIdx && h7CallIdx < h7LockIdx);
  const h7Call = h7Patch.slice(h7CallIdx, h7CallIdx + 260);
  assert(h7Call.includes("&target_provider") && h7Call.includes("target_model.as_deref()"));
  assert(!h7Call.includes("&source.provider") && !h7Call.includes("source.model"));

  const h10 = HISTORY_CASES.find((entry) => entry.id === "h10-replay-message-mixin");
  const h10Variants = h10.buildVariants();
  for (const diff of [h10Variants.defective, h10Variants.clean]) {
    const patch = diff.split("\n\n검토할 변경분\n")[1];
    assert(patch.includes("let loading_history = state.loading_history;"));
    assert(patch.includes("read_bounded_line("));
    assert(patch.includes("handle_notification_with_history_state("));
  }
  const h10NotifyOnly = replaceInPatch(
    h10Variants.clean,
    "                         line.started_during_history_load,\n",
    "                         false,\n",
  );
  assert.deepEqual(h10.verify(h10NotifyOnly), {
    passed: false,
    reason: "replay_boundary_latch_dropped",
  });
  const h10ReadOnly = replaceInPatch(
    h10Variants.clean,
    "                     loading_history,\n",
    "                     false,\n",
  );
  assert.deepEqual(h10.verify(h10ReadOnly), {
    passed: false,
    reason: "history_load_latch_disabled",
  });

  const h11 = HISTORY_CASES.find((entry) => entry.id === "h11-ime-chip-undo-sync");
  const h11Variants = h11.buildVariants();
  for (const diff of [h11Variants.defective, h11Variants.clean]) {
    const patch = diff.split("\n\n검토할 변경분\n")[1];
    assert(patch.includes("self.apply_edit_range_inner("));
  }
  const h11UndoOnly = replaceInPatch(
    h11Variants.clean,
    "             false,\n",
    "             true,\n",
  );
  assert.deepEqual(h11.verify(h11UndoOnly), {
    passed: false,
    reason: "per_ime_update_undo_pushed",
  });
});
