import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  type Dirent,
  existsSync,
  lstatSync,
  readdirSync,
  readFileSync,
  readlinkSync,
  realpathSync,
  renameSync,
  rmSync,
  symlinkSync,
} from "node:fs";
import { basename, dirname, isAbsolute, join, resolve } from "node:path";
import { runAfBootstrap } from "@codeden/server/af-bootstrap";

export interface InstalledAfVersion {
  dirName: string;
  dirPath: string;
  binaryPath: string;
  linkPath: string;
  version: string;
  sha8: string;
  isCurrent: boolean;
}

export interface ProcessInspection {
  alive: boolean;
  exePath: string | null;
}

export type ProcessInspector = (pid: number) => ProcessInspection;

export type AfBootstrapRunner = (opts: {
  executable: string;
  argv: string[];
  cwd?: string;
  env?: NodeJS.ProcessEnv;
  timeoutMs?: number;
}) => Promise<{ code: number; stdout: string; stderr: string; timedOut: boolean }>;

export interface PruneKeptVersion {
  dirName: string;
  reason: "current" | "active_process" | "tools_lock";
  pids: number[];
}

export interface PruneOldVersionsResult {
  kept: PruneKeptVersion[];
  removed: string[];
  errors: Array<{ dirName: string; message: string }>;
}

export interface DoctorProjectKit {
  id: string;
  path: string | null;
  version: string | null;
  capabilities: string[];
  differsFromMachine: boolean;
}

export interface BlockingRollbackProject {
  id: string;
  path: string | null;
  version: string | null;
  capabilities: string[];
  unsupportedCapabilities: string[];
}

export type RollbackPreflightResult =
  | {
      ok: true;
      target: InstalledAfVersion;
      targetCapabilities: string[];
    }
  | {
      ok: false;
      code: "target_missing" | "kit_ahead_of_target" | "doctor_failed";
      message: string;
      blockingProjects: BlockingRollbackProject[];
    };

export type RollbackResult =
  | {
      ok: true;
      target: InstalledAfVersion;
      toolsLockPath: string;
      currentLink: string;
    }
  | {
      ok: false;
      code: "target_missing" | "kit_ahead_of_target" | "doctor_failed" | "tools_resolve_failed";
      message: string;
      blockingProjects: BlockingRollbackProject[];
    };

const VERSION_DIR_RE = /^(.+)-([a-f0-9]{8})$/;
let linkSeq = 0;

function binaryNames(platform: NodeJS.Platform) {
  return platform === "win32"
    ? { exeName: "af.exe", linkName: "afx.exe" }
    : { exeName: "af", linkName: "afx" };
}

function safeRealpath(targetPath: string): string {
  try {
    return realpathSync(targetPath);
  } catch {
    return resolve(targetPath);
  }
}

export function replaceSymlinkAtomic(target: string, linkPath: string): void {
  linkSeq += 1;
  const tmpLink = join(dirname(linkPath), `.link-${process.pid}-${Date.now()}-${linkSeq}`);
  try {
    rmSync(tmpLink, { force: true });
    symlinkSync(target, tmpLink);
    renameSync(tmpLink, linkPath);
  } catch (error) {
    rmSync(tmpLink, { force: true });
    throw error;
  }
}

export function switchCurrentAfLink(
  stateRoot: string,
  dirName: string,
  platform: NodeJS.Platform = process.platform,
): string {
  if (
    !dirName ||
    dirName.includes("/") ||
    dirName.includes("\\") ||
    dirName.includes("..") ||
    !VERSION_DIR_RE.test(dirName)
  ) {
    throw new Error(`Invalid installed version directory name: ${dirName}`);
  }
  const installRoot = join(stateRoot, "install");
  const versionDir = join(installRoot, dirName);
  const currentLink = join(installRoot, "current");
  if (platform === "win32") {
    rmSync(currentLink, { recursive: true, force: true });
    symlinkSync(versionDir, currentLink, "junction");
  } else {
    replaceSymlinkAtomic(dirName, currentLink);
  }
  return currentLink;
}

export function readCurrentVersionDirName(stateRoot: string): string | null {
  const currentLink = join(stateRoot, "install", "current");
  try {
    const stat = lstatSync(currentLink);
    if (!stat.isSymbolicLink()) return null;
    const raw = readlinkSync(currentLink);
    return basename(raw);
  } catch {
    return null;
  }
}

