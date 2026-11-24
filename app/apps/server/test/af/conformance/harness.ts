import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { join, resolve } from "node:path";
import { type AfInvoker, createAfInvoker } from "../../../src/af/invoke";
import {
  isLoginShellPathApplied,
  markLoginShellPathApplied,
  resetLoginShellPathApplied,
} from "../../../src/af/tools";
import { type RunningServer, startServer } from "../../../src/server";
import {
  RUNNER_REQUEST_TIMEOUT_FLOOR_MS,
  TOKEN,
  waitForAfProjectionReady,
} from "../../support/harness";

const BUNDLED_CONFORMANCE_AF_BIN = resolve(import.meta.dirname, "conformance-af.mjs");
export const CONFORMANCE_AF_BIN = process.env.AF_SEAM_BIN || BUNDLED_CONFORMANCE_AF_BIN;
export const DEFAULT_CONFORMANCE_HOST_ID = "01900000-0000-7000-8000-000000000001";
const DET_COMMIT_DATE = "1735689600 +0000";
const DEFAULT_SPEC_TEXT = "- S1: adds a flag (verify: test test_flag)\n";
const FIXTURE_GATE_SH = `#!/bin/sh
if [ -n "$AF_VERIFY_JUNIT" ]; then
  if [ -f flag.txt ]; then
    printf '<testsuite tests="1" failures="0"><testcase classname="gate" name="test_flag"/></testsuite>' > "$AF_VERIFY_JUNIT"
  else
    printf '<testsuite tests="1" failures="1"><testcase classname="gate" name="test_flag"><failure message="flag.txt missing"/></testcase></testsuite>' > "$AF_VERIFY_JUNIT"
  fi
fi
[ -f flag.txt ]
`;
const FIXTURE_PROFILE_YAML = `id: fixture
branching:
  base: main
  integration: main
pr:
  target_branch: main
gates:
  - id: test
    command: ["./gate.sh"]
    required: true
judge_inputs: ["gate.sh"]
`;

export interface DeterministicWorkspace {
  root: string;
  repo: string;
  repo2: string;
  state: string;
  home: string;
  specFile: string;
  fixtureBinDir: string;
  afPath: string;
  afSha: string;
  hostId: string;
  pinnedPathEnv: string;
  clockFile: string;
  seedFile: string;
  detEnv: Record<string, string>;
}

export function sha256File(filePath: string): string {
  return createHash("sha256").update(readFileSync(filePath)).digest("hex");
}

function writeFixtureReviewers(binDir: string): void {
  mkdirSync(binDir, { recursive: true });
  const script = `#!/bin/sh
if [ "$#" -eq 1 ] && [ "$1" = "--version" ]; then
  printf 'fixture-reviewer 1.0.0\\n'
  exit 0
fi
is_json=0
prev=""
for arg in "$@"; do
  if [ "$prev" = "--output-format" ] && [ "$arg" = "json" ]; then
    is_json=1
  fi
  prev="$arg"
done
if [ "$is_json" -eq 1 ]; then
  printf '{"type":"result","subtype":"success","is_error":false,"result":"## Review\\\\nLooks right.\\\\n\\\\nverdict: approve\\\\n","total_cost_usd":0.0123,"usage":{"input_tokens":10,"cache_creation_input_tokens":20,"cache_read_input_tokens":30,"output_tokens":40},"modelUsage":{"fixture-model":{}}}\\n'
else
  printf '## Review\\nLooks right.\\n\\nverdict: approve\\n'
fi
`;
  for (const name of ["claude", "codex"]) {
    const target = join(binDir, name);
    writeFileSync(target, `${script}# fixture reviewer: ${name}\n`, { mode: 0o755 });
  }
}

