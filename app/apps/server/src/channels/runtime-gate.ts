import { readFileSync } from "node:fs";
import type { DatabaseSync } from "node:sqlite";
import { HostMode } from "@codeden/contracts";

export type ConnectorGateBlockCode = "host_boot_hold" | "estop_active";

export class ConnectorRuntimeGateError extends Error {
  readonly status = 409 as const;

  constructor(
    readonly code: ConnectorGateBlockCode,
    message: string,
  ) {
    super(message);
    this.name = "ConnectorRuntimeGateError";
  }
}

export interface ConnectorRuntimeGateOptions {
  readonly db?: DatabaseSync;
  readonly getHostMode?: () => HostMode;
  readonly hostModeFile?: string;
  readonly headlessHost?: boolean;
  readonly disableGateForTests?: boolean;
}

const DEFAULT_HOST_MODE_FILE = "/run/afdesk/mode";
const AFDESK_HOST_MODE_FILE_ENV = "AFDESK_HOST_MODE_FILE";

function readHostModeFromDisk(opts: ConnectorRuntimeGateOptions): HostMode {
  if (opts.getHostMode) {
    return opts.getHostMode();
  }
  const configuredPath =
    opts.hostModeFile?.trim() || process.env[AFDESK_HOST_MODE_FILE_ENV]?.trim();
  const isHeadless = opts.headlessHost ?? Boolean(configuredPath);
  if (!isHeadless) {
    return "normal";
  }
  const target = configuredPath || DEFAULT_HOST_MODE_FILE;
  try {
    const raw = readFileSync(target, "utf8").trim();
    const parsed = HostMode.safeParse(raw);
    return parsed.success ? parsed.data : "quarantine";
  } catch {
    return "boot-hold";
  }
}

function readDbEstopFlag(db: DatabaseSync | undefined): boolean {
  if (!db?.isOpen) return false;
  try {
    const hasTable = Boolean(
      db
        .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'desk_flags'")
        .get(),
    );
    if (!hasTable) return false;
    const row = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
      | { value?: string }
      | undefined;
    return row?.value === "1";
  } catch {
    return false;
  }
}

/**
 * Enforces host mode (`boot-hold`/`quarantine`/`adopting`) and `desk_flags.estop`
 * across all outbound connector sends, inbound webhook/channel triggers, and pollers.
 */
export class ConnectorRuntimeGate {
  private readonly opts: ConnectorRuntimeGateOptions;

  constructor(opts: ConnectorRuntimeGateOptions = {}) {
    if (opts.disableGateForTests && process.env.VITEST !== "true") {
      throw new Error("disableGateForTests is forbidden outside VITEST");
    }
    this.opts = opts;
  }

  getState(): {
    readonly blocked: boolean;
    readonly code: ConnectorGateBlockCode | null;
    readonly hostMode: HostMode;
    readonly estop: boolean;
  } {
    if (this.opts.disableGateForTests) {
      return { blocked: false, code: null, hostMode: "normal", estop: false };
    }
    const hostMode = readHostModeFromDisk(this.opts);
    const estop = readDbEstopFlag(this.opts.db);
    if (hostMode !== "normal") {
      return { blocked: true, code: "host_boot_hold", hostMode, estop };
    }
    if (estop) {
      return { blocked: true, code: "estop_active", hostMode, estop };
    }
    return { blocked: false, code: null, hostMode, estop };
  }

  isBlocked(): boolean {
    return this.getState().blocked;
  }

  assertAllowed(operation: string): void {
    const state = this.getState();
    if (!state.blocked) return;
    if (state.code === "host_boot_hold") {
      throw new ConnectorRuntimeGateError(
        "host_boot_hold",
        `Cannot ${operation} while host mode is '${state.hostMode}'`,
      );
    }
    throw new ConnectorRuntimeGateError(
      "estop_active",
      `Cannot ${operation} while global bot pause (estop) is active`,
    );
  }
}
