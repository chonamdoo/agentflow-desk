import {
  compileGenUiBlockToA2UiSurface,
  redactSecrets,
  validateAndClassifyA2UiSurface,
} from "@codeden/contracts";
import { z } from "zod";

/** AG-UI `ACTIVITY_SNAPSHOT.activityType` for bot-drawn UI blocks (mobile `GenUiActivityMapper`). */
export const GENUI_ACTIVITY_TYPE = "genui";

export const GENUI_ALLOWED_KINDS = [
  "form",
  "choice_list",
  "progress_group",
  "table",
  "preview_card",
  "toggle_group",
] as const;
export type GenUiKind = (typeof GENUI_ALLOWED_KINDS)[number];

const SAFE_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;
const id = z.string().regex(SAFE_ID_RE);
const text = (max: number) => z.string().max(max);

/** The mobile gate degrades a block whose submit label reads like an approval; so do we. */
const FORBIDDEN_LABEL_WORDS = ["approve", "allow", "confirm", "승인", "허용", "확인"] as const;
const FORBIDDEN_TITLE_MIMICRY = ["agentflow 검증 요약", "actiondescriptor"] as const;

/** A form must never ask the owner to type a credential into a bot-drawn field. */
const SECRET_FIELD_RE =
  /password|passcode|passwd|비밀\s*번호|암호|패스워드|card\s*(number|no)|카드\s*번호|cvv|cvc|\botp\b|\bpin\b|secret|api[\s_-]*key|token|private\s*key|seed\s*phrase|주민\s*등록|\bssn\b|인증\s*번호|보안\s*코드/i;

function asksForSecret(...parts: readonly string[]): boolean {
  return parts.some((part) => SECRET_FIELD_RE.test(part));
}

function mimicsAuthority(label: string): boolean {
  const lowered = label.trim().toLowerCase();
  return FORBIDDEN_LABEL_WORDS.some((word) => lowered.includes(word));
}

const FieldSchema = z
  .object({
    id,
    label: text(120).min(1),
    value: text(500).default(""),
    placeholder: text(200).default(""),
    required: z.boolean().default(false),
  })
  .strict();

const OptionSchema = z
  .object({
    id,
    title: text(120).min(1),
    subtitle: text(200).default(""),
    selected: z.boolean().default(false),
  })
  .strict();

const ProgressItemSchema = z
  .object({
    id,
    label: text(120).min(1),
    detail: text(200).default(""),
    fraction: z.number().min(0).max(1),
  })
  .strict();

const ToggleSchema = z
  .object({
    id,
    label: text(120).min(1),
    schedule: text(120).default(""),
    enabled: z.boolean(),
  })
  .strict();

