import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import {
  type BundleTreeDiff,
  diffBundleTrees,
  scanBundleForString,
} from "../../scripts/build-variant.mjs";

export interface CheckResult {
  ok: boolean;
  reason?: string;
}

export interface Check1Result extends CheckResult {
  grade?: string;
  selfSha?: string;
}

export interface Check2Result extends CheckResult {
  lockedAfPath?: string;
  resolvedRoot?: string;
}

export interface Check3Result extends CheckResult {
  seamExitCode?: number | null;
  afdeskTestMatches?: string[];
}

export interface Check4Result extends CheckResult {
  projectId?: string;
  cardKey?: string;
}

export interface Check5Result extends CheckResult {
  diff?: BundleTreeDiff;
}

export function parseSha256Sums(content: string): Map<string, string> {
  const out = new Map<string, string>();
  for (const rawLine of content.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;
    const match = /^([0-9a-fA-F]{64})\s+\*?(.+)$/.exec(line);
    const hash = match?.[1];
    const name = match?.[2];
    if (hash && name) {
      out.set(name.trim(), hash.toLowerCase());
    }
  }
  return out;
}

export function verifyHooklessCheck1DoctorAndHash(opts: {
  afxPath: string;
  sha256SumsPath: string;
  sha256Key?: string;
  cwd?: string;
  env?: NodeJS.ProcessEnv;
}): Check1Result {
  const res = spawnSync(opts.afxPath, ["doctor"], {
    cwd: opts.cwd,
    encoding: "utf8",
    env: opts.env,
  });
  if (res.status !== 0 && res.status !== 1) {
    return {
      ok: false,
      reason: `afx doctor exited ${res.status ?? 1}: ${res.stderr}`,
    };
  }
  let parsed: {
    doctor?: { scope?: { grade?: unknown }; self?: { sha256?: unknown } };
    scope?: { grade?: unknown };
    self?: { sha256?: unknown };
  };
  try {
    parsed = JSON.parse(res.stdout) as typeof parsed;
  } catch (err) {
    return { ok: false, reason: `afx doctor invalid JSON: ${String(err)}` };
  }
  const grade = parsed?.doctor?.scope?.grade ?? parsed?.scope?.grade;
  const selfSha = parsed?.doctor?.self?.sha256 ?? parsed?.self?.sha256;
  if (typeof grade !== "string" || grade.length === 0) {
    return { ok: false, reason: "afx doctor missing scope grade" };
  }
  if (typeof selfSha !== "string" || selfSha.length !== 64) {
    return { ok: false, reason: `afx doctor missing valid self.sha256: ${String(selfSha)}` };
  }
  const sums = parseSha256Sums(readFileSync(opts.sha256SumsPath, "utf8"));
  const expected = opts.sha256Key ? sums.get(opts.sha256Key) : sums.values().next().value;
  if (!expected) {
    return { ok: false, reason: `SHA256SUMS missing entry (${opts.sha256Key ?? "first"})` };
  }
  if (selfSha.toLowerCase() !== expected.toLowerCase()) {
    return {
      ok: false,
      reason: `self.sha256 (${selfSha}) !== SHA256SUMS (${expected})`,
    };
  }
  return { ok: true, grade, selfSha };
}

