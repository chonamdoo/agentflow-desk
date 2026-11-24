import { createHash, timingSafeEqual } from "node:crypto";
import { z } from "zod";
import { detectOutboundSecretLeak } from "../omnichannel/omnichannel-tickets";

export const MAX_BOT_RECIPE_V2_BYTES = 512 * 1024;
export const BOT_RECIPE_V2_SCHEMA_ID = "agentflow.bot-recipe/2" as const;

const HTTPS_PREFIX = ["https:", "", ""].join("/");
const SHA1_COMMIT_RE = /^[0-9a-f]{40}$/;
const SHA256_HEX_RE = /^[0-9a-f]{64}$/;

export const BotRecipeV2CategorySchema = z.enum([
  "shorts",
  "longform",
  "blog_cardnews",
  "sns_marketing",
  "research_ops",
  "development",
  "custom",
]);

export const BotRecipeV2SkillSchema = z
  .object({
    skillId: z.string().trim().min(1).max(80),
    source: z
      .string()
      .url()
      .refine((u) => u.startsWith(HTTPS_PREFIX), "Skill source URL must use HTTPS"),
    gitCommit: z.string().regex(SHA1_COMMIT_RE, "gitCommit must be a 40-char lowercase hex SHA"),
    treeSha256: z
      .string()
      .regex(SHA256_HEX_RE, "treeSha256 must be a 64-char lowercase hex digest"),
  })
  .strict();

export const BotRecipeV2RoutineSchema = z
  .object({
    name: z.string().trim().min(1).max(80),
    triggerKind: z.string().trim().min(1).max(40),
    cron: z.string().trim().min(1).max(80).optional(),
    instruction: z.string().trim().min(1).max(4096),
    precheck: z
      .object({
        source: z.string().min(1).max(16384),
        sha256: z.string().regex(SHA256_HEX_RE),
      })
      .strict()
      .optional(),
  })
  .strict();

export const BotRecipeV2Schema = z
  .object({
    schema: z.literal(BOT_RECIPE_V2_SCHEMA_ID),
    name: z.string().trim().min(1).max(80),
    role: z.string().trim().min(1).max(200),
    category: BotRecipeV2CategorySchema,
    soulTemplate: z.string().min(1).max(16384),
    capabilityRequests: z
      .array(
        z
          .object({
            capability: z.string().trim().min(1).max(80),
            reason: z.string().trim().min(1).max(200),
          })
          .strict(),
      )
      .max(32),
    connectorRequirements: z
      .array(
        z
          .object({
            connectorId: z.string().trim().min(1).max(80),
            access: z.enum(["read", "write"]),
          })
          .strict(),
      )
      .max(16),
    skills: z.array(BotRecipeV2SkillSchema).max(16),
    routines: z.array(BotRecipeV2RoutineSchema).max(16),
    deliverableSpecs: z
      .array(
        z
          .object({
            type: z.string().trim().min(1).max(64),
            signoff: z.enum(["required", "optional"]),
          })
          .strict(),
      )
      .max(16),
  })
  .strict();

export type BotRecipeV2 = z.infer<typeof BotRecipeV2Schema>;

export interface BotExportSource {
  name: string;
  role: string;
  category: z.infer<typeof BotRecipeV2CategorySchema>;
  soulTemplate: string;
  capabilityRequests: Array<{ capability: string; reason: string }>;
  connectorRequirements: Array<{ connectorId: string; access: "read" | "write" }>;
  skills: Array<{ skillId: string; source: string; gitCommit: string; treeSha256: string }>;
  routines: Array<{
    name: string;
    triggerKind: string;
    cron?: string;
    instruction: string;
    precheck?: { source: string; sha256?: string };
  }>;
  deliverableSpecs: Array<{ type: string; signoff: "required" | "optional" }>;
  vaultRefs?: string[];
  oauthTokens?: Record<string, string>;
  webhookUrls?: string[];
  webhookSigningKeys?: string[];
  memoryNotes?: Array<{ id: string; content: string }>;
  roomHistory?: unknown[];
  usageStats?: unknown;
  approvalHistory?: unknown[];
  pairings?: unknown[];
  autonomyLevel?: number;
  hostnames?: string[];
}

export interface RecipeV2ExportResult {
  recipe: BotRecipeV2;
  sha256: string;
  strippedFields: string[];
  redactions: {
    localPaths: number;
    privateUrls: number;
    emails: number;
    hostnames: number;
  };
}

