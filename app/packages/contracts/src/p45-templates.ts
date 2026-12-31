import { z } from "zod";
import { isValidIanaTimeZone } from "./bots/schemas";

export const BOT_TEMPLATE_CATEGORIES = [
  { id: "all", labelKo: "전체" },
  { id: "coding", labelKo: "개발·코드" },
  { id: "releases_ci", labelKo: "릴리스·CI" },
  { id: "support_triage", labelKo: "지원·분류" },
  { id: "planning_docs", labelKo: "기획·문서" },
  { id: "ops", labelKo: "운영·장애" },
  { id: "personal_assistant", labelKo: "개인 비서·채널" },
] as const;

export const BotTemplateGalleryCategorySchema = z.enum([
  "coding",
  "releases_ci",
  "support_triage",
  "planning_docs",
  "ops",
  "personal_assistant",
]);
export type BotTemplateGalleryCategory = z.infer<typeof BotTemplateGalleryCategorySchema>;

export const TemplateConnectorSlotSchema = z.strictObject({
  slot: z.string().min(1).max(64),
  displayName: z.string().min(1).max(120),
  requirement: z.enum(["required", "any_of", "optional"]),
  groupId: z.string().min(1).max(64).optional(),
  state: z.enum(["connected", "not_connected", "permission_required"]).optional(),
});
export type TemplateConnectorSlot = z.infer<typeof TemplateConnectorSlotSchema>;

export const TemplateBundledSkillRefSchema = z.strictObject({
  skillId: z.string().min(1).max(128),
  nameKo: z.string().min(1).max(120),
});
export type TemplateBundledSkillRef = z.infer<typeof TemplateBundledSkillRefSchema>;

export const TemplateDefaultTriggerSchema = z.strictObject({
  label: z.enum(["off", "first_chat"]),
  whenKo: z.string().min(1).max(160),
  routineId: z.string().min(1).max(128).optional(),
});
export type TemplateDefaultTrigger = z.infer<typeof TemplateDefaultTriggerSchema>;

export const BotTemplateListingV1Schema = z.strictObject({
  templateId: z.string().min(1).max(128),
  packId: z.string().min(1).max(128),
  packVersion: z.number().int().positive(),
  galleryCategory: BotTemplateGalleryCategorySchema,
  titleKo: z.string().min(1).max(120),
  summaryKo: z.string().min(1).max(400),
  source: z.enum(["builtin", "link"]),
  sampleChatMd: z.string().min(1).max(8_192),
  firstStepsKo: z.array(z.string().min(1).max(240)).min(1).max(6),
  bundledSkills: z.array(TemplateBundledSkillRefSchema).default([]),
  defaultTriggers: z.array(TemplateDefaultTriggerSchema).default([]),
  integrations: z.array(TemplateConnectorSlotSchema).default([]),
  needsSetup: z.boolean().optional(),
});
export type BotTemplateListingV1 = z.infer<typeof BotTemplateListingV1Schema>;

export const FromALinkPreviewRequestSchema = z.strictObject({
  url: z.string().min(1).max(2_048),
  expectedSha256: z
    .string()
    .regex(/^[0-9a-f]{64}$/)
    .optional(),
  selectedAgentSlug: z
    .string()
    .regex(/^[a-z0-9][a-z0-9_-]{1,46}[a-z0-9]$/)
    .optional(),
});
export type FromALinkPreviewRequest = z.infer<typeof FromALinkPreviewRequestSchema>;

export const ImportBundlePreviewRequestSchema = z.strictObject({
  format: z
    .enum([
      "auto",
      "native_recipe_v2",
      "botmrr_markdown",
      "grok_bot_prompt_json_v1",
      "agent_skill_dir",
      "agent_plugin_manifest",
      "openbot_yaml_v1",
      "bot_markdown_v1",
      "bot_pack_zip_v1",
    ])
    .optional(),
  fileName: z.string().min(1).max(256).optional(),
  rawText: z.string().max(1_048_576).optional(),
  zipBase64: z.string().max(3_145_728).optional(),
  files: z
    .array(
      z.strictObject({
        relPath: z.string().min(1).max(256),
        contentUtf8: z.string().optional(),
        contentBase64: z.string().optional(),
      }),
    )
    .max(256)
    .optional(),
  selectedAgentSlug: z
    .string()
    .regex(/^[a-z0-9][a-z0-9_-]{1,46}[a-z0-9]$/)
    .optional(),
  gitCommit: z
    .string()
    .regex(/^[0-9a-f]{40}$/)
    .optional(),
});
export type ImportBundlePreviewRequest = z.infer<typeof ImportBundlePreviewRequestSchema>;

export const FromALinkErrorCodeSchema = z.enum([
  "scheme_not_allowed",
  "non_public_host",
  "redirect_blocked",
  "manifest_too_large",
  "sha256_mismatch",
  "unverified_digest",
  "invalid_pack",
]);
export type FromALinkErrorCode = z.infer<typeof FromALinkErrorCodeSchema>;

