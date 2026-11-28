import type { DatabaseSync } from "node:sqlite";
import {
  P45_SKILL_LIMITS,
  type SkillManifestEntry,
  SkillManifestEntrySchema,
  type SkillOrigin,
} from "@codeden/contracts/bots";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";
import {
  canonicalJson,
  defaultP45SecretScanner,
  runInP45SavepointTx,
  type SecretScanPort,
} from "./scenario-ports";
import { stripHiddenUnicode } from "./skill-frontmatter";

export interface BotSkillCatalogRecord {
  readonly botId: string;
  readonly skillId: string;
  readonly gitCommit: string;
  readonly treeSha256: string;
  readonly name: string;
  readonly description: string;
  readonly triggers: readonly string[];
  readonly allowedTools: readonly string[];
  readonly version: string | null;
  readonly manifest: readonly SkillManifestEntry[];
  readonly instructionsBytes: number;
  readonly origin: SkillOrigin;
  readonly pinnedBy: "owner";
  readonly pinnedAt: number;
}

export interface BotSkillScriptApprovalRecord {
  readonly botId: string;
  readonly skillId: string;
  readonly relPath: string;
  readonly treeSha256: string;
  readonly scriptSha256: string;
  readonly approvalId: string;
  readonly approvedBy: "owner";
  readonly approvedAt: number;
}

export interface BotRunSkillActivationRecord {
  readonly runId: string;
  readonly botId: string;
  readonly seq: number;
  readonly skillId: string;
  readonly treeSha256: string;
  readonly instructionsBytes: number;
  readonly activatedAt: number;
}

export interface SkillPinRef {
  readonly gitCommit: string;
  readonly treeSha256: string;
  readonly pinnedBy: "owner";
  readonly pinnedAt: number;
}

export interface SkillPinConflict {
  readonly botId: string;
  readonly skillId: string;
  readonly reason: "pin_mismatch" | "missing_in_bot_skills" | "missing_in_catalog";
  readonly botSkillsPin: SkillPinRef | null;
  readonly catalogPin: SkillPinRef | null;
}

export class SkillPinConflictError extends Error {
  readonly code = "E_SKILL_PIN_CONFLICT" as const;
  readonly conflict: SkillPinConflict;

  constructor(conflict: SkillPinConflict, message: string) {
    super(message);
    this.name = "SkillPinConflictError";
    this.conflict = conflict;
  }
}

const P45_SKILL_CATALOG_TABLES = [
  "bot_skill_catalog",
  "bot_skill_script_approvals",
  "bot_run_skill_activations",
  "bot_run_skill_ref_reads",
] as const;