export function initGitRepo(repoDir: string): void {
  mkdirSync(repoDir, { recursive: true });
  const gitEnv = {
    ...process.env,
    GIT_AUTHOR_DATE: DET_COMMIT_DATE,
    GIT_COMMITTER_DATE: DET_COMMIT_DATE,
  };
  const git = (...args: string[]) =>
    execFileSync("git", ["-C", repoDir, ...args], { stdio: "pipe", env: gitEnv });
  git("init", "-q", "-b", "main");
  git("config", "user.email", "conformance@example.com");
  git("config", "user.name", "Conformance");
  writeFileSync(join(repoDir, "README.md"), "# conformance\n");
  writeFileSync(join(repoDir, "gate.sh"), FIXTURE_GATE_SH, { mode: 0o755 });
  mkdirSync(join(repoDir, ".agent-flow", "profiles"), { recursive: true });
  writeFileSync(join(repoDir, ".agent-flow", "profiles", "fixture.yaml"), FIXTURE_PROFILE_YAML);
  git("add", ".");
  git("commit", "-q", "-m", "init");
}

export function resetDeterministicWorkspace(
  baseRoot: string,
  opts: { hostId?: string; pinnedPathEnv?: string; initScope?: boolean } = {},
): DeterministicWorkspace {
  rmSync(baseRoot, { recursive: true, force: true });
  mkdirSync(baseRoot, { recursive: true });
  const root = realpathSync(baseRoot);
  const repo = join(root, "repo");
  const repo2 = join(root, "repo2");
  const state = join(root, "state");
  const home = join(root, "home");
  const specFile = join(root, "spec.md");
  const fixtureBinDir = join(root, "fixture-bin");

  initGitRepo(repo);
  initGitRepo(repo2);
  mkdirSync(state, { recursive: true });
  mkdirSync(home, { recursive: true });
  writeFileSync(specFile, DEFAULT_SPEC_TEXT);
  writeFixtureReviewers(fixtureBinDir);

  if (!process.env.AF_SEAM_BIN) {
    chmodSync(BUNDLED_CONFORMANCE_AF_BIN, 0o755);
  }
  const afPath = realpathSync(CONFORMANCE_AF_BIN);
  const afSha = sha256File(afPath);
  const hostId = opts.hostId ?? DEFAULT_CONFORMANCE_HOST_ID;
  const basePathEnv = opts.pinnedPathEnv ?? process.env.PATH ?? "/usr/bin:/bin";
  const pinnedPathEnv = opts.pinnedPathEnv ? basePathEnv : `${fixtureBinDir}:${basePathEnv}`;
  const clockFile = join(root, "det-clock.txt");
  const seedFile = join(root, "det-id-seed.txt");

  writeFileSync(clockFile, "1700000000\n");
  writeFileSync(seedFile, "afdesk-c9-seed-0001\n");
  writeFileSync(join(state, "host-id"), `${hostId}\n`);
  writeFileSync(
    join(state, "tools.lock.json"),
    JSON.stringify(
      {
        schema: 1,
        af: { path: afPath, sha256: afSha },
        path_env: pinnedPathEnv,
      },
      null,
      2,
    ),
  );

  const detEnv: Record<string, string> = {
    AF_TEST_CLOCK: clockFile,
    AF_TEST_ID_SEED: seedFile,
    AF_TEST_IDENTITY: "path",
    GIT_AUTHOR_DATE: DET_COMMIT_DATE,
    GIT_COMMITTER_DATE: DET_COMMIT_DATE,
  };

  const ws: DeterministicWorkspace = {
    root,
    repo,
    repo2,
    state,
    home,
    specFile,
    fixtureBinDir,
    afPath,
    afSha,
    hostId,
    pinnedPathEnv,
    clockFile,
    seedFile,
    detEnv,
  };

  if (opts.initScope) {
    const scopeRes = runCliAf(ws, ["scope", "init"]);
    if (scopeRes.code !== 0) {
      throw new Error(`af scope init failed (${scopeRes.code}): ${scopeRes.stderr}`);
    }
  }

  return ws;
}

const PTY_STDIN_RUNNER = `
import os, pty, subprocess, sys
m, s = pty.openpty()
try:
    p = subprocess.run(sys.argv[1:], stdin=s)
    sys.exit(p.returncode)
finally:
    os.close(s)
    os.close(m)
`;