export function listInstalledAfVersions(
  stateRoot: string,
  platform: NodeJS.Platform = process.platform,
): InstalledAfVersion[] {
  const installRoot = join(stateRoot, "install");
  if (!existsSync(installRoot)) return [];
  const currentName = readCurrentVersionDirName(stateRoot);
  const { exeName, linkName } = binaryNames(platform);
  const out: InstalledAfVersion[] = [];
  for (const entry of readdirSync(installRoot, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue;
    const match = VERSION_DIR_RE.exec(entry.name);
    if (!match?.[1] || !match[2]) continue;
    const dirPath = join(installRoot, entry.name);
    const binaryPath = join(dirPath, exeName);
    if (!existsSync(binaryPath)) continue;
    out.push({
      dirName: entry.name,
      dirPath,
      binaryPath,
      linkPath: join(dirPath, linkName),
      version: match[1],
      sha8: match[2],
      isCurrent: entry.name === currentName,
    });
  }
  return out.sort((a, b) => a.dirName.localeCompare(b.dirName));
}

function readToolsLockDirName(stateRoot: string): string | null {
  const lockPath = join(stateRoot, "tools.lock.json");
  if (!existsSync(lockPath)) return null;
  try {
    const parsed = JSON.parse(readFileSync(lockPath, "utf8")) as { af?: { path?: unknown } };
    const afPath = typeof parsed?.af?.path === "string" ? parsed.af.path.trim() : "";
    if (!afPath || !isAbsolute(afPath)) return null;
    const installRoot = safeRealpath(join(stateRoot, "install"));
    const realAf = safeRealpath(afPath);
    if (!realAf.startsWith(`${installRoot}/`)) return null;
    const rel = realAf.slice(installRoot.length + 1);
    const first = rel.split("/")[0];
    return first && VERSION_DIR_RE.test(first) ? first : null;
  } catch {
    return null;
  }
}

function isPidAlive(pid: number): boolean {
  if (!Number.isInteger(pid) || pid <= 1) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException)?.code === "EPERM";
  }
}

export function isLinuxStatZombie(statLine: string): boolean {
  const closeParen = statLine.lastIndexOf(")");
  if (closeParen < 0) return false;
  const rest = statLine.slice(closeParen + 1).trim();
  return rest.startsWith("Z");
}

export function parseMacPsStateAndComm(output: string): ProcessInspection {
  const line = output.trim();
  if (!line) return { alive: false, exePath: null };
  const match = /^(\S+)(?:\s+(.*))?$/.exec(line);
  if (!match?.[1]) return { alive: true, exePath: null };
  if (match[1].startsWith("Z")) {
    return { alive: false, exePath: null };
  }
  const comm = (match[2] ?? "").trim();
  return { alive: true, exePath: comm || null };
}

export function defaultProcessInspector(
  pid: number,
  platform: NodeJS.Platform = process.platform,
): ProcessInspection {
  if (!isPidAlive(pid)) {
    return { alive: false, exePath: null };
  }
  if (platform === "linux") {
    try {
      const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
      if (isLinuxStatZombie(stat)) {
        return { alive: false, exePath: null };
      }
    } catch {}
    try {
      const raw = readlinkSync(`/proc/${pid}/exe`);
      return { alive: true, exePath: raw.replace(/ \(deleted\)$/, "") };
    } catch {
      return { alive: true, exePath: null };
    }
  }
  if (platform === "darwin") {
    try {
      const out = execFileSync("/bin/ps", ["-ww", "-p", String(pid), "-o", "state=,comm="], {
        encoding: "utf8",
        env: { ...process.env, LC_ALL: "C" },
        stdio: ["ignore", "pipe", "ignore"],
        timeout: 2_000,
      });
      return parseMacPsStateAndComm(out);
    } catch {
      return { alive: true, exePath: null };
    }
  }
  return { alive: true, exePath: null };
}

const PID_KEYS = new Set(["supervisor", "supervisor_pid", "guard", "guard_pid", "pid", "pids"]);

function extractPidsFromUnknown(value: unknown, out: Set<number>, insidePidKey = false): void {
  if (typeof value === "number") {
    if (insidePidKey && Number.isInteger(value) && value > 1) {
      out.add(value);
    }
    return;
  }
  if (typeof value === "string") {
    if (insidePidKey && /^\d+$/.test(value.trim())) {
      const n = Number(value.trim());
      if (Number.isInteger(n) && n > 1) out.add(n);
    }
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) extractPidsFromUnknown(item, out, insidePidKey);
    return;
  }
  if (value && typeof value === "object") {
    for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
      if (PID_KEYS.has(k)) {
        if (v && typeof v === "object" && !Array.isArray(v)) {
          extractPidsFromUnknown(v, out, false);
        } else {
          extractPidsFromUnknown(v, out, true);
        }
      } else if (v && typeof v === "object") {
        extractPidsFromUnknown(v, out, false);
      }
    }
  }
}