export function ensureP45SkillCatalogSchema(db: DatabaseSync): void {
  db.exec("PRAGMA foreign_keys = ON;");
  bootstrapBotSchemaIfMissing(db, P45_SKILL_CATALOG_TABLES, (database) => {
    database.exec(`
    CREATE TABLE IF NOT EXISTS bot_skill_catalog (
      bot_id TEXT NOT NULL CHECK (length(trim(bot_id)) > 0),
      skill_id TEXT NOT NULL CHECK (length(trim(skill_id)) > 0),
      git_commit TEXT NOT NULL CHECK (length(git_commit) = 40 AND git_commit NOT GLOB '*[^0-9a-f]*'),
      tree_sha256 TEXT NOT NULL CHECK (length(tree_sha256) = 64 AND tree_sha256 NOT GLOB '*[^0-9a-f]*'),
      name TEXT NOT NULL CHECK (length(CAST(name AS BLOB)) BETWEEN 1 AND 64),
      description TEXT NOT NULL CHECK (length(CAST(description AS BLOB)) BETWEEN 1 AND 240),
      triggers_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(triggers_json)),
      allowed_tools_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(allowed_tools_json)),
      version TEXT,
      manifest_json TEXT NOT NULL CHECK (json_valid(manifest_json)),
      instructions_bytes INTEGER NOT NULL CHECK (instructions_bytes BETWEEN 1 AND 32768),
      origin TEXT NOT NULL CHECK (origin IN ('owner','imported','plugin')),
      pinned_by TEXT NOT NULL CHECK (pinned_by = 'owner'),
      pinned_at INTEGER NOT NULL CHECK (pinned_at >= 0),
      PRIMARY KEY (bot_id, skill_id)
    );

    CREATE TABLE IF NOT EXISTS bot_skill_script_approvals (
      bot_id TEXT NOT NULL,
      skill_id TEXT NOT NULL,
      rel_path TEXT NOT NULL CHECK (substr(rel_path, 1, 8) = 'scripts/'),
      tree_sha256 TEXT NOT NULL CHECK (length(tree_sha256) = 64 AND tree_sha256 NOT GLOB '*[^0-9a-f]*'),
      script_sha256 TEXT NOT NULL CHECK (length(script_sha256) = 64 AND script_sha256 NOT GLOB '*[^0-9a-f]*'),
      approval_id TEXT NOT NULL CHECK (length(trim(approval_id)) > 0),
      approved_by TEXT NOT NULL CHECK (approved_by = 'owner'),
      approved_at INTEGER NOT NULL CHECK (approved_at >= 0),
      PRIMARY KEY (bot_id, skill_id, rel_path),
      FOREIGN KEY (bot_id, skill_id) REFERENCES bot_skill_catalog(bot_id, skill_id)
    );

    CREATE TABLE IF NOT EXISTS bot_run_skill_activations (
      run_id TEXT NOT NULL CHECK (length(trim(run_id)) > 0),
      bot_id TEXT NOT NULL CHECK (length(trim(bot_id)) > 0),
      seq INTEGER NOT NULL CHECK (seq >= 1),
      skill_id TEXT NOT NULL CHECK (length(trim(skill_id)) > 0),
      tree_sha256 TEXT NOT NULL CHECK (length(tree_sha256) = 64 AND tree_sha256 NOT GLOB '*[^0-9a-f]*'),
      instructions_bytes INTEGER NOT NULL CHECK (instructions_bytes BETWEEN 1 AND 32768),
      activated_at INTEGER NOT NULL CHECK (activated_at >= 0),
      PRIMARY KEY (run_id, bot_id, seq),
      UNIQUE (run_id, bot_id, skill_id)
    );

    CREATE TABLE IF NOT EXISTS bot_run_skill_ref_reads (
      run_id TEXT NOT NULL CHECK (length(trim(run_id)) > 0),
      bot_id TEXT NOT NULL CHECK (length(trim(bot_id)) > 0),
      seq INTEGER NOT NULL CHECK (seq >= 1),
      skill_id TEXT NOT NULL CHECK (length(trim(skill_id)) > 0),
      rel_path TEXT NOT NULL CHECK (substr(rel_path, 1, 11) = 'references/'),
      sha256 TEXT NOT NULL CHECK (length(sha256) = 64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
      read_at INTEGER NOT NULL CHECK (read_at >= 0),
      PRIMARY KEY (run_id, bot_id, seq)
    );
  `);
  });
}

interface RawBotSkillRow {
  readonly bot_id: string;
  readonly skill_id: string;
  readonly git_commit: string;
  readonly tree_sha256: string;
  readonly pinned_by: "owner";
  readonly pinned_at: number;
}

interface RawCatalogRow {
  readonly bot_id: string;
  readonly skill_id: string;
  readonly git_commit: string;
  readonly tree_sha256: string;
  readonly name: string;
  readonly description: string;
  readonly triggers_json: string;
  readonly allowed_tools_json: string;
  readonly version: string | null;
  readonly manifest_json: string;
  readonly instructions_bytes: number;
  readonly origin: SkillOrigin;
  readonly pinned_by: "owner";
  readonly pinned_at: number;
}

interface RawScriptApprovalRow {
  readonly bot_id: string;
  readonly skill_id: string;
  readonly rel_path: string;
  readonly tree_sha256: string;
  readonly script_sha256: string;
  readonly approval_id: string;
  readonly approved_by: "owner";
  readonly approved_at: number;
}

interface RawActivationRow {
  readonly run_id: string;
  readonly bot_id: string;
  readonly seq: number;
  readonly skill_id: string;
  readonly tree_sha256: string;
  readonly instructions_bytes: number;
  readonly activated_at: number;
}

function toPinRef(row: {
  readonly git_commit: string;
  readonly tree_sha256: string;
  readonly pinned_by: "owner";
  readonly pinned_at: number;
}): SkillPinRef {
  return Object.freeze({
    gitCommit: row.git_commit,
    treeSha256: row.tree_sha256,
    pinnedBy: row.pinned_by,
    pinnedAt: row.pinned_at,
  });
}

