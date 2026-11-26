import { execFile } from "node:child_process";
import { readFileSync } from "node:fs";
import type { DatabaseSync } from "node:sqlite";
import { promisify } from "node:util";
import { HostMode } from "@codeden/contracts";

const execFileAsync = promisify(execFile);

export const DEFAULT_HOST_MODE_FILE = "/run/afdesk/mode";
export const AFDESK_HOST_MODE_FILE_ENV = "AFDESK_HOST_MODE_FILE";
export const DEFAULT_HOSTCTL_BIN = "/usr/local/sbin/afdesk-hostctl";
const RESUME_HELPER_TIMEOUT_MS = 15_000;

export type HostModeErrorCode = "host_mode_unreadable" | "host_mode_invalid" | "host_mode_refused";

export class HostModeError extends Error {
  constructor(
    readonly code: HostModeErrorCode,
    message: string,
    options?: ErrorOptions,
  ) {
    super(message, options);
    this.name = "HostModeError";
  }
}

export interface StartupHostModeResolution {
  readonly mode: "normal" | "boot-hold";
  readonly headlessHost: boolean;
  readonly modeFile: string | null;
}

export type HostResumeHelper = () => Promise<void>;

export function resolveHostModeFilePath(
  explicit?: string,
  env: Readonly<Record<string, string | undefined>> = process.env,
): string {
  const configured = explicit?.trim() || env[AFDESK_HOST_MODE_FILE_ENV]?.trim();
  return configured || DEFAULT_HOST_MODE_FILE;
}

export function readHostMode(modeFile = DEFAULT_HOST_MODE_FILE): HostMode {
  let raw: string;
  try {
    raw = readFileSync(modeFile, "utf8");
  } catch (error) {
    throw new HostModeError(
      "host_mode_unreadable",
      `Failed to read host mode file "${modeFile}": ${error instanceof Error ? error.message : String(error)}`,
      { cause: error },
    );
  }
  const trimmed = raw.trim();
  const parsed = HostMode.safeParse(trimmed);
  if (!parsed.success) {
    throw new HostModeError(
      "host_mode_invalid",
      `Invalid host mode "${trimmed}" in "${modeFile}"; expected one of normal, boot-hold, quarantine, adopting`,
    );
  }
  return parsed.data;
}

export function resolveStartupHostMode(opts: {
  readonly headlessHost: boolean;
  readonly modeFile?: string;
  readonly env?: Readonly<Record<string, string | undefined>>;
}): StartupHostModeResolution {
  if (!opts.headlessHost) {
    return {
      mode: "normal",
      headlessHost: false,
      modeFile: null,
    };
  }
  const modeFile = resolveHostModeFilePath(opts.modeFile, opts.env);
  const mode = readHostMode(modeFile);
  if (mode !== "normal" && mode !== "boot-hold") {
    throw new HostModeError(
      "host_mode_refused",
      `Refusing to start server in headless host mode "${mode}" (from "${modeFile}")`,
    );
  }
  return {
    mode,
    headlessHost: true,
    modeFile,
  };
}

export function createDefaultResumeHelper(opts?: {
  readonly hostctlBin?: string;
}): HostResumeHelper {
  const hostctlBin = opts?.hostctlBin ?? DEFAULT_HOSTCTL_BIN;
  return async () => {
    await execFileAsync("sudo", ["-n", hostctlBin, "resume"], {
      timeout: RESUME_HELPER_TIMEOUT_MS,
      encoding: "utf8",
    });
  };
}

const SESSION_WORKER_START_PATH_RE =
  /^\/sessions\/[^/]+\/(?:fork|handoff|review|side-chat|messages|compact|queue\/[^/]+\/send-now)$/;
const BOT_WORKER_START_PATH_RE =
  /^\/bots\/[^/]+\/(?:runs|messages|routines\/[^/]+\/run|workflows\/[^/]+\/run|approvals\/[^/]+\/execute)$/;
const BOT_TICKET_DISPATCH_PATH = "/bots/tickets/dispatch";
const AUTOMATION_RUN_PATH_RE = /^\/automations\/[^/]+\/run$/;
const ORCHESTRATION_START_PATH_RE =
  /^\/orchestration\/(?:orchestrator(?:\/(?:messages|start-fresh))?|home\/project-request|projects\/[^/]+\/pm(?:\/(?:messages|start-fresh))?)$/;

export function isBootHoldBlockedStartPath(method: string, path: string): boolean {
  if (method.toUpperCase() !== "POST") return false;
  const subPath = path.startsWith("/api/") ? path.slice(4) : path;
  if (subPath === "/sessions" || subPath === "/sessions/") return true;
  if (subPath === "/af/start" || subPath === "/af/publish") return true;
  if (subPath === BOT_TICKET_DISPATCH_PATH) return true;
  if (subPath === "/bots/workflows" || subPath === "/bots/watches") return true;
  if (AUTOMATION_RUN_PATH_RE.test(subPath)) return true;
  if (SESSION_WORKER_START_PATH_RE.test(subPath)) return true;
  if (BOT_WORKER_START_PATH_RE.test(subPath)) return true;
  if (ORCHESTRATION_START_PATH_RE.test(subPath)) return true;
  return false;
}

export function isHostModeAutoTriggerBlocked(mode: HostMode | undefined): boolean {
  return mode !== undefined && mode !== "normal";
}

export function readBootEstopFlag(db: DatabaseSync): boolean {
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
}