function resolveRepoAfDir(repoPath: string): string | null {
  const dotGit = join(repoPath, ".git");
  if (!existsSync(dotGit)) return null;
  try {
    const st = lstatSync(dotGit);
    if (st.isDirectory()) return join(dotGit, "agent-flow");
    if (st.isFile()) {
      const text = readFileSync(dotGit, "utf8");
      const match = /^gitdir:\s*(.+)$/m.exec(text);
      if (!match?.[1]) return null;
      const gitDir = resolve(repoPath, match[1].trim());
      const commonDirFile = join(gitDir, "commondir");
      if (existsSync(commonDirFile)) {
        const relCommon = readFileSync(commonDirFile, "utf8").trim();
        if (relCommon) return join(resolve(gitDir, relCommon), "agent-flow");
      }
      return join(gitDir, "agent-flow");
    }
  } catch {
    return null;
  }
  return null;
}

export function discoverRegisteredRepoPaths(stateRoot: string): string[] {
  const byId = new Map<string, string>();
  const controlPath = join(stateRoot, "control.jsonl");
  if (existsSync(controlPath)) {
    try {
      for (const rawLine of readFileSync(controlPath, "utf8").split(/\r?\n/)) {
        const line = rawLine.trim();
        if (!line) continue;
        let rec: Record<string, unknown>;
        try {
          rec = JSON.parse(line) as Record<string, unknown>;
        } catch {
          continue;
        }
        const kind =
          typeof rec.kind === "string" ? rec.kind : typeof rec.type === "string" ? rec.type : "";
        const payload =
          rec.payload && typeof rec.payload === "object"
            ? (rec.payload as Record<string, unknown>)
            : rec;
        const id = typeof payload.id === "string" ? payload.id : "";
        if (!id) continue;
        if (
          (kind === "project.added" || kind === "project.rebound") &&
          typeof payload.path === "string"
        ) {
          const p = payload.path.trim();
          if (isAbsolute(p)) byId.set(id, p);
        } else if (kind === "project.removed") {
          byId.delete(id);
        }
      }
    } catch {}
  }
  return [...new Set(byId.values())];
}

const RECEIPT_SUBDIRS = new Set(["scope", "receipts", "roles"]);

function scanReceiptDirForPids(
  dir: string,
  out: Set<number>,
  depth = 0,
  inReceiptSubdir = false,
): void {
  if (depth > 5 || !existsSync(dir)) return;
  let entries: Dirent[];
  try {
    entries = readdirSync(dir, { withFileTypes: true });
  } catch {
    return;
  }
  for (const entry of entries) {
    if (
      entry.name === "install" ||
      entry.name === "worktrees" ||
      entry.name === ".git" ||
      entry.name === "kit" ||
      entry.name === "objects"
    ) {
      continue;
    }
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      scanReceiptDirForPids(
        full,
        out,
        depth + 1,
        inReceiptSubdir || RECEIPT_SUBDIRS.has(entry.name),
      );
      continue;
    }
    if (!entry.isFile()) continue;
    if (entry.name === "guard.pid" || entry.name.endsWith(".pid")) {
      try {
        const raw = readFileSync(full, "utf8").trim();
        if (raw.startsWith("{")) {
          extractPidsFromUnknown(JSON.parse(raw), out, false);
        } else {
          extractPidsFromUnknown(raw, out, true);
        }
      } catch {}
      continue;
    }
    if (
      entry.name.endsWith(".json") &&
      (inReceiptSubdir ||
        entry.name.includes("receipt") ||
        entry.name.includes("supervisor") ||
        entry.name.includes("guard") ||
        entry.name.includes("role") ||
        entry.name.includes("hold"))
    ) {
      try {
        extractPidsFromUnknown(JSON.parse(readFileSync(full, "utf8")), out);
      } catch {}
    }
  }
}

