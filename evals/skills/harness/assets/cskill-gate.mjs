// The S5 web task repo's gate (design §17 Stage C 실행 규약): Node's built-in
// test runner over the repo, as `node --test` runs it. Inside agentFlow
// verify (`AF_VERIFY_JUNIT` set) the runner also writes JUnit there and one
// testcase named `cskill_gate` records this gate's own result, so a spec
// item `(verify: test cskill_gate)` means "the gate passed".
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";

const junit = process.env.AF_VERIFY_JUNIT;
const args = ["--test"];
if (junit) {
  args.push("--test-reporter=spec", "--test-reporter-destination=stdout",
            "--test-reporter=junit", `--test-reporter-destination=${junit}`);
}
const run = spawnSync(process.execPath, args, { stdio: "inherit" });
const code = run.status ?? 1;
if (junit) {
  const testcase = code === 0
    ? '<testcase classname="cskill" name="cskill_gate"/>'
    : `<testcase classname="cskill" name="cskill_gate"><failure message="gate exit ${code}"/></testcase>`;
  const suite = `<testsuite name="cskill">${testcase}</testsuite>`;
  let text = existsSync(junit) ? readFileSync(junit, "utf8") : "";
  text = text.includes("</testsuites>")
    ? text.slice(0, text.lastIndexOf("</testsuites>")) + suite + "</testsuites>"
    : `<?xml version="1.0" encoding="utf-8"?><testsuites>${suite}</testsuites>`;
  writeFileSync(junit, text);
}
process.exit(code);
