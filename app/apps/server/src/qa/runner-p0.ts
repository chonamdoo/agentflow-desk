import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import {
  closeSync,
  existsSync,
  constants as fsConstants,
  fsyncSync,
  mkdirSync,
  openSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
  writeSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";
import type { QaPlatform } from "@codeden/contracts";
import type { QaArtifactStore } from "./artifact-store";
import { formatAppQaRunId, mapAppQaStatus, type QaRawTestResult } from "./binding";
import type { QaDispatchTarget, QaService } from "./service";

/** Pinned `app-qa` commit SHA for P0-b local execution (§11). */
export const PINNED_APP_QA_SHA = "59af2f5dade54cd63fb971bdd0ae407a211b628b" as const;

export interface QaP0JobContext {
  readonly requestId: string;
  readonly projectId: string;
  readonly afRun: string;
  readonly platform: QaPlatform;
  readonly attempt: number;
  readonly commitSha: string;
  readonly suiteId: string;
  readonly suiteVersion: string;
  readonly appQaRunId: string;
  readonly appQaSha: string;
  readonly appId: string;
  readonly deviceId: string;
  readonly deviceName: string;
  readonly requiredTestIds: readonly string[];
  readonly resultJsonPath: string;
}

export interface QaP0ProducedArtifact {
  readonly artifactId: string;
  readonly kind: string;
  readonly bytes: Uint8Array;
}

export interface QaP0ExecutionOutput {
  readonly status: string;
  readonly code?: string | null;
  readonly builtCommitSha: string;
  readonly artifactSha256?: string | null;
  readonly installedSha256?: string | null;
  readonly appQaRunId?: string | null;
  readonly deviceId?: string | null;
  readonly deviceName?: string | null;
  readonly osVersion?: string | null;
  readonly requiredTestIds: readonly string[];
  readonly tests: readonly QaRawTestResult[];
  readonly summaryJson?: string | null;
  readonly failedStep?: string | null;
  readonly reportedSuiteVersion?: string | null;
  readonly artifacts: readonly QaP0ProducedArtifact[];
}

export interface QaP0ExecutionHandle {
  readonly pid?: number;
  readonly pgid?: number;
  readonly cancel: () => Promise<void> | void;
  readonly result: Promise<QaP0ExecutionOutput>;
}

export interface QaP0Executor {
  readonly start: (job: QaP0JobContext) => QaP0ExecutionHandle;
}

export interface QaP0JournalEntry {
  readonly requestId: string;
  readonly platform: QaPlatform;
  readonly attempt: number;
  readonly appQaRunId: string;
  readonly appQaSha: string;
  readonly state: "reserved" | "running" | "completed";
  readonly pid: number | null;
  readonly pgid: number | null;
  readonly reservedAt: string;
  readonly updatedAt: string;
  readonly outcome?: "reported" | "cancelled" | "interrupted";
}

export interface QaP0LocalRunnerOptions {
  readonly service: QaService;
  readonly artifactStore: QaArtifactStore;
  readonly journalDir: string;
  readonly executor?: QaP0Executor;
  readonly appQaSha?: string;
  readonly reapProcessGroup?: (pgid: number) => void;
  readonly now?: () => number;
  readonly log?: (message: string) => void;
}

export interface AppQaBuildBindingMetadata {
  readonly builtCommitSha: string;
  readonly artifactSha256: string | null;
  readonly installedSha256: string | null;
  readonly osVersion?: string | null;
}

export interface AppQaCliExecutorOptions {
  readonly appQaBin: string;
  readonly suiteFileFor?: (job: QaP0JobContext) => string;
  readonly cwd?: string;
  readonly buildMetadataFor?: (job: QaP0JobContext) => AppQaBuildBindingMetadata;
}

function targetKey(target: QaDispatchTarget): string {
  return `${target.requestId}__${target.platform}__${target.attempt}`;
}

function syncDirBestEffort(dirPath: string): void {
  let fd: number | undefined;
  try {
    fd = openSync(dirPath, fsConstants.O_RDONLY);
    fsyncSync(fd);
  } catch {
    return;
  } finally {
    if (fd !== undefined) closeSync(fd);
  }
}

function writeFileSyncAll(fd: number, data: Uint8Array): void {
  let offset = 0;
  while (offset < data.byteLength) {
    const written = writeSync(fd, data, offset, data.byteLength - offset);
    if (written <= 0) throw new Error("Short write to QA P0 journal");
    offset += written;
  }
}

function writeJournalAtomic(dirPath: string, filePath: string, entry: QaP0JournalEntry): void {
  mkdirSync(dirPath, { recursive: true });
  const tempPath = join(dirPath, `.tmp-journal-${randomUUID()}`);
  const payload = Buffer.from(JSON.stringify(entry), "utf8");
  const fd = openSync(
    tempPath,
    fsConstants.O_WRONLY | fsConstants.O_CREAT | fsConstants.O_EXCL,
    0o600,
  );
  try {
    writeFileSyncAll(fd, payload);
    fsyncSync(fd);
  } catch (error) {
    closeSync(fd);
    rmSync(tempPath, { force: true });
    throw error;
  }
  closeSync(fd);
  renameSync(tempPath, filePath);
  syncDirBestEffort(dirPath);
}

function defaultReapProcessGroup(pgid: number): void {
  if (!Number.isSafeInteger(pgid) || pgid <= 1 || pgid === process.pid) return;
  try {
    process.kill(-pgid, "SIGTERM");
  } catch {
    return;
  }
  try {
    process.kill(-pgid, "SIGKILL");
  } catch {
    return;
  }
}

interface RawAppQaStep {
  readonly name?: string;
  readonly action?: string;
  readonly verdict?: string;
  readonly status?: string;
  readonly reason?: string;
}

interface RawAppQaTestResult {
  readonly id?: string;
  readonly platform?: string;
  readonly deviceId?: string;
  readonly deviceName?: string;
  readonly verdict?: string;
  readonly code?: string | null;
  readonly qaStatus?: string;
  readonly status?: string;
  readonly reason?: string;
  readonly message?: string;
  readonly durationMs?: number;
  readonly steps?: readonly RawAppQaStep[];
}

interface RawAppQaRunSummary {
  readonly $schema?: string;
  readonly runId?: string;
  readonly status?: string;
  readonly qaStatus?: string;
  readonly code?: string | null;
  readonly builtCommitSha?: string;
  readonly artifactSha256?: string | null;
  readonly installedSha256?: string | null;
  readonly deviceId?: string | null;
  readonly deviceName?: string | null;
  readonly osVersion?: string | null;
  readonly devices?: ReadonlyArray<{
    readonly platform?: string;
    readonly id?: string;
    readonly name?: string;
  }>;
  readonly counts?: Readonly<Record<string, number>>;
  readonly qaCounts?: Readonly<Record<string, number>>;
  readonly tests?: readonly RawAppQaTestResult[];
  readonly failedStep?: string | null;
  readonly reportPath?: string | null;
}

/** Builds `app-qa run` argv flags strictly matching `app-qa@59af2f5` (`--platform`, `--device`, `--run-id`, `--result-json`). */
export function buildAppQaRunArgs(job: QaP0JobContext, suiteArg: string): string[] {
  const args = [
    "run",
    suiteArg,
    "--platform",
    job.platform,
    "--run-id",
    job.appQaRunId,
    "--result-json",
    job.resultJsonPath,
  ];
  const deviceId = job.deviceId.trim();
  if (deviceId.length > 0) {
    args.push("--device", `${job.platform}:${deviceId}`);
  }
  return args;
}

function deriveAggregateStatus(
  parsed: RawAppQaRunSummary,
  mappedTests: readonly QaRawTestResult[],
): string {
  if (typeof parsed.qaStatus === "string" && parsed.qaStatus.trim().length > 0) {
    return parsed.qaStatus;
  }
  if (typeof parsed.status === "string" && parsed.status.trim().length > 0) {
    return parsed.status;
  }
  if (mappedTests.length === 0) return "BLOCKED";

  let hasFail = (parsed.qaCounts?.FAIL ?? 0) > 0 || (parsed.counts?.FAIL ?? 0) > 0;
  let hasBlocked =
    (parsed.qaCounts?.BLOCKED ?? 0) > 0 ||
    (parsed.qaCounts?.INCONCLUSIVE ?? 0) > 0 ||
    (parsed.qaCounts?.NOT_RUN ?? 0) > 0 ||
    (parsed.qaCounts?.SKIPPED ?? 0) > 0 ||
    (parsed.counts?.ERROR ?? 0) > 0 ||
    (parsed.counts?.INCONCLUSIVE ?? 0) > 0 ||
    (parsed.counts?.SKIP ?? 0) > 0;

  for (const test of mappedTests) {
    const verdict = mapAppQaStatus(test.status);
    if (verdict === "FAIL") hasFail = true;
    else if (verdict !== "PASS") hasBlocked = true;
  }

  if (hasFail) return "FAIL";
  if (hasBlocked) return "BLOCKED";
  return "PASS";
}

function findFirstFailedStep(
  parsed: RawAppQaRunSummary,
  rawTests: readonly RawAppQaTestResult[],
): string | null {
  if (typeof parsed.failedStep === "string" && parsed.failedStep.trim().length > 0) {
    return parsed.failedStep;
  }
  for (const test of rawTests) {
    const rawStatus = test.qaStatus ?? test.verdict ?? test.status ?? "BLOCKED";
    if (mapAppQaStatus(rawStatus) === "PASS") continue;
    const failedSubStep = test.steps?.find((step) => {
      const stepStatus = step.verdict ?? step.status ?? "";
      return stepStatus !== "" && mapAppQaStatus(stepStatus) !== "PASS";
    });
    if (failedSubStep) {
      const label = failedSubStep.name ?? failedSubStep.action ?? failedSubStep.reason;
      if (label) return test.id ? `${test.id}: ${label}` : label;
    }
    if (test.id) return test.id;
  }
  return null;
}

/** Parses an `app-qa/summary/v2` `RunSummary` JSON file into a Desk `QaP0ExecutionOutput`. */
export function parseAppQaRunSummary(
  rawText: string,
  job: QaP0JobContext,
  buildMeta?: AppQaBuildBindingMetadata,
): QaP0ExecutionOutput {
  const parsed = JSON.parse(rawText) as RawAppQaRunSummary;
  const rawTests = Array.isArray(parsed.tests) ? parsed.tests : [];
  const tests: QaRawTestResult[] = rawTests
    .filter((t): t is RawAppQaTestResult & { readonly id: string } => typeof t.id === "string")
    .map((t) => ({
      id: t.id,
      status: t.qaStatus ?? t.verdict ?? t.status ?? "BLOCKED",
      ...(t.reason !== undefined
        ? { message: t.reason }
        : t.message !== undefined
          ? { message: t.message }
          : {}),
      ...(typeof t.durationMs === "number"
        ? { durationMs: Math.max(0, Math.round(t.durationMs)) }
        : {}),
    }));

  const matchedDevice =
    parsed.devices?.find((d) => d.platform === job.platform) ?? parsed.devices?.[0];
  const firstTest = rawTests[0];
  const deviceId = matchedDevice?.id ?? firstTest?.deviceId ?? parsed.deviceId ?? job.deviceId;
  const deviceName =
    matchedDevice?.name ?? firstTest?.deviceName ?? parsed.deviceName ?? job.deviceName;
  const aggregateStatus = deriveAggregateStatus(parsed, tests);
  const failedCode =
    parsed.code ??
    rawTests.find((t) => typeof t.code === "string" && t.code.length > 0)?.code ??
    null;

  const artifacts: QaP0ProducedArtifact[] = [
    {
      artifactId: "summary.json",
      kind: "summary_json",
      bytes: Buffer.from(rawText, "utf8"),
    },
  ];
  if (typeof parsed.reportPath === "string" && parsed.reportPath.trim().length > 0) {
    const candidateReport = resolve(dirname(job.resultJsonPath), parsed.reportPath);
    if (existsSync(candidateReport)) {
      artifacts.push({
        artifactId: "report.html",
        kind: "report",
        bytes: readFileSync(candidateReport),
      });
    }
  }

  return {
    status: aggregateStatus,
    code: failedCode,
    builtCommitSha: buildMeta?.builtCommitSha ?? parsed.builtCommitSha ?? job.commitSha,
    artifactSha256: buildMeta?.artifactSha256 ?? parsed.artifactSha256 ?? null,
    installedSha256: buildMeta?.installedSha256 ?? parsed.installedSha256 ?? null,
    appQaRunId: parsed.runId ?? job.appQaRunId,
    deviceId,
    deviceName,
    osVersion: buildMeta?.osVersion ?? parsed.osVersion ?? null,
    requiredTestIds: job.requiredTestIds,
    tests,
    summaryJson: rawText,
    failedStep: findFirstFailedStep(parsed, rawTests),
    artifacts,
  };
}

/** Spawns the pinned `app-qa` CLI in its own process group with `--run-id` and `--result-json`. */
export function createAppQaCliExecutor(opts: AppQaCliExecutorOptions): QaP0Executor {
  return {
    start(job: QaP0JobContext): QaP0ExecutionHandle {
      const suiteArg = opts.suiteFileFor ? opts.suiteFileFor(job) : job.suiteId;
      const args = buildAppQaRunArgs(job, suiteArg);

      const child = spawn(opts.appQaBin, args, {
        cwd: opts.cwd,
        detached: process.platform !== "win32",
        stdio: ["ignore", "pipe", "pipe"],
      });
      const pid = child.pid;
      const pgid = pid;

      const cancel = async (): Promise<void> => {
        if (pgid !== undefined) {
          defaultReapProcessGroup(pgid);
        }
        if (child.exitCode === null && child.signalCode === null) {
          await new Promise<void>((resolveExit) => {
            child.once("close", () => resolveExit());
            setTimeout(resolveExit, 500).unref();
          });
        }
      };

      const result = new Promise<QaP0ExecutionOutput>((resolveResult) => {
        child.once("error", (err) => {
          resolveResult({
            status: "BLOCKED",
            code: "app_qa_spawn_error",
            builtCommitSha: job.commitSha,
            artifactSha256: null,
            installedSha256: null,
            appQaRunId: job.appQaRunId,
            deviceId: job.deviceId,
            deviceName: job.deviceName,
            osVersion: null,
            requiredTestIds: job.requiredTestIds,
            tests: [],
            failedStep: err.message,
            artifacts: [],
          });
        });

        child.once("close", () => {
          if (!existsSync(job.resultJsonPath)) {
            resolveResult({
              status: "BLOCKED",
              code: "report_missing",
              builtCommitSha: job.commitSha,
              artifactSha256: null,
              installedSha256: null,
              appQaRunId: job.appQaRunId,
              deviceId: job.deviceId,
              deviceName: job.deviceName,
              osVersion: null,
              requiredTestIds: job.requiredTestIds,
              tests: [],
              failedStep: "app_qa_result_json_missing",
              artifacts: [],
            });
            return;
          }
          try {
            const rawText = readFileSync(job.resultJsonPath, "utf8");
            const buildMeta = opts.buildMetadataFor?.(job);
            resolveResult(parseAppQaRunSummary(rawText, job, buildMeta));
          } catch (error) {
            resolveResult({
              status: "BLOCKED",
              code: "report_parse_error",
              builtCommitSha: job.commitSha,
              artifactSha256: null,
              installedSha256: null,
              appQaRunId: job.appQaRunId,
              deviceId: job.deviceId,
              deviceName: job.deviceName,
              osVersion: null,
              requiredTestIds: job.requiredTestIds,
              tests: [],
              failedStep: error instanceof Error ? error.message : String(error),
              artifacts: [],
            });
          }
        });
      });

      return { pid, pgid, cancel, result };
    },
  };
}

interface ActiveExecution {
  readonly key: string;
  readonly target: QaDispatchTarget;
  readonly journalPath: string;
  readonly handle: QaP0ExecutionHandle;
  entry: QaP0JournalEntry;
  cancelling: boolean;
}

/**
 * P0-b local QA runner (no lease/claim/heartbeat): enforces exclusive local journal reservation
 * before touching any device, single-device serialization, child process group reaping before
 * reporting, and 0-re-execution startup reconciliation (§8.2, §8.6).
 */
export class QaP0LocalRunner {
  private readonly service: QaService;
  private readonly artifactStore: QaArtifactStore;
  private readonly journalDir: string;
  private readonly executor?: QaP0Executor;
  readonly appQaSha: string;
  private readonly reapProcessGroup: (pgid: number) => void;
  private readonly now: () => number;
  private readonly log?: (message: string) => void;

  private readonly queue: QaDispatchTarget[] = [];
  private readonly queuedKeys = new Set<string>();
  private active: ActiveExecution | null = null;
  private stopped = false;

  constructor(opts: QaP0LocalRunnerOptions) {
    this.service = opts.service;
    this.artifactStore = opts.artifactStore;
    this.journalDir = resolve(opts.journalDir);
    this.executor = opts.executor;
    this.appQaSha = opts.appQaSha ?? PINNED_APP_QA_SHA;
    this.reapProcessGroup = opts.reapProcessGroup ?? defaultReapProcessGroup;
    this.now = opts.now ?? (() => Date.now());
    this.log = opts.log;
  }

  enqueue(target: QaDispatchTarget): void {
    if (this.stopped || !this.executor) return;
    const key = targetKey(target);
    if (this.queuedKeys.has(key) || this.active?.key === key) return;
    if (existsSync(this.journalPathFor(target))) return;
    this.queuedKeys.add(key);
    this.queue.push(target);
    void this.pump();
  }

  async cancelRunning(target: QaDispatchTarget): Promise<void> {
    const key = targetKey(target);
    if (this.active?.key !== key) return;
    const current = this.active;
    if (current.cancelling) return;
    current.cancelling = true;

    try {
      await current.handle.cancel();
    } catch (error) {
      this.log?.(`qa p0 cancel error: ${error instanceof Error ? error.message : String(error)}`);
    }
    const pgid = current.entry.pgid ?? current.handle.pgid ?? current.handle.pid;
    if (pgid !== undefined) {
      this.reapProcessGroup(pgid);
    }

    this.completeJournal(current.journalPath, current.entry, "cancelled");
    this.service.confirmAttemptCancelled(target.requestId, target.platform, target.attempt);

    if (this.active === current) {
      this.active = null;
      void this.pump();
    }
  }

  /**
   * Reconciles interrupted P0-b journal entries on server startup: reaps leftover child process
   * groups and records `BLOCKED(interrupted)` with zero re-executions (§8.6).
   */
  async reconcileOnStartup(): Promise<number> {
    mkdirSync(this.journalDir, { recursive: true });
    let reconciled = 0;

    for (const fileName of readdirSync(this.journalDir)) {
      if (!fileName.endsWith(".json") || fileName.startsWith(".tmp-")) continue;
      const filePath = join(this.journalDir, fileName);
      let entry: QaP0JournalEntry;
      try {
        entry = JSON.parse(readFileSync(filePath, "utf8")) as QaP0JournalEntry;
      } catch {
        continue;
      }
      if (entry.state === "completed") continue;

      const pgid = entry.pgid ?? entry.pid;
      if (pgid !== null && pgid !== undefined) {
        this.reapProcessGroup(pgid);
      }

      try {
        const attempt = this.service.getAttempt(entry.requestId, entry.platform, entry.attempt);
        if (attempt.state !== "reported" && attempt.state !== "cancelled") {
          this.service.reportAttemptResult({
            requestId: entry.requestId,
            platform: entry.platform,
            attempt: entry.attempt,
            status: "BLOCKED",
            code: "interrupted",
            appQaRunId: entry.appQaRunId,
            requiredTestIds: [],
            tests: [],
            failedStep: "reconcile_on_startup",
            artifactIds: [],
          });
          reconciled += 1;
        }
      } catch (error) {
        this.log?.(
          `qa p0 startup reconcile error: ${error instanceof Error ? error.message : String(error)}`,
        );
      }
      this.completeJournal(filePath, entry, "interrupted");
    }

    for (const running of this.service.listRunningAttempts()) {
      this.service.reportAttemptResult({
        requestId: running.requestId,
        platform: running.platform,
        attempt: running.attempt,
        status: "BLOCKED",
        code: "interrupted",
        appQaRunId: formatAppQaRunId(running.requestId, running.platform, running.attempt),
        requiredTestIds: [],
        tests: [],
        failedStep: "reconcile_on_startup",
        artifactIds: [],
      });
      reconciled += 1;
    }

    return reconciled;
  }

  stop(): void {
    this.stopped = true;
    this.queue.length = 0;
    this.queuedKeys.clear();
  }

  private journalPathFor(target: QaDispatchTarget): string {
    return join(this.journalDir, `${targetKey(target)}.json`);
  }

  private reserveJournalExclusive(
    target: QaDispatchTarget,
    appQaRunId: string,
  ): { readonly path: string; readonly entry: QaP0JournalEntry } | null {
    mkdirSync(this.journalDir, { recursive: true });
    const filePath = this.journalPathFor(target);
    const nowIso = new Date(this.now()).toISOString();
    const entry: QaP0JournalEntry = {
      requestId: target.requestId,
      platform: target.platform,
      attempt: target.attempt,
      appQaRunId,
      appQaSha: this.appQaSha,
      state: "reserved",
      pid: null,
      pgid: null,
      reservedAt: nowIso,
      updatedAt: nowIso,
    };
    const payload = Buffer.from(JSON.stringify(entry), "utf8");
    let fd: number;
    try {
      fd = openSync(
        filePath,
        fsConstants.O_WRONLY | fsConstants.O_CREAT | fsConstants.O_EXCL,
        0o600,
      );
    } catch (error) {
      const code =
        typeof error === "object" && error !== null && "code" in error
          ? (error as { code?: unknown }).code
          : undefined;
      if (code === "EEXIST") return null;
      throw error;
    }
    try {
      writeFileSyncAll(fd, payload);
      fsyncSync(fd);
    } catch (error) {
      closeSync(fd);
      rmSync(filePath, { force: true });
      throw error;
    }
    closeSync(fd);
    syncDirBestEffort(this.journalDir);
    return { path: filePath, entry };
  }

  private completeJournal(
    filePath: string,
    entry: QaP0JournalEntry,
    outcome: "reported" | "cancelled" | "interrupted",
  ): void {
    const updated: QaP0JournalEntry = {
      ...entry,
      state: "completed",
      outcome,
      updatedAt: new Date(this.now()).toISOString(),
    };
    writeJournalAtomic(this.journalDir, filePath, updated);
  }

  private async pump(): Promise<void> {
    if (this.stopped || this.active || !this.executor) return;
    if (!this.service.isDispatchEnabled()) return;

    while (!this.stopped && !this.active && this.queue.length > 0) {
      const target = this.queue.shift();
      if (!target) break;
      const key = targetKey(target);
      this.queuedKeys.delete(key);

      const appQaRunId = formatAppQaRunId(target.requestId, target.platform, target.attempt);
      let reservation: { readonly path: string; readonly entry: QaP0JournalEntry } | null;
      try {
        reservation = this.reserveJournalExclusive(target, appQaRunId);
      } catch (error) {
        this.log?.(
          `qa p0 journal reservation failed: ${error instanceof Error ? error.message : String(error)}`,
        );
        continue;
      }
      if (!reservation) continue;

      let transition: { readonly started: boolean };
      try {
        transition = this.service.markAttemptRunning(
          target.requestId,
          target.platform,
          target.attempt,
        );
      } catch {
        this.completeJournal(reservation.path, reservation.entry, "cancelled");
        continue;
      }
      if (!transition.started) {
        this.completeJournal(reservation.path, reservation.entry, "cancelled");
        continue;
      }

      const request = this.service.getRequest(target.requestId);
      const platformCfg = this.service.getSuitePlatformConfig(request.suiteId, target.platform);
      const job: QaP0JobContext = {
        requestId: target.requestId,
        projectId: request.projectId,
        afRun: request.afRun,
        platform: target.platform,
        attempt: target.attempt,
        commitSha: request.commitSha,
        suiteId: request.suiteId,
        suiteVersion: request.suiteVersion,
        appQaRunId,
        appQaSha: this.appQaSha,
        appId: platformCfg?.appId ?? "",
        deviceId: platformCfg?.deviceId ?? "",
        deviceName: platformCfg?.deviceName ?? platformCfg?.deviceId ?? "",
        requiredTestIds: platformCfg?.requiredTestIds ?? [],
        resultJsonPath: join(this.journalDir, `${key}.result.json`),
      };

      const handle = this.executor.start(job);
      const runningEntry: QaP0JournalEntry = {
        ...reservation.entry,
        state: "running",
        pid: handle.pid ?? null,
        pgid: handle.pgid ?? handle.pid ?? null,
        updatedAt: new Date(this.now()).toISOString(),
      };
      writeJournalAtomic(this.journalDir, reservation.path, runningEntry);

      const active: ActiveExecution = {
        key,
        target,
        journalPath: reservation.path,
        handle,
        entry: runningEntry,
        cancelling: false,
      };
      this.active = active;

      void this.finishExecution(active);
      return;
    }
  }

  private async finishExecution(active: ActiveExecution): Promise<void> {
    let output: QaP0ExecutionOutput;
    try {
      output = await active.handle.result;
    } catch (error) {
      output = {
        status: "BLOCKED",
        code: "executor_error",
        builtCommitSha: this.service.getRequest(active.target.requestId).commitSha,
        artifactSha256: null,
        installedSha256: null,
        appQaRunId: active.entry.appQaRunId,
        deviceId: null,
        deviceName: null,
        osVersion: null,
        requiredTestIds: [],
        tests: [],
        failedStep: error instanceof Error ? error.message : String(error),
        artifacts: [],
      };
    }

    if (this.stopped || active.cancelling) return;

    const pgid = active.entry.pgid ?? active.handle.pgid ?? active.handle.pid;
    if (pgid !== undefined) {
      this.reapProcessGroup(pgid);
    }

    const storedArtifactIds: string[] = [];
    for (const artifact of output.artifacts) {
      this.artifactStore.storeArtifact({
        requestId: active.target.requestId,
        platform: active.target.platform,
        attempt: active.target.attempt,
        artifactId: artifact.artifactId,
        kind: artifact.kind,
        bytes: artifact.bytes,
      });
      storedArtifactIds.push(artifact.artifactId);
    }

    try {
      this.service.reportAttemptResult({
        requestId: active.target.requestId,
        platform: active.target.platform,
        attempt: active.target.attempt,
        status: output.status,
        code: output.code,
        builtCommitSha: output.builtCommitSha,
        artifactSha256: output.artifactSha256,
        installedSha256: output.installedSha256,
        appQaRunId: output.appQaRunId,
        deviceId: output.deviceId,
        deviceName: output.deviceName,
        osVersion: output.osVersion,
        requiredTestIds: output.requiredTestIds,
        tests: output.tests,
        summaryJson: output.summaryJson,
        failedStep: output.failedStep,
        reportedSuiteVersion: output.reportedSuiteVersion,
        artifactIds: storedArtifactIds,
      });
      this.completeJournal(active.journalPath, active.entry, "reported");
    } catch (error) {
      this.log?.(`qa p0 report failed: ${error instanceof Error ? error.message : String(error)}`);
    } finally {
      if (this.active === active) {
        this.active = null;
        void this.pump();
      }
    }
  }
}