export function collectReceiptPids(stateRoot: string, repoPaths: readonly string[] = []): number[] {
  const pids = new Set<number>();
  scanReceiptDirForPids(stateRoot, pids);
  const allRepos = new Set<string>([...discoverRegisteredRepoPaths(stateRoot), ...repoPaths]);
  for (const repoPath of allRepos) {
    if (!repoPath || !isAbsolute(repoPath)) continue;
    const afDir = resolveRepoAfDir(repoPath);
    if (afDir) scanReceiptDirForPids(afDir, pids);
  }
  return [...pids];
}

function exeBelongsToVersionDir(exePath: string, versionDir: string): boolean {
  const normalizedDir = safeRealpath(versionDir);
  const normalizedExe = safeRealpath(exePath);
  return (
    normalizedExe === normalizedDir ||
    normalizedExe.startsWith(`${normalizedDir}/`) ||
    normalizedExe.startsWith(`${normalizedDir}\\`)
  );
}

export function pruneOldAfVersions(opts: {
  stateRoot: string;
  currentDirName?: string | null;
  repoPaths?: readonly string[];
  platform?: NodeJS.Platform;
  inspectProcess?: ProcessInspector;
  log?: (message: string) => void;
}): PruneOldVersionsResult {
  const platform = opts.platform ?? process.platform;
  const versions = listInstalledAfVersions(opts.stateRoot, platform);
  const currentName = opts.currentDirName ?? readCurrentVersionDirName(opts.stateRoot);
  const lockedDirName = readToolsLockDirName(opts.stateRoot);
  const inspect = opts.inspectProcess ?? ((pid: number) => defaultProcessInspector(pid, platform));
  const candidatePids = collectReceiptPids(opts.stateRoot, opts.repoPaths);

  const liveByDir = new Map<string, number[]>();
  const unresolvedAlivePids: number[] = [];
  for (const pid of candidatePids) {
    const info = inspect(pid);
    if (!info.alive) continue;
    if (!info.exePath) {
      unresolvedAlivePids.push(pid);
      continue;
    }
    for (const v of versions) {
      if (exeBelongsToVersionDir(info.exePath, v.dirPath)) {
        const list = liveByDir.get(v.dirName) ?? [];
        list.push(pid);
        liveByDir.set(v.dirName, list);
      }
    }
  }

  const kept: PruneKeptVersion[] = [];
  const removed: string[] = [];
  const errors: Array<{ dirName: string; message: string }> = [];

  for (const v of versions) {
    if (v.dirName === currentName) {
      kept.push({ dirName: v.dirName, reason: "current", pids: liveByDir.get(v.dirName) ?? [] });
      continue;
    }
    if (v.dirName === lockedDirName) {
      kept.push({ dirName: v.dirName, reason: "tools_lock", pids: liveByDir.get(v.dirName) ?? [] });
      continue;
    }
    const activePids = liveByDir.get(v.dirName) ?? [];
    if (activePids.length > 0) {
      kept.push({ dirName: v.dirName, reason: "active_process", pids: activePids });
      opts.log?.(
        `versions: keeping old install ${v.dirName} (active supervisor/guard pids: ${activePids.join(",")})`,
      );
      continue;
    }
    if (unresolvedAlivePids.length > 0) {
      kept.push({ dirName: v.dirName, reason: "active_process", pids: [...unresolvedAlivePids] });
      opts.log?.(
        `versions: keeping old install ${v.dirName} (unresolved live supervisor/guard pids: ${unresolvedAlivePids.join(",")})`,
      );
      continue;
    }
    try {
      rmSync(v.dirPath, { recursive: true, force: true });
      removed.push(v.dirName);
      opts.log?.(`versions: pruned unused old install ${v.dirName}`);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      errors.push({ dirName: v.dirName, message });
      opts.log?.(`versions: failed to prune ${v.dirName}: ${message}`);
    }
  }

  return { kept, removed, errors };
}

export function parseCapabilities(raw: unknown): string[] {
  if (!Array.isArray(raw)) return [];
  return [
    ...new Set(
      raw.filter((item): item is string => typeof item === "string" && item.trim().length > 0),
    ),
  ].sort();
}

