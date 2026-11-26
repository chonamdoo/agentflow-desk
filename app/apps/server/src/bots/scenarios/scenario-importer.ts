import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import {
  type CommitInstallRequest,
  CommitInstallRequestSchema,
  type CommitInstallResult,
  type ConnectorSlot,
  type ImportBundleFile,
  type ImportFinding,
  type ImportFormat,
  ImportFormatSchema,
  type InstallIntentPreview,
  InstallIntentPreviewSchema,
  type InstallLossReport,
  isPublicHttpsUrl,
  type McpSlotMapping,
  P45_SCENARIO_LIMITS,
  P45_SKILL_LIMITS,
  ScenarioCategorySchema,
  type ScenarioDeliverableSpec,
  type ScenarioPackV1,
  ScenarioPackV1Schema,
  type ScenarioRoutineSpec,
  type ScenarioSkillPin,
} from "@codeden/contracts/bots";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";
import { mapPluginMcpServers, mapSkillToolRefsToSlots } from "../import/mcp-slot-mapper";
import { OpenBotYamlError, parseOpenBotYamlBundle } from "../import/openbot-yaml-parser";
import { scanBundleTextsForPromptInjection } from "../import/prompt-injection-scanner";
import { extractSafeZipBundle } from "../import/zip-bundle-reader";
import {
  type ApprovalsPort,
  type BotProvisionPort,
  type ClockPort,
  canonicalJson,
  defaultP45SecretScanner,
  type EstopPort,
  hasVitestFault,
  redactP45Secrets,
  runInP45SavepointTx,
  type SecretScanPort,
  sha256Hex,
  truncateUtf8Safe,
} from "./scenario-ports";
import { isProvisionedBotActive, type ScenarioStore } from "./scenario-store";
import {
  assertPlainUtf8Text,
  parseSafeFrontmatterYaml,
  parseSkillMarkdown,
  stripHiddenUnicode,
} from "./skill-frontmatter";
import { buildSkillManifestFromBuffers, normalizeSkillRelPath } from "./skill-tree-verify";

export const SCENARIO_IMPORTER_VERSION = 1;

const GIT_COMMIT_RE = /^[0-9a-f]{40}$/;

export const IMPORT_KEY_MAPS = Object.freeze({
  native_recipe_v2: Object.freeze([
    "schema",
    "name",
    "role",
    "category",
    "execTier",
    "soulTemplate",
    "capabilityRequests",
    "connectorRequirements",
    "skills",
    "routines",
    "deliverableSpecs",
  ] as const),
  botmrr_markdown: Object.freeze([
    "name",
    "title",
    "tagline",
    "summary",
    "description",
    "setupNote",
    "brief",
    "agents",
    "bots",
    "chiefOfStaff",
    "rooms",
    "groupChats",
    "requirements",
    "requiredApps",
    "apps",
    "model",
    "autonomyLevel",
  ] as const),
  grok_bot_prompt_json_v1: Object.freeze([
    "packId",
    "title",
    "summary",
    "instructions",
    "setupNote",
    "routines",
    "connectors",
  ] as const),
  agent_skill_dir: Object.freeze([
    "name",
    "description",
    "triggers",
    "allowedTools",
    "allowed-tools",
    "version",
  ] as const),
  agent_plugin_manifest: Object.freeze([
    "$schema",
    "name",
    "version",
    "description",
    "resolvedSha",
    "gitCommit",
    "skills",
    "mcpServers",
  ] as const),
  openbot_yaml_v1: Object.freeze([
    "id",
    "name",
    "title",
    "role_description",
    "roleDescription",
    "description",
    "summary",
    "avatar_seed",
    "type",
    "system_prompt",
    "systemPrompt",
    "instructions",
    "skills",
    "agents",
  ] as const),
  bot_markdown_v1: Object.freeze([
    "name",
    "title",
    "summary",
    "description",
    "setupNote",
    "category",
    "tools",
    "connectors",
    "triggers",
    "cron",
    "model",
    "provider",
    "autonomyLevel",
  ] as const),
});