function detectPinConflict(
  botId: string,
  skillId: string,
  botSkillRow: RawBotSkillRow | undefined,
  catalogRow: RawCatalogRow | undefined,
): SkillPinConflict | null {
  if (!botSkillRow && !catalogRow) {
    return null;
  }
  if (botSkillRow && !catalogRow) {
    return {
      botId,
      skillId,
      reason: "missing_in_catalog",
      botSkillsPin: toPinRef(botSkillRow),
      catalogPin: null,
    };
  }
  if (!botSkillRow && catalogRow) {
    return {
      botId,
      skillId,
      reason: "missing_in_bot_skills",
      botSkillsPin: null,
      catalogPin: toPinRef(catalogRow),
    };
  }
  if (
    botSkillRow &&
    catalogRow &&
    (botSkillRow.git_commit !== catalogRow.git_commit ||
      botSkillRow.tree_sha256 !== catalogRow.tree_sha256)
  ) {
    return {
      botId,
      skillId,
      reason: "pin_mismatch",
      botSkillsPin: toPinRef(botSkillRow),
      catalogPin: toPinRef(catalogRow),
    };
  }
  return null;
}

function mapCatalogRow(
  row: RawCatalogRow,
  authoritativePin?: RawBotSkillRow,
): BotSkillCatalogRecord {
  const rawManifest = JSON.parse(row.manifest_json) as unknown[];
  const manifest = rawManifest.map((entry) => SkillManifestEntrySchema.parse(entry));
  return Object.freeze({
    botId: row.bot_id,
    skillId: row.skill_id,
    gitCommit: authoritativePin ? authoritativePin.git_commit : row.git_commit,
    treeSha256: authoritativePin ? authoritativePin.tree_sha256 : row.tree_sha256,
    name: row.name,
    description: row.description,
    triggers: Object.freeze(JSON.parse(row.triggers_json) as string[]),
    allowedTools: Object.freeze(JSON.parse(row.allowed_tools_json) as string[]),
    version: row.version,
    manifest: Object.freeze(manifest),
    instructionsBytes: row.instructions_bytes,
    origin: row.origin,
    pinnedBy: authoritativePin ? authoritativePin.pinned_by : row.pinned_by,
    pinnedAt: authoritativePin ? authoritativePin.pinned_at : row.pinned_at,
  });
}

function mapScriptApprovalRow(row: RawScriptApprovalRow): BotSkillScriptApprovalRecord {
  return Object.freeze({
    botId: row.bot_id,
    skillId: row.skill_id,
    relPath: row.rel_path,
    treeSha256: row.tree_sha256,
    scriptSha256: row.script_sha256,
    approvalId: row.approval_id,
    approvedBy: row.approved_by,
    approvedAt: row.approved_at,
  });
}

function mapActivationRow(row: RawActivationRow): BotRunSkillActivationRecord {
  return Object.freeze({
    runId: row.run_id,
    botId: row.bot_id,
    seq: row.seq,
    skillId: row.skill_id,
    treeSha256: row.tree_sha256,
    instructionsBytes: row.instructions_bytes,
    activatedAt: row.activated_at,
  });
}

export class SkillCatalogStore {
  private readonly db: DatabaseSync;
  private readonly secretScanner: SecretScanPort;

  constructor(
    db: DatabaseSync,
    opts: { readonly skipSchemaInit?: boolean; readonly secretScanner?: SecretScanPort } = {},
  ) {
    this.db = db;
    this.secretScanner = opts.secretScanner ?? defaultP45SecretScanner;
    this.db.exec("PRAGMA foreign_keys = ON;");
    if (!opts.skipSchemaInit) {
      ensureP45SkillCatalogSchema(this.db);
    }
  }

  private hasBotSkillsTable(): boolean {
    return Boolean(
      this.db
        .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'bot_skills'")
        .get(),
    );
  }

  private readBotSkillRow(botId: string, skillId: string): RawBotSkillRow | undefined {
    return this.db
      .prepare("SELECT * FROM bot_skills WHERE bot_id = ? AND skill_id = ?")
      .get(botId, skillId) as RawBotSkillRow | undefined;
  }