export function verifyHooklessCheck2Paths(opts: {
  afxPath: string;
  stateRoot: string;
  desktopStateRoot?: string;
  env?: NodeJS.ProcessEnv;
}): Check2Result {
  const lockPath = join(opts.stateRoot, "tools.lock.json");
  if (!existsSync(lockPath)) {
    return { ok: false, reason: `tools.lock.json missing at ${lockPath}` };
  }
  const lock = JSON.parse(readFileSync(lockPath, "utf8")) as { af?: { path?: unknown } };
  const lockedAfPath = lock?.af?.path;
  if (typeof lockedAfPath !== "string" || lockedAfPath.length === 0) {
    return { ok: false, reason: "tools.lock.json missing af.path" };
  }
  if (lockedAfPath.includes("/current/") || lockedAfPath.endsWith("/current")) {
    return {
      ok: false,
      reason: `tools.lock.json af.path traverses current symlink: ${lockedAfPath}`,
    };
  }
  if (!existsSync(lockedAfPath)) {
    return { ok: false, reason: `tools.lock.json af.path does not exist: ${lockedAfPath}` };
  }
  const realLocked = realpathSync(lockedAfPath);
  if (realLocked !== lockedAfPath) {
    return {
      ok: false,
      reason: `tools.lock.json af.path is not canonical realpath (${lockedAfPath} -> ${realLocked})`,
    };
  }
  const srRes = spawnSync(opts.afxPath, ["state-root"], { encoding: "utf8", env: opts.env });
  if (srRes.status !== 0) {
    return { ok: false, reason: `afx state-root exited ${srRes.status ?? 1}: ${srRes.stderr}` };
  }
  const srParsed = JSON.parse(srRes.stdout) as { resolved?: unknown };
  const resolvedRoot = srParsed?.resolved;
  if (
    typeof resolvedRoot !== "string" ||
    resolvedRoot !== opts.stateRoot ||
    (opts.desktopStateRoot && resolvedRoot !== opts.desktopStateRoot)
  ) {
    return {
      ok: false,
      reason: `state-root mismatch (afx=${String(resolvedRoot)}, expected=${opts.stateRoot}, desktop=${opts.desktopStateRoot ?? ""})`,
    };
  }
  return { ok: true, lockedAfPath, resolvedRoot };
}

export function verifyHooklessCheck3NoHooks(opts: {
  afPath: string;
  releaseBundleDir: string;
  env?: NodeJS.ProcessEnv;
}): Check3Result {
  const probe = spawnSync(opts.afPath, ["doctor", "--seam-selftest"], {
    encoding: "utf8",
    env: { ...opts.env, AF_TEST_FAULT: "seams.selftest:kill" },
  });
  if (probe.signal === "SIGKILL" || probe.status === 137) {
    return {
      ok: false,
      reason: "Release af honored AF_TEST_FAULT=seams.selftest:kill (process was SIGKILLed)",
    };
  }
  if (probe.status === 0) {
    return {
      ok: false,
      reason: "Release af unexpectedly accepted --seam-selftest with exit code 0",
    };
  }
  const afdeskTestMatches = scanBundleForString(opts.releaseBundleDir, "AFDESK_TEST");
  if (afdeskTestMatches.length > 0) {
    return {
      ok: false,
      reason: `Release bundle contains AFDESK_TEST in: ${afdeskTestMatches.join(", ")}`,
      afdeskTestMatches,
    };
  }
  return { ok: true, seamExitCode: probe.status, afdeskTestMatches: [] };
}

export async function verifyHooklessCheck4RealFlow(opts: {
  afxPath: string;
  repoDir: string;
  homeDir: string;
  spec?: string;
  profile?: string;
  allowDirty?: boolean;
  env?: NodeJS.ProcessEnv;
  api: (
    method: string,
    path: string,
    body?: unknown,
  ) => Promise<{ status: number; body: Record<string, unknown> }>;
  waitForState: <T>(fn: () => Promise<T | null>) => Promise<T | null>;
}): Promise<Check4Result> {
  const addRes = spawnSync(opts.afxPath, ["project", "add", opts.repoDir], {
    cwd: opts.homeDir,
    encoding: "utf8",
    env: opts.env,
  });
  if (addRes.status !== 0) {
    return { ok: false, reason: `afx project add failed: ${addRes.stderr}` };
  }

  const projectId = await opts.waitForState(async () => {
    const st = await opts.api("GET", "/af/state");
    if (st.status !== 200) return null;
    const projects = (st.body.projects as Array<{ id: string; path: string }> | undefined) ?? [];
    const match = projects.find((p) => p.path === opts.repoDir);
    return match?.id ?? null;
  });
  if (!projectId) {
    return { ok: false, reason: "Registered project never appeared in desktop /api/af/state" };
  }

  const cardId = "c-c27-release";
  const startRes = await opts.api("POST", "/af/start", {
    project: projectId,
    card: cardId,
    title: "Hookless C27 Flow",
    provider: "claude",
    composition: "core-stage1",
    task: "Verify release hookless cancel flow",
    ...(opts.spec !== undefined ? { spec: opts.spec } : {}),
    ...(opts.profile !== undefined ? { profile: opts.profile } : {}),
    ...(opts.allowDirty !== undefined ? { allowDirty: opts.allowDirty } : {}),
  });
  if (startRes.status !== 200) {
    return { ok: false, reason: `POST /api/af/start failed: ${JSON.stringify(startRes)}` };
  }

  const startedCard = await opts.waitForState(async () => {
    const st = await opts.api("GET", "/af/state");
    const cards = (st.body.cards as Array<{ key: string }> | undefined) ?? [];
    return cards.find((c) => c.key === `card:${cardId}`) ?? null;
  });
  if (!startedCard) {
    return { ok: false, reason: `Card card:${cardId} never appeared after start` };
  }

  const abortRes = spawnSync(opts.afxPath, ["abort", "--origin", `card:${cardId}`], {
    cwd: opts.repoDir,
    encoding: "utf8",
    env: opts.env,
  });
  if (abortRes.status !== 0) {
    return { ok: false, reason: `afx abort failed: ${abortRes.stderr}` };
  }

  const finalSnap = await opts.waitForState(async () => {
    const snap = await opts.api("GET", "/snapshot");
    if (snap.status !== 200) return null;
    const af = snap.body.af as { cards?: Array<{ key: string; card_state: string }> } | undefined;
    const card = af?.cards?.find((c) => c.key === `card:${cardId}`);
    if (card?.card_state !== "CANCELLED") return null;
    return snap.body;
  });
  if (!finalSnap) {
    return { ok: false, reason: `Card card:${cardId} never reached CANCELLED` };
  }

  const inbox = (finalSnap.inbox as Array<{ kind: string }> | undefined) ?? [];
  const sessions = (finalSnap.sessions as Array<{ status: string }> | undefined) ?? [];
  const runFailed = inbox.filter((i) => i.kind === "run_failed");
  const failedSessions = sessions.filter((s) => s.status === "failed");
  if (runFailed.length > 0 || failedSessions.length > 0) {
    return {
      ok: false,
      reason: `Unexpected failures after terminal abort (run_failed=${runFailed.length}, failedSessions=${failedSessions.length})`,
    };
  }

  return { ok: true, projectId, cardKey: `card:${cardId}` };
}

