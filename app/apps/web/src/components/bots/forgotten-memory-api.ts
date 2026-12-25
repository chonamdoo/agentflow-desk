import { z } from "zod";
import { serverOrigin } from "@/lib/api";
import { botFetch } from "@/lib/view-only";

const Backups = z.object({
  backups: z.array(z.looseObject({ fileName: z.string().min(1), ok: z.boolean() })),
});

const ForgottenNote = z.object({
  botId: z.string().min(1),
  noteId: z.string().min(1),
  forgottenAt: z.int().nonnegative(),
  status: z.enum(["active", "pending", "quarantined", "expired"]),
  titlePreview: z.string(),
  bodyPreview: z.string(),
});

const Preview = z.object({ items: z.array(ForgottenNote) });
const Restored = z.object({ restored: z.array(z.object({ noteId: z.string() })).min(1) });

export type ForgottenNote = z.infer<typeof ForgottenNote> & { readonly fileName: string };

export interface ForgottenMemory {
  readonly notes: readonly ForgottenNote[];
  readonly backups: number;
  readonly unreadable: number;
}

export class ForgottenMemoryError extends Error {
  readonly code: string;

  constructor(code: string, message: string) {
    super(message);
    this.code = code;
  }
}

const SKIPPED_BACKUP_CODES: readonly string[] = [
  "backup_memory_unreadable",
  "backup_not_found",
  "invalid_backup_file",
];

const ErrorBody = z.object({
  error: z.object({ code: z.string(), message: z.string().default("") }),
});

async function request<T>(path: string, schema: z.ZodType<T>, init: RequestInit): Promise<T> {
  const res = await botFetch(`${serverOrigin}/api/bots/backups${path}`, {
    credentials: "include",
    cache: "no-store",
    ...init,
  });
  const payload: unknown = await res.json().catch(() => null);
  if (!res.ok) {
    const parsed = ErrorBody.safeParse(payload);
    const code = parsed.success ? parsed.data.error.code : `http_${res.status}`;
    throw new ForgottenMemoryError(code, parsed.success ? parsed.data.error.message : code);
  }
  return schema.parse(payload);
}

const post = (body: object, signal?: AbortSignal): RequestInit => ({
  method: "POST",
  headers: { "content-type": "application/json" },
  body: JSON.stringify(body),
  signal,
});

export async function listForgottenMemory(
  botId: string,
  signal?: AbortSignal,
): Promise<ForgottenMemory> {
  const { backups } = await request("", Backups, { signal });
  const previews = await Promise.all(
    backups.map(async ({ fileName, ok }) => {
      if (!ok) return null;
      try {
        const { items } = await request(
          "/memory-restore/preview",
          Preview,
          post({ fileName }, signal),
        );
        return items.filter((item) => item.botId === botId).map((item) => ({ ...item, fileName }));
      } catch (error) {
        if (error instanceof ForgottenMemoryError && SKIPPED_BACKUP_CODES.includes(error.code)) {
          return null;
        }
        throw error;
      }
    }),
  );
  const newest = new Map<string, ForgottenNote>();
  for (const note of previews.flatMap((items) => items ?? [])) {
    if (!newest.has(note.noteId)) newest.set(note.noteId, note);
  }
  return {
    notes: [...newest.values()].sort((a, b) => b.forgottenAt - a.forgottenAt),
    backups: backups.length,
    unreadable: previews.filter((items) => items === null).length,
  };
}

export async function restoreForgottenNote({ botId, noteId, fileName }: ForgottenNote) {
  await request(
    "/memory-restore/unforget",
    Restored,
    post({ fileName, items: [{ botId, noteId }] }),
  );
}
