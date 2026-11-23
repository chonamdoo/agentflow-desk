import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readlinkSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { DEFAULT_AFDESK_FLAGS } from "@codeden/server/afdesk-flags";
import { afterEach, describe, expect, it } from "vitest";
import { ensureBundledAfInstalled } from "../src/main/first-run";
import {
  checkRollbackAllowed,
  collectReceiptPids,
  discoverRegisteredRepoPaths,
  findUnsupportedCapabilities,
  isLinuxStatZombie,
  listInstalledAfVersions,
  parseDoctorProjects,
  parseMacPsStateAndComm,
  pruneOldAfVersions,
  readCurrentVersionDirName,
  rollbackMachineAfVersion,
  switchCurrentAfLink,
} from "../src/main/versions";

const tempDirs: string[] = [];

function createTempDir(prefix = "c28-"): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function sha256Hex(filePath: string): string {
  return createHash("sha256").update(readFileSync(filePath)).digest("hex").toLowerCase();
}

interface FakeAfSpec {
  version: string;
  capabilities: string[];
  maxLedgerSchema: number;
  logFile: string;
  failToolsResolve?: boolean;
}

function writeFakeVersionedAf(filePath: string, spec: FakeAfSpec): void {
  mkdirSync(dirname(filePath), { recursive: true });
  const script = `#!${process.execPath}
const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { spawnSync } = require("node:child_process");

const VERSION = ${JSON.stringify(spec.version)};
const CAPABILITIES = ${JSON.stringify(spec.capabilities)};
const MAX_SCHEMA = ${JSON.stringify(spec.maxLedgerSchema)};
const LOG_FILE = ${JSON.stringify(spec.logFile)};
const FAIL_TOOLS_RESOLVE = ${JSON.stringify(Boolean(spec.failToolsResolve))};

const SELF_BIN = fs.realpathSync(process.argv[1]);
const SELF_SHA = crypto.createHash("sha256").update(fs.readFileSync(SELF_BIN)).digest("hex").toLowerCase();
const ARGS = process.argv.slice(2);
const DISABLED = new Set(
  (process.env.AF_TEST_DISABLE || "")
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean),
);
const IS_RELAYED = process.env.AF_RELAYED === "1";

function appendLog(entry) {
  fs.mkdirSync(path.dirname(LOG_FILE), { recursive: true });
  fs.appendFileSync(LOG_FILE, JSON.stringify({ version: VERSION, selfSha: SELF_SHA, relayed: IS_RELAYED, args: ARGS, ...entry }) + "\\n");
}

function stateRoot() {
  return process.env.AGENT_FLOW_STATE_ROOT || path.join(process.env.HOME || "", ".local", "state", "agent-flow");
}

function flagValue(name) {
  const idx = ARGS.indexOf(name);
  return idx >= 0 && idx + 1 < ARGS.length ? ARGS[idx + 1] : null;
}

function readControlProjects(sr) {
  const controlPath = path.join(sr, "control.jsonl");
  const map = new Map();
  if (!fs.existsSync(controlPath)) return map;
  for (const line of fs.readFileSync(controlPath, "utf8").split(/\\r?\\n/)) {
    if (!line.trim()) continue;
    const rec = JSON.parse(line);
    if (rec.kind === "project.added") map.set(rec.id, rec.path);
    if (rec.kind === "project.removed") map.delete(rec.id);
  }
  return map;
}

function resolveProject(sr, token) {
  if (!token) return null;
  if (path.isAbsolute(token) && fs.existsSync(token)) {
    const projects = readControlProjects(sr);
    for (const [id, p] of projects.entries()) {
      if (path.resolve(p) === path.resolve(token)) return { id, path: p };
    }
    return { id: path.basename(token), path: token };
  }
  const projects = readControlProjects(sr);
  const p = projects.get(token);
  return p ? { id: token, path: p } : null;
}

function kitDir(repoPath) {
  return path.join(repoPath, ".git", "agent-flow", "kit");
}

function readKitMeta(repoPath) {
  const metaPath = path.join(kitDir(repoPath), "kit.json");
  if (!fs.existsSync(metaPath)) return null;
  return JSON.parse(fs.readFileSync(metaPath, "utf8"));
}

function installKit(repoPath) {
  const kd = kitDir(repoPath);
  fs.mkdirSync(kd, { recursive: true });
  const dst = path.join(kd, "af");
  fs.copyFileSync(SELF_BIN, dst);
  fs.chmodSync(dst, 0o755);
  const digest = crypto.createHash("sha256").update(fs.readFileSync(dst)).digest("hex").toLowerCase();
  const meta = { version: VERSION, digest, capabilities: CAPABILITIES };
  fs.writeFileSync(path.join(kd, "kit.json"), JSON.stringify(meta, null, 2));
  return meta;
}

function runsDir(repoPath) {
  return path.join(repoPath, ".git", "agent-flow", "runs");
}

function listRuns(repoPath) {
  const dir = runsDir(repoPath);
  if (!fs.existsSync(dir)) return [];
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue;
    const runFile = path.join(dir, entry.name, "run.json");
    if (!fs.existsSync(runFile)) continue;
    out.push(JSON.parse(fs.readFileSync(runFile, "utf8")));
  }
  return out;
}

function unfinishedRuns(repoPath) {
  return listRuns(repoPath).filter((r) => r.state === "running" || r.state === "paused");
}

function relayToKit(repoPath) {
  const kitBin = path.join(kitDir(repoPath), "af");
  const child = spawnSync(kitBin, ARGS, {
    encoding: "utf8",
    env: { ...process.env, AF_RELAYED: "1" },
  });
  if (child.stdout) process.stdout.write(child.stdout);
  if (child.stderr) process.stderr.write(child.stderr);
  process.exit(child.status ?? 1);
}

function hasCap(caps, needed) {
  if (caps.includes(needed)) return true;
  const m = /^afdesk\\/(\\d+)$/.exec(needed);
  if (!m) return false;
  const needTier = Number(m[1]);
  return caps.some((c) => {
    const cm = /^afdesk\\/(\\d+)$/.exec(c);
    return cm && Number(cm[1]) >= needTier;
  });
}

if (ARGS[0] === "--version") {
  appendLog({ event: "version" });
  process.stdout.write("af " + VERSION + "\\n");
  process.exit(0);
}

if (ARGS[0] === "state-root") {
  appendLog({ event: "state-root" });
  process.stdout.write(JSON.stringify({ resolved: stateRoot() }) + "\\n");
  process.exit(0);
}

if (ARGS[0] === "tools" && ARGS[1] === "resolve") {
  const sr = stateRoot();
  const currentLink = path.join(sr, "install", "current");
  let currentBefore = null;
  try {
    currentBefore = fs.readlinkSync(currentLink);
  } catch {}
  appendLog({ event: "tools.resolve", currentBefore });
  if (FAIL_TOOLS_RESOLVE) {
    process.stderr.write("tools resolve forced failure\\n");
    process.exit(1);
  }
  const afExe = flagValue("--af") || SELF_BIN;
  fs.mkdirSync(sr, { recursive: true });
  fs.writeFileSync(
    path.join(sr, "tools.lock.json"),
    JSON.stringify({ schema: 1, af: { path: afExe, sha256: SELF_SHA }, providers: {} }, null, 2),
  );
  process.stdout.write(JSON.stringify({ ok: true, af: afExe, sha256: SELF_SHA }) + "\\n");
  process.exit(0);
}

if (ARGS[0] === "project" && ARGS[1] === "add") {
  const sr = stateRoot();
  const repoPath = flagValue("--path") || process.cwd();
  const id = flagValue("--id") || path.basename(repoPath);
  fs.mkdirSync(sr, { recursive: true });
  fs.mkdirSync(path.join(repoPath, ".git", "agent-flow"), { recursive: true });
  fs.appendFileSync(
    path.join(sr, "control.jsonl"),
    JSON.stringify({ kind: "project.added", id, path: repoPath }) + "\\n",
  );
  fs.writeFileSync(
    path.join(repoPath, ".git", "agent-flow", "project.json"),
    JSON.stringify({ schema: 1, id, state_root: sr }, null, 2),
  );
  const meta = readKitMeta(repoPath) || installKit(repoPath);
  appendLog({ event: "project.add", id, repoPath, kitVersion: meta.version });
  process.stdout.write(JSON.stringify({ ok: true, id, path: repoPath, kit: meta }) + "\\n");
  process.exit(0);
}

if (ARGS[0] === "doctor" && ARGS.includes("--all")) {
  const sr = stateRoot();
  const projects = [];
  for (const [id, repoPath] of readControlProjects(sr).entries()) {
    const meta = readKitMeta(repoPath);
    projects.push({
      id,
      path: repoPath,
      kit: meta
        ? {
            version: meta.version,
            digest: meta.digest,
            capabilities: meta.capabilities,
            differs_from_machine: meta.digest !== SELF_SHA,
          }
        : null,
    });
  }
  appendLog({ event: "doctor", projectCount: projects.length });
  process.stdout.write(JSON.stringify({ projects }) + "\\n");
  process.exit(0);
}

if (ARGS[0] === "status" && ARGS.includes("--all") && ARGS.includes("--board")) {
  const sr = stateRoot();
  const projects = [];
  for (const [id, repoPath] of readControlProjects(sr).entries()) {
    const meta = readKitMeta(repoPath);
    projects.push({
      id,
      path: repoPath,
      kit: meta
        ? {
            version: meta.version,
            digest: meta.digest,
            capabilities: meta.capabilities,
            differs_from_machine: meta.digest !== SELF_SHA,
          }
        : null,
    });
  }
  appendLog({ event: "status.board", projectCount: projects.length });
  process.stdout.write(
    JSON.stringify({
      self: { exe: SELF_BIN, sha256: SELF_SHA, version: VERSION },
      projects,
    }) + "\\n",
  );
  process.exit(0);
}

if (ARGS[0] === "install") {
  const sr = stateRoot();
  if (ARGS.includes("--all")) {
    const upgraded = [];
    const skipped = [];
    for (const [id, repoPath] of readControlProjects(sr).entries()) {
      const active = unfinishedRuns(repoPath);
      if (active.length > 0) {
        skipped.push({ id, code: "kit_upgrade_blocked", unfinished_runs: active.map((r) => r.run) });
        continue;
      }
      const meta = installKit(repoPath);
      upgraded.push({ id, version: meta.version, digest: meta.digest });
    }
    appendLog({ event: "install.all", upgraded, skipped });
    process.stdout.write(JSON.stringify({ ok: true, upgraded, skipped }) + "\\n");
    process.exit(0);
  }
  const proj = resolveProject(sr, flagValue("--project"));
  if (!proj) {
    process.stderr.write("missing project\\n");
    process.exit(2);
  }
  const active = unfinishedRuns(proj.path);
  if (active.length > 0) {
    appendLog({ event: "install.blocked", project: proj.id, runs: active.map((r) => r.run) });
    process.stdout.write(
      JSON.stringify({ ok: false, code: "kit_upgrade_blocked", project: proj.id, unfinished_runs: active.map((r) => r.run) }) + "\\n",
    );
    process.exit(78);
  }
  const meta = installKit(proj.path);
  appendLog({ event: "install.project", project: proj.id, kitVersion: meta.version });
  process.stdout.write(JSON.stringify({ ok: true, project: proj.id, kit: meta }) + "\\n");
  process.exit(0);
}

if (ARGS[0] === "start") {
  const sr = stateRoot();
  const proj = resolveProject(sr, flagValue("--project"));
  if (!proj) process.exit(2);
  const runId = flagValue("--run") || "run-1";
  const needCap = flagValue("--need") || "afdesk/1";
  const ledgerSchema = Number(flagValue("--ledger-schema") || String(MAX_SCHEMA));
  let meta = readKitMeta(proj.path);
  if (!meta) meta = installKit(proj.path);

  if (DISABLED.has("cap_vs_version") && meta.digest !== SELF_SHA) {
    process.stdout.write(JSON.stringify({ ok: false, code: "kit_too_old", reason: "version_differs" }) + "\\n");
    process.exit(78);
  }

  if (!hasCap(meta.capabilities, needCap)) {
    const active = unfinishedRuns(proj.path);
    if (active.length > 0) {
      appendLog({ event: "start.kit_too_old", project: proj.id, needCap });
      process.stdout.write(
        JSON.stringify({ ok: false, code: "kit_too_old", need: needCap, unfinished_runs: active.map((r) => r.run) }) + "\\n",
      );
      process.exit(78);
    }
    meta = installKit(proj.path);
  }

  if (!IS_RELAYED && !DISABLED.has("repo_kit_pin")) {
    relayToKit(proj.path);
  }

  const rDir = path.join(runsDir(proj.path), runId);
  fs.mkdirSync(rDir, { recursive: true });
  const record = {
    run: runId,
    state: "running",
    card_state: "WORKING",
    kit_version: VERSION,
    kit_sha256: SELF_SHA,
    ledger_schema: ledgerSchema,
  };
  fs.writeFileSync(path.join(rDir, "run.json"), JSON.stringify(record, null, 2));
  appendLog({ event: "start.exec", project: proj.id, run: runId, kitVersion: meta.version });
  process.stdout.write(JSON.stringify({ ok: true, run: runId, self: { version: VERSION, sha256: SELF_SHA } }) + "\\n");
  process.exit(0);
}

if (ARGS[0] === "continue" || ARGS[0] === "resume" || ARGS[0] === "pause") {
  const sr = stateRoot();
  const proj = resolveProject(sr, flagValue("--project"));
  if (!proj) process.exit(2);
  const runId = flagValue("--run") || "run-1";

  if (!IS_RELAYED && !DISABLED.has("repo_kit_pin")) {
    relayToKit(proj.path);
  }

  const runFile = path.join(runsDir(proj.path), runId, "run.json");
  if (!fs.existsSync(runFile)) {
    process.stderr.write("run not found\\n");
    process.exit(2);
  }
  const run = JSON.parse(fs.readFileSync(runFile, "utf8"));
  if (ARGS[0] === "pause") {
    run.state = "paused";
    run.card_state = "PAUSED";
    fs.writeFileSync(runFile, JSON.stringify(run, null, 2));
  } else if (ARGS[0] === "resume") {
    run.state = "running";
    run.card_state = "WORKING";
    fs.writeFileSync(runFile, JSON.stringify(run, null, 2));
  }
  appendLog({ event: ARGS[0], project: proj.id, run: runId });
  process.stdout.write(
    JSON.stringify({
      ok: true,
      verb: ARGS[0],
      run: runId,
      card_state: run.card_state,
      self: { version: VERSION, sha256: SELF_SHA },
    }) + "\\n",
  );
  process.exit(0);
}

if (ARGS[0] === "abort") {
  const sr = stateRoot();
  const proj = resolveProject(sr, flagValue("--project"));
  if (!proj) process.exit(2);
  const runId = flagValue("--run") || "run-1";

  if (DISABLED.has("contract_14_abort") && !IS_RELAYED) {
    relayToKit(proj.path);
  }

  const rDir = path.join(runsDir(proj.path), runId);
  const runFile = path.join(rDir, "run.json");
  if (!fs.existsSync(runFile)) {
    process.stderr.write("run not found\\n");
    process.exit(2);
  }
  const run = JSON.parse(fs.readFileSync(runFile, "utf8"));
  const unreadableFutureLedger = Number(run.ledger_schema || 1) > MAX_SCHEMA;

  if (unreadableFutureLedger) {
    if (DISABLED.has("end_marker_abort")) {
      process.stderr.write("unsupported ledger schema: " + run.ledger_schema + "\\n");
      process.exit(2);
    }
    fs.writeFileSync(
      path.join(rDir, "aborted.json"),
      JSON.stringify({ run: runId, via: "end_marker", aborted_by_sha256: SELF_SHA, cause: "human_abort" }, null, 2),
    );
    appendLog({ event: "abort.end_marker", project: proj.id, run: runId });
    process.stdout.write(
      JSON.stringify({
        ok: true,
        run: runId,
        via: "end_marker",
        card_state: "CANCELLED",
        executed_by_sha256: SELF_SHA,
        relayed: IS_RELAYED,
      }) + "\\n",
    );
    process.exit(4);
  }

  run.state = "cancelled";
  run.card_state = "CANCELLED";
  fs.writeFileSync(runFile, JSON.stringify(run, null, 2));
  fs.writeFileSync(
    path.join(rDir, "aborted.json"),
    JSON.stringify({ run: runId, via: "direct", aborted_by_sha256: SELF_SHA, cause: "human_abort" }, null, 2),
  );
  appendLog({ event: "abort.direct", project: proj.id, run: runId });
  process.stdout.write(
    JSON.stringify({
      ok: true,
      run: runId,
      via: "direct",
      card_state: "CANCELLED",
      executed_by_sha256: SELF_SHA,
      relayed: IS_RELAYED,
    }) + "\\n",
  );
  process.exit(0);
}

process.stderr.write("unexpected args: " + ARGS.join(" ") + "\\n");
process.exit(2);
`;
  writeFileSync(filePath, script, "utf8");
  chmodSync(filePath, 0o755);
}

