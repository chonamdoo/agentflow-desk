import { readFileSync } from "node:fs";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const rules = new Map([
  ["list-first", "목록 우선"],
  ["conclusion-first", "결론 먼저"],
  ["one-fact", "한 문장 한 사실 (ASD-STE100)"],
]);
const candidate = process.argv[2];
const rule = rules.get(candidate);
const open = process.argv[3] === "--open";
if (!rule || process.argv.length !== (open ? 4 : 3)) {
  throw new Error("Choose one optional rule from " + [...rules.keys()].join(", "));
}
const source = read("../../../server-rs/crates/af-desk-server/src/agent_instructions.rs");
const baseline = source.match(
  /pub const DEFAULT_RESPONSE_STYLE_PROMPT_MD: &str = r#"([\s\S]+?)"#;/,
)?.[1];
const matches = baseline?.split("\n").filter((line) => line.startsWith("- **" + rule + "**"));
if (matches?.length !== 1) throw new Error("Expected exactly one line for " + rule);
const sourceCases = open
  ? JSON.parse(read("open.json")).filter((item) => item.candidate === candidate)
  : JSON.parse(read("requests.json"));
const cases = sourceCases.map(({ id, kind, input, expected }) => ({
  id,
  kind,
  baseline,
  remove: matches[0],
  expected,
  input: "도구나 파일을 사용하지 말고 다음 가상 기록만 바탕으로 답하세요. " + input,
}));
console.log(
  JSON.stringify({ axis: open ? "diagnostic" : "prompt", candidate, repeats: 2, cases }, null, 2),
);