export function parseDoctorProjects(stdout: string): DoctorProjectKit[] {
  const parsed = JSON.parse(stdout) as {
    projects?: unknown;
    doctor?: { projects?: unknown };
  };
  const list = Array.isArray(parsed.projects)
    ? parsed.projects
    : Array.isArray(parsed.doctor?.projects)
      ? parsed.doctor.projects
      : [];
  const out: DoctorProjectKit[] = [];
  for (const entry of list) {
    if (!entry || typeof entry !== "object") continue;
    const obj = entry as {
      id?: unknown;
      path?: unknown;
      kit?: {
        version?: unknown;
        capabilities?: unknown;
        differs_from_machine?: unknown;
      };
    };
    const id = typeof obj.id === "string" ? obj.id : "";
    if (!id) continue;
    out.push({
      id,
      path: typeof obj.path === "string" ? obj.path : null,
      version: typeof obj.kit?.version === "string" ? obj.kit.version : null,
      capabilities: parseCapabilities(obj.kit?.capabilities),
      differsFromMachine: Boolean(obj.kit?.differs_from_machine),
    });
  }
  return out;
}

export function findUnsupportedCapabilities(
  projectCapabilities: readonly string[],
  targetCapabilities: readonly string[],
): string[] {
  const known = new Set(targetCapabilities);
  const maxAfdeskTier = targetCapabilities.reduce((max, cap) => {
    const m = /^afdesk\/(\d+)$/.exec(cap);
    return m?.[1] ? Math.max(max, Number(m[1])) : max;
  }, 0);

  return projectCapabilities.filter((cap) => {
    if (known.has(cap)) return false;
    const m = /^afdesk\/(\d+)$/.exec(cap);
    if (m?.[1] && maxAfdeskTier > 0) {
      return Number(m[1]) > maxAfdeskTier;
    }
    return true;
  });
}

function sha256FileHex(filePath: string): string | null {
  try {
    return createHash("sha256").update(readFileSync(filePath)).digest("hex").toLowerCase();
  } catch {
    return null;
  }
}

function extractCapabilitiesFromJson(stdout: string, targetSha256: string | null): string[] {
  try {
    const parsed = JSON.parse(stdout) as {
      self?: { capabilities?: unknown };
      doctor?: { self?: { capabilities?: unknown }; capabilities?: unknown; projects?: unknown };
      capabilities?: unknown;
      projects?: unknown;
    };
    const direct = parseCapabilities(
      parsed.self?.capabilities ??
        parsed.doctor?.self?.capabilities ??
        parsed.doctor?.capabilities ??
        parsed.capabilities,
    );
    if (direct.length > 0) return direct;
    const projects = Array.isArray(parsed.projects)
      ? parsed.projects
      : Array.isArray(parsed.doctor?.projects)
        ? parsed.doctor.projects
        : [];
    for (const entry of projects) {
      if (!entry || typeof entry !== "object") continue;
      const kit = (
        entry as {
          kit?: { differs_from_machine?: unknown; capabilities?: unknown; digest?: unknown };
        }
      ).kit;
      if (kit?.differs_from_machine === false) {
        const digest = typeof kit.digest === "string" ? kit.digest.trim().toLowerCase() : "";
        if (targetSha256 && (!digest || digest !== targetSha256)) {
          continue;
        }
        const caps = parseCapabilities(kit.capabilities);
        if (caps.length > 0) return caps;
      }
    }
    return [];
  } catch {
    return [];
  }
}

async function discoverTargetCapabilities(
  targetBinary: string,
  env: NodeJS.ProcessEnv,
  runAf: AfBootstrapRunner,
): Promise<string[] | null> {
  const targetSha256 = sha256FileHex(targetBinary);
  const candidates: string[][] = [
    ["status", "--all", "--board"],
    ["doctor", "--all"],
  ];
  for (const argv of candidates) {
    const res = await runAf({
      executable: targetBinary,
      argv,
      env,
      timeoutMs: 15_000,
    });
    if (res.timedOut || (res.code !== 0 && res.code !== 1)) continue;
    const caps = extractCapabilitiesFromJson(res.stdout, targetSha256);
    if (caps.length > 0) return caps;
  }
  return null;
}

