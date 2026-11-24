import { randomBytes, randomUUID } from "node:crypto";
import {
  closeSync,
  constants,
  fchmodSync,
  fsyncSync,
  mkdirSync,
  openSync,
  readFileSync,
  renameSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { dirname } from "node:path";
import { badRequest, conflict, notFound } from "../services/errors";

export type VaultUseStatus = "claimed" | "committed" | "failed" | "uncertain";

export interface VaultUseRecord {
  readonly useId: string;
  readonly vaultId: string;
  readonly runId: string;
  readonly sessionId: string;
  readonly origin: string;
  readonly actionHash: string;
  readonly status: VaultUseStatus;
  readonly claimedAt: string;
  readonly settledAt: string | null;
  readonly reason: string | null;
  readonly bootEpoch: string;
}

export interface ClaimVaultUseInput {
  readonly vaultId: string;
  readonly runId: string;
  readonly sessionId: string;
  readonly origin: string;
  readonly actionHash: string;
  readonly useId?: string;
}

export interface VaultUseStoreOptions {
  readonly storeFile?: string;
  readonly bootEpoch?: string;
  readonly now?: () => number;
  readonly syncDirectory?: (dirPath: string) => void;
}

export class VaultPreDispatchError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "VaultPreDispatchError";
  }
}

function normalizeOrigin(raw: string): string {
  let parsed: URL;
  try {
    parsed = new URL(raw.trim());
  } catch {
    throw badRequest("Vault use origin must be a valid URL", "invalid_vault_origin");
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw badRequest("Vault use origin must use http or https", "invalid_vault_origin");
  }
  return parsed.origin.toLowerCase();
}

function claimKey(vaultId: string, runId: string, actionHash: string): string {
  return JSON.stringify([vaultId, runId, actionHash]);
}

function isValidStatus(value: unknown): value is VaultUseStatus {
  return (
    value === "claimed" || value === "committed" || value === "failed" || value === "uncertain"
  );
}

function parseStoredRecords(raw: string): VaultUseRecord[] {
  const parsed = JSON.parse(raw) as unknown;
  if (!Array.isArray(parsed)) {
    throw new Error("Invalid vault_uses store format");
  }
  const out: VaultUseRecord[] = [];
  for (const item of parsed) {
    if (!item || typeof item !== "object" || Array.isArray(item)) {
      throw new Error("Invalid vault_uses entry");
    }
    const r = item as Record<string, unknown>;
    if (
      typeof r.useId !== "string" ||
      typeof r.vaultId !== "string" ||
      typeof r.runId !== "string" ||
      typeof r.sessionId !== "string" ||
      typeof r.origin !== "string" ||
      typeof r.actionHash !== "string" ||
      !isValidStatus(r.status) ||
      typeof r.claimedAt !== "string" ||
      !Number.isFinite(Date.parse(r.claimedAt)) ||
      (r.settledAt !== null &&
        (typeof r.settledAt !== "string" || !Number.isFinite(Date.parse(r.settledAt)))) ||
      (r.reason !== null && typeof r.reason !== "string") ||
      typeof r.bootEpoch !== "string"
    ) {
      throw new Error("Corrupt vault_uses record");
    }
    out.push({
      useId: r.useId,
      vaultId: r.vaultId,
      runId: r.runId,
      sessionId: r.sessionId,
      origin: r.origin,
      actionHash: r.actionHash,
      status: r.status,
      claimedAt: r.claimedAt,
      settledAt: r.settledAt,
      reason: r.reason,
      bootEpoch: r.bootEpoch,
    });
  }
  return out;
}

function defaultSyncDirectory(dirPath: string): void {
  if (process.platform === "win32") return;
  const dirFd = openSync(dirPath, constants.O_RDONLY | (constants.O_DIRECTORY ?? 0));
  try {
    fsyncSync(dirFd);
  } finally {
    closeSync(dirFd);
  }
}

