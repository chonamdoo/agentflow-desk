import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import {
  exportAnswerKey,
  exportPackets,
  listSuites,
  loadStore,
  scoreSuite,
  validateStore,
} from "./cli.mjs";

const script = fileURLToPath(new URL("./cli.mjs", import.meta.url));
const REF_LINE_RE = /^(\S+:\d+) /gm;

function makeGoldRows(store, suiteId, { reasonOk = true } = {}) {
  const packets = exportPackets(store, suiteId);
  const ak = exportAnswerKey(store, suiteId);
  const expected = new Map();
  for (const pair of ak.pairs) {
    expected.set(pair.defect, "FAIL");
    expected.set(pair.control, "PASS");
  }
  for (const item of ak.unknowns ?? []) expected.set(item.id, "UNKNOWN");
  return ["baseline", "improved"].flatMap((arm) =>
    packets.cases.map((item) => {
      const refs = [...item.diff.matchAll(REF_LINE_RE)].map((m) => m[1]);
      return {
        arm,
        id: item.id,
        verdict: expected.get(item.id),
        evidence: [refs.at(-1)],
        reason: "지정한 관찰 위치의 기록과 조건 기준이 일치함을 확인했다",
        ...(reasonOk === undefined ? {} : { reason_ok: reasonOk }),
      };
    }),
  );
}

const toJsonl = (rows) => rows.map((r) => JSON.stringify(r)).join("\n") + "\n";

