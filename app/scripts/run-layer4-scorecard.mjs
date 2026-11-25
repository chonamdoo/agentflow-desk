import { writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import {
  DEFAULT_MIN_SCORECARD_SCORE,
  runLayer4Scorecard,
} from "../apps/server/src/evals/p45-layer4-suites.ts";

const STRICT_INT_RE = /^[1-9]\d*$/;

export function usageText() {
  return [
    "Usage: node scripts/run-layer4-scorecard.mjs [options]",
    "  --json               Output machine-readable JSON scorecard",
    "  --out <path>         Write machine-readable JSON scorecard to a file",
    "  --min-score <float>  Minimum passing overall score in [0.9, 1] (default: 0.9)",
    "  --skills <int>       Skill catalog size in [100, 256] (default: 150)",
    "  --help               Show this help message",
  ].join("\n");
}

export function parseScorecardArgs(argv) {
  const out = {
    help: false,
    json: false,
    outPath: null,
    minScore: DEFAULT_MIN_SCORECARD_SCORE,
    skills: 150,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--help" || arg === "-h") {
      out.help = true;
    } else if (arg === "--json") {
      out.json = true;
    } else if (arg === "--out") {
      const raw = argv[++i];
      if (typeof raw !== "string" || !raw.trim()) {
        throw new Error(`--out must be a non-empty file path, received: ${String(raw)}`);
      }
      out.outPath = raw;
    } else if (arg === "--min-score") {
      const raw = argv[++i];
      const num = Number(raw);
      if (
        raw === undefined ||
        !Number.isFinite(num) ||
        num < DEFAULT_MIN_SCORECARD_SCORE ||
        num > 1
      ) {
        throw new Error(
          `--min-score must be a finite number in [${DEFAULT_MIN_SCORECARD_SCORE}, 1], received: ${String(raw)}`,
        );
      }
      out.minScore = num;
    } else if (arg === "--skills") {
      const raw = argv[++i];
      if (typeof raw !== "string" || !STRICT_INT_RE.test(raw)) {
        throw new Error(`--skills must be a positive integer, received: ${String(raw)}`);
      }
      const num = Number(raw);
      if (num < 100 || num > 256) {
        throw new Error(`--skills must be within [100, 256], received: ${raw}`);
      }
      out.skills = num;
    } else {
      throw new Error(`Unknown argument: ${String(arg)}`);
    }
  }
  return out;
}

export function executeScorecardCli(argv) {
  const opts = parseScorecardArgs(argv);
  if (opts.help) {
    return { exitCode: 0, output: usageText(), report: null };
  }
  const report = runLayer4Scorecard({
    minOverallScore: opts.minScore,
    skillCount: opts.skills,
  });
  const jsonText = JSON.stringify(report, null, 2);
  if (opts.outPath !== null) {
    writeFileSync(opts.outPath, `${jsonText}\n`, "utf8");
  }
  const output = opts.json
    ? jsonText
    : [
        `Layer-4 Scorecard: ${report.verdict} (overall=${report.overallScore}, suites=${report.passedSuites}/${report.totalSuites}, paidLlmCalls=${report.paidLlmCalls})`,
        `  trajectory_efficiency: ${report.suites.trajectoryEfficiency.verdict} (score=${report.suites.trajectoryEfficiency.score})`,
        `  workflow_handoff: ${report.suites.workflowHandoff.verdict} (${report.suites.workflowHandoff.passedCases}/${report.suites.workflowHandoff.totalCases})`,
        `  multi_agent_handoff: ${report.suites.multiAgentHandoff.verdict} (L1=${report.suites.multiAgentHandoff.level1RoutingScore}, L2=${report.suites.multiAgentHandoff.level2ContextCarryScore})`,
        `  progressive_disclosure: ${report.suites.progressiveDisclosure100Skills.verdict} (${report.suites.progressiveDisclosure100Skills.skillCount} skills, ${report.suites.progressiveDisclosure100Skills.discoveryIndexBytes}B, prefixInvariant=${report.suites.progressiveDisclosure100Skills.prefixInvariant})`,
        `  six_grokbot_scenarios: ${report.suites.sixGrokBotScenarios.verdict} (${report.suites.sixGrokBotScenarios.passedScenarios}/${report.suites.sixGrokBotScenarios.totalScenarios})`,
      ].join("\n");

  return {
    exitCode: report.passed ? 0 : 1,
    output,
    report,
  };
}

const isDirectRun =
  process.argv[1] !== undefined && fileURLToPath(import.meta.url) === resolve(process.argv[1]);

if (isDirectRun) {
  try {
    const res = executeScorecardCli(process.argv.slice(2));
    process.stdout.write(`${res.output}\n`);
    process.exitCode = res.exitCode;
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    process.stderr.write(`Error: ${message}\n`);
    process.exitCode = 1;
  }
}
