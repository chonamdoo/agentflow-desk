import { z } from "zod";
import {
  type P45ActionClass,
  P45ActionClassSchema,
  type P45DeliverableType,
  P45DeliverableTypeSchema,
  P45Sha256HexSchema,
} from "./bots/schemas";
import { SkillManifestEntrySchema, SkillRelPathSchema } from "./p45-skills";

export {
  type P45ActionClass,
  P45ActionClassSchema,
  type P45DeliverableType,
  P45DeliverableTypeSchema,
  P45Sha256HexSchema,
};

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
  defaultInstallIntentTtlMs: 900_000,
} as const;

export function utf8ByteLength(value: string): number {
  return new TextEncoder().encode(value).length;
}

const utf8Max = (max: number) =>
  z.string().refine((v) => utf8ByteLength(v) <= max, `Exceeds ${max} UTF-8 bytes`);

export const P45GitCommitHexSchema = z.string().regex(/^[0-9a-f]{40}$/);
export const P45SlugSchema = z.string().regex(/^[a-z0-9][a-z0-9_-]{1,46}[a-z0-9]$/);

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

const IPV4_OCTET = "(?:25[0-5]|2[0-4]\\d|1\\d\\d|[1-9]?\\d)";
const IPV4_RE = new RegExp(`^${IPV4_OCTET}\\.${IPV4_OCTET}\\.${IPV4_OCTET}\\.${IPV4_OCTET}$`);
const NON_PUBLIC_DOMAIN_RE =
  /^(?:localhost|0x[0-9a-f]+|\d+|[a-z0-9.-]+\.(?:local|internal|lan|home\.arpa|localhost|nip\.io|sslip\.io|xip\.io|localtest\.me|lvh\.me|vcap\.me)|nip\.io|sslip\.io|xip\.io|localtest\.me|lvh\.me|vcap\.me)$/i;

function parseIpv4Octets(ip: string): [number, number, number, number] | null {
  if (!IPV4_RE.test(ip)) return null;
  const parts = ip.split(".").map((p) => Number(p));
  if (parts.length !== 4 || parts.some((n) => !Number.isInteger(n) || n < 0 || n > 255)) {
    return null;
  }
  return [parts[0] as number, parts[1] as number, parts[2] as number, parts[3] as number];
}

function isRfc1918Ipv4(o: [number, number, number, number]): boolean {
  if (o[0] === 10) return true;
  if (o[0] === 172 && o[1] >= 16 && o[1] <= 31) return true;
  if (o[0] === 192 && o[1] === 168) return true;
  return false;
}

function isNonPublicIpv4(o: [number, number, number, number]): boolean {
  if (o[0] === 0 || o[0] === 10 || o[0] === 127) return true;
  if (o[0] === 100 && o[1] >= 64 && o[1] <= 127) return true;
  if (o[0] === 169 && o[1] === 254) return true;
  if (o[0] === 172 && o[1] >= 16 && o[1] <= 31) return true;
  if (o[0] === 192 && o[1] === 0 && (o[2] === 0 || o[2] === 2)) return true;
  if (o[0] === 192 && o[1] === 168) return true;
  if (o[0] === 198 && (o[1] === 18 || o[1] === 19)) return true;
  if (o[0] === 198 && o[1] === 51 && o[2] === 100) return true;
  if (o[0] === 203 && o[1] === 0 && o[2] === 113) return true;
  if (o[0] >= 224) return true;
  return false;
}

function parseIpv6Groups(raw: string): number[] | null {
  const input = raw.toLowerCase();
  if (!input || input.length > 45 || !/^[0-9a-f:.]+$/.test(input)) return null;
  const doubleColonParts = input.split("::");
  if (doubleColonParts.length > 2) return null;

  const parseSegmentList = (seg: string): number[] | null => {
    if (!seg) return [];
    const tokens = seg.split(":");
    const groups: number[] = [];
    for (let i = 0; i < tokens.length; i += 1) {
      const tok = tokens[i] ?? "";
      if (tok.includes(".")) {
        if (i !== tokens.length - 1) return null;
        const v4 = parseIpv4Octets(tok);
        if (!v4) return null;
        groups.push((v4[0] << 8) | v4[1], (v4[2] << 8) | v4[3]);
      } else {
        if (!/^[0-9a-f]{1,4}$/.test(tok)) return null;
        groups.push(Number.parseInt(tok, 16));
      }
    }
    return groups;
  };

  if (doubleColonParts.length === 1) {
    const groups = parseSegmentList(doubleColonParts[0] ?? "");
    return groups && groups.length === 8 ? groups : null;
  }

  const left = parseSegmentList(doubleColonParts[0] ?? "");
  const right = parseSegmentList(doubleColonParts[1] ?? "");
  if (!left || !right) return null;
  const missing = 8 - (left.length + right.length);
  if (missing < 1) return null;
  return [...left, ...new Array<number>(missing).fill(0), ...right];
}