export const FromALinkPreviewResultSchema = z.discriminatedUnion("ok", [
  z.strictObject({
    ok: z.literal(true),
    intentId: z.string().min(1),
    packId: z.string().min(1),
    packVersion: z.number().int().positive(),
    bundleSha256: z.string().regex(/^[0-9a-f]{64}$/),
    previewSha256: z.string().regex(/^[0-9a-f]{64}$/),
    policyEpoch: z.number().int().nonnegative(),
    titleKo: z.string().min(1),
    summaryKo: z.string().min(1),
    autonomyLevel: z.literal(0),
    routinesPaused: z.literal(true),
    scriptsInert: z.literal(true),
    warnings: z.array(z.string()).default([]),
  }),
  z.strictObject({
    ok: z.literal(false),
    code: FromALinkErrorCodeSchema,
    messageKo: z.string().min(1).max(400),
    blockers: z.array(z.string().max(256)).max(64).optional(),
  }),
]);
export type FromALinkPreviewResult = z.infer<typeof FromALinkPreviewResultSchema>;

export const BringItOverSourceSchema = z.strictObject({
  sourceId: z.enum(["hermes", "local_markdown", "custom_dir"]),
  label: z.string().min(1).max(120),
  detected: z.boolean(),
});
export type BringItOverSource = z.infer<typeof BringItOverSourceSchema>;

export const BringItOverImportSchema = z.strictObject({
  sourceId: z.enum(["hermes", "local_markdown", "custom_dir"]),
  intentId: z.string().min(1),
  bundleSha256: z.string().regex(/^[0-9a-f]{64}$/),
  previewSha256: z.string().regex(/^[0-9a-f]{64}$/),
  importedFiles: z.array(z.string().min(1)).default([]),
  skippedPaths: z.array(z.string().min(1)).default([]),
  autonomyLevel: z.literal(0),
  routinesPaused: z.literal(true),
  scriptsInert: z.literal(true),
});
export type BringItOverImport = z.infer<typeof BringItOverImportSchema>;

export const BotExecHostSchema = z.strictObject({
  hostId: z.string().min(1).max(128),
  kind: z.enum(["local", "ssh", "remote_agentflow"]),
  label: z.string().min(1).max(120),
  address: z.string().min(1).max(512).nullable().optional(),
  state: z.enum(["ready", "server_required", "unreachable"]),
  selectable: z.boolean(),
});
export type BotExecHost = z.infer<typeof BotExecHostSchema>;

export const BotCreateOptionsSchema = z.strictObject({
  asOf: z.number().int().nonnegative(),
  hosts: z.array(BotExecHostSchema),
  agents: z.array(
    z.strictObject({
      harness: z.string().min(1),
      label: z.string().min(1),
      tier: z.enum(["scoped", "unscoped"]),
      installed: z.boolean(),
    }),
  ),
  importCandidates: z.array(BringItOverSourceSchema),
});
export type BotCreateOptions = z.infer<typeof BotCreateOptionsSchema>;

export const RoutineSafeDryRunQuietHoursSchema = z.strictObject({
  start: z.string().min(1),
  end: z.string().min(1),
  timezone: z.string().min(1).optional(),
});

export const RoutineSafeDryRunDetailSchema = z.strictObject({
  result: z.string().max(4_000),
  valid: z.boolean(),
  wouldExecute: z.boolean(),
  sideEffects: z.literal(false),
  botRunCreated: z.literal(false),
  providerInvoked: z.literal(false),
  estopActive: z.boolean(),
  botArchived: z.boolean(),
  botPaused: z.boolean(),
  paused: z.boolean(),
  activeRunExists: z.boolean(),
  inQuietHoursNow: z.boolean(),
  firstChatPending: z.boolean(),
  firstChatTriggered: z.boolean(),
  scheduleMode: z.string().min(1),
  scheduleSummary: z.string().min(1).max(4_000),
  cron: z.string().min(1).nullable(),
  timezone: z.string().min(1),
  timezoneRule: z.enum(["legacy", "local"]).optional(),
  nextRunAtMs: z.number().int().nonnegative().nullable(),
  nextScheduledSlotMs: z.number().int().nonnegative().nullable(),
  nextRunLabel: z.string().min(1).nullable(),
  missedPolicy: z.string().min(1),
  overlapPolicy: z.string().min(1),
  quietHours: RoutineSafeDryRunQuietHoursSchema.nullable(),
  critical: z.boolean(),
  workflowId: z.string().min(1).nullable(),
  deepDrill: z.boolean(),
  promptPreview: z.string().max(4_000),
  warnings: z.array(z.string().min(1)),
  errors: z.array(z.string().min(1)),
});

export const RoutineSafeDryRunResultSchema = z.strictObject({
  ok: z.boolean(),
  botId: z.string().min(1),
  routineId: z.string().min(1),
  routineRemainedPaused: z.boolean(),
  externalWritesAttempted: z.literal(0),
  state: z.enum(["DONE", "NEEDS_YOU", "FAILED", "ESTOPPED"]),
  summary: z.string().max(4_000),
  dryRun: RoutineSafeDryRunDetailSchema,
});
export type RoutineSafeDryRunResult = z.infer<typeof RoutineSafeDryRunResultSchema>;