  private readCatalogRow(botId: string, skillId: string): RawCatalogRow | undefined {
    return this.db
      .prepare("SELECT * FROM bot_skill_catalog WHERE bot_id = ? AND skill_id = ?")
      .get(botId, skillId) as RawCatalogRow | undefined;
  }

  listPinConflicts(botId: string): readonly SkillPinConflict[] {
    if (!this.hasBotSkillsTable()) {
      return Object.freeze([]);
    }
    const botSkillRows = this.db
      .prepare("SELECT * FROM bot_skills WHERE bot_id = ? ORDER BY skill_id ASC")
      .all(botId) as unknown as RawBotSkillRow[];
    const catalogRows = this.db
      .prepare("SELECT * FROM bot_skill_catalog WHERE bot_id = ? ORDER BY skill_id ASC")
      .all(botId) as unknown as RawCatalogRow[];

    const botSkillById = new Map(botSkillRows.map((row) => [row.skill_id, row]));
    const catalogById = new Map(catalogRows.map((row) => [row.skill_id, row]));
    const allSkillIds = [...new Set([...botSkillById.keys(), ...catalogById.keys()])].sort();

    const conflicts: SkillPinConflict[] = [];
    for (const skillId of allSkillIds) {
      const conflict = detectPinConflict(
        botId,
        skillId,
        botSkillById.get(skillId),
        catalogById.get(skillId),
      );
      if (conflict) {
        conflicts.push(conflict);
      }
    }
    return Object.freeze(conflicts);
  }

