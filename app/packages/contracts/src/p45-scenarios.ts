import { z } from "zod";
import { SkillManifestEntrySchema, SkillRelPathSchema } from "./p45-skills";

export const P45_SCENARIO_LIMITS = {
  packBytes: 524_288,
  instructionsBytes: 16_384,
  setupNoteBytes: 4_096,
  sampleBytes: 8_192,
  maxSkillsPerPack: 256,
  maxRoutinesPerPack: 8,
  maxWatchesPerPack: 8,
  maxConnectorSlotsPerPack: 12,
  maxDeliverablesPerPack: 8,
  maxCapabilitiesPerPack: 24,
  maxImportBundleFiles: 256,
  maxImportSkillFiles: 64,
  maxImportSkillBytes: 8 * 1024 * 1024,
  maxImportManifestBytes: 524_288,
} as const;

export function utf8ByteLength(value: string): number {
  return new TextEncoder().encode(value).length;
}

const utf8Max = (max: number) =>
  z.string().refine((v) => utf8ByteLength(v) <= max, `Exceeds ${max} UTF-8 bytes`);

export const P45Sha256HexSchema = z.string().regex(/^[0-9a-f]{64}$/);
export const P45GitCommitHexSchema = z.string().regex(/^[0-9a-f]{40}$/);
export const P45SlugSchema = z.string().regex(/^[a-z0-9][a-z0-9_-]{1,46}[a-z0-9]$/);

export const P45ActionClassSchema = z.enum([
  "read_local",
  "read_remote_verified",
  "read_remote",
  "draft_local",
  "write_scoped",
  "write_external",
  "send",
  "financial",
  "destructive",
  "bot_contact",
  "credential_fill",
  "af_delegate",
]);
export type P45ActionClass = z.infer<typeof P45ActionClassSchema>;

export const P45BotRunDomainSchema = z.enum([
  "research",
  "browser_ops",
  "studio",
  "inbox",
  "calendar",
  "finance",
  "crm",
  "hardware",
  "custom",
]);
export type P45BotRunDomain = z.infer<typeof P45BotRunDomainSchema>;

export const P45DeliverableTypeSchema = z.enum([
  "csv",
  "pdf",
  "media",
  "image_set",
  "email_draft",
  "post_draft",
  "research_report",
  "ledger_entry",
  "skill_patch",
  "external_effect",
  "af_run",
  "bot_page",
]);
export type P45DeliverableType = z.infer<typeof P45DeliverableTypeSchema>;

export const ScenarioCategorySchema = z.enum([
  "coding",
  "content",
  "research_watch",
  "inbox_calendar_draft",
  "ops_incident",
  "data_analysis",
  "tool_builder",
  "ops_doctor",
  "custom",
]);
export type ScenarioCategory = z.infer<typeof ScenarioCategorySchema>;

export const ScenarioExecutionProfileSchema = z.enum([
  "standard",
  "read_and_draft",
  "af_delegate_only",
]);
export type ScenarioExecutionProfile = z.infer<typeof ScenarioExecutionProfileSchema>;

const PRIVATE_HOST_RE =
  /^(?:localhost|127(?:\.\d{1,3}){3}|0(?:\.\d{1,3}){3}|\[::\]|\[::[^\]]+\]|\[f[cd][0-9a-f]{2}:[^\]]+\]|\[fe[89ab][0-9a-f]:[^\]]+\]|10(?:\.\d{1,3}){3}|192\.168(?:\.\d{1,3}){2}|172\.(?:1[6-9]|2\d|3[01])(?:\.\d{1,3}){2}|100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7])(?:\.\d{1,3}){2}|169\.254(?:\.\d{1,3}){2}|198\.1[89](?:\.\d{1,3}){2}|(?:22[4-9]|23\d|24\d|25[0-5])(?:\.\d{1,3}){3}|0x[0-9a-f]{6,8}|\d{8,10}|[a-zA-Z0-9.-]+\.(?:local|internal|lan|home\.arpa|localhost))$/i;

