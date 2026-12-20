import { z } from "zod";

const service = z.enum(["gmail", "google_calendar"]);
const id = z.string().regex(/^[A-Za-z0-9_-]{1,96}$/);
const operation = z.enum(["mail.list", "mail.read", "calendar.availability"]);
const writeOperation = z.enum(["calendar.create", "mail.send", "channel.send"]);
const version = z.number().int().positive();
const grant = z.strictObject({
  botId: id,
  contextKind: z.enum(["direct", "workflow"]),
  contextId: id,
  operation,
  valid: z.boolean(),
});
export const PersonalConnectionSchema = z.strictObject({
  connectionId: id,
  connectorId: z
    .string()
    .regex(/^[A-Za-z0-9_.-]{1,118}$/)
    .refine((value) => !value.includes("..")),
  kind: service,
  number: version,
  alias: z.string().nullable(),
  version,
  status: z.enum([
    "connected",
    "readable",
    "reauth_required",
    "insufficient_scope",
    "source_unavailable",
    "refresh_required",
  ]),
  grants: z.array(grant),
  providerStatus: z.enum(["unknown", "verified", "reauth_required"]),
  remembered: z.boolean().optional(),
  canRefresh: z.boolean().optional(),
  expiresAt: z.number().int().optional(),
  scopes: z.array(z.string()).optional(),
});
export const PersonalManagementSchema = z.strictObject({
  services: z.array(
    z.strictObject({
      kind: service,
      scopes: z.array(z.string()),
      writeScopes: z.array(z.string()).optional(),
      operations: z.array(operation),
      writeOperations: z.array(writeOperation).optional(),
      configured: z.boolean(),
    }),
  ),
  connections: z.array(
    z.union([
      PersonalConnectionSchema,
      z.strictObject({
        connectionId: id,
        status: z.literal("cleanup_pending"),
      }),
    ]),
  ),
});
export const PersonalAliasSchema = z.strictObject({ connectionId: id, version, alias: z.string() });
export type PersonalConnection = z.infer<typeof PersonalConnectionSchema>;
export type PersonalManagement = z.infer<typeof PersonalManagementSchema>;

export const PersonalLoginSchema = z.object({
  state: z.string(),
  session: z.string(),
  authorizeUrl: z.url(),
  expiresAt: z.number(),
  scopes: z.array(z.string()),
  mode: z.literal("loopback"),
});
export const PersonalConsentSchema = z.union([
  z.object({ waiting: z.literal(true) }),
  z.object({ connectionId: id, scopes: z.array(z.string()) }),
]);
export const PersonalPreviewSchema = z.object({
  previewId: z.string(),
  affected: z.array(z.object({ connectionId: id })),
  possiblyShared: z.array(z.string()),
  otherProjectClientsMayRequireReauthentication: z.boolean(),
});
export const PersonalRevokedSchema = z.object({
  accessBlocked: z.literal(true),
  localDeleted: z.boolean(),
  remote: z.enum(["accepted", "failed", "unknown"]),
});
export const PersonalTargetSchema = z.object({
  sender: z.string(),
  subject: z.string(),
  receivedAt: z.string(),
});
export const PersonalAnswerSchema = z.object({
  requestId: id,
  conversationId: id,
  summary: z.string(),
  result: z.object({
    source: z.string(),
    observedAt: z.string(),
    timeZone: z.string(),
    status: z.enum(["ok", "partial"]),
    items: z.array(
      z.union([
        z.object({ text: z.string() }),
        PersonalTargetSchema,
        z.object({ start: z.string(), end: z.string() }),
      ]),
    ),
    missing: z.number(),
    nextCursor: z.unknown().transform((v) => v != null),
  }),
});
export type PersonalTarget = z.infer<typeof PersonalTargetSchema>;
export type PersonalAnswer = z.infer<typeof PersonalAnswerSchema>;
export const PersonalBotListSchema = z.object({
  bots: z.array(z.object({ botId: id, displayName: z.string(), state: z.string() })),
});
export const PersonalConversationSchema = z.object({ conversationId: id });
export const PersonalWorkflowsSchema = z.object({
  workflows: z.array(
    z.object({
      workflowId: id,
      name: z.string(),
      enabled: z.boolean(),
      definition: z.object({
        steps: z.array(
          z.object({
            kind: z.string(),
            connectorId: z.string().optional(),
            operation: z.string().optional(),
            args: z.object({ timeZone: z.string() }).optional().catch(undefined),
          }),
        ),
      }),
    }),
  ),
});
export const PersonalCountsSchema = z.object({
  outcome: z.object({ readCount: z.number(), filteredCount: z.number() }),
});