export function verifyHooklessCheck5TwoBundleDiff(opts: {
  releaseDir: string;
  testDir: string;
}): Check5Result {
  const diff = diffBundleTrees(opts.releaseDir, opts.testDir);
  if (!diff.ok) {
    return {
      ok: false,
      reason: `Bundle tree diff failed: missingInTest=${JSON.stringify(diff.missingInTest)}, missingInRelease=${JSON.stringify(diff.missingInRelease)}, differing=${JSON.stringify(diff.differingFiles)}, unexpected=${JSON.stringify(diff.unexpectedDiffs)}`,
      diff,
    };
  }
  return { ok: true, diff };
}

const isMain = process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const { values } = parseArgs({
    options: {
      "release-bundle": { type: "string" },
      "test-bundle": { type: "string" },
      afx: { type: "string" },
      sha256sums: { type: "string" },
      "sha256-key": { type: "string" },
      "state-root": { type: "string" },
      cwd: { type: "string" },
    },
  });
  if (
    !values["release-bundle"] ||
    !values["test-bundle"] ||
    !values.afx ||
    !values.sha256sums ||
    !values["state-root"]
  ) {
    process.stderr.write(
      "Usage: installed-conformance.ts --release-bundle <dir> --test-bundle <dir> --afx <path> --sha256sums <file> --state-root <dir> [--sha256-key <key>] [--cwd <repo>]\n",
    );
    process.exit(2);
  }
  const c1 = verifyHooklessCheck1DoctorAndHash({
    afxPath: values.afx,
    sha256SumsPath: values.sha256sums,
    sha256Key: values["sha256-key"],
    cwd: values.cwd,
    env: process.env,
  });
  const c2 = verifyHooklessCheck2Paths({
    afxPath: values.afx,
    stateRoot: values["state-root"],
    desktopStateRoot: values["state-root"],
    env: process.env,
  });
  const c3 = verifyHooklessCheck3NoHooks({
    afPath: values.afx,
    releaseBundleDir: values["release-bundle"],
    env: process.env,
  });
  const c5 = verifyHooklessCheck5TwoBundleDiff({
    releaseDir: values["release-bundle"],
    testDir: values["test-bundle"],
  });
  const results = { check1: c1, check2: c2, check3: c3, check5: c5 };
  process.stdout.write(`${JSON.stringify(results, null, 2)}\n`);
  if (!c1.ok || !c2.ok || !c3.ok || !c5.ok) {
    process.exit(1);
  }
}