export function isPublicHttpsUrl(rawUrl: string): boolean {
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return false;
  }
  if (parsed.protocol !== "https:") return false;
  if (parsed.username !== "" || parsed.password !== "") return false;
  const host = parsed.hostname.toLowerCase();
  if (!host || PRIVATE_HOST_RE.test(host)) return false;
  return true;
}

const IPV4_OCTET = "(?:25[0-5]|2[0-4]\\d|1\\d\\d|[1-9]?\\d)";
const IPV4_RE = new RegExp(`^${IPV4_OCTET}\\.${IPV4_OCTET}\\.${IPV4_OCTET}\\.${IPV4_OCTET}$`);
const PRIVATE_LAN_IPV4_RE =
  /^(?:10(?:\.\d{1,3}){3}|172\.(?:1[6-9]|2\d|3[01])(?:\.\d{1,3}){2}|192\.168(?:\.\d{1,3}){2})$/;
const ULA_IPV6_RE = /^f[cd][0-9a-f]{2}:[0-9a-f:]{2,39}$/i;
const PUBLIC_OR_LAN_IPV6_RE = /^[0-9a-f:]{2,45}$/i;

export function isValidLanIp(ip: string): boolean {
  if (IPV4_RE.test(ip)) return PRIVATE_LAN_IPV4_RE.test(ip);
  return ULA_IPV6_RE.test(ip);
}

export function isValidPinnedEndpointIp(
  ip: string,
  protocol: "https" | "http_pinned_lan",
): boolean {
  if (protocol === "http_pinned_lan") {
    return isValidLanIp(ip);
  }
  if (IPV4_RE.test(ip)) {
    if (ip.startsWith("127.") || ip.startsWith("169.254.") || ip.startsWith("0.")) return false;
    return true;
  }
  if (PUBLIC_OR_LAN_IPV6_RE.test(ip)) {
    const low = ip.toLowerCase();
    if (low === "::1" || low === "::" || low.startsWith("fe80:")) return false;
    return true;
  }
  return false;
}

