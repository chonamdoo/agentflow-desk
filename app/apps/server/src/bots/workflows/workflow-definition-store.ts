import type { DatabaseSync } from "node:sqlite";
import {
  type WorkflowDefinition,
  type WorkflowDefinitionRecord,
  WorkflowDefinitionSchema,
  type WorkflowTrigger,
  WorkflowTriggerSchema,
} from "@codeden/contracts/bots";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";
import { runInImmediateSavepoint } from "../watches/occurrence-outbox.js";
import { computeWorkflowDefinitionSha256 } from "./workflow-runner.js";

const WORKFLOW_DEFINITION_TABLES = ["workflow_definitions"] as const;

function ensureWorkflowDefinitionSchema(db: DatabaseSync): void {
  bootstrapBotSchemaIfMissing(db, WORKFLOW_DEFINITION_TABLES, (database) => {
    database.exec(`
      CREATE TABLE IF NOT EXISTS workflow_definitions (
        workflow_id TEXT PRIMARY KEY CHECK (length(trim(workflow_id)) > 0),
        bot_id TEXT NOT NULL CHECK (length(trim(bot_id)) > 0),
        version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
        definition_sha256 TEXT NOT NULL CHECK (length(definition_sha256) = 64 AND definition_sha256 NOT GLOB '*[^0-9a-f]*'),
        name TEXT NOT NULL CHECK (length(trim(name)) > 0),
        description TEXT NOT NULL DEFAULT '',
        enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
        trigger_json TEXT NOT NULL CHECK (json_valid(trigger_json)),
        skill_ids_json TEXT NOT NULL CHECK (json_valid(skill_ids_json)),
        definition_json TEXT NOT NULL CHECK (json_valid(definition_json)),
        created_at INTEGER NOT NULL CHECK (created_at >= 0),
        updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
      );
      CREATE INDEX IF NOT EXISTS idx_workflow_definitions_bot_updated
        ON workflow_definitions(bot_id, updated_at DESC);
    `);
  });
}

interface RawWorkflowDefinitionRow {
  readonly workflow_id: string;
  readonly bot_id: string;
  readonly version: number;
  readonly definition_sha256: string;
  readonly name: string;
  readonly description: string;
  readonly enabled: number;
  readonly trigger_json: string;
  readonly skill_ids_json: string;
  readonly definition_json: string;
  readonly created_at: number;
  readonly updated_at: number;
}

function mapDefinitionRow(row: RawWorkflowDefinitionRow): WorkflowDefinitionRecord {
  const parsedDef = WorkflowDefinitionSchema.parse(JSON.parse(row.definition_json));
  const parsedTrigger = WorkflowTriggerSchema.parse(JSON.parse(row.trigger_json));
  const rawSkills = JSON.parse(row.skill_ids_json) as unknown;
  const skillIds = Array.isArray(rawSkills)
    ? rawSkills.filter((s): s is string => typeof s === "string" && s.trim().length > 0)
    : [];
  return {
    workflowId: row.workflow_id,
    botId: row.bot_id,
    version: Number(row.version),
    definitionSha256: row.definition_sha256,
    name: row.name,
    description: row.description,
    enabled: Number(row.enabled) === 1,
    trigger: parsedTrigger,
    skillIds,
    definition: parsedDef,
    createdAt: Number(row.created_at),
    updatedAt: Number(row.updated_at),
  };
}

export class WorkflowDefinitionStore {
  readonly db: DatabaseSync;

  constructor(db: DatabaseSync) {
    this.db = db;
    ensureWorkflowDefinitionSchema(db);
  }

