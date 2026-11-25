import { createHash } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import type {
  PlaybookParameter,
  PlaybookRecord,
  PlaybookStatus,
  PlaybookStep,
} from "@codeden/contracts/bots";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";
import { runInImmediateSavepoint } from "../watches/occurrence-outbox.js";

export function ensurePlaybookSchema(db: DatabaseSync): void {
  bootstrapBotSchemaIfMissing(db, ["bot_playbooks"], (database) => {
    database.exec(`
    CREATE TABLE IF NOT EXISTS bot_playbooks (
      playbook_id TEXT PRIMARY KEY CHECK (length(trim(playbook_id)) > 0),
      bot_id TEXT NOT NULL CHECK (length(trim(bot_id)) > 0),
      name TEXT NOT NULL CHECK (length(trim(name)) > 0),
      revision INTEGER NOT NULL DEFAULT 1 CHECK (revision >= 1),
      status TEXT NOT NULL CHECK (status IN ('draft','dry_run_passed','dry_run_failed','owner_approved','needs_reteach','archived')),
      parameters_json TEXT NOT NULL CHECK (json_valid(parameters_json)),
      steps_json TEXT NOT NULL CHECK (json_valid(steps_json)),
      playbook_sha256 TEXT NOT NULL CHECK (length(playbook_sha256) = 64 AND playbook_sha256 NOT GLOB '*[^0-9a-f]*'),
      last_dry_run_status TEXT CHECK (last_dry_run_status IS NULL OR last_dry_run_status IN ('passed','failed')),
      dry_run_revision INTEGER CHECK (dry_run_revision IS NULL OR dry_run_revision >= 1),
      approval_id TEXT,
      supervised_first_run_completed INTEGER NOT NULL DEFAULT 0 CHECK (supervised_first_run_completed IN (0, 1)),
      created_at INTEGER NOT NULL CHECK (created_at >= 0),
      updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
      CHECK (
        status != 'owner_approved' OR (
          last_dry_run_status IS NOT NULL
          AND last_dry_run_status = 'passed'
          AND dry_run_revision IS NOT NULL
          AND dry_run_revision = revision
          AND approval_id IS NOT NULL
          AND length(trim(approval_id)) > 0
        )
      )
    );
  `);
  });
}

interface RawPlaybookRow {
  playbook_id: string;
  bot_id: string;
  name: string;
  revision: number;
  status: PlaybookStatus;
  parameters_json: string;
  steps_json: string;
  playbook_sha256: string;
  last_dry_run_status: "passed" | "failed" | null;
  dry_run_revision: number | null;
  approval_id: string | null;
  supervised_first_run_completed: number;
  created_at: number;
  updated_at: number;
}

function mapPlaybookRow(row: RawPlaybookRow): PlaybookRecord {
  return {
    playbookId: row.playbook_id,
    botId: row.bot_id,
    name: row.name,
    revision: row.revision,
    status: row.status,
    parameters: JSON.parse(row.parameters_json) as PlaybookParameter[],
    steps: JSON.parse(row.steps_json) as PlaybookStep[],
    playbookSha256: row.playbook_sha256,
    lastDryRunStatus: row.last_dry_run_status,
    dryRunRevision: row.dry_run_revision,
    approvalId: row.approval_id,
    supervisedFirstRunCompleted: row.supervised_first_run_completed === 1,
    createdAt: row.created_at,
    updatedAt: row.updated_at,
  };
}

export function computePlaybookSha256(
  name: string,
  revision: number,
  parameters: ReadonlyArray<PlaybookParameter>,
  steps: ReadonlyArray<PlaybookStep>,
): string {
  return createHash("sha256")
    .update(JSON.stringify({ name, revision, parameters, steps }), "utf8")
    .digest("hex");
}

export class PlaybookStore {
  readonly db: DatabaseSync;

  constructor(db: DatabaseSync) {
    this.db = db;
    ensurePlaybookSchema(db);
  }

  saveDraft(input: {
    readonly playbookId: string;
    readonly botId: string;
    readonly name: string;
    readonly parameters: ReadonlyArray<PlaybookParameter>;
    readonly steps: ReadonlyArray<PlaybookStep>;
    readonly nowMs: number;
  }): PlaybookRecord {
    return runInImmediateSavepoint(this.db, "pb_save", () => {
      const existing = this.getPlaybook(input.playbookId);
      if (existing && existing.botId !== input.botId) {
        throw new Error("E_PLAYBOOK_BOT_MISMATCH");
      }
      const revision = existing ? existing.revision + 1 : 1;
      const playbookSha256 = computePlaybookSha256(
        input.name,
        revision,
        input.parameters,
        input.steps,
      );
      const parametersJson = JSON.stringify(input.parameters);
      const stepsJson = JSON.stringify(input.steps);

      if (!existing) {
        this.db
          .prepare(
            `INSERT INTO bot_playbooks (
              playbook_id, bot_id, name, revision, status, parameters_json, steps_json,
              playbook_sha256, last_dry_run_status, dry_run_revision, approval_id,
              supervised_first_run_completed, created_at, updated_at
            ) VALUES (?, ?, ?, 1, 'draft', ?, ?, ?, NULL, NULL, NULL, 0, ?, ?)`,
          )
          .run(
            input.playbookId,
            input.botId,
            input.name,
            parametersJson,
            stepsJson,
            playbookSha256,
            input.nowMs,
            input.nowMs,
          );
      } else {
        this.db
          .prepare(
            `UPDATE bot_playbooks
             SET name = ?,
                 revision = ?,
                 status = 'draft',
                 parameters_json = ?,
                 steps_json = ?,
                 playbook_sha256 = ?,
                 last_dry_run_status = NULL,
                 dry_run_revision = NULL,
                 approval_id = NULL,
                 supervised_first_run_completed = 0,
                 updated_at = ?
             WHERE playbook_id = ?`,
          )
          .run(
            input.name,
            revision,
            parametersJson,
            stepsJson,
            playbookSha256,
            input.nowMs,
            input.playbookId,
          );
      }

      const saved = this.getPlaybook(input.playbookId);
      if (!saved) {
        throw new Error("E_PLAYBOOK_NOT_FOUND");
      }
      return saved;
    });
  }