export interface SkillPinVerification {
  actualCommit: string;
  actualTreeSha256: string;
}

export type SkillPinVerifier = (skill: {
  skillId: string;
  source: string;
  gitCommit: string;
  treeSha256: string;
}) => Promise<SkillPinVerification> | SkillPinVerification;

export interface ImportedBotPlan {
  recipe: BotRecipeV2;
  autonomyLevel: 0;
  defaultGuardMode: "ask_every_time";
  connectedConnectors: [];
  connectorChecklist: Array<{ connectorId: string; access: "read" | "write"; connected: false }>;
  grantedCapabilities: [];
  capabilityRequests: Array<{ capability: string; reason: string; granted: false }>;
  routines: Array<{
    name: string;
    triggerKind: string;
    cron?: string;
    instruction: string;
    status: "paused";
    precheckEnabled: false;
    precheck?: { source: string; sha256: string };
  }>;
  pinnedSkills: Array<{
    skillId: string;
    source: string;
    gitCommit: string;
    treeSha256: string;
    pinnedBy: "owner_pending";
  }>;
  codeExecutedOnImport: false;
}

const PRIVATE_HOST_EXPR =
  "(?:localhost|127(?:\\.\\d{1,3}){3}|0\\.0\\.0\\.0|\\[::1\\]|\\[::\\]|\\[::ffff:[^\\]]+\\]|\\[f[cd][0-9a-f]{2}:[^\\]]+\\]|\\[fe[89ab][0-9a-f]:[^\\]]+\\]|10(?:\\.\\d{1,3}){3}|192\\.168(?:\\.\\d{1,3}){2}|172\\.(?:1[6-9]|2\\d|3[01])(?:\\.\\d{1,3}){2}|100\\.(?:6[4-9]|[7-9]\\d|1[01]\\d|12[0-7])(?:\\.\\d{1,3}){2}|169\\.254(?:\\.\\d{1,3}){2}|[a-zA-Z0-9.-]+\\.(?:local|internal|lan|home\\.arpa|localhost))";

