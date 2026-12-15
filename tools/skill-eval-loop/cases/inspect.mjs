import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
const cases = JSON.parse(readFileSync(new URL("./open.json", import.meta.url), "utf8"));

function inspect(item, answer) {
  const lines = answer
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
  const segments = lines.flatMap((line) => line.split(/(?<=[.!?。])\s+/));
  const marked = lines.filter((line) => /^(?:[-*+]\s+|\d+[.)]\s+|\|)/.test(line));
  const contains = (text, key) => {
    if (!/^[A-Z]+\d+$/.test(key)) return text.includes(key);
    return new RegExp("(^|[^A-Za-z0-9])" + key + "(?![A-Za-z0-9])").test(text);
  };
  const groups = item.candidate === "list-first" ? marked : segments;
  const positions = item.facts.map((f) => groups.findIndex((line) => contains(line, f)));
  const pattern =
    item.candidate === "conclusion-first"
      ? positions[0] >= 0 && positions[0] < 2
      : positions.every((i) => i >= 0) && new Set(positions).size === positions.length;
  return {
    missing: item.facts.filter((key) => !contains(answer, key)),
    leaked: (item.exclude ?? []).filter((key) => contains(answer, key)),
    pattern,
    segments: segments.length,
    markedLines: marked.length,
  };
}

if (process.argv.length === 3 && process.argv[2] === "--check") {
  assert.equal(new Set(cases.map((item) => item.id)).size, cases.length);
  for (const candidate of ["list-first", "conclusion-first", "one-fact"]) {
    assert(cases.filter((item) => item.candidate === candidate).length >= 2);
  }
  for (const item of cases) {
    assert.equal(inspect(item, item.example).pattern, true, item.id);
    assert.equal(inspect(item, item.contrast).pattern, false, item.id);
    for (const answer of [item.example, item.contrast]) {
      assert.deepEqual(inspect(item, answer).missing, []);
      assert.deepEqual(inspect(item, answer).leaked, []);
    }
    assert.deepEqual(inspect(item, "").missing, item.facts);
    const ids = item.facts.filter((key) => /^[A-Z]+\d+$/.test(key));
    for (const nearMatch of [ids.map((key) => key + "0"), ids.map((key) => "X" + key)]) {
      assert.deepEqual(inspect(item, nearMatch.join(" ")).missing, item.facts);
    }
    for (const key of item.exclude ?? [])
      assert.deepEqual(inspect(item, item.example + key).leaked, [key]);
  }
  console.log(
    JSON.stringify({ source: "diagnostic-controls", inputs: cases.length, contrasts: cases.length }),
  );
} else {
  if (process.argv.length !== 4) throw new Error("Pass a case ID and plain text answer file");
  const item = cases.find((item) => item.id === process.argv[2]);
  assert(item, "Unknown case ID");
  const answer = readFileSync(process.argv[3], "utf8");
  assert(answer.trim().length > 0, "Empty response");
  console.log(JSON.stringify({ id: item.id, rubric: item.rubric, ...inspect(item, answer) }, null, 2));
}