const PreviewSchema = z
  .object({
    title: text(160).min(1),
    subtitle: text(240).optional(),
    url: z
      .string()
      .max(512)
      .refine((value) => /^https:\/\//i.test(value), "preview url must be https")
      .optional(),
    live: z.boolean().default(false),
  })
  .strict();

/** What a bot hands the server. Everything the owner sees is bounded and bot-attributed. */
export const GenUiBlockInputSchema = z
  .object({
    kind: z.enum(GENUI_ALLOWED_KINDS),
    title: text(200).min(1),
    subtitle: text(400).optional(),
    submitLabel: text(40).optional(),
    /** Id of the form field whose submitted value names the target on the approval card. */
    targetFieldId: id.optional(),
    fields: z.array(FieldSchema).max(12).default([]),
    options: z.array(OptionSchema).max(20).default([]),
    progress: z.array(ProgressItemSchema).max(12).default([]),
    toggles: z.array(ToggleSchema).max(12).default([]),
    columns: z.array(text(80)).max(8).default([]),
    rows: z
      .array(z.array(text(200)).max(8))
      .max(50)
      .default([]),
    preview: PreviewSchema.optional(),
    fallback: text(1000).optional(),
  })
  .strict()
  .superRefine((block, ctx) => {
    if (block.kind === "form" && block.fields.length === 0) {
      ctx.addIssue({
        code: "custom",
        path: ["fields"],
        message: "a form needs at least one field",
      });
    }
    if (block.kind === "progress_group" && block.progress.length === 0) {
      ctx.addIssue({ code: "custom", path: ["progress"], message: "no progress items" });
    }
    const ids = block.fields.map((field) => field.id);
    if (new Set(ids).size !== ids.length) {
      ctx.addIssue({ code: "custom", path: ["fields"], message: "duplicate field id" });
    }
    if (block.targetFieldId !== undefined && !ids.includes(block.targetFieldId)) {
      ctx.addIssue({ code: "custom", path: ["targetFieldId"], message: "unknown field id" });
    }
    if (block.submitLabel !== undefined && mimicsAuthority(block.submitLabel)) {
      ctx.addIssue({
        code: "custom",
        path: ["submitLabel"],
        message: "submit label must not read like an approval",
      });
    }
    const title = block.title.trim().toLowerCase();
    if (FORBIDDEN_TITLE_MIMICRY.some((phrase) => title.includes(phrase))) {
      ctx.addIssue({
        code: "custom",
        path: ["title"],
        message: "title must not imitate the app's verification summary",
      });
    }
    for (const [index, field] of block.fields.entries()) {
      if (FORBIDDEN_LABEL_WORDS.some((word) => field.label.trim().toLowerCase() === word)) {
        ctx.addIssue({
          code: "custom",
          path: ["fields", index, "label"],
          message: "field label must not be an approval word",
        });
      }
      if (asksForSecret(field.label, field.id, field.placeholder)) {
        ctx.addIssue({
          code: "custom",
          path: ["fields", index, "label"],
          message: "a form must not ask for a password, card number, code or other secret",
        });
      }
    }
  });
export type GenUiBlockInput = z.output<typeof GenUiBlockInputSchema>;

function clean(value: string): string {
  return redactSecrets(value)
    .replace(/\p{Cc}/gu, " ")
    .trim();
}

function cleanBlock(block: GenUiBlockInput): GenUiBlockInput {
  return {
    ...block,
    title: clean(block.title),
    ...(block.subtitle !== undefined ? { subtitle: clean(block.subtitle) } : {}),
    ...(block.submitLabel !== undefined ? { submitLabel: clean(block.submitLabel) } : {}),
    ...(block.fallback !== undefined ? { fallback: clean(block.fallback) } : {}),
    fields: block.fields.map((f) => ({
      ...f,
      label: clean(f.label),
      value: clean(f.value),
      placeholder: clean(f.placeholder),
    })),
    options: block.options.map((o) => ({
      ...o,
      title: clean(o.title),
      subtitle: clean(o.subtitle),
    })),
    progress: block.progress.map((p) => ({ ...p, label: clean(p.label), detail: clean(p.detail) })),
    toggles: block.toggles.map((t) => ({
      ...t,
      label: clean(t.label),
      schedule: clean(t.schedule),
    })),
    columns: block.columns.map(clean),
    rows: block.rows.map((row) => row.map(clean)),
  };
}

function isA2UiSurfaceInput(raw: unknown): boolean {
  if (Array.isArray(raw)) return true;
  if (!raw || typeof raw !== "object") return false;
  const record = raw as Record<string, unknown>;
  return (
    Array.isArray(record.components) ||
    Array.isArray(record.messages) ||
    (record.a2ui !== undefined && typeof record.kind !== "string")
  );
}

/** Validates and sanitises a bot-authored block (legacy or A2UI v1.0 surface); throws a ZodError when not allowed. */
export function parseGenUiBlock(raw: unknown): GenUiBlockInput {
  if (isA2UiSurfaceInput(raw)) {
    const candidate =
      !Array.isArray(raw) && raw && typeof raw === "object" && "a2ui" in raw
        ? (raw as Record<string, unknown>).a2ui
        : raw;
    const validated = validateAndClassifyA2UiSurface(candidate);
    if (!validated.ok) {
      throw new z.ZodError([
        {
          code: "custom",
          path: ["a2ui"],
          message: validated.message,
        },
      ]);
    }
    const compiled = validated.block;
    return cleanBlock(
      GenUiBlockInputSchema.parse({
        kind: compiled.kind,
        title: compiled.title,
        ...(compiled.subtitle !== undefined ? { subtitle: compiled.subtitle } : {}),
        ...(compiled.submitLabel !== undefined ? { submitLabel: compiled.submitLabel } : {}),
        fields: compiled.fields.map(({ id: fid, label, value, placeholder, required }) => ({
          id: fid,
          label,
          value,
          placeholder,
          required,
        })),
        options: compiled.options.map(({ id: oid, title, subtitle, selected }) => ({
          id: oid,
          title,
          subtitle,
          selected,
        })),
        progress: compiled.progress.map(({ id: pid, label, detail, fraction }) => ({
          id: pid,
          label,
          detail,
          fraction,
        })),
        toggles: compiled.toggles.map(({ id: tid, label, schedule, enabled }) => ({
          id: tid,
          label,
          schedule,
          enabled,
        })),
        columns: [...compiled.columns],
        rows: compiled.rows.map((row) => [...row]),
        ...(compiled.preview !== undefined ? { preview: compiled.preview } : {}),
        fallback: compiled.fallback,
      }),
    );
  }
  return cleanBlock(GenUiBlockInputSchema.parse(raw));
}

/**
 * Builds the AG-UI activity content both mobile mappers read, plus the canonical A2UI v1.0 surface:
 * - iOS `GenUiActivityMapper` reads `kind`, `title`, `subtitle`, `submitLabel`, `fields`,
 *   `options`, `progress`, `columns`, `rows`, `fallback` at the top level;
 * - Android `GenUiActivityMapper` reads `componentType`, `title` and a `payload` object;
 * - A2UI v1.0 consumers read `a2ui` (`createSurface` / `updateComponents` / `updateDataModel`).
 */
export function buildGenUiActivityContent(
  blockId: string,
  block: GenUiBlockInput,
  status: "open" | "submitted",
): Record<string, unknown> {
  const fallback =
    block.fallback ??
    [block.title, ...block.fields.map((f) => `${f.label}: ${f.value || f.placeholder}`)]
      .filter((part) => part.length > 0)
      .join("\n");
  const a2ui = compileGenUiBlockToA2UiSurface(blockId, block);
  return {
    blockId,
    status,
    kind: block.kind,
    componentType: block.kind,
    title: block.title,
    ...(block.subtitle !== undefined ? { subtitle: block.subtitle } : {}),
    ...(block.submitLabel !== undefined ? { submitLabel: block.submitLabel } : {}),
    fields: block.fields,
    options: block.options,
    progress: block.progress.map((p) => ({ id: p.id, label: p.label, fraction: p.fraction })),
    columns: block.columns,
    rows: block.rows,
    fallback,
    a2ui,
    payload: {
      fields: block.fields,
      options: block.options.map(({ id: optionId, title, subtitle }) => ({
        id: optionId,
        title,
        subtitle,
      })),
      progressItems: block.progress.map((p) => ({
        label: p.label,
        detail: p.detail,
        fraction: p.fraction,
      })),
      tableHeaders: block.columns,
      tableRows: block.rows,
      ...(block.preview !== undefined
        ? {
            previewTitle: block.preview.title,
            ...(block.preview.subtitle !== undefined
              ? { previewSubtitle: block.preview.subtitle }
              : {}),
            ...(block.preview.url !== undefined ? { previewUrl: block.preview.url } : {}),
            previewLive: block.preview.live,
          }
        : {}),
      toggles: block.toggles,
      fallbackText: fallback,
    },
  };
}