export const ParsedScheduleSchema = z.object({
  title: z.string(),
  promptMd: z.string(),
  scheduleMode: z.enum(["daily", "weekdays", "weekly", "monthly", "custom"]),
  timeOfDay: z.string().nullable(),
  daysOfWeek: z.array(z.number().int().min(0).max(6)).nullable(),
  dayOfMonth: z.number().int().min(1).max(31).nullable(),
  cron: z.string().min(1),
  deepDrill: z.boolean(),
  relativeMinutes: z.number().int().nullable(),
});
export type ParsedSchedule = z.infer<typeof ParsedScheduleSchema>;

const FIXED_OFFSET_TIMEZONE_RE = /^[+-]\d{2}:\d{2}$/;

export const SchedulePreviewTimezoneSchema = z
  .string()
  .trim()
  .min(1)
  .max(64)
  .refine(
    (tz) => !FIXED_OFFSET_TIMEZONE_RE.test(tz) && isValidIanaTimeZone(tz),
    "invalid IANA timezone",
  );

export const SchedulePreviewTimeOfDaySchema = z.string().regex(/^(?:[01]\d|2[0-3]):[0-5]\d$/);

export const SchedulePreviewDayOfWeekSchema = z.enum([
  "sun",
  "mon",
  "tue",
  "wed",
  "thu",
  "fri",
  "sat",
  "0",
  "1",
  "2",
  "3",
  "4",
  "5",
  "6",
]);

export const SchedulePreviewCronSchema = z
  .string()
  .trim()
  .min(1)
  .max(120)
  .refine((val) => val.split(/\s+/).length === 5, "cron must have 5 fields");

const previewTimezone = {
  timezoneRule: z.literal("local"),
  timezone: SchedulePreviewTimezoneSchema,
};

export const SchedulePreviewRequestSchema = z.union([
  z.strictObject({
    ...previewTimezone,
    scheduleMode: z.enum(["daily", "weekdays"]),
    timeOfDay: SchedulePreviewTimeOfDaySchema,
  }),
  z.strictObject({
    ...previewTimezone,
    scheduleMode: z.literal("weekly"),
    timeOfDay: SchedulePreviewTimeOfDaySchema,
    daysOfWeek: z.array(SchedulePreviewDayOfWeekSchema).min(1).max(7),
  }),
  z.strictObject({
    ...previewTimezone,
    scheduleMode: z.literal("monthly"),
    timeOfDay: SchedulePreviewTimeOfDaySchema,
    dayOfMonth: z.number().int().min(1).max(31),
  }),
  z.strictObject({
    ...previewTimezone,
    scheduleMode: z.literal("interval"),
    intervalMinutes: z.number().int().min(1).max(1_440),
  }),
  z.strictObject({
    ...previewTimezone,
    scheduleMode: z.literal("interval"),
    intervalHours: z.number().int().min(1).max(24),
  }),
  z.strictObject({
    ...previewTimezone,
    scheduleMode: z.literal("custom"),
    cron: SchedulePreviewCronSchema,
  }),
]);
export type SchedulePreviewRequest = z.infer<typeof SchedulePreviewRequestSchema>;

export const SchedulePreviewResponseSchema = z
  .strictObject({
    ...previewTimezone,
    nextRunsMs: z.array(z.number().int().nonnegative().max(8_640_000_000_000_000)).max(3)
      .refine((runs) => runs.every((run, i) => i === 0 || run > (runs[i - 1] ?? 0)), "nextRunsMs must be strictly ascending"),
  });
export type SchedulePreviewResponse = z.infer<typeof SchedulePreviewResponseSchema>;

export const BotDraftSuggestedTriggerSchema = z.strictObject({
  label: z.string().min(1).max(160),
  cron: z.string().min(1).max(120).optional(),
  scheduleMode: z.enum(["daily", "weekly", "interval", "off", "first_chat"]).optional(),
});
export type BotDraftSuggestedTrigger = z.infer<typeof BotDraftSuggestedTriggerSchema>;

export const BotDraftSuggestionSchema = z.strictObject({
  displayName: z.string().min(1).max(120),
  role: z.string().min(1).max(400),
  instructionsMd: z.string().min(1).max(16_384),
  suggestedTriggers: z.array(BotDraftSuggestedTriggerSchema).min(1).max(8),
  suggestedTools: z.array(z.string().min(1).max(128)).max(16),
  suggestedPermission: z.union([z.literal(0), z.literal(1), z.literal(2), z.literal(3)]),
});
export type BotDraftSuggestion = z.infer<typeof BotDraftSuggestionSchema>;

export const BotDraftSuggestionResponseSchema = z.strictObject({
  draft: BotDraftSuggestionSchema,
});
export type BotDraftSuggestionResponse = z.infer<typeof BotDraftSuggestionResponseSchema>;
