import type { DatabaseSync } from "node:sqlite";
import {
  type ImportFinding,
  type ImportFormat,
  type InstallLossReport,
  type ScenarioPackV1,
  ScenarioPackV1Schema,
} from "@codeden/contracts/bots";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";
import { canonicalJson, runInP45SavepointTx, sha256Hex } from "./scenario-ports";

export interface StoredScenarioPackRecord {
  readonly packSha256: string;
  readonly packId: string;
  readonly packVersion: number;
  readonly category: ScenarioPackV1["category"];
  readonly domain: ScenarioPackV1["domain"];
  readonly origin: "builtin" | "imported" | "owner_built";
  readonly pack: ScenarioPackV1;
  readonly createdAt: number;
}

export interface StoredInstallIntentRecord {
  readonly intentId: string;
  readonly ownerId: string;
  readonly format: ImportFormat;
  readonly importerVersion: number;
  readonly bundleSha256: string;
  readonly previewSha256: string;
  readonly packSha256: string | null;
  readonly pack: ScenarioPackV1 | null;
  readonly lossReport: InstallLossReport;
  readonly findings: readonly ImportFinding[];
  readonly hasBlockers: boolean;
  readonly state: "previewed" | "committed" | "rejected";
  readonly provisionedBotId: string | null;
  readonly approvalId: string | null;
  readonly expiresAt: number;
  readonly createdAt: number;
  readonly updatedAt: number;
}

const P45_SCENARIO_TABLES = ["p45_scenario_packs", "p45_install_intents"] as const;

export function ensureP45ScenarioSchema(db: DatabaseSync): void {
  db.exec("PRAGMA foreign_keys = ON;");
  bootstrapBotSchemaIfMissing(db, P45_SCENARIO_TABLES, (database) => {
    database.exec(`
    CREATE TABLE IF NOT EXISTS p45_scenario_packs (
      pack_sha256 TEXT PRIMARY KEY CHECK (length(pack_sha256) = 64 AND pack_sha256 NOT GLOB '*[^0-9a-f]*'),
      pack_id TEXT NOT NULL CHECK (length(pack_id) BETWEEN 3 AND 48),
      pack_version INTEGER NOT NULL CHECK (pack_version >= 1),
      category TEXT NOT NULL CHECK (category IN (
        'coding','content','research_watch','inbox_calendar_draft',
        'ops_incident','data_analysis','tool_builder','ops_doctor','custom'
      )),
      domain TEXT NOT NULL CHECK (domain IN (
        'research','browser_ops','studio','inbox','calendar',
        'finance','crm','hardware','custom'
      )),
      origin TEXT NOT NULL CHECK (origin IN ('builtin','imported','owner_built')),
      pack_json TEXT NOT NULL CHECK (json_valid(pack_json) AND length(CAST(pack_json AS BLOB)) <= 524288),
      created_at INTEGER NOT NULL CHECK (created_at >= 0)
    );

    CREATE UNIQUE INDEX IF NOT EXISTS idx_p45_scenario_packs_builtin_ver
      ON p45_scenario_packs (pack_id, pack_version)
      WHERE origin = 'builtin';

    CREATE TABLE IF NOT EXISTS p45_install_intents (
      intent_id TEXT PRIMARY KEY CHECK (length(trim(intent_id)) > 0),
      owner_id TEXT NOT NULL CHECK (length(trim(owner_id)) > 0),
      format TEXT NOT NULL CHECK (format IN (
        'native_recipe_v2','botmrr_markdown','grok_bot_prompt_json_v1',
        'agent_skill_dir','agent_plugin_manifest',
        'openbot_yaml_v1','bot_markdown_v1','bot_pack_zip_v1'
      )),
      importer_version INTEGER NOT NULL CHECK (importer_version >= 1),
      bundle_sha256 TEXT NOT NULL CHECK (length(bundle_sha256) = 64 AND bundle_sha256 NOT GLOB '*[^0-9a-f]*'),
      preview_sha256 TEXT NOT NULL CHECK (length(preview_sha256) = 64 AND preview_sha256 NOT GLOB '*[^0-9a-f]*'),
      pack_sha256 TEXT CHECK (pack_sha256 IS NULL OR (length(pack_sha256) = 64 AND pack_sha256 NOT GLOB '*[^0-9a-f]*')),
      pack_json TEXT CHECK (pack_json IS NULL OR json_valid(pack_json)),
      loss_report_json TEXT NOT NULL CHECK (json_valid(loss_report_json)),
      findings_json TEXT NOT NULL CHECK (json_valid(findings_json)),
      has_blockers INTEGER NOT NULL CHECK (has_blockers IN (0, 1)),
      state TEXT NOT NULL CHECK (state IN ('previewed','committed','rejected')),
      provisioned_bot_id TEXT,
      approval_id TEXT,
      expires_at INTEGER NOT NULL CHECK (expires_at >= created_at),
      created_at INTEGER NOT NULL CHECK (created_at >= 0),
      updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
      CHECK ((state = 'committed') = (provisioned_bot_id IS NOT NULL AND approval_id IS NOT NULL AND pack_sha256 IS NOT NULL)),
      CHECK (has_blockers = 0 OR state != 'committed'),
      UNIQUE (owner_id, bundle_sha256, preview_sha256)
    );
  `);
  });
}