export function runCliAf(
  ws: DeterministicWorkspace,
  argv: string[],
  opts: { cwd?: string; env?: NodeJS.ProcessEnv; binPath?: string; human?: boolean } = {},
): { code: number; stdout: string; stderr: string } {
  const env: NodeJS.ProcessEnv = {
    ...process.env,
    PATH: ws.pinnedPathEnv,
    ...ws.detEnv,
    AGENT_FLOW_STATE_ROOT: ws.state,
    HOME: ws.home,
    ...opts.env,
  };
  if (opts.env?.AF_HUMAN_SURFACE === undefined) {
    delete env.AF_HUMAN_SURFACE;
  }
  const targetBin = opts.binPath ?? ws.afPath;
  const usePty = opts.human !== false;
  const res = usePty
    ? spawnSync("python3", ["-I", "-c", PTY_STDIN_RUNNER, targetBin, ...argv], {
        cwd: opts.cwd ?? ws.repo,
        encoding: "utf8",
        env,
      })
    : spawnSync(targetBin, argv, {
        cwd: opts.cwd ?? ws.repo,
        encoding: "utf8",
        env,
      });
  return {
    code: res.status ?? 1,
    stdout: res.stdout ?? "",
    stderr: res.stderr ?? "",
  };
}

export function parseStartRunId(stdout: string): string {
  const lines = stdout
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
  for (let i = lines.length - 1; i >= 0; i -= 1) {
    try {
      const parsed = JSON.parse(lines[i] ?? "") as { run?: unknown };
      if (typeof parsed.run === "string" && parsed.run.length > 0) {
        return parsed.run;
      }
    } catch {}
  }
  throw new Error(`Unable to parse run id from af start output: ${stdout}`);
}

function parseFirstJsonObject(stdout: string): Record<string, unknown> | null {
  for (const rawLine of stdout.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line.startsWith("{")) continue;
    try {
      const parsed = JSON.parse(line) as unknown;
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
        return parsed as Record<string, unknown>;
      }
    } catch {}
  }
  return null;
}

function readRenderBindingMetadata(
  repoDir: string,
  runId: string,
  expectedPhase: string,
): { invocation: string; attempt: number; specRev: number; planRev: number | null } {
  const renderDir = join(repoDir, ".git", "agent-flow", "runs", runId, "render");
  const fileRe = /^i(\d+)-(\d+)(?:-r(\d+))?\.md$/;
  const headerRe =
    /run\s+(\S+)\s+·\s+node\s+(\S+)\s+\(([^)]+)\)\s+·\s+invocation\s+(\S+)\s+·\s+spec rev\s+(\d+)\s+·\s+plan rev\s+(\d+|-)\s+·\s+attempt\s+([^/]+)\/(\d+)/;
  const entries = readdirSync(renderDir)
    .map((name) => {
      const m = fileRe.exec(name);
      if (!m) return null;
      return {
        name,
        key: [Number(m[1]), Number(m[2]), Number(m[3] ?? 0)] as const,
      };
    })
    .filter((item): item is NonNullable<typeof item> => item !== null)
    .sort((a, b) => b.key[0] - a.key[0] || b.key[1] - a.key[1] || b.key[2] - a.key[2]);

  for (const entry of entries) {
    const text = readFileSync(join(renderDir, entry.name), "utf8");
    const m = headerRe.exec(text);
    if (!m || m[1] !== runId || m[3] !== expectedPhase) continue;
    const planRevRaw = m[6] ?? "-";
    return {
      invocation: m[4] ?? "",
      attempt: Number(m[8]),
      specRev: Number(m[5]),
      planRev: /^\d+$/.test(planRevRaw) ? Number(planRevRaw) : null,
    };
  }
  throw new Error(`No render metadata for run=${runId} phase=${expectedPhase} in ${renderDir}`);
}

