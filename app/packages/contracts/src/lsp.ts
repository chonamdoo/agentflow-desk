import { z } from "zod";
import { LspInstallModeSchema, LspUnavailableCodeSchema } from "./feature-discovery";

const nullableString = z
  .string()
  .nullish()
  .transform((v) => v ?? null);

const nullableInt = z
  .number()
  .int()
  .nullish()
  .transform((v) => v ?? null);

export const LspLanguageSchema = z.enum(["rust", "type_script", "kotlin", "swift"]);
export type LspLanguage = z.infer<typeof LspLanguageSchema>;

export const LspReadQueryKindSchema = z.enum([
  "definition",
  "references",
  "hover",
  "document_symbols",
  "workspace_symbols",
  "diagnostics",
]);
export type LspReadQueryKind = z.infer<typeof LspReadQueryKindSchema>;

const EXTENSION_LANGUAGE: Readonly<Record<string, LspLanguage>> = {
  rs: "rust",
  ts: "type_script",
  tsx: "type_script",
  mts: "type_script",
  cts: "type_script",
  js: "type_script",
  jsx: "type_script",
  mjs: "type_script",
  cjs: "type_script",
  kt: "kotlin",
  kts: "kotlin",
  swift: "swift",
};

export function lspLanguageForPath(path: string): LspLanguage | null {
  const name = path.split(/[\\/]/).at(-1) ?? "";
  const dot = name.lastIndexOf(".");
  if (dot <= 0) return null;
  return EXTENSION_LANGUAGE[name.slice(dot + 1).toLowerCase()] ?? null;
}

export const LspReadRequestSchema = z
  .object({
    language: LspLanguageSchema,
    worktreeRoot: z.string().min(1),
    operation: LspReadQueryKindSchema,
    path: z.string().min(1).optional(),
    line: z.number().int().nonnegative().optional(),
    character: z.number().int().nonnegative().optional(),
    includeDeclaration: z.boolean().optional(),
    query: z.string().optional(),
    bufferText: z.string().optional(),
    timeoutMs: z.number().int().positive().optional(),
  })
  .strict();
export type LspReadRequest = z.infer<typeof LspReadRequestSchema>;

export const LspRangeSchema = z.object({
  startLine: z.number().int().nonnegative(),
  startCharacter: z.number().int().nonnegative(),
  endLine: z.number().int().nonnegative(),
  endCharacter: z.number().int().nonnegative(),
  encoding: z.string(),
});
export type LspRange = z.infer<typeof LspRangeSchema>;

export const LspLocationSchema = z.object({
  path: z.string(),
  range: LspRangeSchema,
});
export type LspLocation = z.infer<typeof LspLocationSchema>;

export const LspSymbolSchema = z.object({
  name: z.string(),
  kind: z.number().int(),
  path: z.string(),
  range: LspRangeSchema,
  containerName: nullableString,
});
export type LspSymbol = z.infer<typeof LspSymbolSchema>;

export const LspDiagnosticSchema = z.object({
  path: z.string(),
  severity: z.number().int(),
  code: nullableString,
  source: nullableString,
  message: z.string(),
  range: LspRangeSchema,
  generation: z.number().int(),
  documentVersion: nullableInt,
});
export type LspDiagnostic = z.infer<typeof LspDiagnosticSchema>;

export const LspAdvertisedCapabilitiesSchema = z.object({
  definition: z.boolean(),
  references: z.boolean(),
  hover: z.boolean(),
  documentSymbols: z.boolean(),
  workspaceSymbols: z.boolean(),
  diagnostics: z.boolean(),
});
export type LspAdvertisedCapabilities = z.infer<typeof LspAdvertisedCapabilitiesSchema>;

export const LspReadResponseSchema = z.object({
  source: z.string(),
  language: LspLanguageSchema,
  worktreeRoot: z.string(),
  operation: LspReadQueryKindSchema,
  supported: z.boolean(),
  advertisedCapabilities: LspAdvertisedCapabilitiesSchema,
  positionEncoding: z.string(),
  pid: z.number().int(),
  locations: z.array(LspLocationSchema),
  symbols: z.array(LspSymbolSchema),
  diagnostics: z.array(LspDiagnosticSchema),
  hover: nullableString,
  diagnosticsGeneration: nullableInt,
  documentVersion: nullableInt,
});
export type LspReadResponse = z.infer<typeof LspReadResponseSchema>;