interface RawPackRow {
  readonly pack_sha256: string;
  readonly pack_id: string;
  readonly pack_version: number;
  readonly category: ScenarioPackV1["category"];
  readonly domain: ScenarioPackV1["domain"];
  readonly origin: "builtin" | "imported" | "owner_built";
  readonly pack_json: string;
  readonly created_at: number;
}

interface RawIntentRow {
  readonly intent_id: string;
  readonly owner_id: string;
  readonly format: ImportFormat;
  readonly importer_version: number;
  readonly bundle_sha256: string;
  readonly preview_sha256: string;
  readonly pack_sha256: string | null;
  readonly pack_json: string | null;
  readonly loss_report_json: string;
  readonly findings_json: string;
  readonly has_blockers: number;
  readonly state: "previewed" | "committed" | "rejected";
  readonly provisioned_bot_id: string | null;
  readonly approval_id: string | null;
  readonly expires_at: number;
  readonly created_at: number;
  readonly updated_at: number;
}

function mapPackRow(row: RawPackRow): StoredScenarioPackRecord {
  return Object.freeze({
    packSha256: row.pack_sha256,
    packId: row.pack_id,
    packVersion: row.pack_version,
    category: row.category,
    domain: row.domain,
    origin: row.origin,
    pack: ScenarioPackV1Schema.parse(JSON.parse(row.pack_json)),
    createdAt: row.created_at,
  });
}

function mapIntentRow(row: RawIntentRow): StoredInstallIntentRecord {
  return Object.freeze({
    intentId: row.intent_id,
    ownerId: row.owner_id,
    format: row.format,
    importerVersion: row.importer_version,
    bundleSha256: row.bundle_sha256,
    previewSha256: row.preview_sha256,
    packSha256: row.pack_sha256,
    pack: row.pack_json ? ScenarioPackV1Schema.parse(JSON.parse(row.pack_json)) : null,
    lossReport: JSON.parse(row.loss_report_json) as InstallLossReport,
    findings: JSON.parse(row.findings_json) as ImportFinding[],
    hasBlockers: row.has_blockers === 1,
    state: row.state,
    provisionedBotId: row.provisioned_bot_id,
    approvalId: row.approval_id,
    expiresAt: row.expires_at,
    createdAt: row.created_at,
    updatedAt: row.updated_at,
  });
}

export function isProvisionedBotActive(db: DatabaseSync, botId: string | null): boolean {
  if (!botId) return false;
  const hasBotsTable = Boolean(
    db.prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'bots'").get(),
  );
  if (!hasBotsTable) return true;
  const row = db.prepare("SELECT state FROM bots WHERE bot_id = ?").get(botId) as
    | { readonly state: string }
    | undefined;
  return Boolean(row && row.state !== "archived");
}

export class ScenarioStore {
  private readonly db: DatabaseSync;

  constructor(db: DatabaseSync, opts: { readonly skipSchemaInit?: boolean } = {}) {
    this.db = db;
    this.db.exec("PRAGMA foreign_keys = ON;");
    if (!opts.skipSchemaInit) {
      ensureP45ScenarioSchema(this.db);
    }
  }