  list(botId?: string): WorkflowDefinitionRecord[] {
    const rows = (botId
      ? this.db
          .prepare(
            `SELECT workflow_id, bot_id, version, definition_sha256, name, description,
                      enabled, trigger_json, skill_ids_json, definition_json, created_at, updated_at
                 FROM workflow_definitions
                WHERE bot_id = ?
                ORDER BY updated_at DESC, workflow_id ASC`,
          )
          .all(botId)
      : this.db
          .prepare(
            `SELECT workflow_id, bot_id, version, definition_sha256, name, description,
                      enabled, trigger_json, skill_ids_json, definition_json, created_at, updated_at
                 FROM workflow_definitions
                ORDER BY updated_at DESC, workflow_id ASC`,
          )
          .all()) as unknown as RawWorkflowDefinitionRow[];
    return rows.map(mapDefinitionRow);
  }

  get(workflowId: string): WorkflowDefinitionRecord | null {
    const row = this.db
      .prepare(
        `SELECT workflow_id, bot_id, version, definition_sha256, name, description,
                enabled, trigger_json, skill_ids_json, definition_json, created_at, updated_at
           FROM workflow_definitions
          WHERE workflow_id = ?`,
      )
      .get(workflowId) as unknown as RawWorkflowDefinitionRow | undefined;
    return row ? mapDefinitionRow(row) : null;
  }

