import { z } from "zod";

export const SafeIdSchema = z.string().regex(/^[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$/);
export const CardIdSchema = z.string().regex(/^[A-Za-z0-9_-]{1,64}$/);
export const UuidSchema = z
  .string()
  .regex(/^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/);
export const NonEmptyTextSchema = z
  .string()
  .refine((v) => v.trim().length > 0 && !v.includes("\0"));
export const SafeNonFlagTextSchema = z
  .string()
  .refine((v) => v.trim().length > 0 && !v.trimStart().startsWith("-") && !v.includes("\0"));

const COMPOSITION_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}(?:@[1-9][0-9]*)?$/;
const COMPOSITION_YAML_EXT_RE = /\.ya?ml$/i;

function isSafeCompositionPath(value: string): boolean {
  if (value.startsWith("/") || value.startsWith("~")) return false;
  if (value.includes("\\") || /^[A-Za-z]:/.test(value)) return false;
  if (!COMPOSITION_YAML_EXT_RE.test(value)) return false;
  const segments = value.split("/");
  return segments.every(
    (seg, idx) =>
      seg.length > 0 && seg !== ".." && (seg !== "." || (idx === 0 && segments.length > 1)),
  );
}

const CompositionSelectorSchema = z
  .string()
  .refine(
    (v) =>
      v.length > 0 &&
      v.length <= 256 &&
      !/[\s\0\p{Cc}]/u.test(v) &&
      !v.startsWith("-") &&
      !v.includes("..") &&
      (COMPOSITION_ID_RE.test(v) || isSafeCompositionPath(v)),
    "Invalid composition identifier or relative YAML path",
  );

export const ProviderSchema = z.enum(["claude", "codex"]);

export const ProviderOrPresetSchema = SafeNonFlagTextSchema;
export const HoldModeSchema = z.enum(["pause", "cancel", "clear"]);
export const ActOpSchema = z.enum(["approve", "spec_approve", "spec_confirm", "decide"]);

export const ProjectScopedSchema = z
  .object({
    project: SafeIdSchema,
  })
  .strict();

export const RunScopedSchema = z
  .object({
    project: SafeIdSchema,
    run: SafeIdSchema,
  })
  .strict();

export const CardScopedSchema = z
  .object({
    project: SafeIdSchema,
    card: CardIdSchema,
  })
  .strict();

export const HoldSchema = z
  .object({
    project: SafeIdSchema,
    mode: HoldModeSchema,
  })
  .strict();

export const GlobalHoldSchema = z
  .object({
    mode: HoldModeSchema,
  })
  .strict();

export const ProjectAddSchema = z
  .object({
    path: SafeNonFlagTextSchema,
  })
  .strict();

export const InstallSchema = z.union([
  ProjectScopedSchema,
  z
    .object({
      path: SafeNonFlagTextSchema,
      removeV1Registrations: z.literal(true),
    })
    .strict(),
]);

export type InstallInput = z.infer<typeof InstallSchema>;

export const ProjectRemoveSchema = z
  .object({
    id: SafeIdSchema,
  })
  .strict();

export const StartBaseObject = z
  .object({
    project: SafeIdSchema,
    card: CardIdSchema.optional(),
    request_id: z.unknown().optional(),
    title: NonEmptyTextSchema,
    provider: ProviderOrPresetSchema,
    task: SafeNonFlagTextSchema,
    composition: CompositionSelectorSchema.optional(),
    route: SafeNonFlagTextSchema.optional(),
    flow: SafeNonFlagTextSchema.optional(),
    reason: NonEmptyTextSchema.optional(),
    spec: SafeNonFlagTextSchema.optional(),
    profile: SafeNonFlagTextSchema.optional(),
    model: z.union([SafeNonFlagTextSchema, z.array(SafeNonFlagTextSchema)]).optional(),
    allowDirty: z.boolean().optional(),
    reuseExistingWorktree: z.boolean().optional(),
    noApproval: z.boolean().optional(),
    budget: z.number().positive().finite().optional(),
    managed: z.boolean().optional(),
  })
  .strict();

export function refineFlowReason(
  val: Partial<z.infer<typeof StartBaseObject>>,
  ctx: z.RefinementCtx,
  requireCompositionOrFlow: boolean,
): void {
  if (requireCompositionOrFlow && val.composition === undefined && val.flow === undefined) {
    ctx.addIssue({
      code: "custom",
      message: "composition or flow with reason is required",
    });
  }
  if (val.composition !== undefined && val.flow !== undefined) {
    ctx.addIssue({
      code: "custom",
      message: "composition and flow are mutually exclusive",
    });
  }
  if (val.route !== undefined && val.composition === undefined) {
    ctx.addIssue({
      code: "custom",
      message: "route requires composition",
    });
  }
  if ((val.flow !== undefined) !== (val.reason !== undefined)) {
    ctx.addIssue({
      code: "custom",
      message: "flow and reason must be provided together",
    });
  }
}

export const StartSchema = StartBaseObject.superRefine((val, ctx) =>
  refineFlowReason(val, ctx, true),
);

export const PmStartSchema = StartBaseObject.superRefine((val, ctx) =>
  refineFlowReason(val, ctx, false),
);

export type PmStartInput = z.infer<typeof PmStartSchema>;

export const ActSchema = z
  .object({
    project: SafeIdSchema,
    run: SafeIdSchema,
    op: ActOpSchema,
    index: z.number().int().nonnegative(),
    action_key: NonEmptyTextSchema.optional(),
    choice: z.union([z.number().int().nonnegative(), NonEmptyTextSchema]).optional(),
    choice_key: NonEmptyTextSchema.optional(),
    text: NonEmptyTextSchema.optional(),
  })
  .strict()
  .superRefine((val, ctx) => {
    if (val.op === "decide") {
      const hasChoice = val.choice !== undefined;
      const hasText = val.text !== undefined;
      if (hasChoice === hasText) {
        ctx.addIssue({
          code: "custom",
          message: "decide requires exactly one of choice or text",
        });
      }
      return;
    }
    if (val.choice !== undefined || val.choice_key !== undefined || val.text !== undefined) {
      ctx.addIssue({
        code: "custom",
        message: "choice and text are only valid for decide",
      });
    }
  });

export type StartInput = z.infer<typeof StartSchema>;
export type ActInput = z.infer<typeof ActSchema>;
export type HoldMode = z.infer<typeof HoldModeSchema>;

export const MergeSchema = z
  .object({
    project: SafeIdSchema,
    run: SafeIdSchema,
    expect: SafeNonFlagTextSchema,
  })
  .strict();

export type MergeInput = z.infer<typeof MergeSchema>;