  upsertPack(
    packInput: ScenarioPackV1,
    origin: "builtin" | "imported" | "owner_built",
    nowMs: number,
  ): StoredScenarioPackRecord {
    const pack = ScenarioPackV1Schema.parse(packInput);
    const packJson = canonicalJson(pack);
    const packSha256 = sha256Hex(packJson);

    return runInP45SavepointTx(this.db, () => {
      this.db
        .prepare(
          `INSERT OR IGNORE INTO p45_scenario_packs (
            pack_sha256, pack_id, pack_version, category, domain, origin, pack_json, created_at
          ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          packSha256,
          pack.packId,
          pack.packVersion,
          pack.category,
          pack.domain,
          origin,
          packJson,
          nowMs,
        );
      const row = this.db
        .prepare("SELECT * FROM p45_scenario_packs WHERE pack_sha256 = ?")
        .get(packSha256) as RawPackRow | undefined;
      if (!row) {
        throw new Error(
          `Scenario pack '${pack.packId}' conflict on (pack_id, pack_version, origin)`,
        );
      }
      return mapPackRow(row);
    });
  }

  getPackBySha256(packSha256: string): StoredScenarioPackRecord | null {
    const row = this.db
      .prepare("SELECT * FROM p45_scenario_packs WHERE pack_sha256 = ?")
      .get(packSha256) as RawPackRow | undefined;
    return row ? mapPackRow(row) : null;
  }

  listPacks(): readonly StoredScenarioPackRecord[] {
    const rows = this.db
      .prepare("SELECT * FROM p45_scenario_packs ORDER BY pack_id ASC, pack_version DESC")
      .all() as unknown as RawPackRow[];
    return Object.freeze(rows.map(mapPackRow));
  }

  recordInstallIntent(input: {
    readonly intentId: string;
    readonly ownerId: string;
    readonly format: ImportFormat;
    readonly importerVersion: number;
    readonly bundleSha256: string;
    readonly previewSha256: string;
    readonly packSha256: string | null;
    readonly pack: ScenarioPackV1 | null;
    readonly lossReport: InstallLossReport;
    readonly findings: readonly ImportFinding[];
    readonly hasBlockers: boolean;
    readonly expiresAt: number;
    readonly nowMs: number;
  }): StoredInstallIntentRecord {
    return runInP45SavepointTx(this.db, () => {
      const existing = this.db
        .prepare(
          `SELECT * FROM p45_install_intents
            WHERE owner_id = ? AND bundle_sha256 = ? AND preview_sha256 = ?`,
        )
        .get(input.ownerId, input.bundleSha256, input.previewSha256) as RawIntentRow | undefined;
      if (existing) {
        if (
          existing.state === "committed" &&
          !isProvisionedBotActive(this.db, existing.provisioned_bot_id)
        ) {
          this.db
            .prepare(
              `UPDATE p45_install_intents
                  SET state = 'previewed',
                      provisioned_bot_id = NULL,
                      approval_id = NULL,
                      expires_at = ?,
                      updated_at = ?
                WHERE intent_id = ? AND state = 'committed'`,
            )
            .run(input.expiresAt, input.nowMs, existing.intent_id);
          const reset = this.getInstallIntent(existing.intent_id);
          if (reset) return reset;
        }
        if (existing.state === "previewed" && existing.expires_at < input.expiresAt) {
          this.db
            .prepare(
              `UPDATE p45_install_intents
                  SET expires_at = ?, updated_at = ?
                WHERE intent_id = ? AND state = 'previewed'`,
            )
            .run(input.expiresAt, input.nowMs, existing.intent_id);
          const refreshed = this.getInstallIntent(existing.intent_id);
          if (refreshed) return refreshed;
        }
        return mapIntentRow(existing);
      }

      const packJson = input.pack ? canonicalJson(input.pack) : null;
      this.db
        .prepare(
          `INSERT INTO p45_install_intents (
            intent_id, owner_id, format, importer_version, bundle_sha256, preview_sha256,
            pack_sha256, pack_json, loss_report_json, findings_json, has_blockers,
            state, provisioned_bot_id, approval_id, expires_at, created_at, updated_at
          ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'previewed', NULL, NULL, ?, ?, ?)`,
        )
        .run(
          input.intentId,
          input.ownerId,
          input.format,
          input.importerVersion,
          input.bundleSha256,
          input.previewSha256,
          input.packSha256,
          packJson,
          canonicalJson(input.lossReport),
          canonicalJson(input.findings),
          input.hasBlockers ? 1 : 0,
          input.expiresAt,
          input.nowMs,
          input.nowMs,
        );
      const created = this.getInstallIntent(input.intentId);
      if (!created) throw new Error("Failed to reload install intent");
      return created;
    });
  }

  getInstallIntent(intentId: string): StoredInstallIntentRecord | null {
    const row = this.db
      .prepare("SELECT * FROM p45_install_intents WHERE intent_id = ?")
      .get(intentId) as RawIntentRow | undefined;
    return row ? mapIntentRow(row) : null;
  }

  markIntentCommitted(input: {
    readonly intentId: string;
    readonly ownerId: string;
    readonly provisionedBotId: string;
    readonly approvalId: string;
    readonly nowMs: number;
  }): StoredInstallIntentRecord {
    return runInP45SavepointTx(this.db, () => {
      const current = this.getInstallIntent(input.intentId);
      const canRecommitArchived =
        current !== null &&
        current.state === "committed" &&
        !isProvisionedBotActive(this.db, current.provisionedBotId);
      const upd = this.db
        .prepare(
          `UPDATE p45_install_intents
              SET state = 'committed',
                  provisioned_bot_id = ?,
                  approval_id = ?,
                  updated_at = ?
            WHERE intent_id = ? AND owner_id = ? AND has_blockers = 0
              AND (state = 'previewed' OR (state = 'committed' AND ? = 1))`,
        )
        .run(
          input.provisionedBotId,
          input.approvalId,
          input.nowMs,
          input.intentId,
          input.ownerId,
          canRecommitArchived ? 1 : 0,
        );
      if (Number(upd.changes) !== 1) {
        throw new Error(`Failed to commit install intent '${input.intentId}'`);
      }
      const updated = this.getInstallIntent(input.intentId);
      if (!updated) throw new Error("Failed to reload committed install intent");
      return updated;
    });
  }
}