  create(input: {
    readonly definition: WorkflowDefinition;
    readonly name?: string;
    readonly description?: string;
    readonly enabled?: boolean;
    readonly trigger?: WorkflowTrigger;
    readonly skillIds?: readonly string[];
    readonly nowMs: number;
  }): WorkflowDefinitionRecord {
    const validated = WorkflowDefinitionSchema.parse(input.definition);
    const sha256 = computeWorkflowDefinitionSha256(validated);
    const name = (input.name ?? validated.name ?? validated.workflowId).trim();
    const description = (input.description ?? validated.description ?? "").trim();
    const enabled = input.enabled ?? validated.enabled ?? false;
    const trigger: WorkflowTrigger = WorkflowTriggerSchema.parse(
      input.trigger ?? validated.trigger ?? { type: "manual" },
    );
    const skillIds = [...(input.skillIds ?? validated.skillIds ?? [])];

    return runInImmediateSavepoint(this.db, "wf_def_create", () => {
      this.db
        .prepare(
          `INSERT INTO workflow_definitions (
             workflow_id, bot_id, version, definition_sha256, name, description,
             enabled, trigger_json, skill_ids_json, definition_json, created_at, updated_at
           ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          validated.workflowId,
          validated.botId,
          validated.version,
          sha256,
          name,
          description,
          enabled ? 1 : 0,
          JSON.stringify(trigger),
          JSON.stringify(skillIds),
          JSON.stringify(validated),
          input.nowMs,
          input.nowMs,
        );
      const created = this.get(validated.workflowId);
      if (!created) throw new Error("E_WORKFLOW_DEFINITION_NOT_FOUND");
      return created;
    });
  }

  upsertRunDefinition(definition: WorkflowDefinition, nowMs: number): WorkflowDefinitionRecord {
    const validated = WorkflowDefinitionSchema.parse(definition);
    const sha256 = computeWorkflowDefinitionSha256(validated);
    const existing = this.get(validated.workflowId);
    if (existing && existing.definitionSha256 === sha256) {
      return existing;
    }
    const name = (validated.name ?? existing?.name ?? validated.workflowId).trim();
    const description = (validated.description ?? existing?.description ?? "").trim();
    const enabled = validated.enabled ?? existing?.enabled ?? false;
    const trigger: WorkflowTrigger = WorkflowTriggerSchema.parse(
      validated.trigger ?? existing?.trigger ?? { type: "manual" },
    );
    const skillIds = [...(validated.skillIds ?? existing?.skillIds ?? [])];

    return runInImmediateSavepoint(this.db, "wf_def_upsert", () => {
      this.db
        .prepare(
          `INSERT INTO workflow_definitions (
             workflow_id, bot_id, version, definition_sha256, name, description,
             enabled, trigger_json, skill_ids_json, definition_json, created_at, updated_at
           ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT(workflow_id) DO UPDATE SET
             bot_id = excluded.bot_id,
             version = excluded.version,
             definition_sha256 = excluded.definition_sha256,
             name = excluded.name,
             description = excluded.description,
             trigger_json = excluded.trigger_json,
             skill_ids_json = excluded.skill_ids_json,
             definition_json = excluded.definition_json,
             updated_at = excluded.updated_at`,
        )
        .run(
          validated.workflowId,
          validated.botId,
          validated.version,
          sha256,
          name,
          description,
          enabled ? 1 : 0,
          JSON.stringify(trigger),
          JSON.stringify(skillIds),
          JSON.stringify(validated),
          existing?.createdAt ?? nowMs,
          nowMs,
        );
      const saved = this.get(validated.workflowId);
      if (!saved) throw new Error("E_WORKFLOW_DEFINITION_NOT_FOUND");
      return saved;
    });
  }

  update(
    workflowId: string,
    patch: {
      readonly name?: string;
      readonly description?: string;
      readonly enabled?: boolean;
      readonly trigger?: WorkflowTrigger;
      readonly skillIds?: readonly string[];
      readonly steps?: WorkflowDefinition["steps"];
      readonly nowMs: number;
    },
  ): WorkflowDefinitionRecord | null {
    const existing = this.get(workflowId);
    if (!existing) return null;

    const nextName = patch.name !== undefined ? patch.name.trim() : existing.name;
    const nextDescription =
      patch.description !== undefined ? patch.description.trim() : existing.description;
    const nextEnabled = patch.enabled !== undefined ? patch.enabled : existing.enabled;
    const nextTrigger = patch.trigger
      ? WorkflowTriggerSchema.parse(patch.trigger)
      : existing.trigger;
    const nextSkillIds = patch.skillIds !== undefined ? [...patch.skillIds] : existing.skillIds;
    const structuralChange =
      patch.steps !== undefined || patch.trigger !== undefined || patch.skillIds !== undefined;
    const nextVersion = structuralChange ? existing.version + 1 : existing.version;

    const nextDef = WorkflowDefinitionSchema.parse({
      ...existing.definition,
      version: nextVersion,
      ...(existing.definition.name !== undefined || patch.name !== undefined
        ? { name: nextName }
        : {}),
      ...(existing.definition.description !== undefined || patch.description !== undefined
        ? { description: nextDescription }
        : {}),
      ...(existing.definition.enabled !== undefined || patch.enabled !== undefined
        ? { enabled: nextEnabled }
        : {}),
      ...(existing.definition.trigger !== undefined || patch.trigger !== undefined
        ? { trigger: nextTrigger }
        : {}),
      ...(existing.definition.skillIds !== undefined || patch.skillIds !== undefined
        ? { skillIds: nextSkillIds }
        : {}),
      steps: patch.steps ?? existing.definition.steps,
    });
    const sha256 = computeWorkflowDefinitionSha256(nextDef);

    return runInImmediateSavepoint(this.db, "wf_def_update", () => {
      this.db
        .prepare(
          `UPDATE workflow_definitions
              SET version = ?,
                  definition_sha256 = ?,
                  name = ?,
                  description = ?,
                  enabled = ?,
                  trigger_json = ?,
                  skill_ids_json = ?,
                  definition_json = ?,
                  updated_at = ?
            WHERE workflow_id = ?`,
        )
        .run(
          nextVersion,
          sha256,
          nextName,
          nextDescription,
          nextEnabled ? 1 : 0,
          JSON.stringify(nextTrigger),
          JSON.stringify(nextSkillIds),
          JSON.stringify(nextDef),
          patch.nowMs,
          workflowId,
        );
      return this.get(workflowId);
    });
  }

  delete(workflowId: string): boolean {
    return runInImmediateSavepoint(this.db, "wf_def_delete", () => {
      const res = this.db
        .prepare("DELETE FROM workflow_definitions WHERE workflow_id = ?")
        .run(workflowId);
      return Number(res.changes) > 0;
    });
  }
}
