import {
  type McpFileDownloadRefWire,
  McpFileDownloadRefWireSchema,
  type McpFileUploadRequiredWire,
  McpFileUploadRequiredWireSchema,
  type McpProtocolVersion,
  McpProtocolVersionSchema,
  type McpSkillManifestWire,
  McpSkillManifestWireSchema,
  type McpTaskStatus,
  McpTaskWire2025Schema,
  McpTaskWire2026Schema,
} from "@codeden/contracts";
import { z } from "zod";

export interface NormalizedMcpTask {
  readonly protocolVersion: McpProtocolVersion;
  readonly resultType: "task" | "complete";
  readonly taskId: string;
  readonly status: McpTaskStatus;
  readonly statusMessage: string | null;
  readonly createdAt: string | null;
  readonly lastUpdatedAt: string | null;
  readonly ttlMs: number | null;
  readonly pollIntervalMs?: number;
  readonly inputRequests?: readonly Readonly<Record<string, unknown>>[];
  readonly isError?: boolean;
  readonly content?: readonly unknown[];
  readonly meta?: Readonly<Record<string, unknown>>;
}

export interface NormalizedMcpSkillGetResult {
  readonly skill: McpSkillManifestWire;
  readonly isDynamic: boolean;
}

export interface NormalizedMcpSkillSummary {
  readonly uri: string;
  readonly name: string;
  readonly description?: string;
}

export interface NormalizedMcpResourceContent {
  readonly uri: string;
  readonly mimeType?: string;
  readonly text?: string;
  readonly blob?: string;
}

export interface NormalizedMcpResourceReadResult {
  readonly resultType?: string;
  readonly contents: readonly NormalizedMcpResourceContent[];
  readonly ttlMs?: number | null;
  readonly cacheScope?: string;
  readonly meta?: Readonly<Record<string, unknown>>;
}

export interface NormalizedMcpToolResultComplete {
  readonly kind: "complete";
  readonly content: readonly unknown[];
  readonly isError: boolean;
  readonly meta?: Readonly<Record<string, unknown>>;
  readonly downloads: readonly McpFileDownloadRefWire[];
}

export interface NormalizedMcpToolResultTask {
  readonly kind: "task";
  readonly task: NormalizedMcpTask;
  readonly meta?: Readonly<Record<string, unknown>>;
}

export interface NormalizedMcpToolResultUploadRequired {
  readonly kind: "upload_required";
  readonly uploadRequired: McpFileUploadRequiredWire;
  readonly meta?: Readonly<Record<string, unknown>>;
}

export type NormalizedMcpToolResult =
  | NormalizedMcpToolResultComplete
  | NormalizedMcpToolResultTask
  | NormalizedMcpToolResultUploadRequired;

export interface McpServerDiscoverCapabilities {
  readonly protocolVersion?: McpProtocolVersion;
  readonly resources?: Readonly<Record<string, unknown>>;
  readonly tools?: Readonly<Record<string, unknown>>;
  readonly extensions?: Readonly<Record<string, unknown>>;
}

const McpSkillSummarySchema = z.strictObject({
  uri: z.string().min(1),
  name: z.string().min(1),
  description: z.string().optional(),
});

const McpSkillsListWireSchema = z.object({
  skills: z.array(McpSkillSummarySchema),
});

const McpResourceContentSchema = z.object({
  uri: z.string().min(1),
  mimeType: z.string().min(1).optional(),
  text: z.string().optional(),
  blob: z.string().optional(),
});

const McpResourcesReadWireSchema = z.object({
  resultType: z.string().min(1).optional(),
  contents: z.array(McpResourceContentSchema),
  ttlMs: z.number().int().positive().nullable().optional(),
  cacheScope: z.string().min(1).optional(),
  _meta: z.record(z.string(), z.unknown()).optional(),
});

const Mcp2025TaskEnvelopeSchema = z.object({
  task: McpTaskWire2025Schema.shape.task,
  _meta: z.record(z.string(), z.unknown()).optional(),
});

const Mcp2026TaskEnvelopeSchema = z.object({
  resultType: McpTaskWire2026Schema.shape.resultType,
  taskId: McpTaskWire2026Schema.shape.taskId,
  status: McpTaskWire2026Schema.shape.status,
  statusMessage: McpTaskWire2026Schema.shape.statusMessage,
  createdAt: McpTaskWire2026Schema.shape.createdAt,
  lastUpdatedAt: McpTaskWire2026Schema.shape.lastUpdatedAt,
  ttlMs: McpTaskWire2026Schema.shape.ttlMs,
  pollIntervalMs: McpTaskWire2026Schema.shape.pollIntervalMs,
  inputRequests: McpTaskWire2026Schema.shape.inputRequests,
  isError: McpTaskWire2026Schema.shape.isError,
  content: z.array(z.unknown()).optional(),
  _meta: z.record(z.string(), z.unknown()).optional(),
});

function normalizeWireTaskStatus(
  wireStatus: "working" | "input_required" | "completed" | "failed" | "cancelled",
): McpTaskStatus {
  return wireStatus === "cancelled" ? "stopped" : wireStatus;
}

function asPlainRecord(value: unknown): Readonly<Record<string, unknown>> | undefined {
  if (value !== null && typeof value === "object" && !Array.isArray(value)) {
    return value as Readonly<Record<string, unknown>>;
  }
  return undefined;
}

export function extractDownloadsFromMeta(
  meta: Readonly<Record<string, unknown>> | undefined,
): readonly McpFileDownloadRefWire[] {
  if (!meta) return [];
  const filesBlock = asPlainRecord(meta["io.modelcontextprotocol/files"]);
  if (!filesBlock || !Array.isArray(filesBlock.downloads)) return [];
  return filesBlock.downloads.map((item) => McpFileDownloadRefWireSchema.parse(item));
}