export function driveRunToDone(
  ws: DeterministicWorkspace,
  runId: string,
  cwd: string = ws.repo,
): void {
  const gitCommit = (wsPath: string, file: string, message: string) => {
    const gitEnv = {
      ...process.env,
      GIT_AUTHOR_DATE: DET_COMMIT_DATE,
      GIT_COMMITTER_DATE: DET_COMMIT_DATE,
    };
    const dirty = execFileSync("git", ["-C", wsPath, "status", "--porcelain", "--", file], {
      encoding: "utf8",
      env: gitEnv,
    }).trim();
    if (!dirty) return;
    execFileSync("git", ["-C", wsPath, "add", "-f", "--", file], { stdio: "pipe", env: gitEnv });
    execFileSync(
      "git",
      [
        "-C",
        wsPath,
        "-c",
        "user.name=Conformance",
        "-c",
        "user.email=conformance@example.com",
        "commit",
        "-q",
        "-m",
        message,
      ],
      { stdio: "pipe", env: gitEnv },
    );
  };

  const readStatus = (statusCwd: string) => {
    const st = runCliAf(ws, ["status", "--run", runId], { cwd: statusCwd, human: false });
    if (st.code !== 0) {
      throw new Error(`status --run failed (${st.code}): ${st.stderr}`);
    }
    const report = parseFirstJsonObject(st.stdout) as {
      ok?: boolean;
      runs?: Array<{
        run?: string;
        phase?: string;
        decision?: { decision?: string };
        ws?: { path?: string };
      }>;
    } | null;
    if (report?.ok === true && !Array.isArray(report.runs)) {
      return null;
    }
    const row = report?.runs?.find((r) => r.run === runId);
    if (!row?.ws?.path) {
      throw new Error(`Missing status row/worktree for ${runId}: ${st.stdout}`);
    }
    return {
      phase: row.phase ?? "",
      decision: row.decision?.decision ?? "",
      wsPath: row.ws.path,
    };
  };

  let status = readStatus(cwd);
  if (status === null) {
    const simple = runCliAf(ws, ["continue", "--run", runId], { cwd, human: false });
    if (simple.code !== 0) {
      throw new Error(
        `continue failed for ${runId} (${simple.code}): ${simple.stdout}\n${simple.stderr}`,
      );
    }
    return;
  }

  const wsPath = status.wsPath;
  if (status.decision === "done") {
    const vdDone = runCliAf(ws, ["verify-done", "--run", runId], { cwd: wsPath, human: false });
    if (vdDone.code !== 0) {
      throw new Error(`verify-done failed (${vdDone.code}): ${vdDone.stdout}\n${vdDone.stderr}`);
    }
    return;
  }

  if (
    status.phase !== "planned" &&
    status.phase !== "executing" &&
    status.phase !== "verifying" &&
    status.phase !== "reviewing" &&
    status.phase !== "done" &&
    existsSync(join(wsPath, ".agent-flow", "spec.md"))
  ) {
    gitCommit(wsPath, ".agent-flow/spec.md", "spec");
  }

  if (
    status.phase !== "executing" &&
    status.phase !== "verifying" &&
    status.phase !== "reviewing" &&
    status.phase !== "done"
  ) {
    for (
      let step = 0;
      step < 3 && status.phase !== "planned" && status.phase !== "executing";
      step += 1
    ) {
      const step1 = runCliAf(ws, ["continue", "--run", runId], { cwd: wsPath, human: false });
      if (step1.code !== 0) {
        throw new Error(`continue step1 failed (${step1.code}): ${step1.stdout}\n${step1.stderr}`);
      }
      status = readStatus(wsPath);
      if (status === null) {
        throw new Error(`Unexpected status format for ${runId}`);
      }
    }
    if (status.phase === "planned") {
      const planMeta = readRenderBindingMetadata(cwd, runId, "planned");
      const scratchDir = join(wsPath, ".agent-flow-scratch");
      mkdirSync(scratchDir, { recursive: true });
      const planFile = join(scratchDir, `driver-plan-${runId}.json`);
      writeFileSync(
        planFile,
        JSON.stringify({
          schema: 1,
          spec_rev: planMeta.specRev,
          tasks: [
            {
              task_id: "t1",
              title: "the work",
              criteria: ["S1"],
              write_scope: ["**"],
            },
          ],
        }),
      );
      try {
        const sub = runCliAf(ws, ["plan", "submit", planFile, "--run", runId], {
          cwd: wsPath,
          human: false,
        });
        if (sub.code !== 0) {
          throw new Error(`plan submit failed (${sub.code}): ${sub.stdout}\n${sub.stderr}`);
        }
      } finally {
        rmSync(planFile, { force: true });
      }
      const step2 = runCliAf(ws, ["continue", "--run", runId], { cwd: wsPath, human: false });
      if (step2.code !== 0) {
        throw new Error(`continue step2 failed (${step2.code}): ${step2.stdout}\n${step2.stderr}`);
      }
    }
  }

  const flagPath = join(wsPath, "flag.txt");
  if (!existsSync(flagPath)) {
    writeFileSync(flagPath, "x\n");
  }
  if (existsSync(join(wsPath, ".agent-flow", "spec.md"))) {
    gitCommit(wsPath, ".agent-flow/spec.md", "spec");
  }
  gitCommit(wsPath, "flag.txt", "work");

  const execMeta = readRenderBindingMetadata(cwd, runId, "executing");
  const headSha = execFileSync("git", ["-C", wsPath, "rev-parse", "HEAD"], {
    encoding: "utf8",
  }).trim();
  const scratchDir = join(wsPath, ".agent-flow-scratch");
  mkdirSync(scratchDir, { recursive: true });
  writeFileSync(
    join(scratchDir, "handoff.json"),
    JSON.stringify({
      schema: 1,
      binding: {
        invocation: execMeta.invocation,
        attempt: execMeta.attempt,
        spec_rev: execMeta.specRev,
        plan_rev: execMeta.planRev,
        sha: headSha,
      },
      objective: "the work",
      non_goals: [],
      decisions: [],
      remaining_criteria: [],
      blockers: [],
      evidence_refs: [],
      uncommitted_diff_digest: null,
      open_decisions: [],
    }),
  );

  let decision = "";
  for (let i = 0; i < 8; i += 1) {
    const cont = runCliAf(ws, ["continue", "--run", runId], { cwd: wsPath, human: false });
    if (cont.code !== 0) {
      throw new Error(`continue loop ${i} failed (${cont.code}): ${cont.stdout}\n${cont.stderr}`);
    }
    const parsed = parseFirstJsonObject(cont.stdout) as {
      decision?: { decision?: string };
    } | null;
    decision = parsed?.decision?.decision ?? "";
    if (decision === "done") break;
    if (decision === "blocked" || decision === "aborted") {
      throw new Error(`Unexpected terminal decision ${decision}: ${cont.stdout}`);
    }
  }
  if (decision !== "done") {
    throw new Error(`Run ${runId} did not reach done (last decision=${decision})`);
  }
  const vd = runCliAf(ws, ["verify-done", "--run", runId], { cwd: wsPath, human: false });
  if (vd.code !== 0) {
    throw new Error(`verify-done failed (${vd.code}): ${vd.stdout}\n${vd.stderr}`);
  }
}