export async function checkRollbackAllowed(opts: {
  stateRoot: string;
  targetDirName: string;
  targetCapabilities?: readonly string[];
  platform?: NodeJS.Platform;
  env?: NodeJS.ProcessEnv;
  runAf?: AfBootstrapRunner;
}): Promise<RollbackPreflightResult> {
  const platform = opts.platform ?? process.platform;
  const runAf = opts.runAf ?? runAfBootstrap;
  const versions = listInstalledAfVersions(opts.stateRoot, platform);
  const target = versions.find((v) => v.dirName === opts.targetDirName);
  if (!target) {
    return {
      ok: false,
      code: "target_missing",
      message: `Target installed version not found: ${opts.targetDirName}`,
      blockingProjects: [],
    };
  }
  const current = versions.find((v) => v.isCurrent) ?? target;
  const childEnv: NodeJS.ProcessEnv = {
    ...(opts.env ?? process.env),
    AGENT_FLOW_STATE_ROOT: opts.stateRoot,
  };

  const doctorRes = await runAf({
    executable: current.binaryPath,
    argv: ["doctor", "--all"],
    env: childEnv,
    timeoutMs: 15_000,
  });
  if (doctorRes.timedOut || (doctorRes.code !== 0 && doctorRes.code !== 1)) {
    return {
      ok: false,
      code: "doctor_failed",
      message: `af doctor --all failed (${doctorRes.code}): ${(doctorRes.stderr || doctorRes.stdout).trim()}`,
      blockingProjects: [],
    };
  }

  let projects: DoctorProjectKit[];
  try {
    projects = parseDoctorProjects(doctorRes.stdout);
  } catch {
    return {
      ok: false,
      code: "doctor_failed",
      message: "af doctor --all returned invalid JSON",
      blockingProjects: [],
    };
  }

  const targetCaps = opts.targetCapabilities
    ? parseCapabilities([...opts.targetCapabilities])
    : await discoverTargetCapabilities(target.binaryPath, childEnv, runAf);
  if (!targetCaps || targetCaps.length === 0) {
    return {
      ok: false,
      code: "doctor_failed",
      message: `Unable to determine supported kit capabilities for ${target.dirName}`,
      blockingProjects: [],
    };
  }

  const blockingProjects: BlockingRollbackProject[] = [];
  for (const proj of projects) {
    const unsupported = findUnsupportedCapabilities(proj.capabilities, targetCaps);
    if (unsupported.length > 0) {
      blockingProjects.push({
        id: proj.id,
        path: proj.path,
        version: proj.version,
        capabilities: proj.capabilities,
        unsupportedCapabilities: unsupported,
      });
    }
  }

  if (blockingProjects.length > 0) {
    const listText = blockingProjects
      .map((p) => `${p.id} (${p.unsupportedCapabilities.join(",")})`)
      .join(", ");
    return {
      ok: false,
      code: "kit_ahead_of_target",
      message: `상위 단계 kit를 사용하는 저장소가 있어 되돌릴 수 없습니다: ${listText}. 해당 저장소의 run을 끝내고 kit를 내린 뒤 다시 시도하세요.`,
      blockingProjects,
    };
  }

  return { ok: true, target, targetCapabilities: targetCaps };
}

export async function rollbackMachineAfVersion(opts: {
  stateRoot: string;
  targetDirName: string;
  targetCapabilities?: readonly string[];
  platform?: NodeJS.Platform;
  env?: NodeJS.ProcessEnv;
  runAf?: AfBootstrapRunner;
  log?: (message: string) => void;
}): Promise<RollbackResult> {
  const platform = opts.platform ?? process.platform;
  const runAf = opts.runAf ?? runAfBootstrap;
  const preflight = await checkRollbackAllowed({
    stateRoot: opts.stateRoot,
    targetDirName: opts.targetDirName,
    targetCapabilities: opts.targetCapabilities,
    platform,
    env: opts.env,
    runAf,
  });
  if (!preflight.ok) {
    return preflight;
  }

  const childEnv: NodeJS.ProcessEnv = {
    ...(opts.env ?? process.env),
    AGENT_FLOW_STATE_ROOT: opts.stateRoot,
  };
  const resolveRes = await runAf({
    executable: preflight.target.binaryPath,
    argv: ["tools", "resolve", "--af", preflight.target.binaryPath],
    env: childEnv,
    timeoutMs: 15_000,
  });
  if (resolveRes.timedOut || resolveRes.code !== 0) {
    return {
      ok: false,
      code: "tools_resolve_failed",
      message: `af tools resolve failed (${resolveRes.code}): ${(resolveRes.stderr || resolveRes.stdout).trim()}`,
      blockingProjects: [],
    };
  }

  const currentLink = switchCurrentAfLink(opts.stateRoot, preflight.target.dirName, platform);
  opts.log?.(`versions: rolled back machine af to ${preflight.target.dirName}`);
  return {
    ok: true,
    target: preflight.target,
    toolsLockPath: join(opts.stateRoot, "tools.lock.json"),
    currentLink,
  };
}