export const LspCompatibilitySchema = z.enum([
  "compatible",
  "not_installed",
  "incompatible",
  "unsupported_platform",
]);
export type LspCompatibility = z.infer<typeof LspCompatibilitySchema>;

export const LspInstallStateSchema = z.enum([
  "not_installed",
  "pending_approval",
  "installing",
  "installed",
  "cancelled",
]);
export type LspInstallState = z.infer<typeof LspInstallStateSchema>;

export const LspManualInstallGuideSchema = z.object({
  officialUrl: z.string(),
  recommendedCommand: z.string(),
  reason: z.string(),
  rediscoverEndpoint: z.string(),
});
export type LspManualInstallGuide = z.infer<typeof LspManualInstallGuideSchema>;

export const LspInstallProposalSchema = z.object({
  approvalId: z.string().min(1),
  intentHash: z.string().min(1),
  version: z.string(),
  source: z.object({
    officialProvider: z.string(),
    httpsUrl: z.string(),
    sha256: z.string(),
    sizeBytes: z.number().int().nonnegative(),
  }),
  targetPath: z.string(),
  requiredPermissions: z.object({
    outboundDomain: z.string(),
    writeDir: z.string(),
    executableMode: z.string(),
    toolchainInvocation: z.boolean(),
    readScope: z.string(),
  }),
  expiresAtMs: z.number(),
});
export type LspInstallProposal = z.infer<typeof LspInstallProposalSchema>;

export const LspPendingProposalSchema = z.object({
  proposal: LspInstallProposalSchema,
  proposalCard: z.object({ surfaceId: z.string().min(1) }),
});
export type LspPendingProposal = z.infer<typeof LspPendingProposalSchema>;

export const LspServerDiscoverySchema = z.object({
  language: LspLanguageSchema,
  serverName: z.string(),
  installed: z.boolean(),
  binaryPath: nullableString,
  compatibility: LspCompatibilitySchema,
  compatibilityReason: nullableString,
  detectedVersion: nullableString,
  requiredRuntime: nullableString,
  runtimeAvailable: z.boolean(),
  directInstallSupported: z.boolean(),
  manualGuide: LspManualInstallGuideSchema,
  installState: LspInstallStateSchema,
  lastInstallError: nullableString,
  platformSupported: z.boolean().optional(),
  queryAvailable: z.boolean().optional(),
  directDownloadEnabled: z.boolean().optional(),
  installMode: LspInstallModeSchema.optional(),
  unavailableCode: LspUnavailableCodeSchema.nullable().optional(),
  pendingProposal: LspPendingProposalSchema.optional(),
});
export type LspServerDiscovery = z.infer<typeof LspServerDiscoverySchema>;

export const LspManagerStatusSchema = z.object({
  enabled: z.boolean(),
  disabledReason: nullableString,
  policyDisabled: z.boolean(),
  activeInstances: z.number().int().nonnegative(),
  servers: z.array(LspServerDiscoverySchema),
});
export type LspManagerStatus = z.infer<typeof LspManagerStatusSchema>;

const trimmed = (value: unknown): string | null =>
  typeof value === "string" && value.trim().length > 0 ? value.trim() : null;

export const LSP_QUERY_BODY_LIMIT_BYTES = 1024 * 1024;

export const LspErrorBodySchema = z.unknown().transform((raw) => {
  const body = typeof raw === "object" && raw !== null ? (raw as Record<string, unknown>) : {};
  const nested =
    typeof body.error === "object" && body.error !== null
      ? (body.error as Record<string, unknown>)
      : {};
  return {
    code: trimmed(nested.code) ?? trimmed(body.code) ?? trimmed(body.error) ?? "unknown_error",
    message: trimmed(nested.message) ?? trimmed(body.message) ?? "",
    fallback: trimmed(nested.fallback) ?? trimmed(body.fallback),
  };
});
export type LspErrorBody = z.infer<typeof LspErrorBodySchema>;