export async function waitForRunInState(
  h: DesktopPathBHandle,
  origin: string,
  opts: {
    timeoutMs?: number;
    dataDir?: string;
    expectedWriteCount?: number;
  } = {},
): Promise<{ run: string; worktree?: string; attempt?: { task?: string; n?: number } }> {
  const deadline = Date.now() + (opts.timeoutMs ?? 20_000);
  while (Date.now() < deadline) {
    await h.server.projector?.refresh();
    const st = (await h.api("GET", "/af/state")).body as {
      runs: Array<{
        run: string;
        origin?: string | null;
        worktree?: string;
        attempt?: { task?: string; n?: number };
      }>;
    };
    const found = st.runs.find((r) => r.origin === origin);
    const writesReady =
      opts.dataDir === undefined ||
      opts.expectedWriteCount === undefined ||
      readAfCallsLog(opts.dataDir).filter((entry) => entry.kind === "write" && entry.human === true)
        .length >= opts.expectedWriteCount;
    if (found?.run && found.worktree && existsSync(found.worktree) && writesReady) {
      return found;
    }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`Timed out waiting for run with origin=${origin} in /af/state`);
}

export interface DesktopPathBHandle {
  server: RunningServer;
  invoker: AfInvoker;
  api: (method: string, path: string, body?: unknown) => Promise<{ status: number; body: unknown }>;
  close: () => Promise<void>;
}