export const PinnedLanEndpointSchema = z
  .strictObject({
    endpointId: P45SlugSchema,
    protocol: z.enum(["https", "http_pinned_lan"]),
    ip: z.string().min(3).max(45),
    port: z.number().int().min(1).max(65_535),
    pathPrefix: z
      .string()
      .min(1)
      .max(256)
      .regex(/^\/(?!.*\.\.)[^\0\s?#]*$/),
    capabilityId: z.string().regex(/^hardware\.endpoint\.[a-z0-9_-]{1,48}$/),
    requiredActionClass: z.literal("write_external"),
    requireZeroTaint: z.literal(true),
  })
  .superRefine((val, ctx) => {
    if (!isValidPinnedEndpointIp(val.ip, val.protocol)) {
      ctx.addIssue({
        code: "custom",
        path: ["ip"],
        message: `IP '${val.ip}' is invalid for protocol '${val.protocol}'`,
      });
    }
  });
export type PinnedLanEndpoint = z.infer<typeof PinnedLanEndpointSchema>;

export const ConnectorSlotSchema = z.strictObject({
  slot: P45SlugSchema,
  connectorKind: z.string().regex(/^[a-z0-9_.-]{1,64}$/),
  access: z.enum(["read", "draft", "write"]),
  required: z.boolean(),
  mcpEndpointUrl: z
    .string()
    .url()
    .refine((u) => isPublicHttpsUrl(u), "MCP endpoint must be a public HTTPS URL")
    .optional(),
  toolManifestSha256: P45Sha256HexSchema.optional(),
});
export type ConnectorSlot = z.infer<typeof ConnectorSlotSchema>;

export const ScenarioRoutineSpecSchema = z.strictObject({
  routineId: P45SlugSchema,
  title: z.string().min(1).max(120),
  triggerKind: z.enum(["cron", "watch", "webhook"]),
  cron: z.string().min(1).max(64).optional(),
  timezone: z.string().min(1).max(64).optional(),
  promptMd: utf8Max(8_192),
  paused: z.literal(true),
  authorityCeiling: z.union([z.literal(0), z.literal(1)]),
});
export type ScenarioRoutineSpec = z.infer<typeof ScenarioRoutineSpecSchema>;

export const ScenarioSkillPinSchema = z.strictObject({
  skillId: z.string().regex(/^[a-z0-9][a-z0-9-]{0,62}[a-z0-9]?$/),
  name: utf8Max(64).refine((v) => v.trim().length > 0, "Skill name must be non-empty"),
  description: utf8Max(240).refine((v) => v.trim().length > 0, "Skill description required"),
  triggers: z.array(utf8Max(48)).max(8).default([]),
  gitCommit: P45GitCommitHexSchema,
  treeSha256: P45Sha256HexSchema,
  instructionsBytes: z.number().int().min(1).max(32_768),
  files: z.array(SkillManifestEntrySchema).max(128),
  scriptsInert: z.literal(true),
  sourceUrl: z
    .string()
    .url()
    .refine((u) => isPublicHttpsUrl(u), "Skill source URL must be a public HTTPS URL")
    .optional(),
});
export type ScenarioSkillPin = z.infer<typeof ScenarioSkillPinSchema>;

export const ScenarioDeliverableSpecSchema = z.strictObject({
  deliverableId: P45SlugSchema,
  type: P45DeliverableTypeSchema,
  required: z.boolean(),
  signoffRequired: z.boolean(),
});
export type ScenarioDeliverableSpec = z.infer<typeof ScenarioDeliverableSpecSchema>;

export const ProposedHttpToolSpecV1Schema = z.strictObject({
  schema: z.literal("afdesk.proposed-http-tool/1"),
  toolId: z.string().regex(/^[a-z0-9][a-z0-9_.-]{1,63}$/),
  httpsOrigin: z
    .string()
    .url()
    .refine((u) => {
      if (!isPublicHttpsUrl(u)) return false;
      const parsed = new URL(u);
      return parsed.pathname === "/" && parsed.search === "" && parsed.hash === "";
    }, "httpsOrigin must be a bare public HTTPS origin"),
  method: z.enum(["GET", "POST", "PUT", "PATCH", "DELETE"]),
  pathTemplate: z
    .string()
    .min(1)
    .max(256)
    .regex(/^\/(?!.*\.\.)[^\0\s?#]*$/),
  credentialSlot: P45SlugSchema.nullable(),
  inputSchema: z.record(z.string(), z.unknown()),
  outputSchema: z.record(z.string(), z.unknown()),
  minimumActionClass: z.enum(["read_remote", "write_external"]),
  manifestSha256: P45Sha256HexSchema,
  inertUntilOwnerSignoff: z.literal(true),
});
export type ProposedHttpToolSpecV1 = z.infer<typeof ProposedHttpToolSpecV1Schema>;

export const RoutineOptimizationProposalSchema = z.strictObject({
  proposalId: P45SlugSchema,
  routineId: z.string().min(1).max(128),
  findingKind: z.enum([
    "polling_without_precheck",
    "csv_context_stuffing",
    "high_quiet_skip_churn",
  ]),
  severity: z.enum(["high", "medium", "low"]),
  recommendedAction: z.string().min(1).max(240),
  estimatedTokenSavingsPct: z.number().min(0).max(100),
  evidenceSummary: z.string().min(1).max(512),
});
export type RoutineOptimizationProposal = z.infer<typeof RoutineOptimizationProposalSchema>;

export const ScenarioPackV1Schema = z
  .strictObject({
    schema: z.literal("afdesk.scenario-pack"),
    version: z.literal(1),
    packId: P45SlugSchema,
    packVersion: z.number().int().min(1),
    title: z.string().min(1).max(80),
    summary: z.string().min(1).max(280),
    category: ScenarioCategorySchema,
    domain: P45BotRunDomainSchema,
    executionProfile: ScenarioExecutionProfileSchema,
    instructionsMd: utf8Max(P45_SCENARIO_LIMITS.instructionsBytes),
    setupNoteMd: utf8Max(P45_SCENARIO_LIMITS.setupNoteBytes),
    sampleOutputMd: utf8Max(P45_SCENARIO_LIMITS.sampleBytes),
    skills: z.array(ScenarioSkillPinSchema).max(P45_SCENARIO_LIMITS.maxSkillsPerPack),
    routines: z.array(ScenarioRoutineSpecSchema).max(P45_SCENARIO_LIMITS.maxRoutinesPerPack),
    connectorSlots: z.array(ConnectorSlotSchema).max(P45_SCENARIO_LIMITS.maxConnectorSlotsPerPack),
    requestedCapabilities: z
      .array(z.string().regex(/^[a-z0-9_.*:-]{1,64}$/))
      .max(P45_SCENARIO_LIMITS.maxCapabilitiesPerPack),
    deliverables: z
      .array(ScenarioDeliverableSpecSchema)
      .min(1)
      .max(P45_SCENARIO_LIMITS.maxDeliverablesPerPack),
    pinnedLanEndpoints: z.array(PinnedLanEndpointSchema).max(8).default([]),
    autonomyLevel: z.literal(0),
    providerBinding: z.null(),
    enabledCapabilities: z.array(z.never()).max(0),
    execTier: z.union([z.literal(1), z.literal(2)]),
  })
  .superRefine((val, ctx) => {
    const requiredCount = val.deliverables.filter((d) => d.required).length;
    if (requiredCount < 1) {
      ctx.addIssue({
        code: "custom",
        path: ["deliverables"],
        message: "Every ScenarioPackV1 must declare at least one required deliverable",
      });
    }
    if (val.executionProfile === "af_delegate_only") {
      if (val.domain !== "custom") {
        ctx.addIssue({
          code: "custom",
          path: ["domain"],
          message: "Coding coordinator packs must use domain 'custom' with af_delegate",
        });
      }
      if (!val.deliverables.some((d) => d.type === "af_run" && d.required)) {
        ctx.addIssue({
          code: "custom",
          path: ["deliverables"],
          message: "af_delegate_only packs require a required af_run deliverable",
        });
      }
    }
    if (val.executionProfile === "read_and_draft") {
      for (let i = 0; i < val.connectorSlots.length; i += 1) {
        const slot = val.connectorSlots[i];
        if (slot && slot.access === "write") {
          ctx.addIssue({
            code: "custom",
            path: ["connectorSlots", i, "access"],
            message: "read_and_draft profile forbids write connector slots",
          });
        }
      }
    }
    if (val.pinnedLanEndpoints.length > 0 && val.domain !== "hardware") {
      ctx.addIssue({
        code: "custom",
        path: ["pinnedLanEndpoints"],
        message: "pinnedLanEndpoints are permitted only on hardware domain packs",
      });
    }
  });
export type ScenarioPackV1 = z.infer<typeof ScenarioPackV1Schema>;

export const ImportFormatSchema = z.enum([
  "native_recipe_v2",
  "botmrr_markdown",
  "grok_bot_prompt_json_v1",
  "agent_skill_dir",
  "agent_plugin_manifest",
]);
export type ImportFormat = z.infer<typeof ImportFormatSchema>;

export const ImportBundleFileSchema = z.strictObject({
  relPath: SkillRelPathSchema,
  contentBase64: z.string().optional(),
  contentUtf8: z.string().optional(),
  isSymlink: z.boolean().optional(),
});
export type ImportBundleFile = z.infer<typeof ImportBundleFileSchema>;

export const ImportFindingSchema = z.strictObject({
  code: z.enum([
    "unknown_key_dropped",
    "secret_shape_removed",
    "secret_in_body_blocked",
    "absolute_path_removed",
    "email_removed",
    "model_binding_dropped",
    "history_dropped",
    "schedule_forced_paused",
    "autonomy_forced_l0",
    "slot_renamed",
    "executable_marked_inert",
    "hidden_unicode_removed",
    "imperative_setup_note",
    "stdio_mcp_forbidden",
    "unsafe_mcp_url_blocked",
    "path_collision_blocked",
    "symlink_blocked",
    "nul_byte_blocked",
    "oversize_rejected",
    "parse_rejected",
    "multi_agent_topology_dropped",
  ]),
  severity: z.enum(["blocker", "removed", "forced", "info"]),
  locator: z.string().max(256),
});
export type ImportFinding = z.infer<typeof ImportFindingSchema>;

export const SplitAgentPreviewSchema = z.strictObject({
  agentSlug: P45SlugSchema,
  title: z.string().min(1).max(80),
  summary: z.string().max(280),
});

export const InstallLossReportSchema = z.strictObject({
  droppedKeys: z.array(z.string().max(128)).max(512),
  droppedMultiAgentTopology: z.boolean(),
  droppedRooms: z.array(z.string().max(128)).max(64),
  droppedChiefOfStaff: z.boolean(),
  droppedRequiredApps: z.array(z.string().max(128)).max(64),
  splitAgentPreviews: z.array(SplitAgentPreviewSchema).max(32),
});
export type InstallLossReport = z.infer<typeof InstallLossReportSchema>;

export const InstallIntentPreviewSchema = z.strictObject({
  intentId: z.string().min(1).max(128),
  ownerId: z.string().min(1).max(128),
  format: ImportFormatSchema,
  importerVersion: z.number().int().min(1),
  bundleSha256: P45Sha256HexSchema,
  previewSha256: P45Sha256HexSchema,
  packSha256: P45Sha256HexSchema.nullable(),
  pack: ScenarioPackV1Schema.nullable(),
  hasBlockers: z.boolean(),
  findings: z.array(ImportFindingSchema),
  lossReport: InstallLossReportSchema,
  forced: z.strictObject({
    autonomyLevel: z.literal(0),
    providerBinding: z.null(),
    enabledCapabilities: z.array(z.never()).max(0),
    routinesPaused: z.literal(true),
    scriptsInert: z.literal(true),
  }),
});
export type InstallIntentPreview = z.infer<typeof InstallIntentPreviewSchema>;

export const CommitInstallRequestSchema = z.strictObject({
  intentId: z.string().min(1).max(128),
  ownerId: z.string().min(1).max(128),
  previewSha256: P45Sha256HexSchema,
  approvalId: z.string().min(1).max(128),
  policyEpoch: z.number().int().min(1),
  files: z.array(ImportBundleFileSchema).min(1).max(P45_SCENARIO_LIMITS.maxImportBundleFiles),
});
export type CommitInstallRequest = z.infer<typeof CommitInstallRequestSchema>;

export const CommitInstallResultSchema = z.discriminatedUnion("status", [
  z.strictObject({
    status: z.literal("created"),
    intentId: z.string(),
    botId: z.string(),
    packSha256: P45Sha256HexSchema,
  }),
  z.strictObject({
    status: z.literal("replayed"),
    intentId: z.string(),
    botId: z.string(),
    packSha256: P45Sha256HexSchema,
  }),
  z.strictObject({
    status: z.literal("rejected"),
    code: z.enum([
      "E_INTENT_NOT_FOUND",
      "E_OWNER_MISMATCH",
      "E_BUNDLE_SHA_MISMATCH",
      "E_PREVIEW_SHA_MISMATCH",
      "E_BLOCKER_FINDING",
      "E_APPROVAL_REJECTED",
      "E_ESTOP",
    ]),
  }),
]);
export type CommitInstallResult = z.infer<typeof CommitInstallResultSchema>;
