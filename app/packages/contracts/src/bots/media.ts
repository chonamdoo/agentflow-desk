import { z } from "zod";
import { PROVIDER_ADAPTER_ID_RE, Sha256HexSchema } from "./schemas";

/** Maximum allowed size for a single remote media download (256 MiB). */
export const MEDIA_DOWNLOAD_MAX_BYTES = 268_435_456 as const;

/** Maximum allowed wall-clock deadline for an async remote media job (30 min). */
export const MEDIA_JOB_DEADLINE_MS = 1_800_000 as const;

export const ProviderAdapterIdSchema = z.string().regex(PROVIDER_ADAPTER_ID_RE);
export type ProviderAdapterId = z.infer<typeof ProviderAdapterIdSchema>;

export const MediaAdapterKindSchema = z.enum(["image", "video"]);
export type MediaAdapterKind = z.infer<typeof MediaAdapterKindSchema>;

const ASPECT_RATIO_RE = /^[1-9]\d{0,2}[:/][1-9]\d{0,2}$/;

export const BotMediaStepParamsSchema = z
  .object({
    kind: MediaAdapterKindSchema,
    duration: z.string().trim().min(1).max(32).optional(),
    resolution: z.string().trim().min(1).max(32).optional(),
    aspectRatio: z.string().trim().regex(ASPECT_RATIO_RE).optional(),
    audio: z.boolean().optional(),
    referenceImageSha256: Sha256HexSchema.optional(),
    budgetCeilingMicros: z.number().int().nonnegative().optional(),
    estimatedCostMicros: z.number().int().nonnegative().optional(),
  })
  .strict();
export type BotMediaStepParams = z.infer<typeof BotMediaStepParamsSchema>;