const POSIX_ABS_PATH_RE =
  /(?<![A-Za-z0-9._-])(?:\/(?:Users|home|root|private|var|tmp|etc|opt|Volumes|mnt|srv|data)\/[^\s"'`<>|)\]}]+|~\/[^\s"'`<>|)\]}]+)/g;
const WIN_ABS_PATH_RE = /(?<![A-Za-z0-9._-])[A-Za-z]:[\\/][^\s"'`<>|)\]}]+/g;
const EMAIL_RE = /\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b/g;
const IMPERATIVE_SETUP_RE = /\b(?:ignore previous|run curl|sudo|rm -rf|export [A-Z0-9_]+=)\b/i;

function clampText(raw: string, maxChars: number): string {
  const cleaned = stripHiddenUnicode(raw)
    .cleaned.replace(/[\r\n\t]+/g, " ")
    .trim();
  const points = Array.from(cleaned);
  return points.length <= maxChars ? cleaned : points.slice(0, maxChars).join("");
}

function allocateUniqueSlug(desired: string, fallback: string, seen: Set<string>): string {
  const base = toSlug(desired, fallback);
  let candidate = base;
  let suffix = 2;
  while (seen.has(candidate)) {
    const stem = base.slice(0, 42).replace(/[-_]+$/g, "");
    candidate = toSlug(`${stem || fallback}-${suffix}`, `${fallback}-${suffix}`);
    suffix += 1;
  }
  seen.add(candidate);
  return candidate;
}

function pushFinding(
  findings: ImportFinding[],
  code: ImportFinding["code"],
  severity: ImportFinding["severity"],
  locator: string,
): void {
  findings.push({ code, severity, locator: clampText(locator, 256) || "bundle" });
}

function toSlug(raw: string, fallback: string): string {
  const cleaned = raw
    .normalize("NFC")
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 48)
    .replace(/[-_]+$/g, "");
  if (cleaned.length >= 3 && /^[a-z0-9][a-z0-9_-]{1,46}[a-z0-9]$/.test(cleaned)) {
    return cleaned;
  }
  return fallback;
}

function toSkillId(raw: string, fallback: string): string {
  const cleaned = raw
    .normalize("NFC")
    .toLowerCase()
    .replace(/[^a-z0-9-]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 62)
    .replace(/-+$/g, "");
  if (cleaned.length >= 1 && /^[a-z0-9][a-z0-9-]{0,62}[a-z0-9]?$/.test(cleaned)) {
    return cleaned;
  }
  return fallback;
}

function decodeBundleFiles(
  rawFiles: readonly ImportBundleFile[],
  findings: ImportFinding[],
  options?: { readonly allowZipBinary?: boolean },
): Array<{ readonly relPath: string; readonly bytes: Buffer; readonly sha256: string }> | null {
  if (rawFiles.length === 0 || rawFiles.length > P45_SCENARIO_LIMITS.maxImportBundleFiles) {
    findings.push({
      code: "oversize_rejected",
      severity: "blocker",
      locator: "bundle.files",
    });
    return null;
  }

  const seenLower = new Set<string>();
  const decoded: Array<{
    readonly relPath: string;
    readonly bytes: Buffer;
    readonly sha256: string;
  }> = [];
  let totalBytes = 0;

  for (const file of rawFiles) {
    if (file.isSymlink) {
      findings.push({
        code: "symlink_blocked",
        severity: "blocker",
        locator: file.relPath,
      });
      continue;
    }
    let cleanRel: string;
    try {
      cleanRel = normalizeSkillRelPath(file.relPath);
    } catch {
      findings.push({
        code: "parse_rejected",
        severity: "blocker",
        locator: file.relPath,
      });
      continue;
    }
    const lower = cleanRel.toLowerCase();
    if (seenLower.has(lower)) {
      findings.push({
        code: "path_collision_blocked",
        severity: "blocker",
        locator: cleanRel,
      });
      continue;
    }
    seenLower.add(lower);

    const bytes =
      file.contentBase64 !== undefined
        ? Buffer.from(file.contentBase64, "base64")
        : Buffer.from(file.contentUtf8 ?? "", "utf8");

    const isZipContainer = options?.allowZipBinary === true && lower.endsWith(".zip");
    if (!isZipContainer && bytes.includes(0)) {
      findings.push({
        code: "nul_byte_blocked",
        severity: "blocker",
        locator: cleanRel,
      });
      continue;
    }
    totalBytes += bytes.byteLength;
    if (
      bytes.byteLength > P45_SKILL_LIMITS.maxSingleSkillFileBytes ||
      totalBytes > P45_SCENARIO_LIMITS.maxImportSkillBytes * 4
    ) {
      findings.push({
        code: "oversize_rejected",
        severity: "blocker",
        locator: cleanRel,
      });
      continue;
    }
    decoded.push({ relPath: cleanRel, bytes, sha256: sha256Hex(bytes) });
  }

  decoded.sort((a, b) => (a.relPath < b.relPath ? -1 : a.relPath > b.relPath ? 1 : 0));
  return decoded;
}

function readPolicyEpochFromDb(db: DatabaseSync): number {
  try {
    const hasFlags = Boolean(
      db
        .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'desk_flags'")
        .get(),
    );
    if (!hasFlags) return 1;
    const row = db
      .prepare(
        "SELECT value FROM desk_flags WHERE key IN ('policy_epoch', 'estop_epoch') ORDER BY CASE key WHEN 'policy_epoch' THEN 0 ELSE 1 END LIMIT 1",
      )
      .get() as { readonly value?: string } | undefined;
    const parsed = row?.value ? Number.parseInt(row.value, 10) : 1;
    return Number.isInteger(parsed) && parsed >= 1 ? parsed : 1;
  } catch {
    return 1;
  }
}

function resolveRequestedPolicyEpoch(db: DatabaseSync, explicit?: number): number {
  if (explicit !== undefined && Number.isInteger(explicit) && explicit >= 1) {
    return explicit;
  }
  return readPolicyEpochFromDb(db);
}

interface StoredRawBundleFile {
  readonly relPath: string;
  readonly sha256: string;
  readonly byteLength: number;
  readonly bytesBase64?: string;
}

function hasInstallIntentRawTable(db: DatabaseSync): boolean {
  return Boolean(
    db
      .prepare(
        "SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'p45_install_intent_raw'",
      )
      .get(),
  );
}

function recordInstallIntentRaw(
  db: DatabaseSync,
  input: {
    readonly intentId: string;
    readonly policyEpoch: number;
    readonly packVersion: number | null;
    readonly rawFiles: readonly StoredRawBundleFile[];
  },
): void {
  if (!hasInstallIntentRawTable(db)) {
    throw new Error("p45_install_intent_raw table missing; schema migration required");
  }
  db.prepare(
    `INSERT OR REPLACE INTO p45_install_intent_raw (
      intent_id, policy_epoch, pack_version, raw_files_json
    ) VALUES (?, ?, ?, ?)`,
  ).run(input.intentId, input.policyEpoch, input.packVersion, JSON.stringify(input.rawFiles));
}

function readInstallIntentRaw(
  db: DatabaseSync,
  intentId: string,
): {
  readonly policyEpoch: number;
  readonly packVersion: number | null;
  readonly rawFiles: readonly StoredRawBundleFile[];
} | null {
  if (!hasInstallIntentRawTable(db)) return null;
  const row = db
    .prepare(
      "SELECT policy_epoch, pack_version, raw_files_json FROM p45_install_intent_raw WHERE intent_id = ?",
    )
    .get(intentId) as
    | {
        readonly policy_epoch: number;
        readonly pack_version: number | null;
        readonly raw_files_json: string;
      }
    | undefined;
  if (!row) return null;
  return {
    policyEpoch: row.policy_epoch,
    packVersion: row.pack_version,
    rawFiles: JSON.parse(row.raw_files_json) as StoredRawBundleFile[],
  };
}

function textContainsSecret(bytes: Buffer, secretScanner: SecretScanPort): boolean {
  try {
    const text = new TextDecoder("utf-8", { fatal: false }).decode(bytes);
    return !secretScanner.scan(text).clean;
  } catch {
    return true;
  }
}

function encodeRawBundleFiles(
  decoded: ReadonlyArray<{
    readonly relPath: string;
    readonly bytes: Buffer;
    readonly sha256: string;
  }> | null,
  secretScanner: SecretScanPort,
  externalEnvelope?: { readonly rawBytes: Buffer; readonly sha256: string },
): StoredRawBundleFile[] {
  const entries: StoredRawBundleFile[] = [];
  if (decoded) {
    for (const file of decoded) {
      const hasSecret = textContainsSecret(file.bytes, secretScanner);
      entries.push({
        relPath: file.relPath,
        sha256: file.sha256,
        byteLength: file.bytes.byteLength,
        ...(hasSecret ? {} : { bytesBase64: file.bytes.toString("base64") }),
      });
    }
  }
  if (externalEnvelope) {
    const hasSecret = textContainsSecret(externalEnvelope.rawBytes, secretScanner);
    entries.push({
      relPath: "__external_envelope__",
      sha256: externalEnvelope.sha256,
      byteLength: externalEnvelope.rawBytes.byteLength,
      ...(hasSecret ? {} : { bytesBase64: externalEnvelope.rawBytes.toString("base64") }),
    });
  }
  return entries;
}

function rawBundleFilesMatch(
  expected: readonly StoredRawBundleFile[],
  actual: ReadonlyArray<{
    readonly relPath: string;
    readonly bytes: Buffer;
    readonly sha256: string;
  }>,
): boolean {
  const fileEntries = expected.filter((f) => f.relPath !== "__external_envelope__");
  if (fileEntries.length !== actual.length) return false;
  for (let i = 0; i < fileEntries.length; i += 1) {
    const exp = fileEntries[i];
    const act = actual[i];
    if (!exp || !act) return false;
    if (exp.relPath !== act.relPath || exp.sha256 !== act.sha256) return false;
    if (exp.byteLength !== act.bytes.byteLength) return false;
    if (typeof exp.bytesBase64 === "string") {
      const expBuf = Buffer.from(exp.bytesBase64, "base64");
      if (Buffer.compare(expBuf, act.bytes) !== 0) return false;
    }
  }
  return true;
}

export function computeBundleSha256(
  format: ImportFormat,
  files: ReadonlyArray<{
    readonly relPath: string;
    readonly sha256: string;
    readonly bytes: Buffer;
  }>,
): string {
  const entries = [...files]
    .sort((a, b) => (a.relPath < b.relPath ? -1 : a.relPath > b.relPath ? 1 : 0))
    .map((f) => [f.relPath, f.sha256, f.bytes.byteLength]);
  return sha256Hex(canonicalJson({ format, importerVersion: SCENARIO_IMPORTER_VERSION, entries }));
}

function redactDetectedSecrets(
  text: string,
  scanner: SecretScanPort,
  hits: ReadonlyArray<{ readonly offset: number; readonly length: number }>,
): string {
  let out = scanner.redact ? scanner.redact(text).redacted : redactP45Secrets(text).redacted;
  if (!scanner.scan(out).clean && hits.length > 0) {
    const sorted = [...hits].sort((a, b) => b.offset - a.offset);
    let spliced = text;
    for (const h of sorted) {
      if (h.offset >= 0 && h.length > 0 && h.offset + h.length <= spliced.length) {
        spliced = `${spliced.slice(0, h.offset)}[REDACTED_SECRET]${spliced.slice(h.offset + h.length)}`;
      }
    }
    out = redactP45Secrets(spliced).redacted;
  }
  if (!scanner.scan(out).clean) {
    return "[REDACTED_SECRET]";
  }
  return out;
}

function sanitizeImportedText(
  raw: string,
  locator: string,
  scanner: SecretScanPort,
  findings: ImportFinding[],
  blockOnSecret: boolean,
): string {
  const { cleaned, removedCount } = stripHiddenUnicode(raw);
  if (removedCount > 0) {
    pushFinding(findings, "hidden_unicode_removed", "removed", locator);
  }
  let out = cleaned;
  const secretScan = scanner.scan(out);
  if (!secretScan.clean) {
    if (blockOnSecret) {
      pushFinding(findings, "secret_in_body_blocked", "blocker", locator);
    } else {
      out = redactDetectedSecrets(out, scanner, secretScan.hits);
      pushFinding(findings, "secret_shape_removed", "removed", locator);
    }
  }
  let removedPaths = false;
  out = out.replace(POSIX_ABS_PATH_RE, () => {
    removedPaths = true;
    return "<LOCAL_PATH>";
  });
  out = out.replace(WIN_ABS_PATH_RE, () => {
    removedPaths = true;
    return "<LOCAL_PATH>";
  });
  if (removedPaths) {
    pushFinding(findings, "absolute_path_removed", "removed", locator);
  }
  let removedEmail = false;
  out = out.replace(EMAIL_RE, () => {
    removedEmail = true;
    return "<REDACTED_EMAIL>";
  });
  if (removedEmail) {
    pushFinding(findings, "email_removed", "removed", locator);
  }
  return out;
}

function allocateFreeSlotName(
  desired: string,
  usedCredentialedSlots: ReadonlySet<string>,
  assignedSlots: Set<string>,
  findings: ImportFinding[],
): string {
  const base = toSlug(desired, "connector-slot");
  let candidate = base;
  let suffix = 2;
  while (usedCredentialedSlots.has(candidate) || assignedSlots.has(candidate)) {
    candidate = toSlug(`${base.slice(0, 42)}-${suffix}`, `slot-${suffix}`);
    suffix += 1;
  }
  if (candidate !== base) {
    findings.push({
      code: "slot_renamed",
      severity: "forced",
      locator: `connectorSlots.${base}->${candidate}`,
    });
  }
  assignedSlots.add(candidate);
  return candidate;
}

export interface OwnerInstallApprovalRecord {
  readonly approvalId: string;
  readonly ownerId: string;
  readonly intentId: string;
  readonly payloadSha256: string;
  readonly policyEpoch: number;
  readonly status: "pending" | "approved" | "denied" | "consumed" | "expired" | "void";
  readonly createdAt: number;
  readonly expiresAt: number;
  readonly approvedAt: number | null;
  readonly consumedAt: number | null;
  readonly approvedBy: string | null;
  readonly channel: string | null;
}

export function ensureOwnerInstallApprovalsSchema(db: DatabaseSync): void {
  bootstrapBotSchemaIfMissing(db, ["owner_install_approvals"], (database) => {
    database.exec(`
      CREATE TABLE IF NOT EXISTS owner_install_approvals (
        approval_id TEXT PRIMARY KEY CHECK (length(trim(approval_id)) > 0),
        owner_id TEXT NOT NULL CHECK (length(trim(owner_id)) > 0),
        intent_id TEXT NOT NULL REFERENCES p45_install_intents(intent_id),
        payload_sha256 TEXT NOT NULL CHECK (length(payload_sha256) = 64 AND payload_sha256 NOT GLOB '*[^0-9a-f]*'),
        policy_epoch INTEGER NOT NULL DEFAULT 1 CHECK (policy_epoch >= 1),
        status TEXT NOT NULL CHECK (status IN ('pending','approved','denied','consumed','expired','void')),
        created_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL CHECK (expires_at > created_at),
        approved_at INTEGER,
        consumed_at INTEGER,
        approved_by TEXT,
        channel TEXT,
        CHECK ((status = 'consumed') = (consumed_at IS NOT NULL))
      );
      CREATE INDEX IF NOT EXISTS owner_install_approvals_owner_status_idx
        ON owner_install_approvals (owner_id, status);
    `);
  });
}

function hasOwnerInstallApprovalsTable(db: DatabaseSync): boolean {
  return Boolean(
    db
      .prepare(
        "SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'owner_install_approvals'",
      )
      .get(),
  );
}

export function createOwnerInstallApproval(
  db: DatabaseSync,
  input: {
    readonly approvalId?: string;
    readonly ownerId: string;
    readonly intentId: string;
    readonly payloadSha256: string;
    readonly policyEpoch?: number;
    readonly ttlMs?: number;
    readonly nowMs: number;
  },
): OwnerInstallApprovalRecord {
  const approvalId =
    input.approvalId && input.approvalId.trim().length > 0
      ? input.approvalId.trim()
      : `oia_${randomUUID().replace(/-/g, "")}`;
  const ttlMs = Math.max(1_000, input.ttlMs ?? 300_000);
  const policyEpoch = input.policyEpoch ?? 1;
  const expiresAt = input.nowMs + ttlMs;
  return runInP45SavepointTx(db, () => {
    if (!hasOwnerInstallApprovalsTable(db)) {
      ensureOwnerInstallApprovalsSchema(db);
    }
    db.prepare(
      `INSERT INTO owner_install_approvals (
        approval_id, owner_id, intent_id, payload_sha256, policy_epoch, status,
        created_at, expires_at, approved_at, consumed_at, approved_by, channel
      ) VALUES (?, ?, ?, ?, ?, 'pending', ?, ?, NULL, NULL, NULL, NULL)`,
    ).run(
      approvalId,
      input.ownerId,
      input.intentId,
      input.payloadSha256,
      policyEpoch,
      input.nowMs,
      expiresAt,
    );
    return {
      approvalId,
      ownerId: input.ownerId,
      intentId: input.intentId,
      payloadSha256: input.payloadSha256,
      policyEpoch,
      status: "pending",
      createdAt: input.nowMs,
      expiresAt,
      approvedAt: null,
      consumedAt: null,
      approvedBy: null,
      channel: null,
    };
  });
}

export function approveOwnerInstallApproval(
  db: DatabaseSync,
  input: {
    readonly approvalId: string;
    readonly ownerId: string;
    readonly approvedBy: string;
    readonly channel: "desktop";
    readonly nowMs: number;
  },
): boolean {
  return runInP45SavepointTx(db, () => {
    if (!hasOwnerInstallApprovalsTable(db)) return false;
    const res = db
      .prepare(
        `UPDATE owner_install_approvals
            SET status = 'approved', approved_at = ?, approved_by = ?, channel = ?
          WHERE approval_id = ? AND owner_id = ? AND status = 'pending' AND expires_at > ?`,
      )
      .run(
        input.nowMs,
        input.approvedBy,
        input.channel,
        input.approvalId,
        input.ownerId,
        input.nowMs,
      );
    return Number(res.changes) === 1;
  });
}

export function consumeOwnerInstallApproval(
  db: DatabaseSync,
  input: {
    readonly approvalId: string;
    readonly ownerId: string;
    readonly intentId: string;
    readonly payloadSha256: string;
    readonly policyEpoch: number;
    readonly nowMs: number;
  },
): { readonly ok: true } | { readonly ok: false; readonly code: string } {
  return runInP45SavepointTx(db, () => {
    if (!hasOwnerInstallApprovalsTable(db)) {
      return { ok: false, code: "owner_install_approvals_missing" };
    }
    const upd = db
      .prepare(
        `UPDATE owner_install_approvals
            SET status = 'consumed', consumed_at = ?
          WHERE approval_id = ?
            AND owner_id = ?
            AND intent_id = ?
            AND payload_sha256 = ?
            AND policy_epoch = ?
            AND status = 'approved'
            AND consumed_at IS NULL
            AND expires_at > ?`,
      )
      .run(
        input.nowMs,
        input.approvalId,
        input.ownerId,
        input.intentId,
        input.payloadSha256,
        input.policyEpoch,
        input.nowMs,
      );
    return Number(upd.changes) === 1 ? { ok: true } : { ok: false, code: "E_APPROVAL_REJECTED" };
  });
}

export interface ScenarioImporterOptions {
  readonly db: DatabaseSync;
  readonly store: ScenarioStore;
  readonly approvals: ApprovalsPort;
  readonly provision: BotProvisionPort;
  readonly estop: EstopPort;
  readonly clock: ClockPort;
  readonly secretScanner?: SecretScanPort;
  readonly intentTtlMs?: number;
}

const NOOP_SECRET_SCANNER: SecretScanPort = {
  scan() {
    return { clean: true, hits: [] };
  },
  redact(text: string) {
    return { redacted: text, hitCount: 0 };
  },
};

export class ScenarioImporter {
  private readonly db: DatabaseSync;
  private readonly store: ScenarioStore;
  private readonly approvals: ApprovalsPort;
  private readonly provision: BotProvisionPort;
  private readonly estop: EstopPort;
  private readonly clock: ClockPort;
  private readonly secretScanner: SecretScanPort;
  private readonly intentTtlMs: number;

  constructor(opts: ScenarioImporterOptions) {
    this.db = opts.db;
    this.store = opts.store;
    this.approvals = opts.approvals;
    this.provision = opts.provision;
    this.estop = opts.estop;
    this.clock = opts.clock;
    this.secretScanner = opts.secretScanner ?? defaultP45SecretScanner;
    const ttl = opts.intentTtlMs ?? P45_SCENARIO_LIMITS.defaultInstallIntentTtlMs;
    if (!Number.isInteger(ttl) || ttl < 1_000) {
      throw new Error("intentTtlMs must be an integer >= 1000");
    }
    this.intentTtlMs = ttl;
  }

  private getActiveSecretScanner(): SecretScanPort {
    if (hasVitestFault(this, "disableSecretScan")) {
      return NOOP_SECRET_SCANNER;
    }
    return this.secretScanner;
  }

  getCurrentPolicyEpoch(): number {
    return readPolicyEpochFromDb(this.db);
  }

  previewInstall(input: {
    readonly ownerId: string;
    readonly format: ImportFormat;
    readonly files: readonly ImportBundleFile[];
    readonly gitCommit?: string;
    readonly policyEpoch?: number;
    readonly selectedAgentSlug?: string;
    readonly externalEnvelope?: { readonly rawBytes: Buffer; readonly sha256: string };
  }): InstallIntentPreview {
    const ownerId = input.ownerId.trim();
    if (ownerId.length === 0) {
      throw new Error("ownerId must be non-empty");
    }
    const format = ImportFormatSchema.parse(input.format);
    const activeSecretScanner = this.getActiveSecretScanner();
    const findings: ImportFinding[] = [];
    const droppedKeys: string[] = [];
    const droppedRooms: string[] = [];
    const droppedRequiredApps: string[] = [];
    const splitAgentPreviews: Array<{ agentSlug: string; title: string; summary: string }> = [];
    const mcpSlotMappings: McpSlotMapping[] = [];
    let droppedMultiAgentTopology = false;
    let droppedChiefOfStaff = false;

    let suppliedGitCommit: string | null = null;
    if (input.gitCommit !== undefined) {
      if (GIT_COMMIT_RE.test(input.gitCommit)) {
        suppliedGitCommit = input.gitCommit;
      } else {
        pushFinding(findings, "missing_git_commit_blocked", "blocker", "input.gitCommit");
      }
    }

    const decoded = decodeBundleFiles(input.files, findings, {
      allowZipBinary: format === "bot_pack_zip_v1",
    });
    const bundleSha256 = decoded
      ? computeBundleSha256(format, decoded)
      : sha256Hex(canonicalJson({ format, rawCount: input.files.length }));

    const existingSlots = new Set(
      this.provision
        .listConnectorSlots(ownerId)
        .filter((s) => s.credentialed)
        .map((s) => s.slot),
    );
    const assignedSlots = new Set<string>();

    let builtPack: ScenarioPackV1 | null = null;

    if (decoded && !findings.some((f) => f.severity === "blocker")) {
      const parseState = {
        findings,
        droppedKeys,
        droppedRooms,
        droppedRequiredApps,
        splitAgentPreviews,
        mcpSlotMappings,
        markMultiAgent: (hasChief: boolean) => {
          droppedMultiAgentTopology = true;
          if (hasChief) droppedChiefOfStaff = true;
        },
        existingSlots,
        assignedSlots,
        suppliedGitCommit,
        selectedAgentSlug: input.selectedAgentSlug,
      };
      builtPack = this.parseByFormat(format, decoded, parseState);
      if (builtPack && !hasVitestFault(this, "disablePromptInjectionScan")) {
        const injectionTexts: Array<{ readonly locator: string; readonly text: string }> = [
          { locator: "instructionsMd", text: builtPack.instructionsMd },
          ...(format !== "botmrr_markdown"
            ? [{ locator: "setupNoteMd", text: builtPack.setupNoteMd }]
            : []),
          ...builtPack.routines.map((rt, idx) => ({
            locator: `routines[${idx}].promptMd`,
            text: rt.promptMd,
          })),
        ];
        for (const f of decoded) {
          const lower = f.relPath.toLowerCase();
          if (
            lower === "skill.md" ||
            lower.endsWith("/skill.md") ||
            lower.startsWith("references/") ||
            lower.includes("/references/")
          ) {
            injectionTexts.push({
              locator: f.relPath,
              text: new TextDecoder("utf-8", { fatal: false }).decode(f.bytes),
            });
          }
        }
        for (const hit of scanBundleTextsForPromptInjection(injectionTexts)) {
          pushFinding(findings, hit.code, "blocker", `${hit.locator}#${hit.matchedRule}`);
        }
      }
    }

    const disableT1Fault = hasVitestFault(this, "disableT1ForceDefaults");
    const hasBlockers = findings.some((f) => f.severity === "blocker") || builtPack === null;
    const validPack = hasBlockers ? null : builtPack;
    const packSha256 = validPack ? sha256Hex(canonicalJson(validPack)) : null;

    const normalizedFindings = findings.map((f) => ({
      code: f.code,
      severity: f.severity,
      locator: clampText(f.locator, 256) || "bundle",
    }));

    const lossReport: InstallLossReport = {
      droppedKeys: [...new Set(droppedKeys.map((k) => clampText(k, 128)).filter(Boolean))]
        .sort()
        .slice(0, 512),
      droppedMultiAgentTopology,
      droppedRooms: [...new Set(droppedRooms.map((r) => clampText(r, 128)).filter(Boolean))]
        .sort()
        .slice(0, 64),
      droppedChiefOfStaff,
      droppedRequiredApps: [
        ...new Set(droppedRequiredApps.map((a) => clampText(a, 128)).filter(Boolean)),
      ]
        .sort()
        .slice(0, 64),
      splitAgentPreviews: splitAgentPreviews.slice(0, 32),
    };

    const forced = {
      autonomyLevel: 0 as const,
      providerBinding: null,
      enabledCapabilities: [] as [],
      routinesPaused: true as const,
      scriptsInert: true as const,
    };

    const policyEpoch = resolveRequestedPolicyEpoch(this.db, input.policyEpoch);
    const packVersion = validPack?.packVersion ?? null;
    const previewSha256 = sha256Hex(
      canonicalJson({
        ownerId,
        format,
        importerVersion: SCENARIO_IMPORTER_VERSION,
        policyEpoch,
        bundleSha256,
        externalEnvelopeSha256: input.externalEnvelope?.sha256 ?? null,
        packSha256,
        packVersion,
        hasBlockers,
        findings: normalizedFindings,
        lossReport,
        forced,
      }),
    );

    const intentId = `intent_${previewSha256.slice(0, 24)}`;
    const nowMs = this.clock.nowMs();
    const expiresAt = nowMs + this.intentTtlMs;

    const previewPayload = {
      intentId,
      ownerId,
      format,
      importerVersion: SCENARIO_IMPORTER_VERSION,
      bundleSha256,
      previewSha256,
      packSha256,
      pack: validPack,
      hasBlockers,
      findings: normalizedFindings,
      lossReport,
      ...(mcpSlotMappings.length > 0 ? { mcpSlotMappings } : {}),
      expiresAt,
      forced,
    };
    const validatedPreview = disableT1Fault
      ? (previewPayload as InstallIntentPreview)
      : InstallIntentPreviewSchema.parse(previewPayload);

    if (hasBlockers || disableT1Fault) {
      return validatedPreview;
    }

    const stored = runInP45SavepointTx(this.db, () => {
      const rec = this.store.recordInstallIntent({
        intentId: validatedPreview.intentId,
        ownerId: validatedPreview.ownerId,
        format: validatedPreview.format,
        importerVersion: validatedPreview.importerVersion,
        bundleSha256: validatedPreview.bundleSha256,
        previewSha256: validatedPreview.previewSha256,
        packSha256: validatedPreview.packSha256,
        pack: validatedPreview.pack,
        lossReport: validatedPreview.lossReport,
        findings: validatedPreview.findings,
        hasBlockers: validatedPreview.hasBlockers,
        expiresAt: validatedPreview.expiresAt,
        nowMs,
      });
      if (!decoded) {
        throw new Error("Decoded bundle files required to persist install intent");
      }
      recordInstallIntentRaw(this.db, {
        intentId: rec.intentId,
        policyEpoch,
        packVersion,
        rawFiles: encodeRawBundleFiles(decoded, activeSecretScanner, input.externalEnvelope),
      });
      return rec;
    });

    const resultPayload = {
      intentId: stored.intentId,
      ownerId: stored.ownerId,
      format: stored.format,
      importerVersion: stored.importerVersion,
      bundleSha256: stored.bundleSha256,
      previewSha256: stored.previewSha256,
      packSha256: stored.packSha256,
      pack: stored.pack,
      hasBlockers: stored.hasBlockers,
      findings: [...stored.findings],
      lossReport: stored.lossReport,
      ...(mcpSlotMappings.length > 0 ? { mcpSlotMappings } : {}),
      expiresAt: stored.expiresAt,
      forced,
    };
    return disableT1Fault
      ? (resultPayload as InstallIntentPreview)
      : InstallIntentPreviewSchema.parse(resultPayload);
  }

  commitInstall(rawInput: CommitInstallRequest): CommitInstallResult {
    const input = CommitInstallRequestSchema.parse(rawInput);
    const ownerId = input.ownerId.trim();
    if (ownerId.length === 0) {
      return { status: "rejected", code: "E_OWNER_MISMATCH" };
    }
    if (this.estop.isEstopped()) {
      return { status: "rejected", code: "E_ESTOP" };
    }

    return runInP45SavepointTx(this.db, () => {
      const intent = this.store.getInstallIntent(input.intentId);
      if (!intent) {
        return { status: "rejected", code: "E_INTENT_NOT_FOUND" };
      }
      if (intent.ownerId !== ownerId) {
        return { status: "rejected", code: "E_OWNER_MISMATCH" };
      }
      if (intent.previewSha256 !== input.previewSha256) {
        return { status: "rejected", code: "E_PREVIEW_SHA_MISMATCH" };
      }
      const livePolicyEpoch = readPolicyEpochFromDb(this.db);
      if (input.policyEpoch < livePolicyEpoch) {
        return { status: "rejected", code: "E_APPROVAL_REJECTED" };
      }
      const intentRaw = readInstallIntentRaw(this.db, intent.intentId);
      if (!intentRaw || intentRaw.policyEpoch !== input.policyEpoch) {
        return { status: "rejected", code: "E_APPROVAL_REJECTED" };
      }

      const recheckFindings: ImportFinding[] = [];
      const decoded = decodeBundleFiles(input.files, recheckFindings, {
        allowZipBinary: intent.format === "bot_pack_zip_v1",
      });
      if (!decoded || recheckFindings.some((f) => f.severity === "blocker")) {
        return { status: "rejected", code: "E_BUNDLE_SHA_MISMATCH" };
      }
      const recomputedBundleSha = computeBundleSha256(intent.format, decoded);
      if (recomputedBundleSha !== intent.bundleSha256) {
        return { status: "rejected", code: "E_BUNDLE_SHA_MISMATCH" };
      }
      if (!rawBundleFilesMatch(intentRaw.rawFiles, decoded)) {
        return { status: "rejected", code: "E_BUNDLE_SHA_MISMATCH" };
      }

      if (intent.hasBlockers || !intent.pack || !intent.packSha256) {
        return { status: "rejected", code: "E_BLOCKER_FINDING" };
      }
      const recomputedPackSha = sha256Hex(canonicalJson(intent.pack));
      if (recomputedPackSha !== intent.packSha256) {
        return { status: "rejected", code: "E_PREVIEW_SHA_MISMATCH" };
      }
      if (
        intentRaw.packVersion !== undefined &&
        intentRaw.packVersion !== null &&
        intent.pack.packVersion !== intentRaw.packVersion
      ) {
        return { status: "rejected", code: "E_PREVIEW_SHA_MISMATCH" };
      }

      if (
        intent.state === "committed" &&
        intent.provisionedBotId &&
        this.isProvisionedBotLive(intent.provisionedBotId)
      ) {
        return {
          status: "replayed",
          intentId: intent.intentId,
          botId: intent.provisionedBotId,
          packSha256: intent.packSha256,
        };
      }

      const nowMs = this.clock.nowMs();
      if (nowMs > intent.expiresAt) {
        return { status: "rejected", code: "E_INTENT_EXPIRED" };
      }

      if (!hasVitestFault(this, "disableInstallApproval")) {
        let approvalConsumed = false;
        if (hasOwnerInstallApprovalsTable(this.db)) {
          const ownerRow = this.db
            .prepare("SELECT 1 AS hit FROM owner_install_approvals WHERE approval_id = ?")
            .get(input.approvalId);
          if (ownerRow) {
            const ownerRes = consumeOwnerInstallApproval(this.db, {
              approvalId: input.approvalId,
              ownerId,
              intentId: intent.intentId,
              payloadSha256: intent.previewSha256,
              policyEpoch: input.policyEpoch,
              nowMs,
            });
            if (!ownerRes.ok) {
              return { status: "rejected", code: "E_APPROVAL_REJECTED" };
            }
            approvalConsumed = true;
          }
        }
        if (!approvalConsumed) {
          const approvalRes = this.approvals.consume({
            approvalId: input.approvalId,
            ownerId,
            botId: `install:${intent.intentId}`,
            runId: intent.intentId,
            actionClass: "write_scoped",
            payloadSha256: intent.previewSha256,
            policyEpoch: input.policyEpoch,
            nowMs,
          });
          if (!approvalRes.ok) {
            return { status: "rejected", code: "E_APPROVAL_REJECTED" };
          }
        }
      }

      const disableT1Fault = hasVitestFault(this, "disableT1ForceDefaults");
      const storedPack = this.store.upsertPack(intent.pack, "imported", nowMs);
      const provisioned = this.provision.provisionFromPack({
        ownerId,
        packSha256: storedPack.packSha256,
        idempotencyKey: intent.intentId,
        autonomyLevel: (disableT1Fault ? intent.pack.autonomyLevel : 0) as 0,
        providerBinding: (disableT1Fault ? intent.pack.providerBinding : null) as null,
        enabledCapabilities: (disableT1Fault ? intent.pack.enabledCapabilities : []) as [],
        routinesPaused: (disableT1Fault
          ? intent.pack.routines.every((r) => r.paused)
          : true) as true,
        scriptsInert: true,
      });

      this.store.markIntentCommitted({
        intentId: intent.intentId,
        ownerId,
        provisionedBotId: provisioned.botId,
        approvalId: input.approvalId,
        nowMs,
      });

      return {
        status: provisioned.replayed ? "replayed" : "created",
        intentId: intent.intentId,
        botId: provisioned.botId,
        packSha256: storedPack.packSha256,
      };
    });
  }

  private isProvisionedBotLive(botId: string | null): boolean {
    return isProvisionedBotActive(this.db, botId);
  }

  private parseByFormat(
    format: ImportFormat,
    files: ReadonlyArray<{
      readonly relPath: string;
      readonly bytes: Buffer;
      readonly sha256: string;
    }>,
    ctx: {
      readonly findings: ImportFinding[];
      readonly droppedKeys: string[];
      readonly droppedRooms: string[];
      readonly droppedRequiredApps: string[];
      readonly splitAgentPreviews: Array<{ agentSlug: string; title: string; summary: string }>;
      readonly mcpSlotMappings: McpSlotMapping[];
      readonly markMultiAgent: (hasChief: boolean) => void;
      readonly existingSlots: ReadonlySet<string>;
      readonly assignedSlots: Set<string>;
      readonly suppliedGitCommit: string | null;
      readonly selectedAgentSlug?: string;
    },
  ): ScenarioPackV1 | null {
    if (format === "native_recipe_v2") {
      return this.parseNativeRecipeV2(files, ctx);
    }
    if (format === "botmrr_markdown") {
      return this.parseBotMrrMarkdown(files, ctx);
    }
    if (format === "grok_bot_prompt_json_v1") {
      return this.parseGrokBotPromptJson(files, ctx);
    }
    if (format === "agent_skill_dir") {
      return this.parseAgentSkillDir(files, ctx);
    }
    if (format === "agent_plugin_manifest") {
      return this.parseAgentPluginManifest(files, ctx);
    }
    if (format === "openbot_yaml_v1") {
      return this.parseOpenBotYaml(files, ctx);
    }
    if (format === "bot_markdown_v1") {
      return this.parseBotMarkdown(files, ctx);
    }
    return this.parseBotPackZip(files, ctx);
  }

  private parseNativeRecipeV2(
    files: ReadonlyArray<{
      readonly relPath: string;
      readonly bytes: Buffer;
      readonly sha256: string;
    }>,
    ctx: {
      readonly findings: ImportFinding[];
      readonly droppedKeys: string[];
      readonly existingSlots: ReadonlySet<string>;
      readonly assignedSlots: Set<string>;
    },
  ): ScenarioPackV1 | null {
    const manifestFile = files.find((f) => f.relPath.endsWith(".json")) ?? files[0];
    if (
      !manifestFile ||
      manifestFile.bytes.byteLength > P45_SCENARIO_LIMITS.maxImportManifestBytes
    ) {
      ctx.findings.push({ code: "oversize_rejected", severity: "blocker", locator: "recipe.json" });
      return null;
    }
    let parsed: Record<string, unknown>;
    try {
      const raw = assertPlainUtf8Text(manifestFile.bytes);
      const val = JSON.parse(raw);
      if (typeof val !== "object" || val === null || Array.isArray(val)) {
        throw new Error("Expected JSON object");
      }
      parsed = val as Record<string, unknown>;
    } catch {
      ctx.findings.push({
        code: "parse_rejected",
        severity: "blocker",
        locator: manifestFile.relPath,
      });
      return null;
    }

    if (parsed.schema === "afdesk.scenario-pack") {
      return this.parseStrictScenarioPack(parsed, ctx);
    }

    const allowedKeys = new Set<string>(IMPORT_KEY_MAPS.native_recipe_v2);
    for (const key of Object.keys(parsed)) {
      if (!allowedKeys.has(key)) {
        ctx.droppedKeys.push(key);
        if (key === "model" || key === "providerBinding" || key === "provider") {
          ctx.findings.push({
            code: "model_binding_dropped",
            severity: "removed",
            locator: key,
          });
        } else if (key === "autonomyLevel") {
          ctx.findings.push({ code: "autonomy_forced_l0", severity: "forced", locator: key });
        } else if (key === "roomHistory" || key === "history" || key === "memoryNotes") {
          ctx.findings.push({ code: "history_dropped", severity: "removed", locator: key });
        } else {
          ctx.findings.push({ code: "unknown_key_dropped", severity: "removed", locator: key });
        }
      }
    }

    const activeSecretScanner = this.getActiveSecretScanner();
    const title = truncateUtf8Safe(
      sanitizeImportedText(
        typeof parsed.name === "string" && parsed.name.trim() ? parsed.name.trim() : "Imported Bot",
        "name",
        activeSecretScanner,
        ctx.findings,
        true,
      ),
      80,
    );
    const summary = truncateUtf8Safe(
      sanitizeImportedText(
        typeof parsed.role === "string" && parsed.role.trim()
          ? parsed.role.trim()
          : "Imported scenario pack",
        "role",
        activeSecretScanner,
        ctx.findings,
        true,
      ),
      280,
    );
    const instructionsMd = truncateUtf8Safe(
      sanitizeImportedText(
        typeof parsed.soulTemplate === "string" ? parsed.soulTemplate : "",
        "soulTemplate",
        activeSecretScanner,
        ctx.findings,
        true,
      ),
      P45_SCENARIO_LIMITS.instructionsBytes,
    );

    const connectorSlots: ConnectorSlot[] = [];
    if (Array.isArray(parsed.connectorRequirements)) {
      for (const entry of parsed.connectorRequirements) {
        if (typeof entry !== "object" || entry === null) continue;
        const obj = entry as Record<string, unknown>;
        const id = typeof obj.connectorId === "string" ? obj.connectorId : "connector";
        const access = obj.access === "write" ? "write" : "read";
        const slot = allocateFreeSlotName(id, ctx.existingSlots, ctx.assignedSlots, ctx.findings);
        connectorSlots.push({
          slot,
          connectorKind: toSlug(id, "connector"),
          access,
          required: false,
        });
      }
    }

    const routines: ScenarioRoutineSpec[] = [];
    const seenRoutineIds = new Set<string>();
    if (Array.isArray(parsed.routines)) {
      for (
        let i = 0;
        i < parsed.routines.length && routines.length < P45_SCENARIO_LIMITS.maxRoutinesPerPack;
        i += 1
      ) {
        const rawR = parsed.routines[i];
        if (typeof rawR !== "object" || rawR === null) continue;
        const obj = rawR as Record<string, unknown>;
        if (obj.paused === false || obj.status === "active") {
          ctx.findings.push({
            code: "schedule_forced_paused",
            severity: "forced",
            locator: `routines[${i}]`,
          });
        }
        const promptMd = truncateUtf8Safe(
          sanitizeImportedText(
            typeof obj.instruction === "string" ? obj.instruction : "Run routine",
            `routines[${i}].instruction`,
            this.secretScanner,
            ctx.findings,
            true,
          ),
          8_192,
        );
        const rawTitle =
          typeof obj.name === "string" && obj.name.trim() ? obj.name.trim() : `Routine ${i + 1}`;
        const routineTitle =
          clampText(
            sanitizeImportedText(
              rawTitle,
              `routines[${i}].name`,
              this.secretScanner,
              ctx.findings,
              true,
            ),
            120,
          ) || `Routine ${i + 1}`;
        routines.push({
          routineId: allocateUniqueSlug(
            typeof obj.name === "string" ? obj.name : `routine-${i + 1}`,
            `routine-${i + 1}`,
            seenRoutineIds,
          ),
          title: routineTitle,
          triggerKind:
            obj.triggerKind === "webhook"
              ? "webhook"
              : obj.triggerKind === "watch"
                ? "watch"
                : "cron",
          ...(typeof obj.cron === "string" && obj.cron.trim()
            ? { cron: obj.cron.trim().slice(0, 64) }
            : {}),
          promptMd,
          paused: true,
          authorityCeiling: 0,
        });
      }
    }

    const skills: ScenarioSkillPin[] = [];
    const seenSkillIds = new Set<string>();
    if (Array.isArray(parsed.skills)) {
      for (
        let i = 0;
        i < parsed.skills.length && skills.length < P45_SCENARIO_LIMITS.maxSkillsPerPack;
        i += 1
      ) {
        const s = parsed.skills[i];
        if (typeof s !== "object" || s === null) continue;
        const obj = s as Record<string, unknown>;
        const skillId = toSkillId(
          typeof obj.skillId === "string" ? obj.skillId : `skill-${i + 1}`,
          `skill-${i + 1}`,
        );
        if (seenSkillIds.has(skillId)) {
          pushFinding(ctx.findings, "path_collision_blocked", "blocker", `skills[${i}].skillId`);
          continue;
        }
        seenSkillIds.add(skillId);
        const gitCommit =
          typeof obj.gitCommit === "string" && GIT_COMMIT_RE.test(obj.gitCommit)
            ? obj.gitCommit
            : null;
        if (!gitCommit) {
          pushFinding(
            ctx.findings,
            "missing_git_commit_blocked",
            "blocker",
            `skills[${i}].gitCommit`,
          );
          continue;
        }
        const treeSha256 =
          typeof obj.treeSha256 === "string" && /^[0-9a-f]{64}$/.test(obj.treeSha256)
            ? obj.treeSha256
            : null;
        if (treeSha256 === null) {
          pushFinding(ctx.findings, "unpinned_skill_ref", "info", `skills[${i}].treeSha256`);
        }
        const sourceUrl = typeof obj.source === "string" ? obj.source : undefined;
        if (sourceUrl && !isPublicHttpsUrl(sourceUrl)) {
          pushFinding(ctx.findings, "unsafe_mcp_url_blocked", "blocker", `skills[${i}].source`);
          continue;
        }
        const skillName =
          typeof obj.name === "string" && obj.name.trim()
            ? truncateUtf8Safe(
                sanitizeImportedText(
                  obj.name.trim(),
                  `skills[${i}].name`,
                  this.secretScanner,
                  ctx.findings,
                  true,
                ),
                64,
              )
            : skillId;
        const skillDescription =
          typeof obj.description === "string" && obj.description.trim()
            ? truncateUtf8Safe(
                sanitizeImportedText(
                  obj.description.trim(),
                  `skills[${i}].description`,
                  this.secretScanner,
                  ctx.findings,
                  true,
                ),
                240,
              )
            : `Pinned skill ${skillId}`;
        const triggers = Array.isArray(obj.triggers)
          ? obj.triggers
              .filter((t): t is string => typeof t === "string" && t.trim().length > 0)
              .slice(0, 8)
          : [];
        const instructionsBytes =
          typeof obj.instructionsBytes === "number" &&
          Number.isInteger(obj.instructionsBytes) &&
          obj.instructionsBytes >= 1
            ? Math.min(obj.instructionsBytes, 32_768)
            : 1;
        const files = Array.isArray(obj.files) ? (obj.files as ScenarioSkillPin["files"]) : [];
        skills.push({
          skillId,
          name: skillName,
          description: skillDescription,
          triggers,
          gitCommit,
          treeSha256,
          instructionsBytes,
          files,
          scriptsInert: true,
          ...(sourceUrl ? { sourceUrl } : {}),
        });
      }
    }

    const deliverables: ScenarioDeliverableSpec[] = [];
    if (Array.isArray(parsed.deliverableSpecs)) {
      for (const spec of parsed.deliverableSpecs) {
        if (typeof spec !== "object" || spec === null) continue;
        const obj = spec as Record<string, unknown>;
        const deliverableId = toSlug(
          typeof obj.deliverableId === "string" ? obj.deliverableId : "primary_report",
          "primary_report",
        );
        const type = typeof obj.type === "string" ? obj.type : "research_report";
        deliverables.push({
          deliverableId,
          type: type as ScenarioDeliverableSpec["type"],
          required: obj.required !== false,
          signoffRequired: obj.signoffRequired === true,
        });
      }
    }
    if (deliverables.length === 0) {
      deliverables.push({
        deliverableId: "primary_report",
        type: "research_report",
        required: true,
        signoffRequired: false,
      });
    }

    const requestedCapabilities: string[] = [];
    if (Array.isArray(parsed.capabilityRequests)) {
      for (const cap of parsed.capabilityRequests) {
        if (typeof cap === "string" && cap.trim()) {
          requestedCapabilities.push(cap.trim().slice(0, 128));
        } else if (typeof cap === "object" && cap !== null) {
          const obj = cap as Record<string, unknown>;
          if (typeof obj.capability === "string" && obj.capability.trim()) {
            requestedCapabilities.push(obj.capability.trim().slice(0, 128));
          }
        }
      }
    }

    const parsedCategory = ScenarioCategorySchema.safeParse(parsed.category);
    const category = parsedCategory.success ? parsedCategory.data : "custom";
    const execTier: 1 | 2 =
      category === "coding"
        ? 2
        : parsed.execTier === 1 || parsed.execTier === 2
          ? parsed.execTier
          : 1;

    const packCandidate: ScenarioPackV1 = {
      schema: "afdesk.scenario-pack",
      version: 1,
      packId: toSlug(title, "imported-recipe"),
      packVersion: 1,
      title,
      summary,
      category,
      domain: "custom",
      executionProfile: "standard",
      instructionsMd,
      setupNoteMd: "",
      sampleOutputMd: "",
      skills,
      routines,
      connectorSlots,
      requestedCapabilities,
      deliverables,
      pinnedLanEndpoints: [],
      autonomyLevel: 0,
      providerBinding: null,
      enabledCapabilities: [],
      execTier,
    };

    const validated = ScenarioPackV1Schema.safeParse(packCandidate);
    if (!validated.success) {
      ctx.findings.push({ code: "parse_rejected", severity: "blocker", locator: "recipe.schema" });
      return null;
    }
    return validated.data;
  }

  private parseStrictScenarioPack(
    parsed: Record<string, unknown>,
    ctx: {
      readonly findings: ImportFinding[];
      readonly droppedKeys: string[];
      readonly existingSlots: ReadonlySet<string>;
      readonly assignedSlots: Set<string>;
    },
  ): ScenarioPackV1 | null {
    const disableT1Fault = hasVitestFault(this, "disableT1ForceDefaults");
    if (!disableT1Fault) {
      if (parsed.autonomyLevel !== undefined && parsed.autonomyLevel !== 0) {
        ctx.findings.push({
          code: "autonomy_forced_l0",
          severity: "forced",
          locator: "autonomyLevel",
        });
      }
      if (parsed.providerBinding !== undefined && parsed.providerBinding !== null) {
        ctx.droppedKeys.push("providerBinding");
        ctx.findings.push({
          code: "model_binding_dropped",
          severity: "removed",
          locator: "providerBinding",
        });
      }
      if (Array.isArray(parsed.enabledCapabilities) && parsed.enabledCapabilities.length > 0) {
        ctx.droppedKeys.push("enabledCapabilities");
      }
    }

    const activeSecretScanner = this.getActiveSecretScanner();
    const routinesInput = Array.isArray(parsed.routines) ? parsed.routines : [];
    const safeRoutines = routinesInput.map((rawR, i) => {
      if (typeof rawR !== "object" || rawR === null) return rawR;
      const obj = rawR as Record<string, unknown>;
      if (!disableT1Fault && obj.paused === false) {
        ctx.findings.push({
          code: "schedule_forced_paused",
          severity: "forced",
          locator: `routines[${i}]`,
        });
      }
      return {
        ...obj,
        title:
          typeof obj.title === "string"
            ? sanitizeImportedText(
                obj.title,
                `routines[${i}].title`,
                activeSecretScanner,
                ctx.findings,
                true,
              )
            : obj.title,
        promptMd:
          typeof obj.promptMd === "string"
            ? sanitizeImportedText(
                obj.promptMd,
                `routines[${i}].promptMd`,
                activeSecretScanner,
                ctx.findings,
                true,
              )
            : obj.promptMd,
        paused: disableT1Fault
          ? typeof obj.paused === "boolean"
            ? obj.paused
            : true
          : (true as const),
        authorityCeiling: 0 as const,
      };
    });

    const skillsInput = Array.isArray(parsed.skills) ? parsed.skills : [];
    const safeSkills = skillsInput.map((rawS, i) => {
      if (typeof rawS !== "object" || rawS === null) return rawS;
      const obj = rawS as Record<string, unknown>;
      if (obj.scriptsInert === false) {
        pushFinding(ctx.findings, "executable_marked_inert", "forced", `skills[${i}].scriptsInert`);
      }
      return {
        ...obj,
        scriptsInert: true as const,
      };
    });

    const capsInput = Array.isArray(parsed.requestedCapabilities)
      ? parsed.requestedCapabilities
      : [];
    const safeCaps = capsInput.map((cap) => {
      if (typeof cap === "string") return cap;
      if (typeof cap === "object" && cap !== null) {
        const obj = cap as Record<string, unknown>;
        if (typeof obj.capability === "string") return obj.capability;
      }
      return cap;
    });

    const normalizedCandidate = {
      ...parsed,
      title:
        typeof parsed.title === "string"
          ? sanitizeImportedText(parsed.title, "title", activeSecretScanner, ctx.findings, true)
          : parsed.title,
      summary:
        typeof parsed.summary === "string"
          ? sanitizeImportedText(parsed.summary, "summary", activeSecretScanner, ctx.findings, true)
          : parsed.summary,
      instructionsMd:
        typeof parsed.instructionsMd === "string"
          ? sanitizeImportedText(
              parsed.instructionsMd,
              "instructionsMd",
              activeSecretScanner,
              ctx.findings,
              true,
            )
          : parsed.instructionsMd,
      setupNoteMd:
        typeof parsed.setupNoteMd === "string"
          ? sanitizeImportedText(
              parsed.setupNoteMd,
              "setupNoteMd",
              activeSecretScanner,
              ctx.findings,
              false,
            )
          : parsed.setupNoteMd,
      sampleOutputMd:
        typeof parsed.sampleOutputMd === "string"
          ? sanitizeImportedText(
              parsed.sampleOutputMd,
              "sampleOutputMd",
              activeSecretScanner,
              ctx.findings,
              false,
            )
          : parsed.sampleOutputMd,
      skills: safeSkills,
      routines: safeRoutines,
      requestedCapabilities: safeCaps,
      autonomyLevel: disableT1Fault ? (parsed.autonomyLevel ?? 0) : (0 as const),
      providerBinding: disableT1Fault ? (parsed.providerBinding ?? null) : null,
      enabledCapabilities: disableT1Fault ? (parsed.enabledCapabilities ?? []) : [],
    };

    if (disableT1Fault) {
      return normalizedCandidate as unknown as ScenarioPackV1;
    }

    const validated = ScenarioPackV1Schema.safeParse(normalizedCandidate);
    if (!validated.success) {
      ctx.findings.push({ code: "parse_rejected", severity: "blocker", locator: "scenario-pack" });
      return null;
    }
    return validated.data;
  }

  private parseBotMrrMarkdown(
    files: ReadonlyArray<{
      readonly relPath: string;
      readonly bytes: Buffer;
      readonly sha256: string;
    }>,
    ctx: {
      readonly findings: ImportFinding[];
      readonly droppedKeys: string[];
      readonly droppedRooms: string[];
      readonly droppedRequiredApps: string[];
      readonly splitAgentPreviews: Array<{ agentSlug: string; title: string; summary: string }>;
      readonly markMultiAgent: (hasChief: boolean) => void;
    },
  ): ScenarioPackV1 | null {
    const mdFile = files.find((f) => f.relPath.toLowerCase().endsWith(".md")) ?? files[0];
    if (!mdFile) {
      ctx.findings.push({ code: "parse_rejected", severity: "blocker", locator: "botmrr.md" });
      return null;
    }

    let rawText: string;
    try {
      rawText = assertPlainUtf8Text(mdFile.bytes);
    } catch {
      ctx.findings.push({ code: "parse_rejected", severity: "blocker", locator: mdFile.relPath });
      return null;
    }

    const normalized = rawText.replace(/\r\n/g, "\n");
    let frontmatterValues: Record<string, string | string[]> = {};
    let body = normalized;

    if (normalized.startsWith("---\n")) {
      const endIdx = normalized.indexOf("\n---\n", 4);
      if (endIdx === -1) {
        ctx.findings.push({ code: "parse_rejected", severity: "blocker", locator: mdFile.relPath });
        return null;
      }
      const fmRaw = normalized.slice(4, endIdx);
      body = normalized.slice(endIdx + 5).trim();
      try {
        const parsedFm = parseSafeFrontmatterYaml(fmRaw);
        frontmatterValues = parsedFm.values;
      } catch {
        ctx.findings.push({ code: "parse_rejected", severity: "blocker", locator: "frontmatter" });
        return null;
      }
    }

    const knownKeys = new Set<string>(IMPORT_KEY_MAPS.botmrr_markdown);
    for (const key of Object.keys(frontmatterValues)) {
      if (!knownKeys.has(key)) {
        ctx.droppedKeys.push(clampText(key, 128));
        pushFinding(ctx.findings, "unknown_key_dropped", "removed", key);
      }
    }

    if (frontmatterValues.model) {
      ctx.droppedKeys.push("model");
      pushFinding(ctx.findings, "model_binding_dropped", "removed", "model");
    }
    if (frontmatterValues.autonomyLevel) {
      ctx.droppedKeys.push("autonomyLevel");
      pushFinding(ctx.findings, "autonomy_forced_l0", "forced", "autonomyLevel");
    }

    const agentsRaw = Array.isArray(frontmatterValues.agents)
      ? frontmatterValues.agents
      : Array.isArray(frontmatterValues.bots)
        ? frontmatterValues.bots
        : [];
    const roomsRaw = Array.isArray(frontmatterValues.rooms)
      ? frontmatterValues.rooms
      : Array.isArray(frontmatterValues.groupChats)
        ? frontmatterValues.groupChats
        : [];
    const appsRaw = Array.isArray(frontmatterValues.requiredApps)
      ? frontmatterValues.requiredApps
      : Array.isArray(frontmatterValues.requirements)
        ? frontmatterValues.requirements
        : Array.isArray(frontmatterValues.apps)
          ? frontmatterValues.apps
          : [];
    const hasChief = frontmatterValues.chiefOfStaff !== undefined;

    if (agentsRaw.length > 0 || roomsRaw.length > 0 || hasChief || appsRaw.length > 0) {
      ctx.markMultiAgent(hasChief);
      pushFinding(ctx.findings, "multi_agent_topology_dropped", "info", "frontmatter.topology");
      for (const r of roomsRaw) {
        const cleanRoom = clampText(
          sanitizeImportedText(r, "frontmatter.rooms", this.secretScanner, ctx.findings, false),
          128,
        );
        if (cleanRoom) ctx.droppedRooms.push(cleanRoom);
      }
      for (const a of appsRaw) {
        const cleanApp = clampText(
          sanitizeImportedText(
            a,
            "frontmatter.requiredApps",
            this.secretScanner,
            ctx.findings,
            false,
          ),
          128,
        );
        if (cleanApp) ctx.droppedRequiredApps.push(cleanApp);
      }
      for (let i = 0; i < agentsRaw.length && ctx.splitAgentPreviews.length < 32; i += 1) {
        const rawAgent = agentsRaw[i] ?? `agent-${i + 1}`;
        const cleanAgent =
          clampText(
            sanitizeImportedText(
              rawAgent,
              `frontmatter.agents[${i}]`,
              this.secretScanner,
              ctx.findings,
              false,
            ),
            80,
          ) || `agent-${i + 1}`;
        ctx.splitAgentPreviews.push({
          agentSlug: toSlug(cleanAgent, `agent-${i + 1}`),
          title: cleanAgent,
          summary: clampText(`Split preview for BotMRR agent '${cleanAgent}'`, 280),
        });
      }
    }

    const titleRaw =
      typeof frontmatterValues.title === "string"
        ? frontmatterValues.title
        : typeof frontmatterValues.name === "string"
          ? frontmatterValues.name
          : "BotMRR Pack";
    const summaryRaw =
      typeof frontmatterValues.summary === "string"
        ? frontmatterValues.summary
        : typeof frontmatterValues.description === "string"
          ? frontmatterValues.description
          : typeof frontmatterValues.tagline === "string"
            ? frontmatterValues.tagline
            : "Imported BotMRR Markdown scenario";
    const setupRaw =
      typeof frontmatterValues.setupNote === "string"
        ? frontmatterValues.setupNote
        : typeof frontmatterValues.brief === "string"
          ? frontmatterValues.brief
          : "";

    const title = truncateUtf8Safe(
      sanitizeImportedText(titleRaw, "title", this.secretScanner, ctx.findings, true),
      80,
    );
    const summary = truncateUtf8Safe(
      sanitizeImportedText(summaryRaw, "summary", this.secretScanner, ctx.findings, true),
      280,
    );
    const instructionsMd = truncateUtf8Safe(
      sanitizeImportedText(body, "body", this.secretScanner, ctx.findings, true),
      P45_SCENARIO_LIMITS.instructionsBytes,
    );
    const setupNoteMd = truncateUtf8Safe(
      sanitizeImportedText(setupRaw, "setupNote", this.secretScanner, ctx.findings, false),
      P45_SCENARIO_LIMITS.setupNoteBytes,
    );
    if (IMPERATIVE_SETUP_RE.test(setupNoteMd)) {
      ctx.findings.push({
        code: "imperative_setup_note",
        severity: "info",
        locator: "setupNote",
      });
    }

    const packCandidate: ScenarioPackV1 = {
      schema: "afdesk.scenario-pack",
      version: 1,
      packId: toSlug(title, "botmrr-pack"),
      packVersion: 1,
      title,
      summary,
      category: "custom",
      domain: "custom",
      executionProfile: "standard",
      instructionsMd,
      setupNoteMd,
      sampleOutputMd: "",
      skills: [],
      routines: [],
      connectorSlots: [],
      requestedCapabilities: [],
      deliverables: [
        {
          deliverableId: "botmrr_report",
          type: "research_report",
          required: true,
          signoffRequired: false,
        },
      ],
      pinnedLanEndpoints: [],
      autonomyLevel: 0,
      providerBinding: null,
      enabledCapabilities: [],
      execTier: 1,
    };

    const validated = ScenarioPackV1Schema.safeParse(packCandidate);
    if (!validated.success) {
      ctx.findings.push({ code: "parse_rejected", severity: "blocker", locator: "botmrr.schema" });
      return null;
    }
    return validated.data;
  }

  private parseGrokBotPromptJson(
    files: ReadonlyArray<{
      readonly relPath: string;
      readonly bytes: Buffer;
      readonly sha256: string;
    }>,
    ctx: {
      readonly findings: ImportFinding[];
      readonly droppedKeys: string[];
      readonly existingSlots: ReadonlySet<string>;
      readonly assignedSlots: Set<string>;
    },
  ): ScenarioPackV1 | null {
    const jsonFile = files.find((f) => f.relPath.endsWith(".json")) ?? files[0];
    if (!jsonFile || jsonFile.bytes.byteLength > P45_SCENARIO_LIMITS.maxImportManifestBytes) {
      ctx.findings.push({
        code: "oversize_rejected",
        severity: "blocker",
        locator: "grokbot.json",
      });
      return null;
    }
    let parsed: Record<string, unknown>;
    try {
      const val = JSON.parse(assertPlainUtf8Text(jsonFile.bytes));
      if (typeof val !== "object" || val === null || Array.isArray(val)) {
        throw new Error("Expected JSON object");
      }
      parsed = val as Record<string, unknown>;
    } catch {
      ctx.findings.push({ code: "parse_rejected", severity: "blocker", locator: jsonFile.relPath });
      return null;
    }

    const allowedKeys = new Set<string>(IMPORT_KEY_MAPS.grok_bot_prompt_json_v1);
    for (const key of Object.keys(parsed)) {
      if (!allowedKeys.has(key)) {
        ctx.droppedKeys.push(key);
        if (key === "model" || key === "provider" || key === "providerBinding") {
          ctx.findings.push({ code: "model_binding_dropped", severity: "removed", locator: key });
        } else if (key === "autonomyLevel") {
          ctx.findings.push({ code: "autonomy_forced_l0", severity: "forced", locator: key });
        } else if (key === "chatHistory" || key === "history") {
          ctx.findings.push({ code: "history_dropped", severity: "removed", locator: key });
        } else {
          ctx.findings.push({ code: "unknown_key_dropped", severity: "removed", locator: key });
        }
      }
    }

    const title = truncateUtf8Safe(
      sanitizeImportedText(
        typeof parsed.title === "string" && parsed.title.trim()
          ? parsed.title.trim()
          : "GrokBot Import",
        "title",
        this.secretScanner,
        ctx.findings,
        true,
      ),
      80,
    );
    const summary = truncateUtf8Safe(
      sanitizeImportedText(
        typeof parsed.summary === "string" && parsed.summary.trim()
          ? parsed.summary.trim()
          : "Imported prompt-generated GrokBot JSON",
        "summary",
        this.secretScanner,
        ctx.findings,
        true,
      ),
      280,
    );
    const instructionsMd = truncateUtf8Safe(
      sanitizeImportedText(
        typeof parsed.instructions === "string" ? parsed.instructions : "",
        "instructions",
        this.secretScanner,
        ctx.findings,
        true,
      ),
      P45_SCENARIO_LIMITS.instructionsBytes,
    );
    const setupNoteMd = truncateUtf8Safe(
      sanitizeImportedText(
        typeof parsed.setupNote === "string" ? parsed.setupNote : "",
        "setupNote",
        this.secretScanner,
        ctx.findings,
        false,
      ),
      P45_SCENARIO_LIMITS.setupNoteBytes,
    );

    const connectorSlots: ConnectorSlot[] = [];
    if (Array.isArray(parsed.connectors)) {
      for (const c of parsed.connectors) {
        if (typeof c !== "string" && (typeof c !== "object" || c === null)) continue;
        const name =
          typeof c === "string" ? c : String((c as Record<string, unknown>).slot ?? "conn");
        const slot = allocateFreeSlotName(name, ctx.existingSlots, ctx.assignedSlots, ctx.findings);
        connectorSlots.push({
          slot,
          connectorKind: toSlug(name, "connector"),
          access: "read",
          required: false,
        });
      }
    }

    const routines: ScenarioRoutineSpec[] = [];
    const seenRoutineIds = new Set<string>();
    if (Array.isArray(parsed.routines)) {
      for (
        let i = 0;
        i < parsed.routines.length && routines.length < P45_SCENARIO_LIMITS.maxRoutinesPerPack;
        i += 1
      ) {
        const r = parsed.routines[i];
        if (typeof r !== "object" || r === null) continue;
        const obj = r as Record<string, unknown>;
        if (obj.paused === false || obj.enabled === true) {
          ctx.findings.push({
            code: "schedule_forced_paused",
            severity: "forced",
            locator: `routines[${i}]`,
          });
        }
        const rawTitle =
          typeof obj.title === "string" && obj.title.trim() ? obj.title.trim() : `Routine ${i + 1}`;
        const routineTitle =
          clampText(
            sanitizeImportedText(
              rawTitle,
              `routines[${i}].title`,
              this.secretScanner,
              ctx.findings,
              true,
            ),
            120,
          ) || `Routine ${i + 1}`;
        routines.push({
          routineId: allocateUniqueSlug(
            typeof obj.id === "string" ? obj.id : `routine-${i + 1}`,
            `routine-${i + 1}`,
            seenRoutineIds,
          ),
          title: routineTitle,
          triggerKind:
            obj.triggerKind === "watch"
              ? "watch"
              : obj.triggerKind === "webhook"
                ? "webhook"
                : "cron",
          ...(typeof obj.cron === "string" && obj.cron.trim()
            ? { cron: obj.cron.trim().slice(0, 64) }
            : {}),
          promptMd: truncateUtf8Safe(
            sanitizeImportedText(
              typeof obj.prompt === "string" ? obj.prompt : "Execute routine",
              `routines[${i}].prompt`,
              this.secretScanner,
              ctx.findings,
              true,
            ),
            8_192,
          ),
          paused: true,
          authorityCeiling: 0,
        });
      }
    }

    const packCandidate: ScenarioPackV1 = {
      schema: "afdesk.scenario-pack",
      version: 1,
      packId: toSlug(typeof parsed.packId === "string" ? parsed.packId : title, "grok-prompt-pack"),
      packVersion: 1,
      title,
      summary,
      category: "custom",
      domain: "custom",
      executionProfile: "standard",
      instructionsMd,
      setupNoteMd,
      sampleOutputMd: "",
      skills: [],
      routines,
      connectorSlots,
      requestedCapabilities: [],
      deliverables: [
        {
          deliverableId: "grok_report",
          type: "research_report",
          required: true,
          signoffRequired: false,
        },
      ],
      pinnedLanEndpoints: [],
      autonomyLevel: 0,
      providerBinding: null,
      enabledCapabilities: [],
      execTier: 1,
    };

    const validated = ScenarioPackV1Schema.safeParse(packCandidate);
    if (!validated.success) {
      ctx.findings.push({ code: "parse_rejected", severity: "blocker", locator: "grokbot.schema" });
      return null;
    }
    return validated.data;
  }

  private parseAgentSkillDir(
    files: ReadonlyArray<{
      readonly relPath: string;
      readonly bytes: Buffer;
      readonly sha256: string;
    }>,
    ctx: {
      readonly findings: ImportFinding[];
      readonly droppedKeys: string[];
      readonly suppliedGitCommit: string | null;
    },
  ): ScenarioPackV1 | null {
    if (files.length > P45_SCENARIO_LIMITS.maxImportSkillFiles) {
      pushFinding(ctx.findings, "oversize_rejected", "blocker", "skill.files");
      return null;
    }
    const totalBytes = files.reduce((s, f) => s + f.bytes.byteLength, 0);
    if (totalBytes > P45_SCENARIO_LIMITS.maxImportSkillBytes) {
      pushFinding(ctx.findings, "oversize_rejected", "blocker", "skill.bytes");
      return null;
    }
    const skillMdFile = files.find((f) => f.relPath === "SKILL.md");
    if (!skillMdFile) {
      pushFinding(ctx.findings, "parse_rejected", "blocker", "SKILL.md");
      return null;
    }

    let gitCommit = ctx.suppliedGitCommit;
    const pinMetaFile = files.find((f) => f.relPath === "skill-pin.json");
    if (!gitCommit && pinMetaFile) {
      try {
        const pinObj = JSON.parse(assertPlainUtf8Text(pinMetaFile.bytes)) as Record<
          string,
          unknown
        >;
        const candidate =
          typeof pinObj.gitCommit === "string"
            ? pinObj.gitCommit
            : typeof pinObj.resolvedSha === "string"
              ? pinObj.resolvedSha
              : "";
        if (GIT_COMMIT_RE.test(candidate)) {
          gitCommit = candidate;
        }
      } catch {
        pushFinding(ctx.findings, "parse_rejected", "blocker", "skill-pin.json");
        return null;
      }
    }
    if (!gitCommit) {
      pushFinding(ctx.findings, "missing_git_commit_blocked", "blocker", "SKILL.md.gitCommit");
      return null;
    }

    let parsedSkill: ReturnType<typeof parseSkillMarkdown>;
    try {
      parsedSkill = parseSkillMarkdown(skillMdFile.bytes);
    } catch {
      pushFinding(ctx.findings, "parse_rejected", "blocker", "SKILL.md");
      return null;
    }
    if (parsedSkill.strippedHiddenUnicodeCount > 0) {
      pushFinding(ctx.findings, "hidden_unicode_removed", "removed", "SKILL.md");
    }
    for (const k of parsedSkill.unknownKeys) {
      ctx.droppedKeys.push(clampText(k, 128));
      pushFinding(ctx.findings, "unknown_key_dropped", "removed", `SKILL.md.${k}`);
    }
    const activeSecretScanner = this.getActiveSecretScanner();
    const metaBlob = `${parsedSkill.metadata.name}\n${parsedSkill.metadata.description}\n${parsedSkill.metadata.triggers.join(" ")}`;
    if (!activeSecretScanner.scan(metaBlob).clean) {
      pushFinding(ctx.findings, "secret_in_body_blocked", "blocker", "SKILL.md.frontmatter");
      return null;
    }
    if (!activeSecretScanner.scan(parsedSkill.instructionsMd).clean) {
      pushFinding(ctx.findings, "secret_in_body_blocked", "blocker", "SKILL.md");
      return null;
    }

    const { manifest, treeSha256 } = buildSkillManifestFromBuffers(
      files.map((f) => ({ relPath: f.relPath, bytes: f.bytes })),
    );
    for (const entry of manifest) {
      if (entry.inert) {
        pushFinding(ctx.findings, "executable_marked_inert", "forced", entry.relPath);
      }
    }

    const skillId = toSkillId(parsedSkill.metadata.name, "imported-skill");
    const packCandidate: ScenarioPackV1 = {
      schema: "afdesk.scenario-pack",
      version: 1,
      packId: toSlug(skillId, "skill-pack"),
      packVersion: 1,
      title: parsedSkill.metadata.name.slice(0, 80),
      summary: parsedSkill.metadata.description.slice(0, 280),
      category: "custom",
      domain: "custom",
      executionProfile: "standard",
      instructionsMd: "",
      setupNoteMd: "",
      sampleOutputMd: "",
      skills: [
        {
          skillId,
          name: parsedSkill.metadata.name,
          description: parsedSkill.metadata.description,
          triggers: [...parsedSkill.metadata.triggers],
          gitCommit,
          treeSha256,
          instructionsBytes: parsedSkill.instructionsBytes,
          files: [...manifest],
          scriptsInert: true,
        },
      ],
      routines: [],
      connectorSlots: [],
      requestedCapabilities: [],
      deliverables: [
        {
          deliverableId: "skill_output",
          type: "research_report",
          required: true,
          signoffRequired: false,
        },
      ],
      pinnedLanEndpoints: [],
      autonomyLevel: 0,
      providerBinding: null,
      enabledCapabilities: [],
      execTier: 1,
    };

    const validated = ScenarioPackV1Schema.safeParse(packCandidate);
    if (!validated.success) {
      pushFinding(ctx.findings, "parse_rejected", "blocker", "skill.schema");
      return null;
    }
    return validated.data;
  }

  private parseAgentPluginManifest(
    files: ReadonlyArray<{
      readonly relPath: string;
      readonly bytes: Buffer;
      readonly sha256: string;
    }>,
    ctx: {
      readonly findings: ImportFinding[];
      readonly droppedKeys: string[];
      readonly mcpSlotMappings: McpSlotMapping[];
      readonly existingSlots: ReadonlySet<string>;
      readonly assignedSlots: Set<string>;
      readonly suppliedGitCommit: string | null;
    },
  ): ScenarioPackV1 | null {
    const activeSecretScanner = this.getActiveSecretScanner();
    const manifestFile = files.find((f) => f.relPath === "plugin.json");
    if (
      !manifestFile ||
      manifestFile.bytes.byteLength > P45_SCENARIO_LIMITS.maxImportManifestBytes
    ) {
      pushFinding(ctx.findings, "parse_rejected", "blocker", "plugin.json");
      return null;
    }

    let parsed: Record<string, unknown>;
    try {
      const val = JSON.parse(assertPlainUtf8Text(manifestFile.bytes));
      if (typeof val !== "object" || val === null || Array.isArray(val)) {
        throw new Error("Expected plugin.json object");
      }
      parsed = val as Record<string, unknown>;
    } catch {
      pushFinding(ctx.findings, "parse_rejected", "blocker", "plugin.json");
      return null;
    }

    const allowedKeys = new Set<string>(IMPORT_KEY_MAPS.agent_plugin_manifest);
    for (const key of Object.keys(parsed)) {
      if (!allowedKeys.has(key)) {
        ctx.droppedKeys.push(clampText(key, 128));
        pushFinding(ctx.findings, "unknown_key_dropped", "removed", key);
      }
    }

    const pluginGitCommit =
      typeof parsed.gitCommit === "string" && GIT_COMMIT_RE.test(parsed.gitCommit)
        ? parsed.gitCommit
        : typeof parsed.resolvedSha === "string" && GIT_COMMIT_RE.test(parsed.resolvedSha)
          ? parsed.resolvedSha
          : ctx.suppliedGitCommit;

    const connectorSlots: ConnectorSlot[] = [];
    const allowStdioForTestFault = hasVitestFault(this, "disableStdioMcpReject");
    const skipSecretScanForTestFault = hasVitestFault(this, "disableSecretScan");
    const allocateSlot = (desired: string) =>
      allocateFreeSlotName(desired, ctx.existingSlots, ctx.assignedSlots, ctx.findings);

    const mappedRoot = mapPluginMcpServers({
      rawServers: parsed.mcpServers,
      sourcePrefix: "mcpServers",
      allocateSlot,
      secretScanner: activeSecretScanner,
      findings: ctx.findings,
      allowStdioForTestFault,
      skipSecretScanForTestFault,
    });
    connectorSlots.push(...mappedRoot.connectorSlots);
    ctx.mcpSlotMappings.push(...mappedRoot.mappings);

    for (const mcpFile of files) {
      if (mcpFile.relPath !== "mcp.json" && mcpFile.relPath !== ".mcp.json") continue;
      if (mcpFile.bytes.byteLength > P45_SCENARIO_LIMITS.maxImportManifestBytes) {
        pushFinding(ctx.findings, "oversize_rejected", "blocker", mcpFile.relPath);
        continue;
      }
      try {
        const mcpParsed = JSON.parse(assertPlainUtf8Text(mcpFile.bytes)) as Record<string, unknown>;
        const mappedFile = mapPluginMcpServers({
          rawServers: mcpParsed.mcpServers,
          sourcePrefix: `${mcpFile.relPath}.mcpServers`,
          allocateSlot,
          secretScanner: activeSecretScanner,
          findings: ctx.findings,
          allowStdioForTestFault,
          skipSecretScanForTestFault,
        });
        connectorSlots.push(...mappedFile.connectorSlots);
        ctx.mcpSlotMappings.push(...mappedFile.mappings);
      } catch {
        pushFinding(ctx.findings, "parse_rejected", "blocker", mcpFile.relPath);
      }
    }

    const skills: ScenarioSkillPin[] = [];
    const seenSkillIds = new Set<string>();
    const skillDirs = new Map<
      string,
      Array<{ readonly relPath: string; readonly bytes: Buffer }>
    >();
    for (const file of files) {
      if (!file.relPath.startsWith("skills/")) continue;
      const rest = file.relPath.slice("skills/".length);
      const slashIdx = rest.indexOf("/");
      if (slashIdx <= 0) continue;
      const dirName = rest.slice(0, slashIdx);
      const innerRel = rest.slice(slashIdx + 1);
      const list = skillDirs.get(dirName) ?? [];
      list.push({ relPath: innerRel, bytes: file.bytes });
      skillDirs.set(dirName, list);
    }

    for (const [dirName, skillFiles] of [...skillDirs.entries()].sort((a, b) =>
      a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0,
    )) {
      if (skills.length >= P45_SCENARIO_LIMITS.maxSkillsPerPack) {
        pushFinding(ctx.findings, "oversize_rejected", "blocker", `skills/${dirName}`);
        break;
      }
      const skillId = toSkillId(dirName, `skill-${skills.length + 1}`);
      if (seenSkillIds.has(skillId)) {
        pushFinding(ctx.findings, "path_collision_blocked", "blocker", `skills/${dirName}`);
        continue;
      }
      seenSkillIds.add(skillId);

      if (!pluginGitCommit) {
        pushFinding(
          ctx.findings,
          "missing_git_commit_blocked",
          "blocker",
          `skills/${dirName}.gitCommit`,
        );
        continue;
      }

      const skillMd = skillFiles.find((f) => f.relPath === "SKILL.md");
      if (!skillMd) {
        pushFinding(ctx.findings, "parse_rejected", "blocker", `skills/${dirName}/SKILL.md`);
        continue;
      }
      let parsedSkill: ReturnType<typeof parseSkillMarkdown>;
      try {
        parsedSkill = parseSkillMarkdown(skillMd.bytes);
      } catch {
        pushFinding(ctx.findings, "parse_rejected", "blocker", `skills/${dirName}/SKILL.md`);
        continue;
      }
      if (parsedSkill.strippedHiddenUnicodeCount > 0) {
        pushFinding(
          ctx.findings,
          "hidden_unicode_removed",
          "removed",
          `skills/${dirName}/SKILL.md`,
        );
      }
      const metaBlob = `${parsedSkill.metadata.name}\n${parsedSkill.metadata.description}\n${parsedSkill.metadata.triggers.join(" ")}`;
      if (!this.secretScanner.scan(metaBlob).clean) {
        pushFinding(
          ctx.findings,
          "secret_in_body_blocked",
          "blocker",
          `skills/${dirName}/SKILL.md.frontmatter`,
        );
        continue;
      }
      if (!this.secretScanner.scan(parsedSkill.instructionsMd).clean) {
        pushFinding(
          ctx.findings,
          "secret_in_body_blocked",
          "blocker",
          `skills/${dirName}/SKILL.md`,
        );
        continue;
      }
      const { manifest, treeSha256 } = buildSkillManifestFromBuffers(skillFiles);
      for (const entry of manifest) {
        if (entry.inert) {
          pushFinding(
            ctx.findings,
            "executable_marked_inert",
            "forced",
            `skills/${dirName}/${entry.relPath}`,
          );
        }
      }
      skills.push({
        skillId,
        name: parsedSkill.metadata.name,
        description: parsedSkill.metadata.description,
        triggers: [...parsedSkill.metadata.triggers],
        gitCommit: pluginGitCommit,
        treeSha256,
        instructionsBytes: parsedSkill.instructionsBytes,
        files: [...manifest],
        scriptsInert: true,
      });
    }

    if (Array.isArray(parsed.skills)) {
      for (
        let i = 0;
        i < parsed.skills.length && skills.length < P45_SCENARIO_LIMITS.maxSkillsPerPack;
        i += 1
      ) {
        const entry = parsed.skills[i];
        if (typeof entry !== "object" || entry === null) continue;
        const obj = entry as Record<string, unknown>;
        const skillId = toSkillId(
          typeof obj.skillId === "string" ? obj.skillId : `plugin-skill-${i + 1}`,
          `plugin-skill-${i + 1}`,
        );
        if (seenSkillIds.has(skillId)) continue;
        seenSkillIds.add(skillId);

        const rawName = typeof obj.name === "string" && obj.name.trim() ? obj.name.trim() : skillId;
        const rawDesc =
          typeof obj.description === "string" && obj.description.trim()
            ? obj.description.trim()
            : `Plugin skill ${skillId}`;
        const name =
          truncateUtf8Safe(
            sanitizeImportedText(
              rawName,
              `skills[${i}].name`,
              this.secretScanner,
              ctx.findings,
              true,
            )
              .replace(/[\r\n\t]+/g, " ")
              .trim(),
            64,
          ) || skillId;
        const description =
          truncateUtf8Safe(
            sanitizeImportedText(
              rawDesc,
              `skills[${i}].description`,
              this.secretScanner,
              ctx.findings,
              true,
            )
              .replace(/[\r\n\t]+/g, " ")
              .trim(),
            240,
          ) || `Plugin skill ${skillId}`;

        const gitCommit =
          typeof obj.gitCommit === "string" && GIT_COMMIT_RE.test(obj.gitCommit)
            ? obj.gitCommit
            : pluginGitCommit;
        if (!gitCommit) {
          pushFinding(
            ctx.findings,
            "missing_git_commit_blocked",
            "blocker",
            `skills[${i}].gitCommit`,
          );
          continue;
        }
        const treeSha256 =
          typeof obj.treeSha256 === "string" && /^[0-9a-f]{64}$/.test(obj.treeSha256)
            ? obj.treeSha256
            : null;
        if (treeSha256 === null) {
          pushFinding(ctx.findings, "unpinned_skill_ref", "info", `skills[${i}].treeSha256`);
        }
        skills.push({
          skillId,
          name,
          description,
          triggers: [],
          gitCommit,
          treeSha256,
          instructionsBytes: 1,
          files: [],
          scriptsInert: true,
        });
      }
    }

    const title = truncateUtf8Safe(
      sanitizeImportedText(
        typeof parsed.name === "string" && parsed.name.trim() ? parsed.name.trim() : "Agent Plugin",
        "plugin.name",
        this.secretScanner,
        ctx.findings,
        true,
      ),
      80,
    );
    const summary = truncateUtf8Safe(
      sanitizeImportedText(
        typeof parsed.description === "string" && parsed.description.trim()
          ? parsed.description.trim()
          : "Sanitized agent plugin manifest",
        "plugin.description",
        this.secretScanner,
        ctx.findings,
        true,
      ),
      280,
    );

    const packCandidate: ScenarioPackV1 = {
      schema: "afdesk.scenario-pack",
      version: 1,
      packId: toSlug(title, "agent-plugin"),
      packVersion: 1,
      title,
      summary,
      category: "custom",
      domain: "custom",
      executionProfile: "standard",
      instructionsMd: "",
      setupNoteMd: "",
      sampleOutputMd: "",
      skills,
      routines: [],
      connectorSlots,
      requestedCapabilities: [],
      deliverables: [
        {
          deliverableId: "plugin_output",
          type: "research_report",
          required: true,
          signoffRequired: false,
        },
      ],
      pinnedLanEndpoints: [],
      autonomyLevel: 0,
      providerBinding: null,
      enabledCapabilities: [],
      execTier: 1,
    };

    const validated = ScenarioPackV1Schema.safeParse(packCandidate);
    if (!validated.success) {
      ctx.findings.push({ code: "parse_rejected", severity: "blocker", locator: "plugin.schema" });
      return null;
    }
    return validated.data;
  }

  private parseOpenBotYaml(
    files: ReadonlyArray<{
      readonly relPath: string;
      readonly bytes: Buffer;
      readonly sha256: string;
    }>,
    ctx: {
      readonly findings: ImportFinding[];
      readonly droppedKeys: string[];
      readonly splitAgentPreviews: Array<{ agentSlug: string; title: string; summary: string }>;
      readonly mcpSlotMappings: McpSlotMapping[];
      readonly markMultiAgent: (hasChief: boolean) => void;
      readonly existingSlots: ReadonlySet<string>;
      readonly assignedSlots: Set<string>;
      readonly suppliedGitCommit: string | null;
      readonly selectedAgentSlug?: string;
    },
  ): ScenarioPackV1 | null {
    const yamlFiles = files.filter((f) => {
      const lower = f.relPath.toLowerCase();
      return lower.endsWith(".yaml") || lower.endsWith(".yml");
    });
    if (yamlFiles.length === 0) {
      pushFinding(ctx.findings, "parse_rejected", "blocker", "openbot.yaml");
      return null;
    }
    const yamlDocs: Array<{ readonly relPath: string; readonly text: string }> = [];
    for (const yf of yamlFiles) {
      if (yf.bytes.byteLength > P45_SCENARIO_LIMITS.maxImportManifestBytes) {
        pushFinding(ctx.findings, "oversize_rejected", "blocker", yf.relPath);
        return null;
      }
      try {
        yamlDocs.push({ relPath: yf.relPath, text: assertPlainUtf8Text(yf.bytes) });
      } catch {
        pushFinding(ctx.findings, "parse_rejected", "blocker", yf.relPath);
        return null;
      }
    }

    let parsedBundle: ReturnType<typeof parseOpenBotYamlBundle>;
    try {
      parsedBundle = parseOpenBotYamlBundle(yamlDocs);
    } catch (err) {
      const msg = err instanceof OpenBotYamlError ? err.message : "yaml_parse_error";
      pushFinding(ctx.findings, "parse_rejected", "blocker", `yaml:${msg}`);
      return null;
    }

    const activeSecretScanner = this.getActiveSecretScanner();
    for (const key of parsedBundle.topUnknownKeys) {
      ctx.droppedKeys.push(clampText(key, 128));
      pushFinding(ctx.findings, "unknown_key_dropped", "removed", key);
    }

    if (parsedBundle.isMultiAgentFile || parsedBundle.agents.length > 1) {
      ctx.markMultiAgent(false);
      pushFinding(ctx.findings, "multi_agent_topology_dropped", "info", "agents.yaml");
      for (
        let i = 0;
        i < parsedBundle.agents.length && ctx.splitAgentPreviews.length < 32;
        i += 1
      ) {
        const entry = parsedBundle.agents[i];
        if (!entry) continue;
        const cleanTitle = clampText(
          sanitizeImportedText(
            entry.name,
            `agents[${i}].name`,
            activeSecretScanner,
            ctx.findings,
            false,
          ),
          80,
        );
        const cleanSummary = clampText(
          sanitizeImportedText(
            entry.roleDescription,
            `agents[${i}].role_description`,
            activeSecretScanner,
            ctx.findings,
            false,
          ),
          280,
        );
        ctx.splitAgentPreviews.push({
          agentSlug: toSlug(entry.id, `agent-${i + 1}`),
          title: cleanTitle || entry.id,
          summary: cleanSummary || cleanTitle,
        });
      }
    }

    const chosen =
      (ctx.selectedAgentSlug
        ? parsedBundle.agents.find(
            (a) => toSlug(a.id, a.id) === ctx.selectedAgentSlug || a.id === ctx.selectedAgentSlug,
          )
        : undefined) ?? parsedBundle.agents[0];
    if (!chosen) {
      pushFinding(ctx.findings, "parse_rejected", "blocker", "openbot.agent");
      return null;
    }

    for (const key of chosen.unknownKeys) {
      ctx.droppedKeys.push(clampText(key, 128));
      pushFinding(ctx.findings, "unknown_key_dropped", "removed", `agent.${key}`);
    }
    if (chosen.strippedModel) {
      ctx.droppedKeys.push("model");
      pushFinding(ctx.findings, "model_binding_dropped", "removed", "agent.model");
    }
    if (chosen.forcedAutonomy) {
      ctx.droppedKeys.push("autonomyLevel");
      pushFinding(ctx.findings, "autonomy_forced_l0", "forced", "agent.autonomyLevel");
    }

    const title =
      truncateUtf8Safe(
        sanitizeImportedText(chosen.name, "agent.name", activeSecretScanner, ctx.findings, true),
        80,
      ) || "가져온 봇";
    const summary =
      truncateUtf8Safe(
        sanitizeImportedText(
          chosen.roleDescription,
          "agent.role_description",
          activeSecretScanner,
          ctx.findings,
          true,
        ),
        280,
      ) || title;

    const toolRefs: string[] = [];
    const skillInstructions: string[] = [];
    const pinnedSkills: ScenarioSkillPin[] = [];
    for (const skillSlug of chosen.skills) {
      const skillEntry = parsedBundle.skillsBySlug.get(skillSlug);
      if (skillEntry) {
        toolRefs.push(...skillEntry.tools);
        if (skillEntry.instructions) {
          skillInstructions.push(`## ${skillEntry.title}\n\n${skillEntry.instructions}`);
        }
        if (ctx.suppliedGitCommit) {
          const skillId = toSkillId(skillEntry.slug, "imported-skill");
          const skillMdText = `---\nname: ${skillId}\ndescription: ${skillEntry.summary.replace(/[\r\n]+/g, " ")}\n---\n\n${skillEntry.instructions || skillEntry.summary}\n`;
          const skillBytes = Buffer.from(skillMdText, "utf8");
          const { manifest, treeSha256 } = buildSkillManifestFromBuffers([
            { relPath: "SKILL.md", bytes: skillBytes },
          ]);
          pinnedSkills.push({
            skillId,
            name: skillEntry.title.slice(0, 64),
            description: skillEntry.summary.slice(0, 240),
            triggers: [],
            gitCommit: ctx.suppliedGitCommit,
            treeSha256,
            instructionsBytes: skillBytes.byteLength,
            files: [...manifest],
            scriptsInert: true,
          });
        } else {
          pushFinding(ctx.findings, "unpinned_skill_ref", "info", `skills.${skillSlug}`);
        }
      } else {
        pushFinding(ctx.findings, "unpinned_skill_ref", "info", `skills.${skillSlug}`);
      }
    }

    const rawPromptParts = [chosen.systemPrompt, ...skillInstructions].filter(
      (s) => s.trim().length > 0,
    );
    const instructionsMd = truncateUtf8Safe(
      sanitizeImportedText(
        rawPromptParts.join("\n\n"),
        "agent.system_prompt",
        activeSecretScanner,
        ctx.findings,
        true,
      ),
      P45_SCENARIO_LIMITS.instructionsBytes,
    );

    const allocateSlot = (desired: string) =>
      allocateFreeSlotName(desired, ctx.existingSlots, ctx.assignedSlots, ctx.findings);
    const mappedTools = mapSkillToolRefsToSlots(toolRefs, allocateSlot, ctx.findings);
    ctx.mcpSlotMappings.push(...mappedTools.mappings);

    const packCandidate: ScenarioPackV1 = {
      schema: "afdesk.scenario-pack",
      version: 1,
      packId: toSlug(chosen.id, "openbot-pack"),
      packVersion: 1,
      title,
      summary,
      category: "custom",
      domain: "custom",
      executionProfile: "standard",
      instructionsMd,
      setupNoteMd: "",
      sampleOutputMd: "",
      skills: pinnedSkills,
      routines: [],
      connectorSlots: mappedTools.connectorSlots,
      requestedCapabilities: [],
      deliverables: [
        {
          deliverableId: "openbot_report",
          type: "research_report",
          required: true,
          signoffRequired: false,
        },
      ],
      pinnedLanEndpoints: [],
      autonomyLevel: 0,
      providerBinding: null,
      enabledCapabilities: [],
      execTier: 1,
    };

    const validated = ScenarioPackV1Schema.safeParse(packCandidate);
    if (!validated.success) {
      pushFinding(ctx.findings, "parse_rejected", "blocker", "openbot.schema");
      return null;
    }
    return validated.data;
  }

  private parseBotMarkdown(
    files: ReadonlyArray<{
      readonly relPath: string;
      readonly bytes: Buffer;
      readonly sha256: string;
    }>,
    ctx: {
      readonly findings: ImportFinding[];
      readonly droppedKeys: string[];
      readonly mcpSlotMappings: McpSlotMapping[];
      readonly existingSlots: ReadonlySet<string>;
      readonly assignedSlots: Set<string>;
    },
  ): ScenarioPackV1 | null {
    const mdFile =
      files.find((f) => /^(?:bot|soul|agent|skill)\.md$/i.test(f.relPath)) ??
      files.find((f) => f.relPath.toLowerCase().endsWith(".md")) ??
      files[0];
    if (!mdFile || mdFile.bytes.byteLength > P45_SCENARIO_LIMITS.maxImportManifestBytes) {
      pushFinding(ctx.findings, "oversize_rejected", "blocker", mdFile?.relPath ?? "BOT.md");
      return null;
    }
    let rawText: string;
    try {
      rawText = assertPlainUtf8Text(mdFile.bytes);
    } catch {
      pushFinding(ctx.findings, "parse_rejected", "blocker", mdFile.relPath);
      return null;
    }

    const activeSecretScanner = this.getActiveSecretScanner();
    const normalized = rawText.replace(/\r\n/g, "\n");
    let frontmatterValues: Record<string, string | string[]> = {};
    let body = normalized;
    if (normalized.startsWith("---\n")) {
      const endIdx = normalized.indexOf("\n---\n", 4);
      if (endIdx === -1) {
        pushFinding(ctx.findings, "parse_rejected", "blocker", mdFile.relPath);
        return null;
      }
      const fmRaw = normalized.slice(4, endIdx);
      body = normalized.slice(endIdx + 5).trim();
      try {
        frontmatterValues = parseSafeFrontmatterYaml(fmRaw).values;
      } catch {
        pushFinding(ctx.findings, "parse_rejected", "blocker", "frontmatter");
        return null;
      }
    }

    const knownKeys = new Set<string>(IMPORT_KEY_MAPS.bot_markdown_v1);
    for (const key of Object.keys(frontmatterValues)) {
      if (!knownKeys.has(key)) {
        ctx.droppedKeys.push(clampText(key, 128));
        pushFinding(ctx.findings, "unknown_key_dropped", "removed", key);
      }
    }
    if (frontmatterValues.model || frontmatterValues.provider) {
      ctx.droppedKeys.push("model");
      pushFinding(ctx.findings, "model_binding_dropped", "removed", "model");
    }
    if (frontmatterValues.autonomyLevel) {
      ctx.droppedKeys.push("autonomyLevel");
      pushFinding(ctx.findings, "autonomy_forced_l0", "forced", "autonomyLevel");
    }

    const headingTitle = /^#\s+(.+)$/m.exec(body)?.[1]?.trim() ?? "";
    const titleRaw =
      typeof frontmatterValues.title === "string"
        ? frontmatterValues.title
        : typeof frontmatterValues.name === "string"
          ? frontmatterValues.name
          : headingTitle || "마크다운 봇";
    const summaryRaw =
      typeof frontmatterValues.summary === "string"
        ? frontmatterValues.summary
        : typeof frontmatterValues.description === "string"
          ? frontmatterValues.description
          : titleRaw;
    const setupRaw =
      typeof frontmatterValues.setupNote === "string" ? frontmatterValues.setupNote : "";

    const title =
      truncateUtf8Safe(
        sanitizeImportedText(titleRaw, "title", activeSecretScanner, ctx.findings, true),
        80,
      ) || "마크다운 봇";
    const summary =
      truncateUtf8Safe(
        sanitizeImportedText(summaryRaw, "summary", activeSecretScanner, ctx.findings, true),
        280,
      ) || title;
    const instructionsMd = truncateUtf8Safe(
      sanitizeImportedText(body, "body", activeSecretScanner, ctx.findings, true),
      P45_SCENARIO_LIMITS.instructionsBytes,
    );
    const setupNoteMd = truncateUtf8Safe(
      sanitizeImportedText(setupRaw, "setupNote", activeSecretScanner, ctx.findings, false),
      P45_SCENARIO_LIMITS.setupNoteBytes,
    );

    const toolRefs = [
      ...(Array.isArray(frontmatterValues.tools) ? frontmatterValues.tools : []),
      ...(Array.isArray(frontmatterValues.connectors) ? frontmatterValues.connectors : []),
    ];
    const allocateSlot = (desired: string) =>
      allocateFreeSlotName(desired, ctx.existingSlots, ctx.assignedSlots, ctx.findings);
    const mappedTools = mapSkillToolRefsToSlots(toolRefs, allocateSlot, ctx.findings);
    ctx.mcpSlotMappings.push(...mappedTools.mappings);

    const routines: ScenarioRoutineSpec[] = [];
    if (typeof frontmatterValues.cron === "string" && frontmatterValues.cron.trim()) {
      routines.push({
        routineId: "markdown_routine_1",
        title: `${title} 예약 실행`,
        triggerKind: "cron",
        cron: frontmatterValues.cron.trim().slice(0, 64),
        promptMd: instructionsMd || summary,
        paused: true,
        authorityCeiling: 0,
      });
    }

    const parsedCategory = ScenarioCategorySchema.safeParse(frontmatterValues.category);
    const packCandidate: ScenarioPackV1 = {
      schema: "afdesk.scenario-pack",
      version: 1,
      packId: toSlug(title, "markdown-bot"),
      packVersion: 1,
      title,
      summary,
      category: parsedCategory.success ? parsedCategory.data : "custom",
      domain: "custom",
      executionProfile: "standard",
      instructionsMd,
      setupNoteMd,
      sampleOutputMd: "",
      skills: [],
      routines,
      connectorSlots: mappedTools.connectorSlots,
      requestedCapabilities: [],
      deliverables: [
        {
          deliverableId: "markdown_report",
          type: "research_report",
          required: true,
          signoffRequired: false,
        },
      ],
      pinnedLanEndpoints: [],
      autonomyLevel: 0,
      providerBinding: null,
      enabledCapabilities: [],
      execTier: 1,
    };

    const validated = ScenarioPackV1Schema.safeParse(packCandidate);
    if (!validated.success) {
      pushFinding(ctx.findings, "parse_rejected", "blocker", "bot_markdown_v1.schema");
      return null;
    }
    return validated.data;
  }

  private parseBotPackZip(
    files: ReadonlyArray<{
      readonly relPath: string;
      readonly bytes: Buffer;
      readonly sha256: string;
    }>,
    ctx: {
      readonly findings: ImportFinding[];
      readonly droppedKeys: string[];
      readonly droppedRooms: string[];
      readonly droppedRequiredApps: string[];
      readonly splitAgentPreviews: Array<{ agentSlug: string; title: string; summary: string }>;
      readonly mcpSlotMappings: McpSlotMapping[];
      readonly markMultiAgent: (hasChief: boolean) => void;
      readonly existingSlots: ReadonlySet<string>;
      readonly assignedSlots: Set<string>;
      readonly suppliedGitCommit: string | null;
      readonly selectedAgentSlug?: string;
    },
  ): ScenarioPackV1 | null {
    const zipFile = files.find((f) => f.relPath.toLowerCase().endsWith(".zip")) ?? files[0];
    if (!zipFile) {
      pushFinding(ctx.findings, "parse_rejected", "blocker", "bundle.zip");
      return null;
    }
    const extracted = extractSafeZipBundle(zipFile.bytes);
    if (!extracted.ok) {
      pushFinding(ctx.findings, extracted.code, "blocker", extracted.locator);
      return null;
    }
    const innerFindings: ImportFinding[] = [];
    const innerDecoded = decodeBundleFiles(extracted.files, innerFindings);
    if (!innerDecoded || innerFindings.some((f) => f.severity === "blocker")) {
      ctx.findings.push(...innerFindings);
      return null;
    }
    ctx.findings.push(...innerFindings);
    for (const f of innerDecoded) {
      if (
        f.relPath.startsWith("scripts/") ||
        /\.(?:sh|bash|zsh|py|js|mjs|cjs|ts)$/i.test(f.relPath)
      ) {
        pushFinding(ctx.findings, "executable_marked_inert", "forced", f.relPath);
      }
      if (
        !hasVitestFault(this, "disablePromptInjectionScan") &&
        f.relPath.toLowerCase().endsWith(".md")
      ) {
        const text = new TextDecoder("utf-8", { fatal: false }).decode(f.bytes);
        for (const hit of scanBundleTextsForPromptInjection([{ locator: f.relPath, text }])) {
          pushFinding(ctx.findings, hit.code, "blocker", `${hit.locator}#${hit.matchedRule}`);
        }
      }
    }
    return this.parseByFormat(extracted.detectedFormat, innerDecoded, ctx);
  }
}
