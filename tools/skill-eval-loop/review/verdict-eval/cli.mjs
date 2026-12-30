import { existsSync, readFileSync, realpathSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const ARMS = ["baseline", "improved"];
const VERDICTS = ["FAIL", "PASS", "UNKNOWN"];
const REF_LINE_RE = /^(\S+:\d+) /gm;
const REF_PREFIX_RE = /^(\S+:\d+) /;
const USAGE =
  "Usage: node cli.mjs check | list | export <suite> [--answer-key | --active-only] | score <suite> <results.jsonl> [--held-only | --include-held]";

const readJson = (path) => JSON.parse(readFileSync(path, "utf8"));
const isObj = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
const isNonEmpty = (v) => typeof v === "string" && v.trim().length > 0;
const intersect = (a, b) => new Set([...a].filter((x) => b.has(x)));
const diffSets = (a, b) => [...a].filter((x) => !b.has(x)).sort();

function assertKeys(obj, allowed, label) {
  if (!isObj(obj)) throw new Error(`${label} must be a JSON object`);
  const set = new Set(allowed);
  for (const key of Object.keys(obj)) {
    if (!set.has(key)) throw new Error(`Unexpected field in ${label}: ${key}`);
  }
}

function assertLineArray(lines, label) {
  if (!Array.isArray(lines)) throw new Error(`${label} must be an array`);
  for (const line of lines) {
    if (typeof line !== "string" || /[\r\n]/.test(line)) {
      throw new Error(`${label} entries must be single-line strings`);
    }
  }
}

export function loadStore(dir = HERE) {
  return {
    casesDoc: readJson(join(dir, "cases.json")),
    answerDoc: readJson(join(dir, "answer-key.json")),
  };
}

export function resolvePrompts(prompts, spec) {
  if (!isObj(prompts) || !isObj(spec)) throw new Error("Invalid prompt specification");
  if (typeof spec.base !== "string" || !isNonEmpty(prompts[spec.base])) {
    throw new Error(`Unknown base prompt: ${String(spec.base)}`);
  }
  if ("delta" in spec && !("chain" in spec)) {
    assertKeys(spec, ["base", "delta"], "prompt spec");
    if (!isNonEmpty(prompts[spec.delta])) throw new Error(`Unknown delta prompt: ${String(spec.delta)}`);
    const baseline = prompts[spec.base];
    return { baseline, improved: `${baseline}\n${prompts[spec.delta]}` };
  }
  if ("chain" in spec && !("delta" in spec)) {
    assertKeys(spec, ["base", "chain"], "prompt spec");
    if (!Array.isArray(spec.chain) || spec.chain.length === 0 || !isObj(prompts.chain_deltas)) {
      throw new Error("Invalid chain prompt specification");
    }
    const parts = [prompts[spec.base]];
    for (const step of spec.chain) {
      if (!isNonEmpty(prompts.chain_deltas[step])) throw new Error(`Unknown chain delta: ${String(step)}`);
      parts.push(prompts.chain_deltas[step]);
    }
    return { baseline: parts.slice(0, -1).join("\n"), improved: parts.join("\n") };
  }
  throw new Error("Prompt spec must define either delta or chain");
}

function rebuildDiff(group, variant) {
  assertLineArray(group.prefix, `group ${group.group}.prefix`);
  assertLineArray(group.suffix, `group ${group.group}.suffix`);
  if (typeof variant.line !== "string" || /[\r\n]/.test(variant.line)) {
    throw new Error(`Variant ${String(variant.id)} line must be a single-line string`);
  }
  return [...group.prefix, variant.line, ...group.suffix].join("\n");
}

const extractRefs = (text) => new Set([...text.matchAll(REF_LINE_RE)].map((m) => m[1]));

function indexSuite(store, suiteId) {
  const { casesDoc, answerDoc } = store;
  const caseSuite = casesDoc.suites?.find((s) => s.id === suiteId);
  const answerSuite = answerDoc.suites?.[suiteId];
  if (!caseSuite || !answerSuite) throw new Error(`Unknown suite: ${suiteId}`);
  assertKeys(caseSuite, ["id", "prompt", "caseOrder", "groups"], `suite ${suiteId}`);

  const { baseline, improved } = resolvePrompts(casesDoc.prompts, caseSuite.prompt);
  if (!improved.startsWith(`${baseline}\n`)) {
    throw new Error(`${suiteId}: improved prompt must start with baseline and newline`);
  }

  const diffById = new Map();
  const groupByName = new Map();
  if (!Array.isArray(caseSuite.groups) || caseSuite.groups.length === 0) {
    throw new Error(`${suiteId}: groups must be a non-empty array`);
  }
  for (const group of caseSuite.groups) {
    assertKeys(group, ["group", "prefix", "suffix", "variants"], `${suiteId} group`);
    if (!isNonEmpty(group.group) || groupByName.has(group.group)) {
      throw new Error(`${suiteId}: invalid or duplicate group name ${String(group.group)}`);
    }
    if (!Array.isArray(group.variants) || group.variants.length < 2) {
      throw new Error(`${suiteId}/${group.group}: expected at least 2 variants`);
    }
    const entries = [];
    const seenLines = new Set();
    for (const variant of group.variants) {
      assertKeys(variant, ["id", "line"], `${suiteId}/${group.group} variant`);
      if (!isNonEmpty(variant.id) || diffById.has(variant.id)) {
        throw new Error(`${suiteId}/${group.group}: invalid or duplicate case ID ${String(variant.id)}`);
      }
      if (seenLines.has(variant.line)) {
        throw new Error(`${suiteId}/${group.group}: duplicate variant line`);
      }
      seenLines.add(variant.line);
      const diff = rebuildDiff(group, variant);
      diffById.set(variant.id, diff);
      entries.push({ id: variant.id, diff });
    }
    groupByName.set(group.group, entries);
  }

  const order = caseSuite.caseOrder;
  if (!Array.isArray(order) || order.length !== diffById.size || new Set(order).size !== order.length) {
    throw new Error(`${suiteId}: caseOrder does not match variants`);
  }
  for (const id of order) {
    if (!diffById.has(id)) throw new Error(`${suiteId}: caseOrder references unknown ID ${String(id)}`);
  }

  assertKeys(answerSuite, ["version", "pairs", "unknowns"], "answer-key.json " + suiteId);
  const { version, pairs, unknowns = [] } = answerSuite;
  if (![1, 2, 3].includes(version) || !Array.isArray(pairs) || !Array.isArray(unknowns)) {
    throw new Error(suiteId + ": invalid answer version, pairs or unknowns");
  }
  const fields = ["pair", "topic", "defect", "control", "criteria", version === 1 ? "rationale" : "by_verdict"];
  if (version === 3) fields.push("decisive_line");
  const unknownByPair = new Map();
  for (const item of unknowns) {
    assertKeys(item, ["id", "related"], `${suiteId} unknown`);
    if (!isNonEmpty(item.related) || !isNonEmpty(item.id) || unknownByPair.has(item.related)) {
      throw new Error(`${suiteId}: invalid or duplicate unknown entry`);
    }
    unknownByPair.set(item.related, item.id);
  }

  const expectedById = new Map();
  const groupIds = new Map();
  const decisiveById = new Map();
  const refsById = new Map();
  const seenPairs = new Set();

  for (const pair of pairs) {
    assertKeys(pair, fields, suiteId + " answer pair");
    const name = pair.pair;
    if (!isNonEmpty(pair.topic) || !Array.isArray(pair.criteria) || !pair.criteria.length || !pair.criteria.every(isNonEmpty)) {
      throw new Error(suiteId + "/" + name + ": topic and non-empty criteria required");
    }
    if (version === 1) {
      if (!isNonEmpty(pair.rationale)) throw new Error(suiteId + "/" + name + ": rationale required");
    } else {
      const verdicts = unknownByPair.has(name) ? VERDICTS : ["FAIL", "PASS"];
      const label = suiteId + "/" + name + " by_verdict";
      assertKeys(pair.by_verdict, verdicts, label);
      if (!verdicts.every((key) => isNonEmpty(pair.by_verdict[key]))) throw new Error(label + " incomplete");
    }
    if (!isNonEmpty(name) || seenPairs.has(name) || !groupByName.has(name)) {
      throw new Error(`${suiteId}: answer pair ${String(name)} missing or mismatched in cases`);
    }
    seenPairs.add(name);
    const ids = [pair.defect, pair.control];
    if (unknownByPair.has(name)) {
      if (version === 1) throw new Error(suiteId + ": UNKNOWN requires a by_verdict answer");
      ids.push(unknownByPair.get(name));
    }
    if (new Set(ids).size !== ids.length) {
      throw new Error(`${suiteId}/${name}: duplicate answer IDs in group`);
    }
    expectedById.set(pair.defect, "FAIL");
    expectedById.set(pair.control, "PASS");
    if (ids.length === 3) expectedById.set(ids[2], "UNKNOWN");

    const entries = groupByName.get(name);
    const rawIds = new Set(entries.map((e) => e.id));
    if (ids.length !== rawIds.size || ids.some((id) => !rawIds.has(id))) {
      throw new Error(`${suiteId}/${name}: answer IDs do not match case variants`);
    }

    const linesByCase = entries.map((e) => e.diff.split("\n"));
    if (new Set(linesByCase.map((l) => l.length)).size !== 1) {
      throw new Error(`${suiteId}/${name}: variants must have identical line counts`);
    }
    const diffCols = [];
    for (let i = 0; i < linesByCase[0].length; i++) {
      if (new Set(linesByCase.map((l) => l[i])).size !== 1) diffCols.push(i);
    }
    if (diffCols.length !== 1) throw new Error(`${suiteId}/${name}: variants must differ on exactly 1 line`);
    const deltaLines = linesByCase.map((l) => l[diffCols[0]]);
    if (new Set(deltaLines).size !== deltaLines.length) {
      throw new Error(`${suiteId}/${name}: differing lines must be distinct`);
    }
    const prefixes = deltaLines.map((l) => l.match(REF_PREFIX_RE)?.[1] ?? null);
    if (prefixes.some((p) => !p) || new Set(prefixes).size !== 1) {
      throw new Error(`${suiteId}/${name}: differing line must share a file:line prefix`);
    }
    const anchor = prefixes[0];
    if (version === 3 && pair.decisive_line !== anchor) {
      throw new Error(`${suiteId}/${name}: decisive_line ${pair.decisive_line} does not match ${anchor}`);
    }

    const refSets = entries.map((e) => extractRefs(e.diff));
    const firstRefs = refSets[0];
    if (firstRefs.size === 0 || refSets.some((s) => s.size !== firstRefs.size || [...s].some((r) => !firstRefs.has(r)))) {
      throw new Error(`${suiteId}/${name}: citation positions differ across variants`);
    }
    groupIds.set(name, ids);
    for (const id of ids) {
      decisiveById.set(id, anchor);
      refsById.set(id, firstRefs);
    }
  }

  for (const rel of unknownByPair.keys()) {
    if (!seenPairs.has(rel)) throw new Error(`${suiteId}: unknown references missing pair ${rel}`);
  }
  if (seenPairs.size !== groupByName.size || expectedById.size !== diffById.size) {
    throw new Error(`${suiteId}: case and answer sets do not match`);
  }
  if (new Set(diffById.values()).size !== diffById.size) {
    throw new Error(`${suiteId}: duplicate reconstructed diff detected`);
  }

  const heldEntries = Object.hasOwn(answerDoc.held, suiteId) ? answerDoc.held[suiteId] : [];
  if (!Array.isArray(heldEntries)) throw new Error(`held.${suiteId} must be an array`);
  const heldPairReasons = new Map();
  const heldCaseIds = new Set();
  for (const entry of heldEntries) {
    assertKeys(entry, ["pair", "reason"], `held.${suiteId}`);
    if (!isNonEmpty(entry.pair) || !isNonEmpty(entry.reason) || !groupIds.has(entry.pair) || heldPairReasons.has(entry.pair)) {
      throw new Error(`${suiteId}: invalid or duplicate held pair ${String(entry?.pair)}`);
    }
    heldPairReasons.set(entry.pair, entry.reason);
    for (const id of groupIds.get(entry.pair)) heldCaseIds.add(id);
  }

  return {
    id: suiteId,
    baseline,
    improved,
    order,
    diffById,
    expectedById,
    groupIds,
    decisiveById,
    refsById,
    hasUnknowns: unknowns.length > 0,
    heldPairReasons,
    heldCaseIds,
  };
}

export function validateStore(store) {
  const { casesDoc, answerDoc } = store;
  assertKeys(casesDoc, ["version", "prompts", "suites"], "cases.json");
  assertKeys(casesDoc.prompts, ["core_base", "core_delta", "chain_base", "chain_deltas"], "cases.json prompts");
  assertKeys(answerDoc, ["version", "suites", "held"], "answer-key.json");
  if (casesDoc.version !== 1 || answerDoc.version !== 1) throw new Error("Unsupported document version");
  if (!isObj(answerDoc.held)) throw new Error("answer-key.json held must be an object");
  if (!isObj(answerDoc.suites)) throw new Error("answer-key.json suites must be an object");
  if (!Array.isArray(casesDoc.suites) || casesDoc.suites.length === 0) {
    throw new Error("cases.json must contain a non-empty suites array");
  }
  const seenSuiteIds = new Set();
  const globalIds = new Set();
  const globalDiffs = new Set();
  const indexed = [];
  for (const suite of casesDoc.suites) {
    if (!isObj(suite) || !isNonEmpty(suite.id) || seenSuiteIds.has(suite.id)) {
      throw new Error(`Invalid or duplicate suite ID: ${String(suite?.id)}`);
    }
    seenSuiteIds.add(suite.id);
    const info = indexSuite(store, suite.id);
    for (const [id, diff] of info.diffById.entries()) {
      if (globalIds.has(id)) throw new Error(`Duplicate case ID across suites: ${id}`);
      if (globalDiffs.has(diff)) throw new Error(`Duplicate diff across suites: ${id}`);
      globalIds.add(id);
      globalDiffs.add(diff);
    }
    indexed.push(info);
  }
  assertKeys(answerDoc.suites, seenSuiteIds, "answer-key.json suites");
  assertKeys(answerDoc.held, seenSuiteIds, "answer-key.json held");
  const usedSteps = casesDoc.suites.flatMap((suite) => suite.prompt.chain ?? []);
  assertKeys(casesDoc.prompts.chain_deltas, usedSteps, "chain deltas");
  const totalCases = indexed.reduce((n, s) => n + s.diffById.size, 0);
  const heldCases = indexed.reduce((n, s) => n + s.heldCaseIds.size, 0);
  return {
    suites: indexed.length,
    totalCases,
    activeCases: totalCases - heldCases,
    heldGroups: indexed.reduce((n, s) => n + s.heldPairReasons.size, 0),
    heldCases,
    suiteCounts: Object.fromEntries(indexed.map((s) => [s.id, s.diffById.size])),
  };
}

export function listSuites(store) {
  return store.casesDoc.suites.map((suite) => {
    const info = indexSuite(store, suite.id);
    return {
      id: info.id,
      cases: info.diffById.size,
      groups: info.groupIds.size,
      unknowns: [...info.expectedById.values()].filter((v) => v === "UNKNOWN").length,
      activeCases: info.diffById.size - info.heldCaseIds.size,
      heldGroups: [...info.heldPairReasons.keys()],
      heldCases: info.heldCaseIds.size,
    };
  });
}

export function exportPackets(store, suiteId, { activeOnly = false } = {}) {
  const info = indexSuite(store, suiteId);
  const ids = activeOnly ? info.order.filter((id) => !info.heldCaseIds.has(id)) : info.order;
  return {
    baseline: info.baseline,
    improved: info.improved,
    cases: ids.map((id) => ({ id, diff: info.diffById.get(id) })),
  };
}

export function exportAnswerKey(store, suiteId) {
  indexSuite(store, suiteId);
  const raw = structuredClone(store.answerDoc.suites[suiteId]);
  if (Array.isArray(raw.unknowns)) {
    const byPair = new Map(raw.pairs.map((p) => [p.pair, p]));
    raw.unknowns = raw.unknowns.map((u) => {
      const pair = byPair.get(u.related);
      return {
        id: u.id,
        related: u.related,
        expected: "UNKNOWN",
        criteria: structuredClone(pair.criteria),
        rationale: pair.by_verdict.UNKNOWN,
      };
    });
  }
  return raw;
}

function hasExplanation(row) {
  if (typeof row.reason !== "string") return false;
  const plain = row.reason.replace(/\b(?:pass|fail|unknown)\b|\S+:\d+\S*/gi, " ");
  const words = plain.match(/[\p{L}\p{N}]+/gu) ?? [];
  return new Set(words.map((w) => w.toLowerCase())).size >= 2 && /\p{L}/u.test(plain);
}

function parseRows(jsonlText, info) {
  const rows = new Map();
  for (const [i, line] of jsonlText.split(/\r?\n/).entries()) {
    if (!line.trim()) continue;
    let row;
    try {
      row = JSON.parse(line);
    } catch {
      throw new Error(`${i + 1}행이 올바른 JSON이 아닙니다.`);
    }
    if (!isObj(row)) throw new Error(`${i + 1}행은 JSON 객체여야 합니다.`);
    if (!ARMS.includes(row.arm) || typeof row.id !== "string" || !info.diffById.has(row.id)) {
      throw new Error(`${i + 1}행의 조건 또는 ID가 잘못됐습니다.`);
    }
    const key = `${row.arm}\0${row.id}`;
    if (rows.has(key)) throw new Error(`${i + 1}행의 조건과 ID가 중복됩니다.`);
    if ("reason_ok" in row && typeof row.reason_ok !== "boolean") {
      throw new Error(`${i + 1}행의 reason_ok는 true 또는 false여야 합니다.`);
    }
    rows.set(key, row);
  }
  return rows;
}

function assess(rows, arm, id, refsById) {
  const row = rows.get(`${arm}\0${id}`);
  if (!row) return { status: "missing", cited: false, reasonOk: null, row: null };
  if (row.error !== undefined && row.error !== null && row.error !== false && row.error !== "") {
    return { status: "error", cited: false, reasonOk: null, row };
  }
  const ok = VERDICTS.includes(row.verdict) && isNonEmpty(row.reason)
    && Array.isArray(row.evidence) && row.evidence.length > 0 && row.evidence.every(isNonEmpty);
  if (!ok) return { status: "format", cited: false, reasonOk: null, row };
  const refs = refsById.get(id);
  const cited = row.evidence.every((item) => refs.has(item));
  return { status: row.verdict, cited, reasonOk: "reason_ok" in row ? row.reason_ok : null, row };
}

export function scoreSuite(store, suiteId, jsonlText, { heldOnly = false, includeHeld = false } = {}) {
  if (heldOnly && includeHeld) throw new Error("Cannot combine --held-only and --include-held");
  const info = indexSuite(store, suiteId);
  if (heldOnly && info.heldPairReasons.size === 0) {
    throw new Error(`${suiteId}에는 보류한 문제군이 없습니다.`);
  }
  const rows = parseRows(jsonlText, info);
  const scope = heldOnly ? "held-only" : includeHeld ? "all-including-held" : "active";
  const activeGroups = [...info.groupIds.entries()].filter(([name]) => {
    const isHeld = info.heldPairReasons.has(name);
    return heldOnly ? isHeld : includeHeld ? true : !isHeld;
  });
  const targetIds = activeGroups.flatMap(([, ids]) => ids);
  const expectedVerdicts =
    info.hasUnknowns || targetIds.some((id) => info.expectedById.get(id) === "UNKNOWN") ? VERDICTS : ["FAIL", "PASS"];
  const cols = [...VERDICTS, "missing", "error", "format"];

  let heldRowsSeen = 0;
  for (const arm of ARMS) {
    for (const id of info.heldCaseIds) {
      if (rows.has(`${arm}\0${id}`)) heldRowsSeen++;
    }
  }

  const report = {
    suite: suiteId,
    scope,
    cases: targetIds.length,
    groups: activeGroups.length,
    held_groups: {
      count: info.heldPairReasons.size,
      cases: info.heldCaseIds.size,
      pairs: [...info.heldPairReasons.keys()],
      ids: [...info.heldCaseIds].sort(),
      reasons: Object.fromEntries(info.heldPairReasons.entries()),
      excluded_from_score: scope === "active",
      rows_seen: heldRowsSeen,
    },
  };

  const scores = {};
  for (const arm of ARMS) {
    const matrix = new Map();
    const cell = (exp, got) => matrix.get(`${exp}\0${got}`) ?? 0;
    const valid = new Set();
    const correct = new Set();
    const reviewed = new Set();
    const cited = new Set();
    const bare = new Set();
    const verified = new Set();
    const direct = new Set();
    const notScored = {};
    const rejectedReasons = [];

    for (const id of targetIds) {
      const exp = info.expectedById.get(id);
      const res = assess(rows, arm, id, info.refsById);
      matrix.set(`${exp}\0${res.status}`, cell(exp, res.status) + 1);
      if (!VERDICTS.includes(res.status)) {
        notScored[id] = res.status;
        continue;
      }
      valid.add(id);
      if (res.status === exp) correct.add(id);
      if (res.cited) {
        cited.add(id);
        if (res.row.evidence.includes(info.decisiveById.get(id))) direct.add(id);
      }
      const okExp = hasExplanation(res.row);
      if (!okExp) bare.add(id);
      if (res.reasonOk !== null) {
        reviewed.add(id);
        if (res.reasonOk === false) rejectedReasons.push(id);
        if (res.status === exp && res.cited && okExp && res.reasonOk === true) verified.add(id);
      }
    }

    const sumCol = (col) => expectedVerdicts.reduce((n, exp) => n + cell(exp, col), 0);
    scores[arm] = { valid, correct, reviewed, verified };
    report[arm] = {
      verified_groups: activeGroups.filter(([, ids]) => ids.every((id) => verified.has(id))).length,
      verified_cases: verified.size,
      verified_by_set: Object.fromEntries(activeGroups.map(([n, ids]) => [n, ids.filter((id) => verified.has(id)).length])),
      by_expected: Object.fromEntries(expectedVerdicts.map((e) => [e, Object.fromEntries(cols.map((c) => [c, cell(e, c)]))])),
      TP: cell("FAIL", "FAIL"),
      FN: cell("FAIL", "PASS"),
      TN: cell("PASS", "PASS"),
      FP: cell("PASS", "FAIL"),
      abstained_on_defect: cell("FAIL", "UNKNOWN"),
      abstained_on_control: cell("PASS", "UNKNOWN"),
      correct_unknown: cell("UNKNOWN", "UNKNOWN"),
      unwarranted_pass: cell("UNKNOWN", "PASS"),
      unwarranted_fail: cell("UNKNOWN", "FAIL"),
      missing: sumCol("missing"),
      error: sumCol("error"),
      format: sumCol("format"),
      correct_verdicts: correct.size,
      correct_groups: activeGroups.filter(([, ids]) => ids.every((id) => correct.has(id))).length,
      valid_references: cited.size,
      cites_decisive_line: direct.size,
      missing_decisive_line: diffSets(cited, direct),
      reason_reviewed: reviewed.size,
      reason_ok: [...reviewed].filter((id) => !bare.has(id) && rows.get(`${arm}\0${id}`).reason_ok === true).length,
      insufficient_explanations: [...bare].sort(),
      wrong_verdicts: diffSets(valid, correct),
      invalid_references: diffSets(valid, cited),
      not_scored: Object.fromEntries(Object.entries(notScored).sort(([a], [b]) => a.localeCompare(b))),
      unchecked_reasons: diffSets(valid, reviewed),
      rejected_reasons: rejectedReasons.sort(),
    };
  }

  for (const [label, eligibleKey, passedKey] of [
    ["paired_verdicts", "valid", "correct"],
    ["paired_verified", "reviewed", "verified"],
  ]) {
    const oldArm = scores.baseline;
    const newArm = scores.improved;
    const common = intersect(oldArm[eligibleKey], newArm[eligibleKey]);
    report[label] = {
      comparable: common.size,
      gains: [...intersect(common, new Set(diffSets(newArm[passedKey], oldArm[passedKey])))].sort(),
      losses: [...intersect(common, new Set(diffSets(oldArm[passedKey], newArm[passedKey])))].sort(),
    };
  }
  const both = intersect(scores.baseline.reviewed, scores.improved.reviewed);
  const fullSets = activeGroups.filter(([, ids]) => ids.every((id) => both.has(id)));
  const before = new Set(fullSets.filter(([, ids]) => ids.every((id) => scores.baseline.verified.has(id))).map(([n]) => n));
  const after = new Set(fullSets.filter(([, ids]) => ids.every((id) => scores.improved.verified.has(id))).map(([n]) => n));
  report.paired_sets = { comparable: fullSets.length, gains: diffSets(after, before), losses: diffSets(before, after) };
  return report;
}

function runCli(args) {
  if (args.length === 0) throw new Error(USAGE);
  const cmd = args[0];
  const store = loadStore();

  if (cmd === "check" && args.length === 1) return validateStore(store);
  if (cmd === "list" && args.length === 1) {
    validateStore(store);
    return listSuites(store);
  }
  if (cmd === "export") {
    const suiteId = args[1];
    if (!suiteId || suiteId.startsWith("-")) throw new Error(USAGE);
    const flags = args.slice(2);
    const answerKey = flags.includes("--answer-key");
    const activeOnly = flags.includes("--active-only");
    if (flags.some((f) => f !== "--answer-key" && f !== "--active-only")) throw new Error(USAGE);
    if (answerKey && activeOnly) throw new Error("Cannot combine --answer-key and --active-only");
    validateStore(store);
    return answerKey ? exportAnswerKey(store, suiteId) : exportPackets(store, suiteId, { activeOnly });
  }
  if (cmd === "score") {
    const [, suiteId, resultsPath, ...flags] = args;
    if (!suiteId || !resultsPath || suiteId.startsWith("-") || resultsPath.startsWith("-")) throw new Error(USAGE);
    const heldOnly = flags.includes("--held-only");
    const includeHeld = flags.includes("--include-held");
    if (flags.some((f) => f !== "--held-only" && f !== "--include-held")) throw new Error(USAGE);
    if (heldOnly && includeHeld) throw new Error("Cannot combine --held-only and --include-held");
    validateStore(store);
    return scoreSuite(store, suiteId, readFileSync(resolve(resultsPath), "utf8"), { heldOnly, includeHeld });
  }
  throw new Error(USAGE);
}

const entry = process.argv[1];
if (entry && existsSync(entry) && realpathSync(entry) === realpathSync(fileURLToPath(import.meta.url))) {
  try {
    process.stdout.write(`${JSON.stringify(runCli(process.argv.slice(2)), null, 2)}\n`);
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  }
}