function isIpv6AllZero(g: readonly number[]): boolean {
  return g.every((n) => n === 0);
}

function isIpv6Loopback(g: readonly number[]): boolean {
  return (
    g[0] === 0 &&
    g[1] === 0 &&
    g[2] === 0 &&
    g[3] === 0 &&
    g[4] === 0 &&
    g[5] === 0 &&
    g[6] === 0 &&
    g[7] === 1
  );
}

function isIpv6Ipv4MappedOrCompat(g: readonly number[]): boolean {
  const zeroPrefix = g[0] === 0 && g[1] === 0 && g[2] === 0 && g[3] === 0 && g[4] === 0;
  return zeroPrefix && (g[5] === 0xffff || g[5] === 0);
}

function isIpv6Ula(g: readonly number[]): boolean {
  return ((g[0] ?? 0) & 0xfe00) === 0xfc00;
}

function isIpv6LinkLocalOrSiteLocal(g: readonly number[]): boolean {
  const first = g[0] ?? 0;
  return (first & 0xffc0) === 0xfe80 || (first & 0xffc0) === 0xfec0;
}

function isIpv6Multicast(g: readonly number[]): boolean {
  return ((g[0] ?? 0) & 0xff00) === 0xff00;
}

function isIpv6SpecialRange(g: readonly number[]): boolean {
  if (g[0] === 0x2001 && g[1] === 0x0db8) return true;
  if (g[0] === 0x2001 && g[1] === 0x0000) return true;
  if (g[0] === 0x2001 && g[1] === 0x0002 && g[2] === 0x0000) return true;
  if (g[0] === 0x2002) return true;
  if (g[0] === 0x0064 && g[1] === 0xff9b && g[2] === 0x0001) return true;
  if (g[0] === 0x0064 && g[1] === 0xff9b && g[2] === 0 && g[3] === 0 && g[4] === 0 && g[5] === 0) {
    return true;
  }
  if (g[0] === 0x0100 && g[1] === 0 && g[2] === 0 && g[3] === 0) return true;
  return false;
}

export function isPublicHttpsUrl(rawUrl: string): boolean {
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return false;
  }
  if (parsed.protocol !== "https:") return false;
  if (parsed.username !== "" || parsed.password !== "") return false;
  const rawHost = parsed.hostname.toLowerCase();
  if (!rawHost || rawHost.startsWith(".") || rawHost.includes("..")) return false;
  if (rawHost.startsWith("[") && rawHost.endsWith("]")) {
    const groups = parseIpv6Groups(rawHost.slice(1, -1));
    if (!groups) return false;
    if (
      isIpv6AllZero(groups) ||
      isIpv6Loopback(groups) ||
      isIpv6Ipv4MappedOrCompat(groups) ||
      isIpv6Ula(groups) ||
      isIpv6LinkLocalOrSiteLocal(groups) ||
      isIpv6Multicast(groups) ||
      isIpv6SpecialRange(groups)
    ) {
      return false;
    }
    return true;
  }
  const host = rawHost.replace(/\.+$/, "");
  if (!host || NON_PUBLIC_DOMAIN_RE.test(host)) return false;
  const v4 = parseIpv4Octets(host);
  if (v4) {
    return !isNonPublicIpv4(v4);
  }
  return true;
}

export function isValidLanIp(ip: string): boolean {
  const v4 = parseIpv4Octets(ip);
  if (v4) return isRfc1918Ipv4(v4);
  const v6 = parseIpv6Groups(ip);
  if (v6) return isIpv6Ula(v6);
  return false;
}

