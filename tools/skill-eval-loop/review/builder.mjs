import { checks, manual } from "./regression.mjs";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const [binary, file, rows] = process.argv.slice(2);
if (!file || process.argv.length > 5) {
  throw new Error("Usage: node builder.mjs <af-skill-eval-loop> <suite.json> [rows.json]");
}
const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const suite = JSON.parse(readFileSync(file, "utf8"));
const plan = JSON.parse(
  execFileSync(resolve(binary), ["review-plan", file], {
    maxBuffer: 64 * 1024 * 1024,
    encoding: "utf8",
  }),
);
const report = rows
  ? JSON.parse(
      execFileSync(resolve(binary), ["review-score", file, rows], {
        encoding: "utf8",
        maxBuffer: 64 * 1024 * 1024,
      }),
    )
  : null;
if (report && report.suiteId !== plan.suiteId) throw new Error("Review suite changed");
const styles = "../../../app/apps/web/src/styles/";
const css = read(styles + "generated-tokens.css") + read(styles + "generated-spacing.css");
const payload = JSON.stringify({ suite, plan, report, checks, manual }).replaceAll("<", "\\u003c");
process.stdout.write(
  read("builder.html")
    .replace("@@style@@", () => css)
    .replace("@@logic@@", () => read("builder.js"))
    .replace("@@data@@", () => payload),
);