export function normalizeMcpTaskWire(
  protocolVersion: McpProtocolVersion,
  raw: unknown,
): NormalizedMcpTask {
  const version = McpProtocolVersionSchema.parse(protocolVersion);
  if (version === "2025-11-25") {
    const parsed = Mcp2025TaskEnvelopeSchema.parse(raw);
    const status = normalizeWireTaskStatus(parsed.task.status);
    return {
      protocolVersion: "2025-11-25",
      resultType:
        status === "completed" || status === "failed" || status === "stopped" ? "complete" : "task",
      taskId: parsed.task.taskId,
      status,
      statusMessage: parsed.task.statusMessage ?? null,
      createdAt: null,
      lastUpdatedAt: null,
      ttlMs: parsed.task.ttl ?? null,
      ...(parsed.task.pollInterval !== undefined
        ? { pollIntervalMs: parsed.task.pollInterval }
        : {}),
      ...(parsed._meta !== undefined ? { meta: parsed._meta } : {}),
    };
  }

  const parsed = Mcp2026TaskEnvelopeSchema.parse(raw);
  const status = normalizeWireTaskStatus(parsed.status);
  return {
    protocolVersion: "2026-07-28",
    resultType: parsed.resultType,
    taskId: parsed.taskId,
    status,
    statusMessage: parsed.statusMessage ?? null,
    createdAt: parsed.createdAt ?? null,
    lastUpdatedAt: parsed.lastUpdatedAt ?? null,
    ttlMs: parsed.ttlMs,
    ...(parsed.pollIntervalMs !== undefined ? { pollIntervalMs: parsed.pollIntervalMs } : {}),
    ...(parsed.inputRequests !== undefined ? { inputRequests: parsed.inputRequests } : {}),
    ...(parsed.isError !== undefined ? { isError: parsed.isError } : {}),
    ...(parsed.content !== undefined ? { content: parsed.content } : {}),
    ...(parsed._meta !== undefined ? { meta: parsed._meta } : {}),
  };
}

export function normalizeMcpTaskResult2025(taskId: string, raw: unknown): NormalizedMcpTask {
  const rec = asPlainRecord(raw);
  const content = Array.isArray(rec?.content) ? rec.content : [];
  const isError = typeof rec?.isError === "boolean" ? rec.isError : false;
  const meta = asPlainRecord(rec?._meta);
  return {
    protocolVersion: "2025-11-25",
    resultType: "complete",
    taskId,
    status: "completed",
    statusMessage: null,
    createdAt: null,
    lastUpdatedAt: null,
    ttlMs: null,
    isError,
    content,
    ...(meta !== undefined ? { meta } : {}),
  };
}

export function normalizeMcpSkillsListWire(raw: unknown): readonly NormalizedMcpSkillSummary[] {
  const parsed = McpSkillsListWireSchema.parse(raw);
  return parsed.skills;
}

export function normalizeMcpSkillGetWire(raw: unknown): NormalizedMcpSkillGetResult {
  const rec = asPlainRecord(raw);
  const candidate = rec && "skill" in rec ? rec.skill : raw;
  const skill = McpSkillManifestWireSchema.parse(candidate);
  return {
    skill,
    isDynamic: skill.resources === "dynamic",
  };
}

export function normalizeMcpResourcesReadWire(raw: unknown): NormalizedMcpResourceReadResult {
  const parsed = McpResourcesReadWireSchema.parse(raw);
  return {
    ...(parsed.resultType !== undefined ? { resultType: parsed.resultType } : {}),
    contents: parsed.contents,
    ...(parsed.ttlMs !== undefined ? { ttlMs: parsed.ttlMs } : {}),
    ...(parsed.cacheScope !== undefined ? { cacheScope: parsed.cacheScope } : {}),
    ...(parsed._meta !== undefined ? { meta: parsed._meta } : {}),
  };
}

export function normalizeMcpToolCallResponse(
  protocolVersion: McpProtocolVersion,
  raw: unknown,
): NormalizedMcpToolResult {
  const version = McpProtocolVersionSchema.parse(protocolVersion);
  const rec = asPlainRecord(raw);
  const meta = asPlainRecord(rec?._meta);

  if (rec?.resultType === "upload_required") {
    const uploadRequired = McpFileUploadRequiredWireSchema.parse({
      resultType: rec.resultType,
      requestState: rec.requestState,
      uploads: rec.uploads,
    });
    return {
      kind: "upload_required",
      uploadRequired,
      ...(meta !== undefined ? { meta } : {}),
    };
  }

  if (version === "2025-11-25" && rec && "task" in rec) {
    return {
      kind: "task",
      task: normalizeMcpTaskWire("2025-11-25", raw),
      ...(meta !== undefined ? { meta } : {}),
    };
  }

  if (version === "2026-07-28" && rec?.resultType === "task") {
    return {
      kind: "task",
      task: normalizeMcpTaskWire("2026-07-28", raw),
      ...(meta !== undefined ? { meta } : {}),
    };
  }

  const content = Array.isArray(rec?.content) ? rec.content : [];
  const isError = typeof rec?.isError === "boolean" ? rec.isError : false;
  const downloads = extractDownloadsFromMeta(meta);
  return {
    kind: "complete",
    content,
    isError,
    ...(meta !== undefined ? { meta } : {}),
    downloads,
  };
}

export function supportsSkillsDirectoryRead(
  capabilities: McpServerDiscoverCapabilities | undefined,
): boolean {
  if (!capabilities?.extensions) return false;
  const skillsExt = asPlainRecord(capabilities.extensions["io.modelcontextprotocol/skills"]);
  return skillsExt?.directoryRead === true;
}