  pinSkillMetadata(input: {
    readonly botId: string;
    readonly skillId: string;
    readonly gitCommit: string;
    readonly treeSha256: string;
    readonly name: string;
    readonly description: string;
    readonly triggers?: readonly string[];
    readonly allowedTools?: readonly string[];
    readonly version?: string;
    readonly manifest: readonly SkillManifestEntry[];
    readonly instructionsBytes: number;
    readonly origin: SkillOrigin;
    readonly pinnedAt: number;
  }): BotSkillCatalogRecord {
    const cleanName = stripHiddenUnicode(input.name)
      .cleaned.replace(/[\r\n\t]+/g, " ")
      .trim();
    const cleanDesc = stripHiddenUnicode(input.description)
      .cleaned.replace(/[\r\n\t]+/g, " ")
      .trim();
    const cleanTriggers = (input.triggers ?? []).map((t) =>
      stripHiddenUnicode(t)
        .cleaned.replace(/[\r\n\t]+/g, " ")
        .trim(),
    );
    const metaCheck = this.secretScanner.scan(
      `${cleanName}\n${cleanDesc}\n${cleanTriggers.join(" ")}`,
    );
    if (!metaCheck.clean) {
      throw new Error(`Skill metadata for '${input.skillId}' contains secret material`);
    }

    return runInP45SavepointTx(this.db, () => {
      const hasBotSkills = this.hasBotSkillsTable();
      const existingBotSkill = hasBotSkills
        ? this.readBotSkillRow(input.botId, input.skillId)
        : undefined;
      const existingCatalog = this.readCatalogRow(input.botId, input.skillId);

      if (hasBotSkills) {
        if (
          existingBotSkill &&
          existingCatalog &&
          (existingBotSkill.git_commit !== existingCatalog.git_commit ||
            existingBotSkill.tree_sha256 !== existingCatalog.tree_sha256)
        ) {
          throw new SkillPinConflictError(
            {
              botId: input.botId,
              skillId: input.skillId,
              reason: "pin_mismatch",
              botSkillsPin: toPinRef(existingBotSkill),
              catalogPin: toPinRef(existingCatalog),
            },
            `Conflicting pins between bot_skills and bot_skill_catalog for (${input.botId}, ${input.skillId})`,
          );
        }
        if (
          existingBotSkill &&
          !existingCatalog &&
          (existingBotSkill.git_commit !== input.gitCommit ||
            existingBotSkill.tree_sha256 !== input.treeSha256)
        ) {
          throw new SkillPinConflictError(
            {
              botId: input.botId,
              skillId: input.skillId,
              reason: "pin_mismatch",
              botSkillsPin: toPinRef(existingBotSkill),
              catalogPin: null,
            },
            `Authoritative pin in bot_skills for (${input.botId}, ${input.skillId}) conflicts with requested pin`,
          );
        }
        if (!existingBotSkill && existingCatalog) {
          throw new SkillPinConflictError(
            {
              botId: input.botId,
              skillId: input.skillId,
              reason: "missing_in_bot_skills",
              botSkillsPin: null,
              catalogPin: toPinRef(existingCatalog),
            },
            `Catalog entry exists without authoritative pin in bot_skills for (${input.botId}, ${input.skillId})`,
          );
        }
      }

      if (!existingCatalog && !existingBotSkill) {
        const countRow = this.db
          .prepare("SELECT COUNT(*) AS cnt FROM bot_skill_catalog WHERE bot_id = ?")
          .get(input.botId) as { readonly cnt: number };
        if (countRow.cnt >= P45_SKILL_LIMITS.maxCatalogSkillsPerBot) {
          throw new Error(
            `Bot '${input.botId}' reached max pinned skills limit (${P45_SKILL_LIMITS.maxCatalogSkillsPerBot})`,
          );
        }
      }

      const authoritativePinnedAt =
        existingBotSkill &&
        existingBotSkill.git_commit === input.gitCommit &&
        existingBotSkill.tree_sha256 === input.treeSha256
          ? existingBotSkill.pinned_at
          : input.pinnedAt;

      if (
        hasBotSkills &&
        (!existingBotSkill ||
          existingBotSkill.git_commit !== input.gitCommit ||
          existingBotSkill.tree_sha256 !== input.treeSha256)
      ) {
        this.db
          .prepare(
            `INSERT INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at)
             VALUES (?, ?, ?, ?, 'owner', ?)
             ON CONFLICT(bot_id, skill_id) DO UPDATE SET
               git_commit = excluded.git_commit,
               tree_sha256 = excluded.tree_sha256,
               pinned_by = 'owner',
               pinned_at = excluded.pinned_at`,
          )
          .run(
            input.botId,
            input.skillId,
            input.gitCommit,
            input.treeSha256,
            authoritativePinnedAt,
          );
      }

      this.db
        .prepare(
          `INSERT INTO bot_skill_catalog (
            bot_id, skill_id, git_commit, tree_sha256, name, description,
            triggers_json, allowed_tools_json, version, manifest_json,
            instructions_bytes, origin, pinned_by, pinned_at
          ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'owner', ?)
          ON CONFLICT(bot_id, skill_id) DO UPDATE SET
            git_commit = excluded.git_commit,
            tree_sha256 = excluded.tree_sha256,
            name = excluded.name,
            description = excluded.description,
            triggers_json = excluded.triggers_json,
            allowed_tools_json = excluded.allowed_tools_json,
            version = excluded.version,
            manifest_json = excluded.manifest_json,
            instructions_bytes = excluded.instructions_bytes,
            origin = excluded.origin,
            pinned_by = 'owner',
            pinned_at = excluded.pinned_at`,
        )
        .run(
          input.botId,
          input.skillId,
          input.gitCommit,
          input.treeSha256,
          cleanName,
          cleanDesc,
          canonicalJson(cleanTriggers),
          canonicalJson(input.allowedTools ?? []),
          input.version ?? null,
          canonicalJson(input.manifest),
          input.instructionsBytes,
          input.origin,
          authoritativePinnedAt,
        );

      if (existingCatalog && existingCatalog.tree_sha256 !== input.treeSha256) {
        this.db
          .prepare("DELETE FROM bot_skill_script_approvals WHERE bot_id = ? AND skill_id = ?")
          .run(input.botId, input.skillId);
      }

      const stored = this.getSkill(input.botId, input.skillId);
      if (!stored) throw new Error("Failed to reload pinned skill catalog entry");
      return stored;
    });
  }

  getSkill(botId: string, skillId: string): BotSkillCatalogRecord | null {
    const catalogRow = this.readCatalogRow(botId, skillId);
    if (!this.hasBotSkillsTable()) {
      return catalogRow ? mapCatalogRow(catalogRow) : null;
    }
    const botSkillRow = this.readBotSkillRow(botId, skillId);
    const conflict = detectPinConflict(botId, skillId, botSkillRow, catalogRow);
    if (conflict) {
      throw new SkillPinConflictError(
        conflict,
        `Skill pin conflict (${conflict.reason}) for (${botId}, ${skillId}) between bot_skills and bot_skill_catalog`,
      );
    }
    if (!catalogRow || !botSkillRow) {
      return null;
    }
    return mapCatalogRow(catalogRow, botSkillRow);
  }

