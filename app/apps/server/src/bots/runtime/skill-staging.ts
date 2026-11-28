import { execFileSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import {
  type McpSkillManifestWire,
  type VerifySkillManifestOutput,
  VerifySkillManifestOutputSchema,
} from "@codeden/contracts";
import { P45_SKILL_LIMITS, type SkillManifestEntry } from "@codeden/contracts/bots";
import * as providersPkg from "@codeden/providers";
import { isNativeCapabilityNegotiated } from "../../extensions/capability-gate";
import { consumeApprovalRecord } from "../core/bot-approvals-store";
import { isEstopFlagActive } from "../core/bot-validation";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";
import type { OutboundMcpClient } from "../mcp-client";
import {
  canonicalJson,
  defaultP45SecretScanner,
  type SecretScanPort,
  sha256Hex,
} from "../scenarios/scenario-ports";
import { SkillCatalogStore } from "../scenarios/skill-catalog-store";
import { parseSkillMarkdown } from "../scenarios/skill-frontmatter";
import {
  classifySkillFileRole,
  computeSkillTreeSha256,
  normalizeSkillRelPath,
} from "../scenarios/skill-tree-verify";
import { runInSavepointTx } from "./run-fsm";

export interface StagedSkillFile {
  readonly uri: string;
  readonly relPath: string;
  readonly role: SkillManifestEntry["role"];
  readonly sha256: string;
  readonly bytes: number;
  readonly contentBase64: string;
}

interface StagedSkillFilesEnvelope {
  readonly schema: 1;
  readonly routeMode: "native" | "shim";
  readonly shimId: string | null;
  readonly runId: string | null;
  readonly approvalId: string | null;
  readonly files: readonly StagedSkillFile[];
}

export interface StagedSkillRecord {
  readonly stagingId: string;
  readonly botId: string;
  readonly serverId: string;
  readonly skillUri: string;
  readonly manifestSha256: string;
  readonly treeSha256: string;
  readonly isDynamic: boolean;
  readonly routeMode: "native" | "shim";
  readonly shimId: string | null;
  readonly runId: string | null;
  readonly approvalId: string | null;
  readonly files: readonly StagedSkillFile[];
  readonly status: "staged" | "verified" | "rejected" | "promoted";
  readonly createdAt: number;
  readonly updatedAt: number;
}

export interface StageMcpSkillInput {
  readonly botId: string;
  readonly serverId: string;
  readonly skillUri: string;
  readonly extraResourceUris?: readonly string[];
  readonly routeMode?: "native" | "shim";
  readonly shimId?: string | null;
  readonly runId?: string | null;
  readonly approvalId?: string | null;
}

export type StageAndVerifyResult =
  | {
      readonly ok: true;
      readonly staged: StagedSkillRecord;
      readonly verification: VerifySkillManifestOutput;
    }
  | {
      readonly ok: false;
      readonly code: string;
      readonly staged?: StagedSkillRecord;
    };

export type PromoteStagedSkillResult =
  | {
      readonly ok: true;
      readonly skillId: string;
      readonly treeSha256: string;
      readonly isDynamic: boolean;
    }
  | {
      readonly ok: false;
      readonly code: string;
    };

const GIT_COMMIT_40_RE = /^[0-9a-f]{40}$/;

export function computeSkillPromotePayloadSha256(input: {
  readonly botId: string;
  readonly serverId: string;
  readonly skillUri: string;
  readonly manifestSha256: string;
  readonly treeSha256: string;
  readonly skillId: string;
  readonly gitCommit: string;
  readonly policyEpoch: number;
}): string {
  return sha256Hex(
    canonicalJson([
      "skill_stage_promote",
      input.botId,
      input.serverId,
      input.skillUri,
      input.manifestSha256,
      input.treeSha256,
      input.skillId,
      input.gitCommit,
      input.policyEpoch,
    ]),
  );
}

type ProvidersVerifySkillManifestFn = (
  rootDir: string,
  manifestInput: {
    readonly resources: ReadonlyArray<{
      readonly uri: string;
      readonly digest: string;
      readonly size: number;
    }>;
  },
) => VerifySkillManifestOutput;

function resolveProvidersVerifySkillManifest(): ProvidersVerifySkillManifestFn | null {
  const rec = providersPkg as unknown as Record<string, unknown>;
  return typeof rec.verifySkillManifest === "function"
    ? (rec.verifySkillManifest as ProvidersVerifySkillManifestFn)
    : null;
}

function resolveRelativePathFromResourceUri(skillUri: string, resourceUri: string): string {
  if (resourceUri === skillUri || resourceUri.endsWith("/SKILL.md")) {
    return "SKILL.md";
  }
  const skillDirPrefix = skillUri.endsWith("/SKILL.md")
    ? skillUri.slice(0, -"SKILL.md".length)
    : skillUri.endsWith("/")
      ? skillUri
      : `${skillUri}/`;
  if (resourceUri.startsWith(skillDirPrefix)) {
    return normalizeSkillRelPath(resourceUri.slice(skillDirPrefix.length));
  }
  const parsed = new URL(resourceUri.replace(/^skill:\/\//, "https://skill.local/"));
  const trimmed = parsed.pathname.replace(/^\/+/, "");
  const parts = trimmed.split("/").filter((seg) => seg.length > 0);
  if (parts.length >= 2) {
    return normalizeSkillRelPath(parts.slice(1).join("/"));
  }
  return normalizeSkillRelPath(trimmed);
}

function verifyManifestWithNativeOrTs(input: {
  readonly files: readonly StagedSkillFile[];
  readonly expectedEntries: ReadonlyArray<{
    readonly uri: string;
    readonly digest: string;
    readonly size: number;
  }>;
}):
  | {
      readonly ok: true;
      readonly output: VerifySkillManifestOutput;
      readonly verifier: "native" | "ts";
    }
  | { readonly ok: false; readonly code: string } {
  const nativePath = providersPkg.resolveNativeProviderExec();
  const providerFn = resolveProvidersVerifySkillManifest();

  if (nativePath || providerFn) {
    const tempRoot = mkdtempSync(join(tmpdir(), "afdesk-skill-stage-"));
    try {
      chmodSync(tempRoot, 0o700);
      const relPathByUri = new Map<string, string>();
      const uriByRelPath = new Map<string, string>();
      for (const file of input.files) {
        const cleanRel = normalizeSkillRelPath(file.relPath);
        relPathByUri.set(file.uri, cleanRel);
        uriByRelPath.set(cleanRel, file.uri);
        const absFile = join(tempRoot, cleanRel);
        mkdirSync(dirname(absFile), { recursive: true });
        writeFileSync(absFile, Buffer.from(file.contentBase64, "base64"));
      }
      const manifestResources: Array<{
        readonly uri: string;
        readonly digest: string;
        readonly size: number;
      }> = [];
      for (const entry of input.expectedEntries) {
        const cleanRel = relPathByUri.get(entry.uri);
        if (!cleanRel) {
          return { ok: false, code: "invalid_manifest" };
        }
        manifestResources.push({
          uri: cleanRel,
          digest: entry.digest,
          size: entry.size,
        });
      }

      if (nativePath) {
        try {
          const stdout = execFileSync(
            nativePath,
            ["verify-skill-manifest", "--root", tempRoot, "--stdin"],
            {
              input: JSON.stringify({
                resources: manifestResources,
              }),
              encoding: "utf8",
              timeout: 2_000,
              stdio: ["pipe", "pipe", "pipe"],
              windowsHide: true,
            },
          );
          const parsed = VerifySkillManifestOutputSchema.parse(JSON.parse(stdout));
          return {
            ok: true,
            verifier: "native",
            output: {
              ok: true,
              verified: parsed.verified.map((v) => ({
                uri: uriByRelPath.get(v.uri) ?? v.uri,
                sha256: v.sha256,
                size: v.size,
              })),
            },
          };
        } catch (err) {
          const execErr = err as {
            code?: string;
            stdout?: string | Buffer;
            stderr?: string | Buffer;
          };
          if (execErr.code !== "ENOENT" && execErr.code !== "EACCES") {
            const raw = String(execErr.stdout ?? "") || String(execErr.stderr ?? "");
            try {
              const parsedErr = JSON.parse(raw) as { code?: unknown };
              if (typeof parsedErr.code === "string" && parsedErr.code.length > 0) {
                return { ok: false, code: parsedErr.code };
              }
            } catch {
              return { ok: false, code: "invalid_manifest" };
            }
            return { ok: false, code: "invalid_manifest" };
          }
        }
      }

      if (providerFn) {
        try {
          const rawVerified = VerifySkillManifestOutputSchema.parse(
            providerFn(tempRoot, {
              resources: manifestResources,
            }),
          );
          return {
            ok: true,
            verifier: "ts",
            output: {
              ok: true,
              verified: rawVerified.verified.map((v) => ({
                uri: uriByRelPath.get(v.uri) ?? v.uri,
                sha256: v.sha256,
                size: v.size,
              })),
            },
          };
        } catch (err) {
          const code =
            err !== null && typeof err === "object" && "code" in err
              ? String((err as { code?: unknown }).code)
              : "invalid_manifest";
          return { ok: false, code };
        }
      }
    } finally {
      rmSync(tempRoot, { recursive: true, force: true });
    }
  }

  const byUri = new Map<string, StagedSkillFile>();
  for (const f of input.files) {
    try {
      normalizeSkillRelPath(f.relPath);
    } catch {
      return { ok: false, code: "path_escape" };
    }
    byUri.set(f.uri, f);
  }

  const verified: Array<{ uri: string; sha256: string; size: number }> = [];
  for (const entry of input.expectedEntries) {
    const file = byUri.get(entry.uri);
    if (!file) {
      return { ok: false, code: "invalid_manifest" };
    }
    const rawBytes = Buffer.from(file.contentBase64, "base64");
    if (
      rawBytes.length !== entry.size ||
      rawBytes.length > P45_SKILL_LIMITS.maxSingleSkillFileBytes
    ) {
      return { ok: false, code: "size_mismatch" };
    }
    const actualSha = createHash("sha256").update(rawBytes).digest("hex");
    const expectedSha = entry.digest.startsWith("sha256:")
      ? entry.digest.slice("sha256:".length)
      : entry.digest;
    if (actualSha !== expectedSha) {
      return { ok: false, code: "sha256_mismatch" };
    }
    verified.push({ uri: entry.uri, sha256: actualSha, size: rawBytes.length });
  }

  return { ok: true, verifier: "ts", output: { ok: true, verified } };
}

export function ensureBotSkillStagingSchema(db: DatabaseSync, skipSchemaInit = false): void {
  bootstrapBotSchemaIfMissing(
    db,
    ["bot_skill_staging"],
    (database) => {
      database.exec(`
        CREATE TABLE IF NOT EXISTS bot_skill_staging (
          staging_id TEXT PRIMARY KEY,
          bot_id TEXT NOT NULL REFERENCES bots(bot_id),
          server_id TEXT NOT NULL,
          skill_uri TEXT NOT NULL,
          manifest_sha256 TEXT NOT NULL,
          tree_sha256 TEXT NOT NULL,
          is_dynamic INTEGER NOT NULL DEFAULT 0 CHECK (is_dynamic IN (0, 1)),
          route_mode TEXT CHECK (route_mode IS NULL OR route_mode IN ('native', 'shim')),
          shim_id TEXT,
          run_id TEXT,
          approval_id TEXT,
          files_json TEXT NOT NULL CHECK (json_valid(files_json)),
          status TEXT NOT NULL CHECK (status IN ('staged', 'verified', 'rejected', 'promoted')),
          created_at INTEGER NOT NULL,
          updated_at INTEGER NOT NULL,
          UNIQUE (bot_id, server_id, skill_uri, tree_sha256)
        );
      `);
    },
    { skipSchemaInit },
  );
}

interface RawStagingRow {
  readonly staging_id: string;
  readonly bot_id: string;
  readonly server_id: string;
  readonly skill_uri: string;
  readonly manifest_sha256: string;
  readonly tree_sha256: string;
  readonly is_dynamic: number;
  readonly route_mode?: "native" | "shim" | null;
  readonly shim_id?: string | null;
  readonly run_id?: string | null;
  readonly approval_id?: string | null;
  readonly files_json: string;
  readonly status: StagedSkillRecord["status"];
  readonly created_at: number;
  readonly updated_at: number;
}

function parseStagedFilesEnvelope(filesJson: string): StagedSkillFilesEnvelope {
  const parsed = JSON.parse(filesJson) as unknown;
  if (Array.isArray(parsed)) {
    return {
      schema: 1,
      routeMode: "native",
      shimId: null,
      runId: null,
      approvalId: null,
      files: parsed as StagedSkillFile[],
    };
  }
  const obj = parsed && typeof parsed === "object" ? (parsed as Record<string, unknown>) : {};
  const routeMode = obj.routeMode === "shim" ? "shim" : "native";
  const shimId = typeof obj.shimId === "string" && obj.shimId.length > 0 ? obj.shimId : null;
  const runId = typeof obj.runId === "string" && obj.runId.length > 0 ? obj.runId : null;
  const approvalId =
    typeof obj.approvalId === "string" && obj.approvalId.length > 0 ? obj.approvalId : null;
  const files = Array.isArray(obj.files) ? (obj.files as StagedSkillFile[]) : [];
  return {
    schema: 1,
    routeMode,
    shimId,
    runId,
    approvalId,
    files,
  };
}

function mapStagingRow(row: RawStagingRow): StagedSkillRecord {
  const envelope = parseStagedFilesEnvelope(row.files_json);
  const routeMode =
    row.route_mode === "shim" || row.route_mode === "native" ? row.route_mode : envelope.routeMode;
  const shimId = row.shim_id !== undefined && row.shim_id !== null ? row.shim_id : envelope.shimId;
  const runId = row.run_id !== undefined && row.run_id !== null ? row.run_id : envelope.runId;
  const approvalId =
    row.approval_id !== undefined && row.approval_id !== null
      ? row.approval_id
      : envelope.approvalId;
  return {
    stagingId: row.staging_id,
    botId: row.bot_id,
    serverId: row.server_id,
    skillUri: row.skill_uri,
    manifestSha256: row.manifest_sha256,
    treeSha256: row.tree_sha256,
    isDynamic: row.is_dynamic === 1,
    routeMode,
    shimId,
    runId,
    approvalId,
    files: envelope.files,
    status: row.status,
    createdAt: row.created_at,
    updatedAt: row.updated_at,
  };
}

export class SkillStagingService {
  private readonly db: DatabaseSync;
  private readonly mcpClient: OutboundMcpClient;
  private readonly secretScanner: SecretScanPort;
  private readonly now: () => number;

  constructor(opts: {
    readonly db: DatabaseSync;
    readonly mcpClient: OutboundMcpClient;
    readonly secretScanner?: SecretScanPort;
    readonly skipSchemaInit?: boolean;
    readonly now?: () => number;
  }) {
    this.db = opts.db;
    this.mcpClient = opts.mcpClient;
    this.secretScanner = opts.secretScanner ?? defaultP45SecretScanner;
    this.now = opts.now ?? Date.now;
    ensureBotSkillStagingSchema(opts.db, opts.skipSchemaInit === true);
  }

  getStagedSkill(stagingId: string): StagedSkillRecord | null {
    const row = this.db
      .prepare("SELECT * FROM bot_skill_staging WHERE staging_id = ?")
      .get(stagingId) as unknown as RawStagingRow | undefined;
    return row ? mapStagingRow(row) : null;
  }

  private resolveProvenance(input: StageMcpSkillInput): {
    readonly routeMode: "native" | "shim";
    readonly shimId: string | null;
  } {
    if (input.routeMode === "shim" || (input.shimId && input.shimId.length > 0)) {
      return {
        routeMode: "shim",
        shimId: input.shimId ?? "mcp_skills_polyfill",
      };
    }
    if (input.routeMode === "native") {
      return { routeMode: "native", shimId: null };
    }
    const caps = this.mcpClient.getServerCapabilities?.(input.serverId);
    if (caps) {
      const native = isNativeCapabilityNegotiated("io.modelcontextprotocol/skills", {
        capabilities: caps,
      });
      return native
        ? { routeMode: "native", shimId: null }
        : { routeMode: "shim", shimId: "mcp_skills_polyfill" };
    }
    return { routeMode: "native", shimId: null };
  }

  async stageAndVerifyFromMcp(input: StageMcpSkillInput): Promise<StageAndVerifyResult> {
    const { skill, isDynamic } = await this.mcpClient.skillsGet({
      serverId: input.serverId,
      uri: input.skillUri,
    });

    const resourceList: Array<{ uri: string; expectedDigest?: string; expectedSize?: number }> =
      skill.resources === "dynamic"
        ? [{ uri: skill.uri }, ...(input.extraResourceUris ?? []).map((uri) => ({ uri }))]
        : skill.resources.map((r) => ({
            uri: r.uri,
            expectedDigest: r.digest,
            expectedSize: r.size,
          }));

    if (resourceList.length > P45_SKILL_LIMITS.maxFilesPerSkillTree) {
      return { ok: false, code: "skill_file_limit_exceeded" };
    }

    const stagedFiles: StagedSkillFile[] = [];
    for (const resSpec of resourceList) {
      const readRes = await this.mcpClient.resourcesRead({
        serverId: input.serverId,
        uri: resSpec.uri,
      });
      const item = readRes.contents[0];
      if (!item) {
        return { ok: false, code: "resource_empty" };
      }
      const rawBytes =
        item.blob !== undefined
          ? Buffer.from(item.blob, "base64")
          : Buffer.from(item.text ?? "", "utf8");
      if (rawBytes.length > P45_SKILL_LIMITS.maxSingleSkillFileBytes) {
        return { ok: false, code: "size_mismatch" };
      }
      let relPath: string;
      try {
        relPath = resolveRelativePathFromResourceUri(skill.uri, resSpec.uri);
      } catch {
        return { ok: false, code: "path_escape" };
      }
      const role = classifySkillFileRole(relPath);
      const digestHex = createHash("sha256").update(rawBytes).digest("hex");
      stagedFiles.push({
        uri: resSpec.uri,
        relPath,
        role,
        sha256: digestHex,
        bytes: rawBytes.length,
        contentBase64: rawBytes.toString("base64"),
      });
    }

    const manifestSha256 = sha256Hex(canonicalJson(skill));
    const treeSha256 = computeSkillTreeSha256(
      stagedFiles.map((f) => ({
        relPath: f.relPath,
        role: f.role,
        sha256: f.sha256,
        bytes: f.bytes,
      })),
    );
    const nowMs = this.now();
    const stagingId = `stg_${randomUUID().replaceAll("-", "")}`;
    const provenance = this.resolveProvenance(input);
    const filesEnvelope: StagedSkillFilesEnvelope = {
      schema: 1,
      routeMode: provenance.routeMode,
      shimId: provenance.shimId,
      runId: input.runId ?? null,
      approvalId: input.approvalId ?? null,
      files: stagedFiles,
    };

    const initial = runInSavepointTx(this.db, () => {
      const existingSameTree = this.db
        .prepare(
          `SELECT * FROM bot_skill_staging
           WHERE bot_id = ? AND server_id = ? AND skill_uri = ? AND tree_sha256 = ?`,
        )
        .get(input.botId, input.serverId, skill.uri, treeSha256) as unknown as
        | RawStagingRow
        | undefined;
      if (existingSameTree?.status === "promoted") {
        return {
          alreadyPromoted: true as const,
          staged: mapStagingRow(existingSameTree),
        };
      }

      if (isDynamic) {
        const priorRows = this.db
          .prepare(
            `SELECT staging_id, tree_sha256, approval_id, files_json
             FROM bot_skill_staging
             WHERE bot_id = ? AND server_id = ? AND skill_uri = ?`,
          )
          .all(input.botId, input.serverId, skill.uri) as Array<{
          readonly staging_id: string;
          readonly tree_sha256: string;
          readonly approval_id: string | null;
          readonly files_json: string;
        }>;
        const hasBotApprovals = Boolean(
          this.db
            .prepare(
              "SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'bot_approvals'",
            )
            .get(),
        );
        for (const prior of priorRows) {
          if (prior.tree_sha256 === treeSha256) continue;
          const priorEnv = parseStagedFilesEnvelope(prior.files_json);
          const linkedApprovalId = prior.approval_id ?? priorEnv.approvalId;
          if (hasBotApprovals && linkedApprovalId) {
            this.db
              .prepare(
                "UPDATE bot_approvals SET status = 'void' WHERE approval_id = ? AND status IN ('pending', 'approved')",
              )
              .run(linkedApprovalId);
          }
        }
      }

      this.db
        .prepare(
          `INSERT INTO bot_skill_staging (
            staging_id, bot_id, server_id, skill_uri, manifest_sha256, tree_sha256,
            is_dynamic, route_mode, shim_id, run_id, approval_id, files_json, status, created_at, updated_at
          ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'staged', ?, ?)
          ON CONFLICT(bot_id, server_id, skill_uri, tree_sha256) DO UPDATE SET
            manifest_sha256 = excluded.manifest_sha256,
            is_dynamic = excluded.is_dynamic,
            route_mode = excluded.route_mode,
            shim_id = excluded.shim_id,
            run_id = excluded.run_id,
            approval_id = COALESCE(excluded.approval_id, bot_skill_staging.approval_id),
            files_json = excluded.files_json,
            status = CASE WHEN bot_skill_staging.status = 'promoted' THEN 'promoted' ELSE 'staged' END,
            updated_at = excluded.updated_at`,
        )
        .run(
          stagingId,
          input.botId,
          input.serverId,
          skill.uri,
          manifestSha256,
          treeSha256,
          isDynamic ? 1 : 0,
          provenance.routeMode,
          provenance.shimId,
          input.runId ?? null,
          input.approvalId ?? null,
          JSON.stringify(filesEnvelope),
          nowMs,
          nowMs,
        );
      const row = this.db
        .prepare(
          `SELECT * FROM bot_skill_staging
           WHERE bot_id = ? AND server_id = ? AND skill_uri = ? AND tree_sha256 = ?`,
        )
        .get(input.botId, input.serverId, skill.uri, treeSha256) as unknown as RawStagingRow;
      return {
        alreadyPromoted: false as const,
        staged: mapStagingRow(row),
      };
    });

    if (initial.alreadyPromoted) {
      const expectedEntries =
        skill.resources === "dynamic"
          ? initial.staged.files.map((f) => ({
              uri: f.uri,
              digest: `sha256:${f.sha256}`,
              size: f.bytes,
            }))
          : skill.resources;
      const verifyRes = verifyManifestWithNativeOrTs({
        files: initial.staged.files,
        expectedEntries,
      });
      if (!verifyRes.ok) {
        return { ok: false, code: verifyRes.code, staged: initial.staged };
      }
      return {
        ok: true,
        staged: initial.staged,
        verification: verifyRes.output,
      };
    }

    return this.verifyStagedSkill(initial.staged.stagingId, skill);
  }

  verifyStagedSkill(stagingId: string, manifest: McpSkillManifestWire): StageAndVerifyResult {
    const staged = this.getStagedSkill(stagingId);
    if (!staged) {
      return { ok: false, code: "staging_not_found" };
    }

    const expectedEntries =
      manifest.resources === "dynamic"
        ? staged.files.map((f) => ({
            uri: f.uri,
            digest: `sha256:${f.sha256}`,
            size: f.bytes,
          }))
        : manifest.resources;

    const verifyRes = verifyManifestWithNativeOrTs({
      files: staged.files,
      expectedEntries,
    });

    if (!verifyRes.ok) {
      const rejected = this.updateStagingStatus(staged.stagingId, "rejected");
      return { ok: false, code: verifyRes.code, staged: rejected };
    }

    for (const f of staged.files) {
      const raw = Buffer.from(f.contentBase64, "base64");
      if (f.relPath === "SKILL.md") {
        try {
          const parsed = parseSkillMarkdown(raw);
          if (!this.secretScanner.scan(parsed.instructionsMd).clean) {
            const rejected = this.updateStagingStatus(staged.stagingId, "rejected");
            return { ok: false, code: "secret_detected", staged: rejected };
          }
        } catch {
          const rejected = this.updateStagingStatus(staged.stagingId, "rejected");
          return { ok: false, code: "invalid_skill_markdown", staged: rejected };
        }
      }
    }

    const verified = this.updateStagingStatus(staged.stagingId, "verified");
    return {
      ok: true,
      staged: verified,
      verification: verifyRes.output,
    };
  }

  promoteStagedSkill(input: {
    readonly stagingId: string;
    readonly approvalId: string;
    readonly runId: string;
    readonly skillId: string;
    readonly gitCommit: string;
    readonly policyEpoch: number;
  }): PromoteStagedSkillResult {
    if (isEstopFlagActive(this.db)) {
      return { ok: false, code: "estop_active" };
    }
    const cleanSkillId = input.skillId.trim();
    if (!cleanSkillId) {
      return { ok: false, code: "invalid_skill_id" };
    }
    if (!GIT_COMMIT_40_RE.test(input.gitCommit)) {
      return { ok: false, code: "invalid_git_commit" };
    }

    const nowMs = this.now();
    return runInSavepointTx(this.db, () => {
      const staged = this.getStagedSkill(input.stagingId);
      if (!staged) {
        return { ok: false, code: "staging_not_found" };
      }
      if (staged.status !== "verified") {
        return { ok: false, code: "staging_not_verified" };
      }

      const skillMdFile = staged.files.find((f) => f.relPath === "SKILL.md");
      if (!skillMdFile) {
        return { ok: false, code: "missing_skill_md" };
      }

      let parsedMd: ReturnType<typeof parseSkillMarkdown>;
      try {
        parsedMd = parseSkillMarkdown(Buffer.from(skillMdFile.contentBase64, "base64"));
      } catch {
        return { ok: false, code: "invalid_skill_markdown" };
      }
      if (!this.secretScanner.scan(parsedMd.instructionsMd).clean) {
        return { ok: false, code: "secret_detected" };
      }
      const metaCheck = this.secretScanner.scan(
        `${parsedMd.metadata.name}\n${parsedMd.metadata.description}\n${parsedMd.metadata.triggers.join(" ")}`,
      );
      if (!metaCheck.clean) {
        return { ok: false, code: "secret_detected" };
      }

      const payloadSha256 = computeSkillPromotePayloadSha256({
        botId: staged.botId,
        serverId: staged.serverId,
        skillUri: staged.skillUri,
        manifestSha256: staged.manifestSha256,
        treeSha256: staged.treeSha256,
        skillId: cleanSkillId,
        gitCommit: input.gitCommit,
        policyEpoch: input.policyEpoch,
      });

      const consumed = consumeApprovalRecord(this.db, {
        approvalId: input.approvalId,
        botId: staged.botId,
        runId: input.runId,
        actionClass: "write_scoped",
        payloadSha256,
        policyEpoch: input.policyEpoch,
        nowMs,
      });
      if (!consumed.consumed) {
        return { ok: false, code: consumed.reason };
      }

      const catalogStore = new SkillCatalogStore(this.db, { skipSchemaInit: true });
      const existingCatalog = catalogStore.getSkill(staged.botId, cleanSkillId);
      catalogStore.pinSkillMetadata({
        botId: staged.botId,
        skillId: cleanSkillId,
        gitCommit: input.gitCommit,
        treeSha256: staged.treeSha256,
        name: parsedMd.metadata.name,
        description: parsedMd.metadata.description,
        triggers: parsedMd.metadata.triggers,
        allowedTools: parsedMd.metadata.allowedTools,
        ...(parsedMd.metadata.version !== undefined ? { version: parsedMd.metadata.version } : {}),
        manifest: staged.files.map((f) => ({
          relPath: f.relPath,
          role: f.role,
          sha256: f.sha256,
          bytes: f.bytes,
          inert: f.role === "script",
        })),
        instructionsBytes: parsedMd.instructionsBytes,
        origin: "imported",
        pinnedAt: nowMs,
      });

      if (
        staged.isDynamic ||
        (existingCatalog && existingCatalog.treeSha256 !== staged.treeSha256)
      ) {
        this.db
          .prepare("DELETE FROM bot_skill_script_approvals WHERE bot_id = ? AND skill_id = ?")
          .run(staged.botId, cleanSkillId);
      }

      const updatedEnvelope: StagedSkillFilesEnvelope = {
        schema: 1,
        routeMode: staged.routeMode,
        shimId: staged.shimId,
        runId: input.runId,
        approvalId: input.approvalId,
        files: staged.files,
      };
      this.db
        .prepare(
          "UPDATE bot_skill_staging SET status = 'promoted', run_id = ?, approval_id = ?, files_json = ?, updated_at = ? WHERE staging_id = ?",
        )
        .run(
          input.runId,
          input.approvalId,
          JSON.stringify(updatedEnvelope),
          nowMs,
          staged.stagingId,
        );

      return {
        ok: true,
        skillId: cleanSkillId,
        treeSha256: staged.treeSha256,
        isDynamic: staged.isDynamic,
      };
    });
  }

  isSkillScriptRunnable(input: {
    readonly botId: string;
    readonly skillId: string;
    readonly relPath: string;
    readonly treeSha256: string;
    readonly scriptSha256: string;
  }): boolean {
    const catalogRow = this.db
      .prepare("SELECT tree_sha256 FROM bot_skill_catalog WHERE bot_id = ? AND skill_id = ?")
      .get(input.botId, input.skillId) as { tree_sha256?: string } | undefined;
    if (!catalogRow || catalogRow.tree_sha256 !== input.treeSha256) {
      return false;
    }

    const row = this.db
      .prepare(
        `SELECT tree_sha256, script_sha256, approved_by
         FROM bot_skill_script_approvals
         WHERE bot_id = ? AND skill_id = ? AND rel_path = ?`,
      )
      .get(input.botId, input.skillId, input.relPath) as
      | { tree_sha256: string; script_sha256: string; approved_by: string }
      | undefined;
    if (!row) return false;
    return (
      row.approved_by === "owner" &&
      row.tree_sha256 === input.treeSha256 &&
      row.script_sha256 === input.scriptSha256
    );
  }

  private updateStagingStatus(
    stagingId: string,
    status: StagedSkillRecord["status"],
  ): StagedSkillRecord {
    const nowMs = this.now();
    this.db
      .prepare("UPDATE bot_skill_staging SET status = ?, updated_at = ? WHERE staging_id = ?")
      .run(status, nowMs, stagingId);
    const updated = this.getStagedSkill(stagingId);
    if (!updated) {
      throw new Error(`Staging record '${stagingId}' disappeared`);
    }
    return updated;
  }
}