function runBin(
  binPath: string,
  args: string[],
  env: NodeJS.ProcessEnv,
): { code: number; stdout: string; stderr: string; json: Record<string, unknown> | null } {
  const res = spawnSync(binPath, args, { encoding: "utf8", env });
  let json: Record<string, unknown> | null = null;
  try {
    json = JSON.parse(res.stdout.trim()) as Record<string, unknown>;
  } catch {
    json = null;
  }
  return {
    code: res.status ?? 1,
    stdout: res.stdout ?? "",
    stderr: res.stderr ?? "",
    json,
  };
}

function makeFakeRepo(root: string, name: string): string {
  const repoPath = join(root, name);
  mkdirSync(join(repoPath, ".git"), { recursive: true });
  return repoPath;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("M5 C28 two-layer machine update, pruning, kit compatibility, and rollback", () => {
  it("machine update keeps repo kit, preserves old dir while supervisor is alive, prunes on next launch, and fails when repo kit pinning is disabled", async () => {
    const root = createTempDir("c28-keep-kit-");
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const logFile = join(root, "af.jsonl");
    const repoPath = makeFakeRepo(root, "repo-alpha");
    mkdirSync(homeDir, { recursive: true });

    const v1Bundled = join(root, "bundle-v1", "af");
    const v2Bundled = join(root, "bundle-v2", "af");
    writeFakeVersionedAf(v1Bundled, {
      version: "1.0.0",
      capabilities: ["afdesk/1", "afdesk/2"],
      maxLedgerSchema: 1,
      logFile,
    });
    writeFakeVersionedAf(v2Bundled, {
      version: "2.0.0",
      capabilities: ["afdesk/1", "afdesk/2", "afdesk/3"],
      maxLedgerSchema: 2,
      logFile,
    });

    const env: NodeJS.ProcessEnv = {
      HOME: homeDir,
      AGENT_FLOW_STATE_ROOT: stateRoot,
      PATH: "/usr/bin:/bin",
    };

    const install1 = await ensureBundledAfInstalled({
      bundledBinary: v1Bundled,
      env,
      readLoginShellPath: async () => null,
    });
    expect(install1?.toolsResolveOk).toBe(true);
    const v1DirName = `1.0.0-${install1?.sha8}`;
    const v1Dir = join(stateRoot, "install", v1DirName);
    const currentAf = join(stateRoot, "install", "current", "af");

    expect(
      runBin(currentAf, ["project", "add", "--id", "alpha", "--path", repoPath], env).code,
    ).toBe(0);
    expect(runBin(currentAf, ["start", "--project", "alpha", "--run", "run-1"], env).code).toBe(0);

    const repoKitAf = join(repoPath, ".git", "agent-flow", "kit", "af");
    const repoKitShaBefore = sha256Hex(repoKitAf);
    const contBefore = runBin(currentAf, ["continue", "--project", "alpha", "--run", "run-1"], env);
    expect(contBefore.code).toBe(0);
    expect((contBefore.json?.self as { sha256?: string })?.sha256).toBe(repoKitShaBefore);

    const fakeSupervisorPid = 424242;
    const scopeDir = join(repoPath, ".git", "agent-flow", "runs", "run-1", "scope");
    mkdirSync(scopeDir, { recursive: true });
    writeFileSync(
      join(scopeDir, "worker-1.json"),
      JSON.stringify({
        supervisor: { pid: fakeSupervisorPid, start_time: 12345 },
        run: "run-1",
        unrelated_counts: [777, 888],
      }),
      "utf8",
    );
    expect(discoverRegisteredRepoPaths(stateRoot)).toEqual([repoPath]);
    const discoveredPids = collectReceiptPids(stateRoot);
    expect(discoveredPids).toContain(fakeSupervisorPid);
    expect(discoveredPids).not.toContain(12345);
    expect(discoveredPids).not.toContain(777);
    expect(discoveredPids).not.toContain(888);

    let supervisorAlive = true;
    const inspectProcess = (pid: number) =>
      pid === fakeSupervisorPid && supervisorAlive
        ? { alive: true, exePath: join(v1Dir, "af") }
        : { alive: false, exePath: null };

    const install2 = await ensureBundledAfInstalled({
      bundledBinary: v2Bundled,
      env,
      inspectProcess,
      readLoginShellPath: async () => null,
    });
    expect(install2?.toolsResolveOk).toBe(true);
    const v2DirName = `2.0.0-${install2?.sha8}`;
    const v2Sha = sha256Hex(install2?.installedBinary ?? "");

    const events = readFileSync(logFile, "utf8")
      .trim()
      .split("\n")
      .map(
        (line) => JSON.parse(line) as { event?: string; version?: string; currentBefore?: string },
      );
    const v2ResolveEvent = events.find((e) => e.event === "tools.resolve" && e.version === "2.0.0");
    expect(v2ResolveEvent?.currentBefore).toBe(v1DirName);
    expect(readlinkSync(join(stateRoot, "install", "current"))).toBe(v2DirName);
    expect(sha256Hex(repoKitAf)).toBe(repoKitShaBefore);

    expect(existsSync(v1Dir)).toBe(true);
    expect(install2?.pruneResult.kept).toContainEqual({
      dirName: v1DirName,
      reason: "active_process",
      pids: [fakeSupervisorPid],
    });
    expect(install2?.pruneResult.removed).toEqual([]);

    const contAfter = runBin(currentAf, ["continue", "--project", "alpha", "--run", "run-1"], env);
    expect(contAfter.code).toBe(0);
    expect((contAfter.json?.self as { sha256?: string })?.sha256).toBe(repoKitShaBefore);
    expect((contAfter.json?.self as { sha256?: string })?.sha256).not.toBe(v2Sha);

    const contPinDisabled = runBin(
      currentAf,
      ["continue", "--project", "alpha", "--run", "run-1"],
      { ...env, AF_TEST_DISABLE: "repo_kit_pin" },
    );
    expect(contPinDisabled.code).toBe(0);
    expect((contPinDisabled.json?.self as { sha256?: string })?.sha256).toBe(v2Sha);
    expect((contPinDisabled.json?.self as { sha256?: string })?.sha256).not.toBe(repoKitShaBefore);

    supervisorAlive = false;
    const relaunch = await ensureBundledAfInstalled({
      bundledBinary: v2Bundled,
      env,
      inspectProcess,
      readLoginShellPath: async () => null,
    });
    expect(relaunch?.pruneResult.removed).toContain(v1DirName);
    expect(existsSync(v1Dir)).toBe(false);
    expect(sha256Hex(repoKitAf)).toBe(repoKitShaBefore);
  });

  it("paused run resumes after machine update even after old machine version dir is pruned", async () => {
    const root = createTempDir("c28-paused-");
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const logFile = join(root, "af.jsonl");
    const repoPath = makeFakeRepo(root, "repo-paused");
    mkdirSync(homeDir, { recursive: true });

    const v1Bundled = join(root, "bundle-v1", "af");
    const v2Bundled = join(root, "bundle-v2", "af");
    writeFakeVersionedAf(v1Bundled, {
      version: "1.0.0",
      capabilities: ["afdesk/1", "afdesk/2"],
      maxLedgerSchema: 1,
      logFile,
    });
    writeFakeVersionedAf(v2Bundled, {
      version: "2.0.0",
      capabilities: ["afdesk/1", "afdesk/2", "afdesk/3"],
      maxLedgerSchema: 2,
      logFile,
    });

    const env: NodeJS.ProcessEnv = {
      HOME: homeDir,
      AGENT_FLOW_STATE_ROOT: stateRoot,
      PATH: "/usr/bin:/bin",
    };

    const install1 = await ensureBundledAfInstalled({
      bundledBinary: v1Bundled,
      env,
      readLoginShellPath: async () => null,
    });
    const v1DirName = `1.0.0-${install1?.sha8}`;
    const v1Dir = join(stateRoot, "install", v1DirName);
    const currentAfx = join(stateRoot, "install", "current", "afx");

    expect(
      runBin(currentAfx, ["project", "add", "--id", "paused", "--path", repoPath], env).code,
    ).toBe(0);
    expect(runBin(currentAfx, ["start", "--project", "paused", "--run", "run-p1"], env).code).toBe(
      0,
    );
    expect(runBin(currentAfx, ["pause", "--project", "paused", "--run", "run-p1"], env).code).toBe(
      0,
    );
    const repoKitSha = sha256Hex(join(repoPath, ".git", "agent-flow", "kit", "af"));

    const install2 = await ensureBundledAfInstalled({
      bundledBinary: v2Bundled,
      env,
      readLoginShellPath: async () => null,
    });
    expect(install2?.pruneResult.removed).toContain(v1DirName);
    expect(existsSync(v1Dir)).toBe(false);

    const resumed = runBin(currentAfx, ["resume", "--project", "paused", "--run", "run-p1"], env);
    expect(resumed.code).toBe(0);
    expect(resumed.json?.card_state).toBe("WORKING");
    expect((resumed.json?.self as { sha256?: string })?.sha256).toBe(repoKitSha);

    const attached = runBin(
      currentAfx,
      ["continue", "--project", "paused", "--run", "run-p1"],
      env,
    );
    expect(attached.code).toBe(0);
    expect((attached.json?.self as { sha256?: string })?.sha256).toBe(repoKitSha);
  });

  it("new machine af cancels old kit run directly without relay and fails when contract 14 abort is disabled", async () => {
    const root = createTempDir("c28-cancel-old-");
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const logFile = join(root, "af.jsonl");
    const repoPath = makeFakeRepo(root, "repo-cancel");
    mkdirSync(homeDir, { recursive: true });

    const v1Bundled = join(root, "bundle-v1", "af");
    const v2Bundled = join(root, "bundle-v2", "af");
    writeFakeVersionedAf(v1Bundled, {
      version: "1.0.0",
      capabilities: ["afdesk/1", "afdesk/2"],
      maxLedgerSchema: 1,
      logFile,
    });
    writeFakeVersionedAf(v2Bundled, {
      version: "2.0.0",
      capabilities: ["afdesk/1", "afdesk/2", "afdesk/3"],
      maxLedgerSchema: 2,
      logFile,
    });

    const env: NodeJS.ProcessEnv = {
      HOME: homeDir,
      AGENT_FLOW_STATE_ROOT: stateRoot,
      PATH: "/usr/bin:/bin",
    };

    await ensureBundledAfInstalled({
      bundledBinary: v1Bundled,
      env,
      readLoginShellPath: async () => null,
    });
    const currentAfx = join(stateRoot, "install", "current", "afx");
    expect(
      runBin(currentAfx, ["project", "add", "--id", "cancel", "--path", repoPath], env).code,
    ).toBe(0);
    expect(runBin(currentAfx, ["start", "--project", "cancel", "--run", "run-c1"], env).code).toBe(
      0,
    );
    expect(runBin(currentAfx, ["start", "--project", "cancel", "--run", "run-c2"], env).code).toBe(
      0,
    );

    const install2 = await ensureBundledAfInstalled({
      bundledBinary: v2Bundled,
      env,
      readLoginShellPath: async () => null,
    });
    const v2Sha = sha256Hex(install2?.installedBinary ?? "");

    const aborted = runBin(currentAfx, ["abort", "--project", "cancel", "--run", "run-c1"], env);
    expect(aborted.code).toBe(0);
    expect(aborted.json?.card_state).toBe("CANCELLED");
    expect(aborted.json?.relayed).toBe(false);
    expect(aborted.json?.executed_by_sha256).toBe(v2Sha);
    expect(existsSync(join(repoPath, ".git", "agent-flow", "runs", "run-c1", "aborted.json"))).toBe(
      true,
    );

    const abortedDisabled = runBin(
      currentAfx,
      ["abort", "--project", "cancel", "--run", "run-c2"],
      { ...env, AF_TEST_DISABLE: "contract_14_abort" },
    );
    expect(abortedDisabled.json?.relayed).toBe(true);
    expect(abortedDisabled.json?.executed_by_sha256).not.toBe(v2Sha);
  });

  it("kit difference is visible, not an error, returns 78 kit_too_old only on missing capability, auto-upgrades when idle, and fails when version is conflated with capability", async () => {
    const root = createTempDir("c28-kit-diff-");
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const logFile = join(root, "af.jsonl");
    const repoPath = makeFakeRepo(root, "repo-diff");
    mkdirSync(homeDir, { recursive: true });

    const v1Bundled = join(root, "bundle-v1", "af");
    const v2Bundled = join(root, "bundle-v2", "af");
    writeFakeVersionedAf(v1Bundled, {
      version: "1.0.0",
      capabilities: ["afdesk/1", "afdesk/2"],
      maxLedgerSchema: 1,
      logFile,
    });
    writeFakeVersionedAf(v2Bundled, {
      version: "2.0.0",
      capabilities: ["afdesk/1", "afdesk/2", "afdesk/3"],
      maxLedgerSchema: 2,
      logFile,
    });

    const env: NodeJS.ProcessEnv = {
      HOME: homeDir,
      AGENT_FLOW_STATE_ROOT: stateRoot,
      PATH: "/usr/bin:/bin",
    };

    await ensureBundledAfInstalled({
      bundledBinary: v1Bundled,
      env,
      readLoginShellPath: async () => null,
    });
    const currentAf = join(stateRoot, "install", "current", "af");
    expect(
      runBin(currentAf, ["project", "add", "--id", "diff", "--path", repoPath], env).code,
    ).toBe(0);

    await ensureBundledAfInstalled({
      bundledBinary: v2Bundled,
      env,
      readLoginShellPath: async () => null,
    });

    const docBefore = runBin(currentAf, ["doctor", "--all"], env);
    expect(docBefore.code).toBe(0);
    const parsedProjects = parseDoctorProjects(docBefore.stdout);
    expect(parsedProjects).toEqual([
      {
        id: "diff",
        path: repoPath,
        version: "1.0.0",
        capabilities: ["afdesk/1", "afdesk/2"],
        differsFromMachine: true,
      },
    ]);

    const startCap1 = runBin(
      currentAf,
      ["start", "--project", "diff", "--run", "run-1", "--need", "afdesk/1"],
      env,
    );
    expect(startCap1.code).toBe(0);

    const startVersionConflated = runBin(
      currentAf,
      ["start", "--project", "diff", "--run", "run-fail", "--need", "afdesk/1"],
      { ...env, AF_TEST_DISABLE: "cap_vs_version" },
    );
    expect(startVersionConflated.code).toBe(78);

    const startCap3Blocked = runBin(
      currentAf,
      ["start", "--project", "diff", "--run", "run-2", "--need", "afdesk/3"],
      env,
    );
    expect(startCap3Blocked.code).toBe(78);
    expect(startCap3Blocked.json?.code).toBe("kit_too_old");

    expect(runBin(currentAf, ["abort", "--project", "diff", "--run", "run-1"], env).code).toBe(0);

    const startCap3AutoUpgraded = runBin(
      currentAf,
      ["start", "--project", "diff", "--run", "run-3", "--need", "afdesk/3"],
      env,
    );
    expect(startCap3AutoUpgraded.code).toBe(0);

    const docAfter = runBin(currentAf, ["doctor", "--all"], env);
    const parsedAfter = parseDoctorProjects(docAfter.stdout);
    expect(parsedAfter[0]?.version).toBe("2.0.0");
    expect(parsedAfter[0]?.differsFromMachine).toBe(false);
    expect(parsedAfter[0]?.capabilities).toEqual(["afdesk/1", "afdesk/2", "afdesk/3"]);
  });

  it("install refused with unfinished run for --project (78 kit_upgrade_blocked) and skipped/listed by --all", async () => {
    const root = createTempDir("c28-install-refused-");
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const logFile = join(root, "af.jsonl");
    const repoBusy = makeFakeRepo(root, "repo-busy");
    const repoIdle = makeFakeRepo(root, "repo-idle");
    mkdirSync(homeDir, { recursive: true });

    const v1Bundled = join(root, "bundle-v1", "af");
    const v2Bundled = join(root, "bundle-v2", "af");
    writeFakeVersionedAf(v1Bundled, {
      version: "1.0.0",
      capabilities: ["afdesk/1", "afdesk/2"],
      maxLedgerSchema: 1,
      logFile,
    });
    writeFakeVersionedAf(v2Bundled, {
      version: "2.0.0",
      capabilities: ["afdesk/1", "afdesk/2", "afdesk/3"],
      maxLedgerSchema: 2,
      logFile,
    });

    const env: NodeJS.ProcessEnv = {
      HOME: homeDir,
      AGENT_FLOW_STATE_ROOT: stateRoot,
      PATH: "/usr/bin:/bin",
    };

    await ensureBundledAfInstalled({
      bundledBinary: v1Bundled,
      env,
      readLoginShellPath: async () => null,
    });
    const currentAf = join(stateRoot, "install", "current", "af");
    expect(
      runBin(currentAf, ["project", "add", "--id", "busy", "--path", repoBusy], env).code,
    ).toBe(0);
    expect(
      runBin(currentAf, ["project", "add", "--id", "idle", "--path", repoIdle], env).code,
    ).toBe(0);
    expect(runBin(currentAf, ["start", "--project", "busy", "--run", "run-b1"], env).code).toBe(0);
    expect(runBin(currentAf, ["pause", "--project", "busy", "--run", "run-b1"], env).code).toBe(0);

    await ensureBundledAfInstalled({
      bundledBinary: v2Bundled,
      env,
      readLoginShellPath: async () => null,
    });

    const single = runBin(currentAf, ["install", "--project", "busy"], env);
    expect(single.code).toBe(78);
    expect(single.json?.code).toBe("kit_upgrade_blocked");

    const all = runBin(currentAf, ["install", "--all"], env);
    expect(all.code).toBe(0);
    expect(all.json?.upgraded).toEqual([expect.objectContaining({ id: "idle", version: "2.0.0" })]);
    expect(all.json?.skipped).toEqual([
      expect.objectContaining({ id: "busy", code: "kit_upgrade_blocked" }),
    ]);

    const doc = parseDoctorProjects(runBin(currentAf, ["doctor", "--all"], env).stdout);
    expect(doc.find((p) => p.id === "idle")?.differsFromMachine).toBe(false);
    expect(doc.find((p) => p.id === "busy")?.differsFromMachine).toBe(true);
  });

  it("rollback refused when a kit is ahead and lists blocking repos; succeeds after kit is downgraded", async () => {
    const root = createTempDir("c28-rollback-");
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const logFile = join(root, "af.jsonl");
    const repoAhead = makeFakeRepo(root, "repo-ahead");
    const repoCompat = makeFakeRepo(root, "repo-compat");
    mkdirSync(homeDir, { recursive: true });

    const v1Bundled = join(root, "bundle-v1", "af");
    const v2Bundled = join(root, "bundle-v2", "af");
    writeFakeVersionedAf(v1Bundled, {
      version: "1.0.0",
      capabilities: ["afdesk/1", "afdesk/2"],
      maxLedgerSchema: 1,
      logFile,
    });
    writeFakeVersionedAf(v2Bundled, {
      version: "2.0.0",
      capabilities: ["afdesk/1", "afdesk/2", "afdesk/3"],
      maxLedgerSchema: 2,
      logFile,
    });

    const env: NodeJS.ProcessEnv = {
      HOME: homeDir,
      AGENT_FLOW_STATE_ROOT: stateRoot,
      PATH: "/usr/bin:/bin",
    };

    const install1 = await ensureBundledAfInstalled({
      bundledBinary: v1Bundled,
      env,
      readLoginShellPath: async () => null,
    });
    const v1DirName = `1.0.0-${install1?.sha8}`;
    const v1Bin = install1?.installedBinary ?? "";
    const currentAf = join(stateRoot, "install", "current", "af");
    expect(
      runBin(currentAf, ["project", "add", "--id", "compat", "--path", repoCompat], env).code,
    ).toBe(0);

    const holdPid = 515151;
    writeFileSync(
      join(stateRoot, "supervisor.receipt.json"),
      JSON.stringify({ supervisor: holdPid }),
    );
    const install2 = await ensureBundledAfInstalled({
      bundledBinary: v2Bundled,
      env,
      inspectProcess: (pid) =>
        pid === holdPid ? { alive: true, exePath: v1Bin } : { alive: false, exePath: null },
      readLoginShellPath: async () => null,
    });
    const v2DirName = `2.0.0-${install2?.sha8}`;
    expect(listInstalledAfVersions(stateRoot).map((v) => v.dirName)).toEqual([
      v1DirName,
      v2DirName,
    ]);

    expect(
      runBin(currentAf, ["project", "add", "--id", "ahead", "--path", repoAhead], env).code,
    ).toBe(0);

    const refused = await rollbackMachineAfVersion({
      stateRoot,
      targetDirName: v1DirName,
      env,
    });
    expect(refused.ok).toBe(false);
    if (!refused.ok) {
      expect(refused.code).toBe("kit_ahead_of_target");
      expect(refused.blockingProjects).toEqual([
        {
          id: "ahead",
          path: repoAhead,
          version: "2.0.0",
          capabilities: ["afdesk/1", "afdesk/2", "afdesk/3"],
          unsupportedCapabilities: ["afdesk/3"],
        },
      ]);
      expect(refused.message).toContain("ahead");
    }
    expect(readCurrentVersionDirName(stateRoot)).toBe(v2DirName);
    const lockWhileRefused = JSON.parse(
      readFileSync(join(stateRoot, "tools.lock.json"), "utf8"),
    ) as {
      af?: { path?: string };
    };
    expect(lockWhileRefused.af?.path).toBe(install2?.installedBinary);

    expect(runBin(v1Bin, ["install", "--project", "ahead"], env).code).toBe(0);

    const allowed = await checkRollbackAllowed({
      stateRoot,
      targetDirName: v1DirName,
      env,
    });
    expect(allowed.ok).toBe(true);

    const rolledBack = await rollbackMachineAfVersion({
      stateRoot,
      targetDirName: v1DirName,
      env,
    });
    expect(rolledBack.ok).toBe(true);
    expect(readCurrentVersionDirName(stateRoot)).toBe(v1DirName);
    const lockAfterRollback = JSON.parse(
      readFileSync(join(stateRoot, "tools.lock.json"), "utf8"),
    ) as { af?: { path?: string } };
    expect(lockAfterRollback.af?.path).toBe(v1Bin);
    expect(lockAfterRollback.af?.path).not.toContain("/install/current/");
  });

  it("abort works after forced rollback via end-marker path (0 or 4, P1a aborted.json) and fails when end-marker path is disabled", async () => {
    const root = createTempDir("c28-forced-rollback-");
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const logFile = join(root, "af.jsonl");
    const repoPath = makeFakeRepo(root, "repo-future");
    mkdirSync(homeDir, { recursive: true });

    const v1Bundled = join(root, "bundle-v1", "af");
    const v2Bundled = join(root, "bundle-v2", "af");
    writeFakeVersionedAf(v1Bundled, {
      version: "1.0.0",
      capabilities: ["afdesk/1", "afdesk/2"],
      maxLedgerSchema: 1,
      logFile,
    });
    writeFakeVersionedAf(v2Bundled, {
      version: "2.0.0",
      capabilities: ["afdesk/1", "afdesk/2", "afdesk/3"],
      maxLedgerSchema: 2,
      logFile,
    });

    const env: NodeJS.ProcessEnv = {
      HOME: homeDir,
      AGENT_FLOW_STATE_ROOT: stateRoot,
      PATH: "/usr/bin:/bin",
    };

    const install1 = await ensureBundledAfInstalled({
      bundledBinary: v1Bundled,
      env,
      readLoginShellPath: async () => null,
    });
    const v1DirName = `1.0.0-${install1?.sha8}`;
    const v1Bin = install1?.installedBinary ?? "";

    const holdPid = 616161;
    writeFileSync(join(stateRoot, "guard.pid"), JSON.stringify({ pid: holdPid, start_time: 1 }));
    await ensureBundledAfInstalled({
      bundledBinary: v2Bundled,
      env,
      inspectProcess: (pid) =>
        pid === holdPid ? { alive: true, exePath: v1Bin } : { alive: false, exePath: null },
      readLoginShellPath: async () => null,
    });

    const currentAfx = join(stateRoot, "install", "current", "afx");
    expect(
      runBin(currentAfx, ["project", "add", "--id", "future", "--path", repoPath], env).code,
    ).toBe(0);
    expect(
      runBin(
        currentAfx,
        ["start", "--project", "future", "--run", "run-f1", "--ledger-schema", "2"],
        env,
      ).code,
    ).toBe(0);
    expect(
      runBin(
        currentAfx,
        ["start", "--project", "future", "--run", "run-f2", "--ledger-schema", "2"],
        env,
      ).code,
    ).toBe(0);

    switchCurrentAfLink(stateRoot, v1DirName);
    expect(readCurrentVersionDirName(stateRoot)).toBe(v1DirName);

    const aborted = runBin(currentAfx, ["abort", "--project", "future", "--run", "run-f1"], env);
    expect([0, 4]).toContain(aborted.code);
    expect(aborted.json?.via).toBe("end_marker");
    expect(existsSync(join(repoPath, ".git", "agent-flow", "runs", "run-f1", "aborted.json"))).toBe(
      true,
    );

    const disabledAbort = runBin(currentAfx, ["abort", "--project", "future", "--run", "run-f2"], {
      ...env,
      AF_TEST_DISABLE: "end_marker_abort",
    });
    expect([0, 4]).not.toContain(disabledAbort.code);
    expect(existsSync(join(repoPath, ".git", "agent-flow", "runs", "run-f2", "aborted.json"))).toBe(
      false,
    );
  });

  it("keeps current intact on failed tools resolve, protects tools.lock target during prune, checks capability tiers, and disables network self-update", async () => {
    expect(DEFAULT_AFDESK_FLAGS.selfUpdate).toBe(false);
    expect(findUnsupportedCapabilities(["afdesk/1", "afdesk/2"], ["afdesk/2"])).toEqual([]);
    expect(findUnsupportedCapabilities(["afdesk/1", "afdesk/3"], ["afdesk/1", "afdesk/2"])).toEqual(
      ["afdesk/3"],
    );
    expect(isLinuxStatZombie("4242 (af worker) Z 1 4242 4242 0 -1")).toBe(true);
    expect(isLinuxStatZombie("4242 (af worker) S 1 4242 4242 0 -1")).toBe(false);
    expect(parseMacPsStateAndComm("Z+   /tmp/install/1.0.0-abcdef01/af\n")).toEqual({
      alive: false,
      exePath: null,
    });
    expect(parseMacPsStateAndComm("S+   /tmp/AgentFlow Desk/install/1.0.0-abcdef01/af\n")).toEqual({
      alive: true,
      exePath: "/tmp/AgentFlow Desk/install/1.0.0-abcdef01/af",
    });

    const root = createTempDir("c28-edge-");
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const logFile = join(root, "af.jsonl");
    mkdirSync(homeDir, { recursive: true });

    const v1Bundled = join(root, "bundle-v1", "af");
    const v2Broken = join(root, "bundle-v2-broken", "af");
    writeFakeVersionedAf(v1Bundled, {
      version: "1.0.0",
      capabilities: ["afdesk/1"],
      maxLedgerSchema: 1,
      logFile,
    });
    writeFakeVersionedAf(v2Broken, {
      version: "2.0.0",
      capabilities: ["afdesk/1", "afdesk/2"],
      maxLedgerSchema: 2,
      logFile,
      failToolsResolve: true,
    });

    const env: NodeJS.ProcessEnv = {
      HOME: homeDir,
      AGENT_FLOW_STATE_ROOT: stateRoot,
      PATH: "/usr/bin:/bin",
    };

    const first = await ensureBundledAfInstalled({
      bundledBinary: v1Bundled,
      env,
      readLoginShellPath: async () => null,
    });
    const v1DirName = `1.0.0-${first?.sha8}`;

    const failedUpgrade = await ensureBundledAfInstalled({
      bundledBinary: v2Broken,
      env,
      readLoginShellPath: async () => null,
    });
    expect(failedUpgrade?.toolsResolveOk).toBe(false);
    expect(readCurrentVersionDirName(stateRoot)).toBe(v1DirName);
    expect(existsSync(join(stateRoot, "install", v1DirName))).toBe(true);

    const v2DirName = `2.0.0-${failedUpgrade?.sha8}`;
    const prune = pruneOldAfVersions({
      stateRoot,
      currentDirName: v2DirName,
      inspectProcess: () => ({ alive: false, exePath: null }),
    });
    expect(prune.kept).toContainEqual({ dirName: v1DirName, reason: "tools_lock", pids: [] });
    expect(prune.removed).toEqual([]);

    const unresolvedPid = 717171;
    const rolesDir = join(stateRoot, "roles");
    mkdirSync(rolesDir, { recursive: true });
    writeFileSync(
      join(rolesDir, "pm.json"),
      JSON.stringify({ supervisor: unresolvedPid, role: "pm" }),
      "utf8",
    );
    expect(collectReceiptPids(stateRoot)).toContain(unresolvedPid);
    rmSync(join(stateRoot, "tools.lock.json"), { force: true });
    const failSafePrune = pruneOldAfVersions({
      stateRoot,
      currentDirName: v2DirName,
      inspectProcess: (pid) =>
        pid === unresolvedPid ? { alive: true, exePath: null } : { alive: false, exePath: null },
    });
    expect(failSafePrune.removed).toEqual([]);
    expect(failSafePrune.kept).toContainEqual({
      dirName: v1DirName,
      reason: "active_process",
      pids: [unresolvedPid],
    });
    expect(existsSync(join(stateRoot, "install", v1DirName))).toBe(true);

    expect(() => switchCurrentAfLink(stateRoot, "../escape")).toThrow(/Invalid installed version/);
    const missingRollback = await checkRollbackAllowed({
      stateRoot,
      targetDirName: "9.9.9-00000000",
      env,
    });
    expect(missingRollback.ok).toBe(false);
    if (!missingRollback.ok) {
      expect(missingRollback.code).toBe("target_missing");
    }
    const doctorFailRollback = await checkRollbackAllowed({
      stateRoot,
      targetDirName: v1DirName,
      env,
      runAf: async () => ({ code: 2, stdout: "", stderr: "boom", timedOut: false }),
    });
    expect(doctorFailRollback.ok).toBe(false);
    if (!doctorFailRollback.ok) {
      expect(doctorFailRollback.code).toBe("doctor_failed");
    }
    const unknownTargetCapsRollback = await checkRollbackAllowed({
      stateRoot,
      targetDirName: v1DirName,
      env,
      runAf: async ({ argv }) => {
        if (argv[0] === "doctor") {
          return {
            code: 0,
            stdout: JSON.stringify({
              projects: [
                {
                  id: "p1",
                  path: "/tmp/p1",
                  kit: { version: "2.0.0", capabilities: ["afdesk/3"], differs_from_machine: true },
                },
              ],
            }),
            stderr: "",
            timedOut: false,
          };
        }
        return {
          code: 0,
          stdout: JSON.stringify({
            self: { exe: "/tmp/v1/af", sha256: "a".repeat(64), version: "1.0.0" },
            projects: [
              {
                id: "p1",
                path: "/tmp/p1",
                kit: { version: "2.0.0", capabilities: ["afdesk/3"], differs_from_machine: true },
              },
            ],
          }),
          stderr: "",
          timedOut: false,
        };
      },
    });
    expect(unknownTargetCapsRollback.ok).toBe(false);
    if (!unknownTargetCapsRollback.ok) {
      expect(unknownTargetCapsRollback.code).toBe("doctor_failed");
    }
    const mismatchedDigestRollback = await checkRollbackAllowed({
      stateRoot,
      targetDirName: v1DirName,
      env,
      runAf: async ({ argv }) => {
        if (argv[0] === "doctor") {
          return {
            code: 0,
            stdout: JSON.stringify({
              projects: [
                {
                  id: "p1",
                  path: "/tmp/p1",
                  kit: {
                    version: "2.0.0",
                    digest: "f".repeat(64),
                    capabilities: ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4"],
                    differs_from_machine: false,
                  },
                },
              ],
            }),
            stderr: "",
            timedOut: false,
          };
        }
        return {
          code: 0,
          stdout: JSON.stringify({
            self: { exe: "/tmp/v1/af", sha256: "a".repeat(64), version: "2.0.0" },
            projects: [
              {
                id: "p1",
                path: "/tmp/p1",
                kit: {
                  version: "2.0.0",
                  digest: "f".repeat(64),
                  capabilities: ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4"],
                  differs_from_machine: false,
                },
              },
            ],
          }),
          stderr: "",
          timedOut: false,
        };
      },
    });
    expect(mismatchedDigestRollback.ok).toBe(false);
    if (!mismatchedDigestRollback.ok) {
      expect(mismatchedDigestRollback.code).toBe("doctor_failed");
    }
    const statusSelfCapsRollback = await checkRollbackAllowed({
      stateRoot,
      targetDirName: v1DirName,
      env,
      runAf: async ({ argv }) => {
        if (argv[0] === "doctor") {
          return {
            code: 0,
            stdout: JSON.stringify({
              projects: [
                {
                  id: "p1",
                  path: "/tmp/p1",
                  kit: { version: "1.0.0", capabilities: ["afdesk/1"], differs_from_machine: true },
                },
              ],
            }),
            stderr: "",
            timedOut: false,
          };
        }
        return {
          code: 0,
          stdout: JSON.stringify({
            self: { version: "1.0.0", capabilities: ["afdesk/1", "afdesk/2"] },
            projects: [],
          }),
          stderr: "",
          timedOut: false,
        };
      },
    });
    expect(statusSelfCapsRollback.ok).toBe(true);
  });
});