  listSkillsForBot(botId: string): readonly BotSkillCatalogRecord[] {
    const catalogRows = this.db
      .prepare("SELECT * FROM bot_skill_catalog WHERE bot_id = ? ORDER BY skill_id ASC")
      .all(botId) as unknown as RawCatalogRow[];
    if (!this.hasBotSkillsTable()) {
      return Object.freeze(catalogRows.map((row) => mapCatalogRow(row)));
    }
    const botSkillRows = this.db
      .prepare("SELECT * FROM bot_skills WHERE bot_id = ? ORDER BY skill_id ASC")
      .all(botId) as unknown as RawBotSkillRow[];
    const botSkillById = new Map(botSkillRows.map((row) => [row.skill_id, row]));
    const catalogById = new Map(catalogRows.map((row) => [row.skill_id, row]));
    const allSkillIds = [...new Set([...botSkillById.keys(), ...catalogById.keys()])].sort();

    const records: BotSkillCatalogRecord[] = [];
    for (const skillId of allSkillIds) {
      const botSkillRow = botSkillById.get(skillId);
      const catalogRow = catalogById.get(skillId);
      const conflict = detectPinConflict(botId, skillId, botSkillRow, catalogRow);
      if (conflict) {
        throw new SkillPinConflictError(
          conflict,
          `Skill pin conflict (${conflict.reason}) for (${botId}, ${skillId}) between bot_skills and bot_skill_catalog`,
        );
      }
      if (catalogRow && botSkillRow) {
        records.push(mapCatalogRow(catalogRow, botSkillRow));
      }
    }
    return Object.freeze(records);
  }

  private assertAuthoritativeTreePinIfPresent(
    botId: string,
    skillId: string,
    treeSha256: string,
  ): void {
    if (!this.hasBotSkillsTable()) {
      return;
    }
    const existing = this.getSkill(botId, skillId);
    if (existing && existing.treeSha256 !== treeSha256) {
      throw new SkillPinConflictError(
        {
          botId,
          skillId,
          reason: "pin_mismatch",
          botSkillsPin: {
            gitCommit: existing.gitCommit,
            treeSha256: existing.treeSha256,
            pinnedBy: existing.pinnedBy,
            pinnedAt: existing.pinnedAt,
          },
          catalogPin: null,
        },
        `treeSha256 mismatch against authoritative bot_skills pin for (${botId}, ${skillId})`,
      );
    }
  }

  recordScriptApproval(input: {
    readonly botId: string;
    readonly skillId: string;
    readonly relPath: string;
    readonly treeSha256: string;
    readonly scriptSha256: string;
    readonly approvalId: string;
    readonly approvedAt: number;
  }): BotSkillScriptApprovalRecord {
    return runInP45SavepointTx(this.db, () => {
      this.assertAuthoritativeTreePinIfPresent(input.botId, input.skillId, input.treeSha256);
      this.db
        .prepare(
          `INSERT INTO bot_skill_script_approvals (
            bot_id, skill_id, rel_path, tree_sha256, script_sha256, approval_id, approved_by, approved_at
          ) VALUES (?, ?, ?, ?, ?, ?, 'owner', ?)
          ON CONFLICT(bot_id, skill_id, rel_path) DO UPDATE SET
            tree_sha256 = excluded.tree_sha256,
            script_sha256 = excluded.script_sha256,
            approval_id = excluded.approval_id,
            approved_by = 'owner',
            approved_at = excluded.approved_at`,
        )
        .run(
          input.botId,
          input.skillId,
          input.relPath,
          input.treeSha256,
          input.scriptSha256,
          input.approvalId,
          input.approvedAt,
        );
      const row = this.getScriptApproval(input.botId, input.skillId, input.relPath);
      if (!row) throw new Error("Failed to reload script approval");
      return row;
    });
  }