function writeAtomicJson(
  filePath: string,
  records: readonly VaultUseRecord[],
  syncDirectory: (dirPath: string) => void,
): void {
  const parentDir = dirname(filePath);
  mkdirSync(parentDir, { recursive: true, mode: 0o700 });
  const tmpPath = `${filePath}.${process.pid}.${randomBytes(8).toString("hex")}.tmp`;
  const flags =
    constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | (constants.O_NOFOLLOW ?? 0);
  const fd = openSync(tmpPath, flags, 0o600);
  try {
    writeFileSync(fd, `${JSON.stringify(records)}\n`, "utf8");
    if (process.platform !== "win32") {
      fchmodSync(fd, 0o600);
    }
    fsyncSync(fd);
  } catch (error) {
    closeSync(fd);
    try {
      unlinkSync(tmpPath);
    } catch {}
    throw error;
  }
  closeSync(fd);
  try {
    renameSync(tmpPath, filePath);
  } catch (error) {
    try {
      unlinkSync(tmpPath);
    } catch {}
    throw error;
  }
  syncDirectory(parentDir);
}

export class VaultUseStore {
  private readonly storeFile: string | undefined;
  private readonly bootEpoch: string;
  private readonly now: () => number;
  private readonly syncDirectory: (dirPath: string) => void;
  private readonly byId = new Map<string, VaultUseRecord>();

  constructor(opts: VaultUseStoreOptions = {}) {
    this.storeFile = opts.storeFile;
    this.bootEpoch = opts.bootEpoch ?? randomUUID();
    this.now = opts.now ?? Date.now;
    this.syncDirectory = opts.syncDirectory ?? defaultSyncDirectory;
    this.loadFromDisk();
  }