export async function startDesktopPathB(
  ws: DeterministicWorkspace,
  opts: {
    envOverride?: Record<string, string>;
    dataDir?: string;
    invokerEnv?: NodeJS.ProcessEnv;
    bootstrapAfPath?: string;
    omitProcessStateRoot?: boolean;
  } = {},
): Promise<DesktopPathBHandle> {
  const prevLoginShellApplied = isLoginShellPathApplied();
  const prevAfdeskTest = process.env.AFDESK_TEST;
  const prevStateRoot = process.env.AGENT_FLOW_STATE_ROOT;
  const prevClock = process.env.AF_TEST_CLOCK;
  const prevSeed = process.env.AF_TEST_ID_SEED;
  const prevIdentity = process.env.AF_TEST_IDENTITY;
  const prevAuthorDate = process.env.GIT_AUTHOR_DATE;
  const prevCommitterDate = process.env.GIT_COMMITTER_DATE;
  const prevPath = process.env.PATH;
  const prevOverrides = new Map<string, string | undefined>();
  if (opts.envOverride) {
    for (const key of Object.keys(opts.envOverride)) {
      prevOverrides.set(key, process.env[key]);
    }
  }

  const restoreEnv = () => {
    if (!prevLoginShellApplied) resetLoginShellPathApplied();
    if (prevAfdeskTest === undefined) delete process.env.AFDESK_TEST;
    else process.env.AFDESK_TEST = prevAfdeskTest;
    if (prevStateRoot === undefined) delete process.env.AGENT_FLOW_STATE_ROOT;
    else process.env.AGENT_FLOW_STATE_ROOT = prevStateRoot;
    if (prevClock === undefined) delete process.env.AF_TEST_CLOCK;
    else process.env.AF_TEST_CLOCK = prevClock;
    if (prevSeed === undefined) delete process.env.AF_TEST_ID_SEED;
    else process.env.AF_TEST_ID_SEED = prevSeed;
    if (prevIdentity === undefined) delete process.env.AF_TEST_IDENTITY;
    else process.env.AF_TEST_IDENTITY = prevIdentity;
    if (prevAuthorDate === undefined) delete process.env.GIT_AUTHOR_DATE;
    else process.env.GIT_AUTHOR_DATE = prevAuthorDate;
    if (prevCommitterDate === undefined) delete process.env.GIT_COMMITTER_DATE;
    else process.env.GIT_COMMITTER_DATE = prevCommitterDate;
    if (prevPath === undefined) delete process.env.PATH;
    else process.env.PATH = prevPath;
    for (const [key, prev] of prevOverrides.entries()) {
      if (prev === undefined) delete process.env[key];
      else process.env[key] = prev;
    }
  };

  markLoginShellPathApplied();
  process.env.AFDESK_TEST = "1";
  if (opts.omitProcessStateRoot) {
    delete process.env.AGENT_FLOW_STATE_ROOT;
  } else {
    process.env.AGENT_FLOW_STATE_ROOT = ws.state;
  }
  process.env.AF_TEST_CLOCK = ws.detEnv.AF_TEST_CLOCK;
  process.env.AF_TEST_ID_SEED = ws.detEnv.AF_TEST_ID_SEED;
  process.env.AF_TEST_IDENTITY = ws.detEnv.AF_TEST_IDENTITY;
  process.env.GIT_AUTHOR_DATE = ws.detEnv.GIT_AUTHOR_DATE;
  process.env.GIT_COMMITTER_DATE = ws.detEnv.GIT_COMMITTER_DATE;
  if (!opts.invokerEnv) {
    process.env.PATH = ws.pinnedPathEnv;
  }
  if (opts.envOverride) {
    for (const [k, v] of Object.entries(opts.envOverride)) {
      process.env[k] = v;
    }
  }

  let server: RunningServer;
  let invoker: AfInvoker;
  try {
    const dataDir = opts.dataDir ?? join(ws.home, "data");
    mkdirSync(dataDir, { recursive: true });

    invoker = createAfInvoker({
      home: dataDir,
      userHome: ws.home,
      ...(opts.invokerEnv ? { env: opts.invokerEnv } : {}),
      ...(opts.bootstrapAfPath ? { bootstrapAfPath: opts.bootstrapAfPath } : {}),
    });

    server = await startServer({
      port: 0,
      dataDir,
      token: TOKEN,
      enableFakeProvider: true,
      waitForRunner: true,
      secrets: "memory",
      checkSetupOnStart: false,
      userHome: ws.home,
      realtimeFlushMs: 10,
      runnerRequestTimeoutFloorMs: RUNNER_REQUEST_TIMEOUT_FLOOR_MS,
      afInvoker: invoker,
    });
    await waitForAfProjectionReady(server);
  } catch (err) {
    restoreEnv();
    throw err;
  }

  const api = async (method: string, path: string, body?: unknown) => {
    const res = await fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${TOKEN}`, "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await res.text();
    let parsed: unknown = text;
    try {
      parsed = JSON.parse(text);
    } catch {}
    return { status: res.status, body: parsed };
  };

  return {
    server,
    invoker,
    api,
    close: async () => {
      try {
        await server.close({ stopRunner: true });
      } finally {
        restoreEnv();
      }
    },
  };
}

export function snapshotLedgers(ws: DeterministicWorkspace): Map<string, Buffer> {
  const out = new Map<string, Buffer>();
  const globalControl = join(ws.state, "control.jsonl");
  if (existsSync(globalControl)) {
    out.set("state/control.jsonl", readFileSync(globalControl));
  }
  const collectRepo = (label: string, repoDir: string) => {
    const afDir = join(repoDir, ".git", "agent-flow");
    const repoControl = join(afDir, "control.jsonl");
    if (existsSync(repoControl)) {
      out.set(`${label}/control.jsonl`, readFileSync(repoControl));
    }
    const runsDir = join(afDir, "runs");
    if (existsSync(runsDir)) {
      for (const runId of readdirSync(runsDir).sort()) {
        const ledger = join(runsDir, runId, "ledger.jsonl");
        if (existsSync(ledger)) {
          out.set(`${label}/runs/${runId}/ledger.jsonl`, readFileSync(ledger));
        }
      }
    }
  };
  collectRepo("repo", ws.repo);
  collectRepo("repo2", ws.repo2);
  return out;
}

export function stripSelfFromBoard(board: unknown): unknown {
  if (Array.isArray(board)) return board.map(stripSelfFromBoard);
  if (board && typeof board === "object") {
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(board as Record<string, unknown>)) {
      if (k === "self") continue;
      out[k] = stripSelfFromBoard(v);
    }
    return out;
  }
  return board;
}

export function readAfCallsLog(
  dataDir: string,
): Array<{ kind?: string; argv?: string[]; human?: boolean }> {
  const logPath = join(dataDir, "af-calls.jsonl");
  if (!existsSync(logPath)) return [];
  const raw = readFileSync(logPath, "utf8").trim();
  if (!raw) return [];
  return raw
    .split("\n")
    .map((line) => JSON.parse(line) as { kind?: string; argv?: string[]; human?: boolean });
}

export function relativeLedgerDiff(a: Map<string, Buffer>, b: Map<string, Buffer>): string[] {
  const keys = Array.from(new Set([...a.keys(), ...b.keys()])).sort();
  const diffs: string[] = [];
  for (const key of keys) {
    const bufA = a.get(key);
    const bufB = b.get(key);
    if (!bufA || !bufB) {
      diffs.push(`${key}: missing in ${!bufA ? "A" : "B"}`);
    } else if (Buffer.compare(bufA, bufB) !== 0) {
      const linesA = bufA.toString("utf8").split("\n");
      const linesB = bufB.toString("utf8").split("\n");
      let firstLine = -1;
      const maxLen = Math.max(linesA.length, linesB.length);
      for (let i = 0; i < maxLen; i += 1) {
        if (linesA[i] !== linesB[i]) {
          firstLine = i + 1;
          break;
        }
      }
      diffs.push(
        `${key}: bytes differ (A=${bufA.length}B vs B=${bufB.length}B, first diff line ${firstLine}: A=${(linesA[firstLine - 1] ?? "").slice(0, 180)} | B=${(linesB[firstLine - 1] ?? "").slice(0, 180)})`,
      );
    }
  }
  return diffs;
}