  getScriptApproval(
    botId: string,
    skillId: string,
    relPath: string,
  ): BotSkillScriptApprovalRecord | null {
    const row = this.db
      .prepare(
        "SELECT * FROM bot_skill_script_approvals WHERE bot_id = ? AND skill_id = ? AND rel_path = ?",
      )
      .get(botId, skillId, relPath) as RawScriptApprovalRow | undefined;
    return row ? mapScriptApprovalRow(row) : null;
  }

  listScriptApprovalsForSkill(
    botId: string,
    skillId: string,
  ): readonly BotSkillScriptApprovalRecord[] {
    const rows = this.db
      .prepare(
        "SELECT * FROM bot_skill_script_approvals WHERE bot_id = ? AND skill_id = ? ORDER BY rel_path ASC",
      )
      .all(botId, skillId) as unknown as RawScriptApprovalRow[];
    return Object.freeze(rows.map(mapScriptApprovalRow));
  }

  listActivations(runId: string, botId: string): readonly BotRunSkillActivationRecord[] {
    const rows = this.db
      .prepare(
        "SELECT * FROM bot_run_skill_activations WHERE run_id = ? AND bot_id = ? ORDER BY seq ASC",
      )
      .all(runId, botId) as unknown as RawActivationRow[];
    return Object.freeze(rows.map(mapActivationRow));
  }

  getActivation(runId: string, botId: string, skillId: string): BotRunSkillActivationRecord | null {
    const row = this.db
      .prepare(
        "SELECT * FROM bot_run_skill_activations WHERE run_id = ? AND bot_id = ? AND skill_id = ?",
      )
      .get(runId, botId, skillId) as RawActivationRow | undefined;
    return row ? mapActivationRow(row) : null;
  }

  appendActivation(input: {
    readonly runId: string;
    readonly botId: string;
    readonly skillId: string;
    readonly treeSha256: string;
    readonly instructionsBytes: number;
    readonly activatedAt: number;
  }): BotRunSkillActivationRecord {
    return runInP45SavepointTx(this.db, () => {
      this.assertAuthoritativeTreePinIfPresent(input.botId, input.skillId, input.treeSha256);
      const existing = this.getActivation(input.runId, input.botId, input.skillId);
      if (existing) return existing;
      const maxRow = this.db
        .prepare(
          "SELECT MAX(seq) AS max_seq FROM bot_run_skill_activations WHERE run_id = ? AND bot_id = ?",
        )
        .get(input.runId, input.botId) as { readonly max_seq: number | null } | undefined;
      const seq = (maxRow?.max_seq ?? 0) + 1;
      this.db
        .prepare(
          `INSERT INTO bot_run_skill_activations (
            run_id, bot_id, seq, skill_id, tree_sha256, instructions_bytes, activated_at
          ) VALUES (?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          input.runId,
          input.botId,
          seq,
          input.skillId,
          input.treeSha256,
          input.instructionsBytes,
          input.activatedAt,
        );
      const created = this.getActivation(input.runId, input.botId, input.skillId);
      if (!created) throw new Error("Failed to reload skill activation");
      return created;
    });
  }

  countReferenceReads(runId: string, botId: string): number {
    const row = this.db
      .prepare(
        "SELECT COUNT(*) AS cnt FROM bot_run_skill_ref_reads WHERE run_id = ? AND bot_id = ?",
      )
      .get(runId, botId) as { readonly cnt: number };
    return row.cnt;
  }

  recordReferenceRead(input: {
    readonly runId: string;
    readonly botId: string;
    readonly skillId: string;
    readonly relPath: string;
    readonly sha256: string;
    readonly readAt: number;
  }): number {
    return runInP45SavepointTx(this.db, () => {
      const maxRow = this.db
        .prepare(
          "SELECT MAX(seq) AS max_seq FROM bot_run_skill_ref_reads WHERE run_id = ? AND bot_id = ?",
        )
        .get(input.runId, input.botId) as { readonly max_seq: number | null } | undefined;
      const seq = (maxRow?.max_seq ?? 0) + 1;
      this.db
        .prepare(
          `INSERT INTO bot_run_skill_ref_reads (run_id, bot_id, seq, skill_id, rel_path, sha256, read_at)
           VALUES (?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          input.runId,
          input.botId,
          seq,
          input.skillId,
          input.relPath,
          input.sha256,
          input.readAt,
        );
      return seq;
    });
  }
}