  private loadFromDisk(): void {
    if (!this.storeFile) return;
    let fd: number;
    try {
      fd = openSync(this.storeFile, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0));
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") return;
      throw error;
    }
    let raw: string;
    try {
      raw = readFileSync(fd, "utf8");
    } finally {
      closeSync(fd);
    }
    const records = parseStoredRecords(raw);
    for (const rec of records) {
      this.byId.set(rec.useId, rec);
    }
  }

  private persistSnapshot(records: readonly VaultUseRecord[]): void {
    if (!this.storeFile) return;
    writeAtomicJson(this.storeFile, records, this.syncDirectory);
  }

  get(useId: string): VaultUseRecord | undefined {
    return this.byId.get(useId);
  }

  listForRun(runId: string): VaultUseRecord[] {
    return [...this.byId.values()].filter((r) => r.runId === runId);
  }

  claim(input: ClaimVaultUseInput): VaultUseRecord {
    const vaultId = input.vaultId.trim();
    const runId = input.runId.trim();
    const sessionId = input.sessionId.trim();
    const actionHash = input.actionHash.trim();
    if (!vaultId || !runId || !sessionId || !actionHash) {
      throw badRequest("Missing required vault claim fields", "invalid_vault_claim");
    }
    const origin = normalizeOrigin(input.origin);
    const key = claimKey(vaultId, runId, actionHash);

    for (const existing of this.byId.values()) {
      if (claimKey(existing.vaultId, existing.runId, existing.actionHash) !== key) continue;
      if (existing.status === "claimed") {
        throw conflict("Vault use is already in flight", "vault_use_in_flight");
      }
      if (existing.status === "committed") {
        throw conflict("Vault use has already been committed", "vault_use_already_committed");
      }
      if (existing.status === "uncertain") {
        throw conflict(
          "Prior vault use ended in uncertain state; refusing automatic retry",
          "vault_use_uncertain_no_retry",
        );
      }
    }

    const useId = input.useId?.trim() || randomUUID();
    if (this.byId.has(useId)) {
      throw conflict("Duplicate vault use id", "vault_use_duplicate");
    }
    const record: VaultUseRecord = {
      useId,
      vaultId,
      runId,
      sessionId,
      origin,
      actionHash,
      status: "claimed",
      claimedAt: new Date(this.now()).toISOString(),
      settledAt: null,
      reason: null,
      bootEpoch: this.bootEpoch,
    };
    const nextSnapshot = [...this.byId.values(), record];
    this.persistSnapshot(nextSnapshot);
    this.byId.set(useId, record);
    return record;
  }

  markCommitted(useId: string, reason: string | null = null): VaultUseRecord {
    return this.transition(useId, "committed", reason);
  }

  markFailed(useId: string, reason: string | null = null): VaultUseRecord {
    return this.transition(useId, "failed", reason);
  }

  markUncertain(useId: string, reason: string): VaultUseRecord {
    return this.transition(useId, "uncertain", reason);
  }

  markRunAborted(runId: string, reason = "run_aborted"): VaultUseRecord[] {
    const updated: VaultUseRecord[] = [];
    const settledAt = new Date(this.now()).toISOString();
    const staged = new Map(this.byId);
    for (const [id, rec] of staged.entries()) {
      if (rec.runId === runId && rec.status === "claimed") {
        const next: VaultUseRecord = {
          ...rec,
          status: "uncertain",
          settledAt,
          reason,
        };
        staged.set(id, next);
        updated.push(next);
      }
    }
    if (updated.length > 0) {
      this.persistSnapshot([...staged.values()]);
      for (const next of updated) {
        this.byId.set(next.useId, next);
      }
    }
    return updated;
  }

  reconcileOnStartup(reason = "process_crash_recovery"): VaultUseRecord[] {
    const updated: VaultUseRecord[] = [];
    const settledAt = new Date(this.now()).toISOString();
    const staged = new Map(this.byId);
    for (const [id, rec] of staged.entries()) {
      if (rec.status === "claimed" && rec.bootEpoch !== this.bootEpoch) {
        const next: VaultUseRecord = {
          ...rec,
          status: "uncertain",
          settledAt,
          reason,
        };
        staged.set(id, next);
        updated.push(next);
      }
    }
    if (updated.length > 0) {
      this.persistSnapshot([...staged.values()]);
      for (const next of updated) {
        this.byId.set(next.useId, next);
      }
    }
    return updated;
  }

  async executeWithClaim<T>(
    input: ClaimVaultUseInput,
    dispatch: (claim: VaultUseRecord, signal?: AbortSignal) => Promise<T>,
    signal?: AbortSignal,
  ): Promise<{ claim: VaultUseRecord; result: T }> {
    if (signal?.aborted) {
      throw conflict("Cannot claim vault use on an aborted signal", "vault_use_aborted");
    }
    const claim = this.claim(input);
    const onAbort = () => {
      if (this.byId.get(claim.useId)?.status === "claimed") {
        try {
          this.markUncertain(claim.useId, "signal_aborted");
        } catch {}
      }
    };
    signal?.addEventListener("abort", onAbort, { once: true });
    try {
      const result = await dispatch(claim, signal);
      if (this.byId.get(claim.useId)?.status === "uncertain" || signal?.aborted) {
        if (this.byId.get(claim.useId)?.status === "claimed") {
          try {
            this.markUncertain(claim.useId, "signal_aborted");
          } catch {}
        }
        throw conflict("Vault use became uncertain during abort", "vault_use_uncertain_no_retry");
      }
      const committed = this.markCommitted(claim.useId);
      return { claim: committed, result };
    } catch (error) {
      const current = this.byId.get(claim.useId);
      if (current?.status === "claimed") {
        try {
          if (error instanceof VaultPreDispatchError && !signal?.aborted) {
            this.markFailed(claim.useId, error.message);
          } else {
            this.markUncertain(
              claim.useId,
              signal?.aborted ? "signal_aborted" : "dispatch_outcome_uncertain",
            );
          }
        } catch {}
      }
      throw error;
    } finally {
      signal?.removeEventListener("abort", onAbort);
    }
  }

  private transition(
    useId: string,
    nextStatus: Exclude<VaultUseStatus, "claimed">,
    reason: string | null,
  ): VaultUseRecord {
    const existing = this.byId.get(useId);
    if (!existing) {
      throw notFound(`Unknown vault use: ${useId}`, "vault_use_not_found");
    }
    if (existing.status !== "claimed") {
      throw conflict(
        `Vault use ${useId} is already settled (${existing.status})`,
        "vault_use_invalid_transition",
      );
    }
    const updated: VaultUseRecord = {
      ...existing,
      status: nextStatus,
      settledAt: new Date(this.now()).toISOString(),
      reason,
    };
    const staged = new Map(this.byId);
    staged.set(useId, updated);
    this.persistSnapshot([...staged.values()]);
    this.byId.set(useId, updated);
    return updated;
  }
}
