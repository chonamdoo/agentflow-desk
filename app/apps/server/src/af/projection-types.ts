import { join } from "node:path";

export interface AfBoardSelf {
  exe: string;
  sha256: string;
  version: string;
}

export interface AfBoardKit {
  version: string | null;
  digest: string | null;
  capabilities: string[];
  differs_from_machine: boolean | null;
}

export interface AfBoardLeaf {
  leaf: string;
  members: number;
  supervisor_alive: boolean;
}

export interface AfBoardCleanup {
  pending: unknown[];
  recovery: string[];
}

export interface AfBoardActionChoice {
  label: string;
  argv: string[];
}

export type AfBoardAction =
  | {
      op: "approve";
      label: string;
      argv: string[];
    }
  | {
      op: "spec_approve" | "spec_confirm";
      label: string;
      rev?: number;
      delta?: string;
      argv: string[];
    }
  | {
      op: "decide";
      decision: string;
      question: string;
      choices: AfBoardActionChoice[];
      input?: "text";
      argv?: string[];
    }
  | {
      op: string;
      argv?: string[];
      [key: string]: unknown;
    };

export interface AfBoardWaiting {
  kind: "none" | "human" | "provider_backoff" | "ci" | "controller";
  since: number;
  retry_at: number | null;
  retries: number;
  argv: string[] | null;
}

export interface AfBoardRunRow {
  run: string;
  desired: "live" | "paused" | "held" | "aborted" | "done" | "unknown";
  intent_pending: boolean;
  origin: string | null;
  request_id: string | null;
  attempt: { task: string; n: number } | null;
  waiting_on: string;
  scope: { frozen: boolean; leaves: AfBoardLeaf[] };
  cleanup: AfBoardCleanup;
  lock: { held: boolean; pid?: number; verb?: string; age_s?: number };
  card_state: string;
  host?: string | null;
  pause_request?: boolean;
  worktree?: string | null;
  actions?: AfBoardAction[];
  waiting?: AfBoardWaiting;
  [key: string]: unknown;
}

export interface AfBoardRequestRow {
  request_id: string;
  origin: string;
  run: string | null;
  title: string | null;
  provider: string | null;
  state: "queued" | "cancelled";
  cleanup: AfBoardCleanup;
  host?: string | null;
  start_args?: string[];
  exec_args?: string[];
  refused?: string | null;
  [key: string]: unknown;
}

export interface AfBoardCardRow {
  key: string;
  origin: string | null;
  title: string | null;
  provider: string | null;
  host: string | null;
  request_id: string | null;
  run: string | null;
  card_state: string;
  exec_args?: string[];
}

export interface AfBoardPrRow {
  run: string;
  sha: string;
  url: string;
  merged: boolean;
  [key: string]: unknown;
}

export interface AfHoldState {
  gen: number;
  mode: "pause" | "cancel";
  scope?: "repo" | "global";
  drained?: boolean;
}

export interface AfBoardProjectBoard {
  schema?: string;
  runs: AfBoardRunRow[];
  requests?: AfBoardRequestRow[];
  prs?: AfBoardPrRow[];
  scope?: { grade: string; root: string | null; [key: string]: unknown } | null;
  self?: AfBoardSelf;
  control?: { hold: AfHoldState | null };
  project?: { id: string; path: string; registered: boolean; state_root: string };
  kit?: AfBoardKit;
  cards: AfBoardCardRow[];
  roles?: Array<{ role: string; members: number; supervisor_alive: boolean }>;
  capacity?: { max_live_runs: number; counted: number };
  [key: string]: unknown;
}

export interface AfBoardProjectEntry {
  id: string;
  path: string;
  kit?: AfBoardKit | null;
  board: AfBoardProjectBoard;
}

export interface AfBoardAllSnapshot {
  schema: "af-board/1";
  projects: AfBoardProjectEntry[];
  global?: {
    hold: AfHoldState | null;
    roles?: Array<{ role: string; project?: string; members: number; supervisor_alive: boolean }>;
    [key: string]: unknown;
  };
  state_root?: string;
  self?: AfBoardSelf;
}

export interface ProjectionProjectRecord {
  id: string;
  path: string;
  kit: AfBoardKit | null;
}

export interface ProjectionRunRecord {
  project: string;
  run: string;
  origin: string | null;
  card_state: string;
  desired: string;
  row: AfBoardRunRow;
}

export interface ProjectionCardRecord {
  project: string;
  key: string;
  origin: string | null;
  title: string | null;
  provider: string | null;
  host: string | null;
  request_id: string | null;
  run: string | null;
  card_state: string;
  exec_args?: string[];
}

export interface ProjectionProjectBoardMeta {
  control: { hold: AfHoldState | null } | null;
  scope: AfBoardProjectBoard["scope"] | null;
  requests: AfBoardRequestRow[];
  prs: AfBoardPrRow[];
  roles: NonNullable<AfBoardProjectBoard["roles"]>;
  capacity: AfBoardProjectBoard["capacity"] | null;
  project: AfBoardProjectBoard["project"] | null;
}

export interface ProjectionSnapshotDump {
  projects: ProjectionProjectRecord[];
  runs: ProjectionRunRecord[];
  cards: ProjectionCardRecord[];
  meta: Record<string, string>;
}

export interface ProjectionDbStats {
  rebuildCount: number;
  rebuiltOnOpen: boolean;
}

export class SnapshotValidationError extends Error {
  readonly projectErrors: string[];
  readonly committedSnapshot: AfBoardAllSnapshot;

  constructor(
    projectErrors: string[],
    committedSnapshot: AfBoardAllSnapshot,
    metadataError?: unknown,
  ) {
    const issues: string[] = [];
    if (projectErrors.length > 0)
      issues.push(`Invalid snapshot project entries: ${projectErrors.join("; ")}`);
    if (metadataError !== undefined)
      issues.push(`Could not write shared snapshot metadata: ${String(metadataError)}`);
    super(issues.join("; "), { cause: metadataError });
    this.name = "SnapshotValidationError";
    this.projectErrors = projectErrors;
    this.committedSnapshot = committedSnapshot;
  }
}

export function projectionDbPath(home: string): string {
  return join(home, "projection.db");
}