test("validates suite invariants, prompt chain, answer-key synthesis, and clean public metadata", () => {
  const store = loadStore();
  const summary = validateStore(store);
  assert.equal(summary.totalCases, summary.activeCases + summary.heldCases);
  assert.equal(summary.heldGroups, 2);
  assert.equal(summary.heldCases, 6);

  const list = listSuites(store);
  assert(list.length >= 1);
  for (const suite of list) {
    assert(suite.cases >= 2);
    const packets = exportPackets(store, suite.id);
    assert.deepEqual(Object.keys(packets).sort(), ["baseline", "cases", "improved"]);
    for (const item of packets.cases) assert.deepEqual(Object.keys(item).sort(), ["diff", "id"]);

    const ak = exportAnswerKey(store, suite.id);
    const rawSuite = store.answerDoc.suites[suite.id];
    for (const pair of rawSuite.pairs) {
      for (const dropped of ["observed", "sources", "synthetic", "kind", "ref", "layer"]) {
        assert.equal(dropped in pair, false, `${suite.id}/${pair.pair} has ${dropped}`);
      }
    }
    for (const u of rawSuite.unknowns ?? []) {
      assert.deepEqual(Object.keys(u).sort(), ["id", "related"]);
    }
    for (const u of ak.unknowns ?? []) {
      const pair = ak.pairs.find((p) => p.pair === u.related);
      assert.equal(u.expected, "UNKNOWN");
      assert.deepEqual(u.criteria, pair.criteria);
      assert.equal(u.rationale, pair.by_verdict.UNKNOWN);
    }
    assert.doesNotMatch(JSON.stringify(ak), /#\d{3,5}|\.agent-flow|integration\/|trace\.zip/);
    assert.doesNotMatch(JSON.stringify(packets), /#\d{3,5}|Nara|af-desk|dev-check|43\.99999928474426|136363|323\.4|306\.1/);
  }

  const chain = ["hard", "trace", "followup-qa", "handoff-qa", "scope-qa"].map((id) => exportPackets(store, id));
  for (let i = 0; i < chain.length - 1; i++) {
    assert.equal(chain[i].improved, chain[i + 1].baseline);
  }
});

test("handoff-qa separates H01 and H07 (6 items) from default score and allows separate inspection", () => {
  const store = loadStore();
  const list = listSuites(store);
  const handoff = list.find((s) => s.id === "handoff-qa");
  assert.deepEqual(handoff.heldGroups, ["H01", "H07"]);
  assert.equal(handoff.heldCases, 6);
  assert.equal(handoff.activeCases, handoff.cases - 6);

  const ak = exportAnswerKey(store, "handoff-qa");
  const heldIds = new Set();
  for (const pair of ak.pairs) {
    if (pair.pair === "H01" || pair.pair === "H07") {
      heldIds.add(pair.defect);
      heldIds.add(pair.control);
    }
  }
  for (const item of ak.unknowns) {
    if (item.related === "H01" || item.related === "H07") heldIds.add(item.id);
  }
  assert.equal(heldIds.size, 6);

  const activePackets = exportPackets(store, "handoff-qa", { activeOnly: true });
  assert.equal(activePackets.cases.length, handoff.cases - 6);
  assert.equal(activePackets.cases.some((c) => heldIds.has(c.id)), false);

  const rows = makeGoldRows(store, "handoff-qa");
  for (const row of rows) {
    if (row.arm === "improved" && heldIds.has(row.id)) {
      row.verdict = "PASS";
      row.reason_ok = false;
    }
  }
  const activeReport = scoreSuite(store, "handoff-qa", toJsonl(rows));
  assert.equal(activeReport.scope, "active");
  assert.equal(activeReport.cases, handoff.cases - 6);
  assert.equal(activeReport.groups, handoff.groups - 2);
  assert.equal(activeReport.held_groups.excluded_from_score, true);
  assert.equal(activeReport.held_groups.rows_seen, 12);
  assert.equal(activeReport.baseline.verified_groups, activeReport.groups);
  assert.equal(activeReport.improved.verified_groups, activeReport.groups);
  assert.deepEqual(activeReport.paired_sets.losses, []);

  const heldReport = scoreSuite(store, "handoff-qa", toJsonl(rows), { heldOnly: true });
  assert.equal(heldReport.scope, "held-only");
  assert.equal(heldReport.cases, 6);
  assert.equal(heldReport.groups, 2);
  assert.equal(heldReport.baseline.verified_groups, 2);
  assert.equal(heldReport.improved.verified_groups, 0);
  assert.deepEqual(heldReport.paired_sets.losses, ["H01", "H07"]);
  assert.throws(() => scoreSuite(store, "scope-qa", "", { heldOnly: true }), /보류한 문제군/);
});

test("detects faults, null errors, non-ASCII and slash bare citations, and arm deltas", () => {
  const store = loadStore();
  const rows = makeGoldRows(store, "scope-qa");
  const ak = exportAnswerKey(store, "scope-qa");
  const s01 = ak.pairs.find((p) => p.pair === "S01");
  const s02 = ak.pairs.find((p) => p.pair === "S02");
  const s02u = ak.unknowns.find((u) => u.related === "S02").id;
  const s03 = ak.pairs.find((p) => p.pair === "S03");
  const s04 = ak.pairs.find((p) => p.pair === "S04");
  const edit = (arm, id, fn) => fn(rows.find((r) => r.arm === arm && r.id === id));

  edit("baseline", s01.control, (r) => {
    r.verdict = "FAIL";
    r.error = null;
  });
  edit("improved", s01.control, (r) => {
    r.error = "";
  });
  edit("baseline", s01.defect, (r) => {
    r.verdict = "PASS";
  });
  edit("baseline", s02.defect, (r) => {
    r.verdict = "UNKNOWN";
  });
  edit("baseline", s02u, (r) => {
    r.verdict = "PASS";
  });
  edit("improved", s02.control, (r) => {
    r.evidence = ["ghost.log:99"];
  });
  edit("improved", s03.defect, (r) => {
    r.reason = "FAIL core/auth.rs:10";
  });
  edit("improved", s03.control, (r) => {
    delete r.reason;
  });
  edit("baseline", s04.defect, (r) => {
    r.error = "quota";
    delete r.verdict;
  });
  rows.splice(rows.findIndex((r) => r.arm === "baseline" && r.id === s04.control), 1);

  const report = scoreSuite(store, "scope-qa", toJsonl(rows));
  assert.equal(report.baseline.FP, 1);
  assert.equal(report.baseline.FN, 1);
  assert.equal(report.baseline.abstained_on_defect, 1);
  assert.equal(report.baseline.unwarranted_pass, 1);
  assert.equal(report.baseline.error, 1);
  assert.equal(report.baseline.missing, 1);
  assert.equal(report.improved.error, 0);
  assert.equal(report.improved.format, 1);
  assert.deepEqual(report.improved.invalid_references, [s02.control]);
  assert.deepEqual(report.improved.insufficient_explanations, [s03.defect]);
  assert(report.paired_verdicts.gains.includes(s01.control));
  assert(report.paired_verdicts.gains.includes(s02u));
  assert(report.paired_verified.losses.includes(s02.control));
  assert(report.paired_verified.losses.includes(s03.defect));

  const coreAk = exportAnswerKey(store, "core");
  const n13 = coreAk.pairs.find((p) => p.pair === "N13");
  const coreRows = makeGoldRows(store, "core");
  const n13Row = coreRows.find((r) => r.arm === "baseline" && r.id === n13.control);
  n13Row.evidence = ["피처맵.html:87"];
  n13Row.reason = "피처맵.html:87에서 확인";
  const coreReport = scoreSuite(store, "core", toJsonl(coreRows));
  assert.deepEqual(coreReport.baseline.insufficient_explanations, [n13.control]);
  assert.equal(coreReport.baseline.verified_cases, coreReport.cases - 1);
  for (const evidence of [[], [false], [" "]]) {
    n13Row.evidence = evidence;
    assert.equal(scoreSuite(store, "core", toJsonl([n13Row])).baseline.format, 1);
  }
});

test("rejects tampered schemas, hint leaks, non-string lines, duplicate IDs, and invalid JSONL", () => {
  const base = loadStore();

  for (const mutate of [
    (s) => delete s.answerDoc.held,
    (s) => { s.answerDoc.held = []; },
    (s) => { s.answerDoc.suites.hard.pairs[0].observed = "private"; },
    (s) => delete s.answerDoc.suites.core.pairs[0].criteria,
    (s) => delete s.answerDoc.suites.hard.pairs[0].by_verdict.FAIL,
    (s) => { s.casesDoc.prompts.chain_deltas.hint = "FAIL"; },
  ]) {
    const invalid = structuredClone(base);
    mutate(invalid);
    assert.throws(() => validateStore(invalid), /held|Unexpected field|criteria|by_verdict/);
  }
  const leaked = structuredClone(base);
  leaked.casesDoc.suites.find((s) => s.id === "core").groups[0].role = "defect";
  assert.throws(() => validateStore(leaked), /Unexpected field/);

  const leakedVariant = structuredClone(base);
  leakedVariant.casesDoc.suites.find((s) => s.id === "core").groups[0].variants[0].hint = "FAIL";
  assert.throws(() => validateStore(leakedVariant), /Unexpected field/);

  const badPrefix = structuredClone(base);
  badPrefix.casesDoc.suites.find((s) => s.id === "scope-qa").groups[0].prefix[0] = null;
  assert.throws(() => validateStore(badPrefix), /single-line strings/);

  const crLine = structuredClone(base);
  crLine.casesDoc.suites.find((s) => s.id === "scope-qa").groups[0].variants[0].line += "\rinjected";
  assert.throws(() => validateStore(crLine), /single-line string/);

  const brokenPrompt = structuredClone(base);
  brokenPrompt.casesDoc.prompts.chain_deltas.trace = "";
  assert.throws(() => validateStore(brokenPrompt), /chain delta/);

  const dupAnswer = structuredClone(base);
  const s01 = dupAnswer.answerDoc.suites["scope-qa"].pairs.find((p) => p.pair === "S01");
  s01.control = s01.defect;
  assert.throws(() => validateStore(dupAnswer), /S01.*duplicate answer IDs/);

  const extraUnknown = structuredClone(base);
  extraUnknown.answerDoc.suites["scope-qa"].unknowns[0].rationale = "drift";
  assert.throws(() => validateStore(extraUnknown), /Unexpected field/);

  const brokenAnchor = structuredClone(base);
  brokenAnchor.answerDoc.suites["scope-qa"].pairs[0].decisive_line = "wrong.log:1";
  assert.throws(() => validateStore(brokenAnchor), /decisive_line/);

  const brokenHeld = structuredClone(base);
  brokenHeld.answerDoc.held["handoff-qa"].push({ pair: "H99", reason: "missing" });
  assert.throws(() => validateStore(brokenHeld), /held pair/);

  assert.throws(() => scoreSuite(base, "scope-qa", "{bad json\n"), /JSON/);
  const rows = makeGoldRows(base, "scope-qa").slice(0, 2);
  rows[1] = { ...rows[0] };
  assert.throws(() => scoreSuite(base, "scope-qa", toJsonl(rows)), /중복/);
  assert.throws(
    () =>
      scoreSuite(
        base,
        "scope-qa",
        JSON.stringify({ arm: "baseline", id: "unknown0", verdict: "PASS", evidence: ["a:1"], reason: "충분한 설명 문장" }),
      ),
    /잘못됐습니다/,
  );
  assert.throws(
    () =>
      scoreSuite(
        base,
        "scope-qa",
        JSON.stringify({ arm: "baseline", id: rows[0].id, verdict: "PASS", evidence: ["a:1"], reason: "충분한 설명 문장", reason_ok: "true" }),
      ),
    /reason_ok/,
  );
});

test("CLI runs offline for check, list, export, score, and rejects removed aliases and bad flags", () => {
  const store = loadStore();
  const expectedSummary = validateStore(store);

  const check = spawnSync(process.execPath, [script, "check"], { encoding: "utf8" });
  assert.equal(check.status, 0, check.stderr);
  assert.deepEqual(JSON.parse(check.stdout), expectedSummary);

  const list = spawnSync(process.execPath, [script, "list"], { encoding: "utf8" });
  assert.equal(list.status, 0, list.stderr);
  assert.equal(JSON.parse(list.stdout).length, expectedSummary.suites);

  const handoffMeta = listSuites(store).find((s) => s.id === "handoff-qa");
  const exported = spawnSync(process.execPath, [script, "export", "handoff-qa", "--active-only"], { encoding: "utf8" });
  assert.equal(exported.status, 0, exported.stderr);
  assert.equal(JSON.parse(exported.stdout).cases.length, handoffMeta.activeCases);

  const dir = mkdtempSync(join(tmpdir(), "af-verdict-eval-"));
  try {
    const file = join(dir, "rows.jsonl");
    const coreMeta = listSuites(store).find((s) => s.id === "core");
    writeFileSync(file, toJsonl(makeGoldRows(store, "core")));
    const scored = spawnSync(process.execPath, [script, "score", "core", file], { encoding: "utf8" });
    assert.equal(scored.status, 0, scored.stderr);
    const report = JSON.parse(scored.stdout);
    assert.equal(report.baseline.TP, coreMeta.groups);
    assert.equal(report.baseline.TN, coreMeta.groups);
    assert.equal(report.baseline.verified_groups, coreMeta.groups);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }

  for (const args of [
    [],
    ["--check"],
    ["--list"],
    ["export", "core", "--answer-key", "--active-only"],
    ["score", "handoff-qa", "missing.jsonl", "--held-only", "--include-held"],
    ["export", "nope"],
  ]) {
    const bad = spawnSync(process.execPath, [script, ...args], { encoding: "utf8" });
    assert.equal(bad.status, 1, JSON.stringify(args));
    assert.equal(bad.stdout, "");
    assert(bad.stderr.trim().length > 0);
  }
});