const PRIVATE_URL_RE = new RegExp(
  `\\b(?:https?|wss?|ftp|postgres(?:ql)?|redis|rediss|mongodb(?:\\+srv)?|amqps?):\\x2f\\x2f(?:[^/\\s@]+@)?${PRIVATE_HOST_EXPR}(?::\\d+)?(?:\\/[^\\s"'\`<>|)\\]}]*)?`,
  "gi",
);
const FILE_URL_RE = /\bfile:\x2f\x2f[^\s"'`<>|)\]}]+/gi;
const POSIX_PATH_RE =
  /(?<![A-Za-z0-9._-])(?:\/(?:Users|home|root|private|var|tmp|etc|opt|Volumes|mnt|srv|data|workspace|media)\/[^\s"'`<>|)\]}]+|~\/[^\s"'`<>|)\]}]+|\$(?:HOME|\{HOME\})\/[^\s"'`<>|)\]}]+)/g;
const WINDOWS_PATH_RE =
  /(?<![A-Za-z0-9._-])(?:[A-Za-z]:[\\/][^\s"'`<>|)\]}]+|\\\\[A-Za-z0-9._-]+\\[^\s"'`<>|)\]}]+|%(?:USERPROFILE|APPDATA|LOCALAPPDATA)%[\\/][^\s"'`<>|)\]}]+)/gi;
const EMAIL_RE = /\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b/g;

const RECIPE_SECRET_PATTERNS: ReadonlyArray<{ kind: string; pattern: RegExp }> = [
  { kind: "github_token", pattern: /\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}\b/ },
  { kind: "github_pat", pattern: /\bgithub_pat_[A-Za-z0-9_]{20,}\b/ },
  { kind: "gitlab_pat", pattern: /\bglpat-[A-Za-z0-9_-]{16,}\b/ },
  { kind: "api_sk_token", pattern: /\bsk-(?:proj-|ant-|live-|test-)?[A-Za-z0-9_-]{16,}\b/ },
  { kind: "stripe_key", pattern: /\b(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{16,}\b/ },
  { kind: "xai_token", pattern: /\bxai-[A-Za-z0-9_-]{16,}\b/ },
  { kind: "aws_access_key", pattern: /\b(?:AKIA|ASIA)[0-9A-Z]{16}\b/ },
  { kind: "google_api_key", pattern: /\bAIza[0-9A-Za-z_-]{35}\b/ },
  { kind: "hf_token", pattern: /\bhf_[A-Za-z0-9]{20,}\b/ },
  { kind: "npm_token", pattern: /\bnpm_[A-Za-z0-9]{20,}\b/ },
  { kind: "af_broker_token", pattern: /\baf_(?:tok|cap)_[A-Za-z0-9_-]{8,}\b/ },
  { kind: "vault_ref", pattern: /\bvault:[A-Za-z0-9._:/-]+\b/i },
  { kind: "pem_private_key", pattern: /-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----/ },
  {
    kind: "jwt_token",
    pattern: /\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b/,
  },
  { kind: "bearer_token", pattern: /\bBearer\s+[A-Za-z0-9._~+/=-]{8,}\b/i },
  { kind: "slack_token", pattern: /\bxox[baprs]-[A-Za-z0-9-]{10,}\b/ },
  { kind: "uri_credentials", pattern: /\b[a-z][a-z0-9+.-]*:\x2f\x2f[^/\s:@]*:[^/\s@]+@/i },
];

function escapeRegex(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function sha256Utf8(text: string): string {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

function safeHexEqual(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  return timingSafeEqual(Buffer.from(a, "utf8"), Buffer.from(b, "utf8"));
}

function detectRecipeSecret(text: string): string | null {
  for (const { kind, pattern } of RECIPE_SECRET_PATTERNS) {
    if (pattern.test(text)) return kind;
  }
  return null;
}

function sanitizeText(
  raw: string,
  hostnames: readonly string[],
  counters: RecipeV2ExportResult["redactions"],
): string {
  let out = raw;
  out = out.replace(PRIVATE_URL_RE, () => {
    counters.privateUrls += 1;
    return "<PRIVATE_URL>";
  });
  out = out.replace(FILE_URL_RE, () => {
    counters.localPaths += 1;
    return "<LOCAL_PATH>";
  });
  out = out.replace(POSIX_PATH_RE, () => {
    counters.localPaths += 1;
    return "<LOCAL_PATH>";
  });
  out = out.replace(WINDOWS_PATH_RE, () => {
    counters.localPaths += 1;
    return "<LOCAL_PATH>";
  });
  out = out.replace(EMAIL_RE, () => {
    counters.emails += 1;
    return "<REDACTED_EMAIL>";
  });
  const validHosts = hostnames.filter((h) => h.trim().length >= 4);
  if (validHosts.length > 0) {
    const sorted = [...new Set(validHosts)].sort((a, b) => b.length - a.length);
    const re = new RegExp(
      `(?<![A-Za-z0-9._-])(?:${sorted.map(escapeRegex).join("|")})(?![A-Za-z0-9._-])`,
      "gi",
    );
    out = out.replace(re, () => {
      counters.hostnames += 1;
      return "<HOST>";
    });
  }
  return out;
}

function collectRecipeV2Strings(recipe: BotRecipeV2): string[] {
  const out: string[] = [recipe.name, recipe.role, recipe.soulTemplate];
  for (const req of recipe.capabilityRequests) out.push(req.capability, req.reason);
  for (const conn of recipe.connectorRequirements) out.push(conn.connectorId);
  for (const skill of recipe.skills) out.push(skill.skillId, skill.source);
  for (const routine of recipe.routines) {
    out.push(routine.name, routine.triggerKind, routine.instruction);
    if (routine.cron) out.push(routine.cron);
    if (routine.precheck) out.push(routine.precheck.source);
  }
  for (const spec of recipe.deliverableSpecs) out.push(spec.type);
  return out;
}

export function exportBotRecipeV2(
  source: BotExportSource,
  options?: { unsafeDisableSecretScan?: boolean },
): RecipeV2ExportResult {
  const strippedFields: string[] = [];
  if (source.vaultRefs?.length) strippedFields.push("vaultRefs");
  if (source.oauthTokens && Object.keys(source.oauthTokens).length > 0) {
    strippedFields.push("oauthTokens");
  }
  if (source.webhookUrls?.length) strippedFields.push("webhookUrls");
  if (source.webhookSigningKeys?.length) strippedFields.push("webhookSigningKeys");
  if (source.memoryNotes?.length) strippedFields.push("memoryNotes");
  if (source.roomHistory?.length) strippedFields.push("roomHistory");
  if (source.usageStats !== undefined) strippedFields.push("usageStats");
  if (source.approvalHistory?.length) strippedFields.push("approvalHistory");
  if (source.pairings?.length) strippedFields.push("pairings");
  if (source.autonomyLevel !== undefined) strippedFields.push("autonomyLevel");

  const rawTextCheck = [
    source.name,
    source.role,
    source.soulTemplate,
    ...source.capabilityRequests.map((c) => `${c.capability} ${c.reason}`),
    ...source.routines.map((r) => `${r.name} ${r.instruction} ${r.precheck?.source ?? ""}`),
  ];
  if (!options?.unsafeDisableSecretScan) {
    for (const field of rawTextCheck) {
      const secretKind = detectRecipeSecret(field);
      if (secretKind) {
        throw new Error(`Export blocked: recipe contains secret (${secretKind})`);
      }
    }
  }

  const hostnames = source.hostnames ?? [];
  const redactions = { localPaths: 0, privateUrls: 0, emails: 0, hostnames: 0 };
  const sanitizedRoutines = source.routines.map((routine) => {
    const instruction = sanitizeText(routine.instruction, hostnames, redactions);
    const precheckSource = routine.precheck
      ? sanitizeText(routine.precheck.source, hostnames, redactions)
      : undefined;
    return {
      name: sanitizeText(routine.name, hostnames, redactions),
      triggerKind: routine.triggerKind,
      ...(routine.cron ? { cron: routine.cron } : {}),
      instruction,
      ...(precheckSource !== undefined
        ? { precheck: { source: precheckSource, sha256: sha256Utf8(precheckSource) } }
        : {}),
    };
  });

  const candidate = {
    schema: BOT_RECIPE_V2_SCHEMA_ID,
    name: sanitizeText(source.name, hostnames, redactions),
    role: sanitizeText(source.role, hostnames, redactions),
    category: source.category,
    soulTemplate: sanitizeText(source.soulTemplate, hostnames, redactions),
    capabilityRequests: source.capabilityRequests.map((req) => ({
      capability: req.capability,
      reason: sanitizeText(req.reason, hostnames, redactions),
    })),
    connectorRequirements: source.connectorRequirements.map((conn) => ({
      connectorId: conn.connectorId,
      access: conn.access,
    })),
    skills: source.skills.map((skill) => ({
      skillId: skill.skillId,
      source: skill.source,
      gitCommit: skill.gitCommit,
      treeSha256: skill.treeSha256,
    })),
    routines: sanitizedRoutines,
    deliverableSpecs: source.deliverableSpecs.map((spec) => ({
      type: spec.type,
      signoff: spec.signoff,
    })),
  };

  const parsed = BotRecipeV2Schema.safeParse(candidate);
  if (!parsed.success) {
    throw new Error(`Sanitized BotRecipeV2 failed validation: ${z.prettifyError(parsed.error)}`);
  }
  const serialized = JSON.stringify(parsed.data);
  if (Buffer.byteLength(serialized, "utf8") > MAX_BOT_RECIPE_V2_BYTES) {
    throw new Error(`Exported BotRecipeV2 exceeds ${MAX_BOT_RECIPE_V2_BYTES} bytes`);
  }
  if (!options?.unsafeDisableSecretScan) {
    for (const field of collectRecipeV2Strings(parsed.data)) {
      const secretKind = detectRecipeSecret(field);
      if (secretKind) {
        throw new Error(`Export blocked: sanitized recipe contains secret (${secretKind})`);
      }
    }
  }
  return {
    recipe: parsed.data,
    sha256: sha256Utf8(serialized),
    strippedFields,
    redactions,
  };
}

export async function importBotRecipeV2(
  rawInput: string | Buffer | unknown,
  options?: {
    verifySkillPin?: SkillPinVerifier;
    unsafeDisableSecretScan?: boolean;
    unsafeDisableSkillPinCheck?: boolean;
  },
): Promise<ImportedBotPlan> {
  let rawBytes: number;
  let parsedJson: unknown;
  if (typeof rawInput === "string") {
    rawBytes = Buffer.byteLength(rawInput, "utf8");
    if (rawBytes > MAX_BOT_RECIPE_V2_BYTES) {
      throw new Error(`BotRecipeV2 payload exceeds ${MAX_BOT_RECIPE_V2_BYTES} bytes`);
    }
    try {
      parsedJson = JSON.parse(rawInput);
    } catch {
      throw new Error("BotRecipeV2 payload is not valid JSON");
    }
  } else if (Buffer.isBuffer(rawInput)) {
    rawBytes = rawInput.byteLength;
    if (rawBytes > MAX_BOT_RECIPE_V2_BYTES) {
      throw new Error(`BotRecipeV2 payload exceeds ${MAX_BOT_RECIPE_V2_BYTES} bytes`);
    }
    try {
      parsedJson = JSON.parse(rawInput.toString("utf8"));
    } catch {
      throw new Error("BotRecipeV2 payload is not valid JSON");
    }
  } else {
    const serialized = JSON.stringify(rawInput);
    if (!serialized || Buffer.byteLength(serialized, "utf8") > MAX_BOT_RECIPE_V2_BYTES) {
      throw new Error(`BotRecipeV2 payload exceeds ${MAX_BOT_RECIPE_V2_BYTES} bytes`);
    }
    parsedJson = rawInput;
  }

  const parsed = BotRecipeV2Schema.safeParse(parsedJson);
  if (!parsed.success) {
    throw new Error(`BotRecipeV2 import rejected: ${z.prettifyError(parsed.error)}`);
  }
  const recipe = parsed.data;

  if (!options?.unsafeDisableSecretScan) {
    for (const field of collectRecipeV2Strings(recipe)) {
      const secretKind = detectRecipeSecret(field);
      if (secretKind) {
        throw new Error(`Import blocked: recipe contains secret (${secretKind})`);
      }
      const extraLeak = detectOutboundSecretLeak(field);
      if (extraLeak && extraLeak !== "url_leak") {
        throw new Error(`Import blocked: recipe contains sensitive token (${extraLeak})`);
      }
    }
  }

  for (const routine of recipe.routines) {
    if (routine.precheck) {
      const actualPrecheckSha = sha256Utf8(routine.precheck.source);
      if (!safeHexEqual(actualPrecheckSha, routine.precheck.sha256)) {
        throw new Error(`Routine ${routine.name} precheck SHA-256 mismatch`);
      }
    }
  }

  const pinnedSkills: ImportedBotPlan["pinnedSkills"] = [];
  for (const skill of recipe.skills) {
    if (!options?.unsafeDisableSkillPinCheck) {
      if (!options?.verifySkillPin) {
        throw new Error(`Skill pin verifier required to import skill ${skill.skillId}`);
      }
      const actual = await options.verifySkillPin(skill);
      if (
        !SHA1_COMMIT_RE.test(actual.actualCommit) ||
        !safeHexEqual(actual.actualCommit, skill.gitCommit)
      ) {
        throw new Error(`Skill ${skill.skillId} gitCommit pin mismatch`);
      }
      if (
        !SHA256_HEX_RE.test(actual.actualTreeSha256) ||
        !safeHexEqual(actual.actualTreeSha256, skill.treeSha256)
      ) {
        throw new Error(`Skill ${skill.skillId} treeSha256 mismatch (ToxicSkills defense)`);
      }
    }
    pinnedSkills.push({
      skillId: skill.skillId,
      source: skill.source,
      gitCommit: skill.gitCommit,
      treeSha256: skill.treeSha256,
      pinnedBy: "owner_pending",
    });
  }

  return {
    recipe,
    autonomyLevel: 0,
    defaultGuardMode: "ask_every_time",
    connectedConnectors: [],
    connectorChecklist: recipe.connectorRequirements.map((conn) => ({
      connectorId: conn.connectorId,
      access: conn.access,
      connected: false,
    })),
    grantedCapabilities: [],
    capabilityRequests: recipe.capabilityRequests.map((req) => ({
      capability: req.capability,
      reason: req.reason,
      granted: false,
    })),
    routines: recipe.routines.map((routine) => ({
      name: routine.name,
      triggerKind: routine.triggerKind,
      ...(routine.cron ? { cron: routine.cron } : {}),
      instruction: routine.instruction,
      status: "paused",
      precheckEnabled: false,
      ...(routine.precheck ? { precheck: { ...routine.precheck } } : {}),
    })),
    pinnedSkills,
    codeExecutedOnImport: false,
  };
}