  recordDryRunOutcome(input: {
    readonly playbookId: string;
    readonly revision: number;
    readonly passed: boolean;
    readonly needsReteach: boolean;
    readonly nowMs: number;
  }): PlaybookRecord {
    return runInImmediateSavepoint(this.db, "pb_dryrun", () => {
      const existing = this.getPlaybook(input.playbookId);
      if (!existing) {
        throw new Error("E_PLAYBOOK_NOT_FOUND");
      }
      if (existing.revision !== input.revision) {
        throw new Error("E_PLAYBOOK_REVISION_MISMATCH");
      }
      const nextStatus: PlaybookStatus = input.passed
        ? "dry_run_passed"
        : input.needsReteach
          ? "needs_reteach"
          : "dry_run_failed";
      const dryRunStatus = input.passed ? "passed" : "failed";

      this.db
        .prepare(
          `UPDATE bot_playbooks
           SET status = ?,
               last_dry_run_status = ?,
               dry_run_revision = ?,
               approval_id = NULL,
               updated_at = ?
           WHERE playbook_id = ? AND revision = ?`,
        )
        .run(
          nextStatus,
          dryRunStatus,
          input.revision,
          input.nowMs,
          input.playbookId,
          input.revision,
        );

      const updated = this.getPlaybook(input.playbookId);
      if (!updated) {
        throw new Error("E_PLAYBOOK_NOT_FOUND");
      }
      return updated;
    });
  }

  approveRevision(input: {
    readonly playbookId: string;
    readonly botId: string;
    readonly revision: number;
    readonly approvalId: string;
    readonly nowMs: number;
  }): PlaybookRecord {
    if (input.approvalId.trim().length === 0) {
      throw new Error("E_PLAYBOOK_APPROVAL_ID_REQUIRED");
    }
    return runInImmediateSavepoint(this.db, "pb_approve", () => {
      const existing = this.getPlaybook(input.playbookId);
      if (!existing) {
        throw new Error("E_PLAYBOOK_NOT_FOUND");
      }
      if (existing.botId !== input.botId) {
        throw new Error("E_PLAYBOOK_BOT_MISMATCH");
      }
      if (existing.revision !== input.revision) {
        throw new Error("E_PLAYBOOK_REVISION_MISMATCH");
      }
      if (existing.lastDryRunStatus !== "passed" || existing.dryRunRevision !== existing.revision) {
        throw new Error("E_PLAYBOOK_DRY_RUN_REQUIRED");
      }

      const res = this.db
        .prepare(
          `UPDATE bot_playbooks
           SET status = 'owner_approved',
               approval_id = ?,
               updated_at = ?
           WHERE playbook_id = ?
             AND bot_id = ?
             AND revision = ?
             AND last_dry_run_status = 'passed'
             AND dry_run_revision = revision`,
        )
        .run(input.approvalId, input.nowMs, input.playbookId, input.botId, input.revision);

      if (res.changes !== 1) {
        throw new Error("E_PLAYBOOK_APPROVAL_FAILED");
      }
      const updated = this.getPlaybook(input.playbookId);
      if (!updated) {
        throw new Error("E_PLAYBOOK_NOT_FOUND");
      }
      return updated;
    });
  }

  markSupervisedFirstRunCompleted(playbookId: string, nowMs: number): PlaybookRecord {
    return runInImmediateSavepoint(this.db, "pb_sup", () => {
      const existing = this.getPlaybook(playbookId);
      if (!existing) {
        throw new Error("E_PLAYBOOK_NOT_FOUND");
      }
      if (existing.status !== "owner_approved") {
        throw new Error("E_PLAYBOOK_NOT_OWNER_APPROVED");
      }
      this.db
        .prepare(
          `UPDATE bot_playbooks
           SET supervised_first_run_completed = 1, updated_at = ?
           WHERE playbook_id = ? AND status = 'owner_approved'`,
        )
        .run(nowMs, playbookId);
      const updated = this.getPlaybook(playbookId);
      if (!updated) {
        throw new Error("E_PLAYBOOK_NOT_FOUND");
      }
      return updated;
    });
  }

  getPlaybook(playbookId: string): PlaybookRecord | null {
    const row = this.db
      .prepare(
        `SELECT playbook_id, bot_id, name, revision, status, parameters_json, steps_json,
                playbook_sha256, last_dry_run_status, dry_run_revision, approval_id,
                supervised_first_run_completed, created_at, updated_at
         FROM bot_playbooks WHERE playbook_id = ?`,
      )
      .get(playbookId) as RawPlaybookRow | undefined;
    return row ? mapPlaybookRow(row) : null;
  }
}
