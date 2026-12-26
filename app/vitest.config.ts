import { realpathSync } from "node:fs";
import { availableParallelism, cpus, tmpdir } from "node:os";
import { defineConfig } from "vitest/config";

/**
 * Tests make temp folders under `os.tmpdir()` and compare paths the server and runner
 * canonicalise with `realpath`. On CI runners the temp dir is not canonical: macOS uses
 * `/var/folders/...` (a symlink to `/private/var/...`) and Windows uses an 8.3 short name
 * (`C:\Users\RUNNER~1\...`). Point every worker (and the processes they spawn) at the
 * canonical temp dir so expectations and results agree. `os.tmpdir()` reads these variables
 * on every call.
 */
const canonicalTmp = realpathSync.native(tmpdir());
for (const name of process.platform === "win32" ? ["TEMP", "TMP"] : ["TMPDIR"]) {
  process.env[name] = canonicalTmp;
}

/**
 * Variables CodeDen sets on the processes it starts (the runner's home, the desktop app's
 * installer, a restart's launch info). A shell that inherited them from a running CodeDen would
 * point the suites at its real home and the npm registry instead of their temp homes and fake
 * npm, so every worker starts without them; a test that needs one sets it itself. Switches a
 * developer sets on purpose (`CODEDEN_LIVE`, `CODEDEN_REQUIRE_CLI_DIST`) are kept.
 */
for (const name of [
  "CODEDEN_HOME",
  "CODEDEN_DEPS_INSTALLER",
  "CODEDEN_LAUNCHED_BY",
  "CODEDEN_NO_SWITCH",
]) {
  delete process.env[name];
}

const SPAWNS_PROCESSES = { testTimeout: 40_000, hookTimeout: 60_000 };

/** The fast suites: `pnpm test`, CI and the release run these. */
const FAST = [
  "packages/*",
  "apps/web",
  {
    test: { name: "scripts", root: "scripts", include: ["**/*.test.mjs"], ...SPAWNS_PROCESSES },
  },
];

/** The share of the machine's CPU time that was idle over the next `ms` (0 to 1). */
async function idleShare(ms: number): Promise<number> {
  const sample = () =>
    cpus().reduce(
      (sum, { times: t }) => ({
        idle: sum.idle + t.idle,
        all: sum.all + t.user + t.nice + t.sys + t.idle + t.irq,
      }),
      { idle: 0, all: 0 },
    );
  const before = sample();
  await new Promise((resolve) => setTimeout(resolve, ms));
  const after = sample();
  const all = after.all - before.all;
  return all > 0 ? (after.idle - before.idle) / all : 1;
}

/**
 * On a machine other builds already keep busy (factory builders and reviewers running
 * `pnpm test` side by side), run a quarter of the CPUs' worth of workers instead of one per
 * CPU. With a worker per CPU on top of that load, the process-heavy suites starved each other
 * past their timeouts, and Vitest's own workers could not start within its fixed 60 s.
 * `VITEST_MAX_WORKERS` (which Vitest reads for every project) or `--maxWorkers` still wins.
 */
function capWorkersWhenBusy(): Promise<void> {
  const run = globalThis as { codedenBusyCheck?: Promise<void> };
  run.codedenBusyCheck ??= checkBusy();
  return run.codedenBusyCheck;
}

const VALUE_FLAGS = new Set(
  [
    "-c -p -r -t --config --configLoader --testNamePattern --project --reporter --root --dir",
    "--environment --pool --mode --maxWorkers --maxConcurrency --shard --outputFile --sequence",
    "--retry --repeats --bail --testTimeout --hookTimeout --teardownTimeout --slowTestThreshold",
    "--exclude --coverage.exclude --changed --diff --vmMemoryLimit --execArgv --fsModuleCachePath",
    "--attachmentsDir --tagsFilter --browser --experimental",
  ]
    .join(" ")
    .split(" "),
);

const SUBCOMMANDS = new Set(["run", "watch", "bench", "related", "list", "typecheck"]);
const GLOB_OR_REGEX_META = /[*?[\]{}()|^$+]/;
const SINGLE_TEST_FILE = /(?:^|[/\\])[^/\\]*[A-Za-z0-9_-]\.(?:test|spec)\.[cm]?[jt]sx?$/;

function isSingleTestFileRun(args: string[]): boolean {
  const files: string[] = [];
  let skipNext = false;
  let sawSubcommand = false;
  for (const arg of args) {
    if (skipNext) {
      skipNext = false;
      continue;
    }
    if (arg === "--") break;
    if (VALUE_FLAGS.has(arg)) {
      skipNext = true;
      continue;
    }
    if (arg.startsWith("-")) continue;
    if (files.length === 0 && !sawSubcommand && SUBCOMMANDS.has(arg)) {
      if (arg === "related") return false;
      sawSubcommand = true;
      continue;
    }
    files.push(arg);
  }
  if (files.length !== 1) return false;
  const target = files[0];
  return !GLOB_OR_REGEX_META.test(target) && SINGLE_TEST_FILE.test(target);
}

async function checkBusy(): Promise<void> {
  if (process.env.VITEST_MAX_WORKERS) return;
  if (process.argv.some((arg) => arg.startsWith("--maxWorkers"))) return;
  if (isSingleTestFileRun(process.argv.slice(2))) return;
  const idle = await idleShare(300);
  if (idle >= 0.5) return;
  const workers = Math.max(2, Math.floor(availableParallelism() / 4));
  process.env.VITEST_MAX_WORKERS = String(workers);
  console.log(`The machine is busy (${Math.round(idle * 100)}% idle): ${workers} test workers.`);
}

export default defineConfig(async () => {
  await capWorkersWhenBusy();
  return {
    test: {
      passWithNoTests: true,
      projects: FAST,
    },
  };
});
