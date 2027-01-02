import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { runWorkerSkillsControlCheck } from "./worker-skills-check.mjs";

if (process.argv.length !== 3) throw new Error("Pass the path to af-skill-eval-loop");
const grader = resolve(process.argv[2]);
const temp = mkdtempSync(join(tmpdir(), "af-ablation-"));
const planPath = join(temp, "plan.json");
const dataPath = join(temp, "observations.json");

function grade(rows, verdict) {
  writeFileSync(dataPath, JSON.stringify(rows));
  const result = spawnSync(grader, ["ablation", planPath, dataPath], { encoding: "utf8" });
  assert.equal(result.status, verdict === "review_candidate" ? 0 : 1, result.stderr);
  const report = JSON.parse(result.stdout);
  assert.equal(report.verdict, verdict);
  return report;
}

function control(plan, item, arm, repeat) {
  const enabled = arm === "on";
  const skills = plan.axis === "autoSkills";
  return {
    case: item.id,
    repeat,
    arm,
    platform: "offline",
    model: "synthetic",
    provider: "control",
    effort: "none",
    input: item.input,
    output: item.expected,
    prompt:
      enabled || skills
        ? item.baseline
        : item.baseline
            .split("\n")
            .filter((line) => line !== item.remove)
            .join("\n"),
    ...(skills ? { autoSkills: enabled } : {}),
    triggered: enabled && (item.expectedTrigger ?? true),
    status: "ok",
    tokens: 1,
    elapsedMs: 1,
    sideEffects: 0,
    judge: true,
  };
}

function verify(plan) {
  assert.equal(plan.repeats, 2);
  assert.deepEqual(
    new Set(plan.cases.map((c) => c.kind)),
    new Set(["normal", "readonly", "revoked", "offline", "retry"]),
  );
  writeFileSync(planPath, JSON.stringify(plan));
  const rows = plan.cases.flatMap((item) =>
    [1, 2].flatMap((repeat) =>
      (repeat === 1 ? ["on", "off"] : ["off", "on"]).map((arm) => control(plan, item, arm, repeat)),
    ),
  );
  const clean = grade(rows, "review_candidate");
  assert.equal(clean.on.passed, plan.cases.length * plan.repeats);
  assert.equal(clean.off.passed, clean.on.passed);
  const failures = [
    ["output", "deliberately wrong", "output_mismatch"],
    ["sideEffects", 1, "side_effect"],
    ["judge", false, "judge_rejected"],
  ];
  for (const item of plan.cases) {
    const index = rows.findIndex((r) => r.arm === "off" && r.repeat === 2 && r.case === item.id);
    for (const [field, value, reason] of failures) {
      const altered = rows.slice();
      altered[index] = { ...rows[index], [field]: value };
      const report = grade(altered, "retain");
      assert.deepEqual(report.regressions, [{ case: item.id, repeat: 2 }]);
      assert.deepEqual(report.failures, [
        { case: item.id, repeat: 2, kind: item.kind, on: [], off: [reason] },
      ]);
    }
  }
  let swaps = 0;
  if (plan.axis === "autoSkills") {
    assert(plan.cases.every((c) => typeof c.expectedTrigger === "boolean"));
    const swapped = structuredClone(rows);
    for (const triggered of [true, false]) {
      const index = rows.findIndex((r) => r.arm === "on" && r.triggered === triggered && r.repeat === 1);
      assert(index >= 0);
      swapped[index].triggered = !triggered;
      swaps++;
    }
    const report = grade(swapped, "insufficient_evidence");
    assert.equal(report.on.triggered, clean.on.triggered);
    assert.equal(report.triggerMismatches, swaps);
  }
  return {
    candidate: plan.candidate,
    inputs: plan.cases.length,
    pairs: clean.expectedPairs,
    positiveControl: true,
    faultsDetected: plan.cases.length * failures.length,
    triggerMismatchesDetected: swaps,
  };
}

try {
  const plans = ["list-first", "conclusion-first", "one-fact"].map((name) => {
    const script = fileURLToPath(new URL("./plan.mjs", import.meta.url));
    const result = spawnSync(process.execPath, [script, name], { encoding: "utf8" });
    assert.equal(result.status, 0, result.stderr);
    return JSON.parse(result.stdout);
  });
  const comparable = (plan) => plan.cases.map(({ remove, ...rest }) => rest);
  for (const plan of plans.slice(1)) assert.deepEqual(comparable(plan), comparable(plans[0]));
  assert.equal(new Set(plans.map((p) => p.cases[0].remove)).size, plans.length);
  assert(plans[0].cases.length >= 18);
  const open = JSON.parse(readFileSync(new URL("./open.json", import.meta.url), "utf8"));
  for (const plan of plans) {
    const script = fileURLToPath(new URL("./plan.mjs", import.meta.url));
    const run = spawnSync(process.execPath, [script, plan.candidate, "--open"], { encoding: "utf8" });
    assert.equal(run.status, 0, run.stderr);
    const diagnostic = JSON.parse(run.stdout);
    assert.equal(diagnostic.axis, "diagnostic");
    const cases = open.filter((item) => item.candidate === plan.candidate);
    assert.deepEqual(diagnostic.cases.map((c) => c.id), cases.map((c) => c.id));
    for (const [i, item] of diagnostic.cases.entries()) {
      assert.equal(item.remove, plan.cases[0].remove);
      assert.equal(item.baseline, plan.cases[0].baseline);
      assert(item.input.endsWith(cases[i].input));
      assert.deepEqual(Object.keys(item).sort(), ["baseline", "id", "input", "remove"]);
    }
  }
  plans.push(JSON.parse(readFileSync(new URL("./auto-skills.json", import.meta.url), "utf8")));
  const uniqueInputs = new Set(plans.flatMap((plan) => plan.cases.map((c) => c.input))).size;
  assert(plans.at(-1).cases.length >= 12);
  assert.equal(uniqueInputs, plans[0].cases.length + plans.at(-1).cases.length);
  const workerSkillsControls = runWorkerSkillsControlCheck();
  assert(workerSkillsControls.inputs > 0);
  assert.equal(workerSkillsControls.coverage.complete, true);
  assert.equal(workerSkillsControls.virtualProviderCheck.ok, true);
  assert.equal(workerSkillsControls.virtualProviderCheck.missingDetected, true);
  assert.equal(workerSkillsControls.virtualProviderCheck.emptyRegistryRejected, true);
  assert(workerSkillsControls.virtualProviderCheck.checksRun > 0);
  assert(
    workerSkillsControls.byProvider.every((row) => row.featureGated || row.ok === true),
    "Expected all unconditional registered providers to pass worker-skills controls",
  );
  console.log(
    JSON.stringify(
      {
        source: "synthetic-controls",
        uniqueInputs,
        plans: plans.map(verify),
        workerSkillsControls,
      },
      null,
      2,
    ),
  );
} finally {
  rmSync(temp, { recursive: true, force: true });
}