export function isValidPinnedEndpointIp(
  ip: string,
  protocol: "https" | "http_pinned_lan",
): boolean {
  if (protocol === "http_pinned_lan") {
    return isValidLanIp(ip);
  }
  const v4 = parseIpv4Octets(ip);
  if (v4) {
    if (v4[0] === 0 || v4[0] === 127 || (v4[0] === 169 && v4[1] === 254) || v4[0] >= 224) {
      return false;
    }
    return true;
  }
  const v6 = parseIpv6Groups(ip);
  if (v6) {
    if (
      isIpv6AllZero(v6) ||
      isIpv6Loopback(v6) ||
      isIpv6Ipv4MappedOrCompat(v6) ||
      isIpv6LinkLocalOrSiteLocal(v6) ||
      isIpv6Multicast(v6)
    ) {
      return false;
    }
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

export const ScenarioSkillPinSchema = z
  .strictObject({
    skillId: z.string().regex(/^[a-z0-9][a-z0-9-]{0,62}[a-z0-9]?$/),
    name: utf8Max(64).refine((v) => v.trim().length > 0, "Skill name must be non-empty"),
    description: utf8Max(240).refine((v) => v.trim().length > 0, "Skill description required"),
    triggers: z.array(utf8Max(48)).max(8).default([]),
    gitCommit: P45GitCommitHexSchema,
    treeSha256: P45Sha256HexSchema.nullable(),
    instructionsBytes: z.number().int().min(1).max(32_768),
    files: z.array(SkillManifestEntrySchema).max(128),
    scriptsInert: z.literal(true),
    sourceUrl: z
      .string()
      .url()
      .refine((u) => isPublicHttpsUrl(u), "Skill source URL must be a public HTTPS URL")
      .optional(),
  })
  .superRefine((val, ctx) => {
    if (val.files.length > 0 && val.treeSha256 === null) {
      ctx.addIssue({
        code: "custom",
        path: ["treeSha256"],
        message: "Skill pin with files must carry a verified treeSha256",
      });
    }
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
    const skillIds = new Set<string>();
    for (let i = 0; i < val.skills.length; i += 1) {
      const sid = val.skills[i]?.skillId;
      if (sid && skillIds.has(sid)) {
        ctx.addIssue({
          code: "custom",
          path: ["skills", i, "skillId"],
          message: `Duplicate skillId '${sid}'`,
        });
      } else if (sid) {
        skillIds.add(sid);
      }
    }
    const routineIds = new Set<string>();
    for (let i = 0; i < val.routines.length; i += 1) {
      const rid = val.routines[i]?.routineId;
      if (rid && routineIds.has(rid)) {
        ctx.addIssue({
          code: "custom",
          path: ["routines", i, "routineId"],
          message: `Duplicate routineId '${rid}'`,
        });
      } else if (rid) {
        routineIds.add(rid);
      }
    }
    const slotNames = new Set<string>();
    for (let i = 0; i < val.connectorSlots.length; i += 1) {
      const slot = val.connectorSlots[i]?.slot;
      if (slot && slotNames.has(slot)) {
        ctx.addIssue({
          code: "custom",
          path: ["connectorSlots", i, "slot"],
          message: `Duplicate connector slot '${slot}'`,
        });
      } else if (slot) {
        slotNames.add(slot);
      }
    }
  });
export type ScenarioPackV1 = z.infer<typeof ScenarioPackV1Schema>;

export const ImportFormatSchema = z.enum([
  "native_recipe_v2",
  "botmrr_markdown",
  "grok_bot_prompt_json_v1",
  "agent_skill_dir",
  "agent_plugin_manifest",
  "openbot_yaml_v1",
  "bot_markdown_v1",
  "bot_pack_zip_v1",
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
    "unpinned_skill_ref",
    "unpinned_mcp_manifest",
    "missing_git_commit_blocked",
    "prompt_injection_approval_bypass",
    "prompt_injection_secret_exfil",
    "prompt_injection_memory_poison",
    "prompt_injection_core_tamper",
    "zip_slip_blocked",
    "zip_bomb_blocked",
    "zip_binary_blocked",
    "unpinned_branch_url_blocked",
    "mcp_slot_mapped",
  ]),
  severity: z.enum(["blocker", "removed", "forced", "info"]),
  locator: z.string().max(256),
});
export type ImportFinding = z.infer<typeof ImportFindingSchema>;

export const McpSlotMappingSchema = z.strictObject({
  slot: P45SlugSchema,
  sourceRef: z.string().min(1).max(160),
  marketplaceId: z.string().min(1).max(128),
  displayName: z.string().min(1).max(120),
  vaultHandles: z.array(z.string().min(1).max(160)).max(16).default([]),
  requiresSetup: z.boolean(),
});
export type McpSlotMapping = z.infer<typeof McpSlotMappingSchema>;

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
  mcpSlotMappings: z.array(McpSlotMappingSchema).max(32).optional(),
  expiresAt: z.number().int().min(0),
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
      "E_INTENT_EXPIRED",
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
