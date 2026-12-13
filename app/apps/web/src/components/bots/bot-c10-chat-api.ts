import { serverOrigin } from "@/lib/api";

export interface BotToneFile {
  readonly fileName: string;
  readonly content: string;
  readonly sha256: string;
  readonly bytes: number;
  readonly updatedAt: number;
}

export type BotPersonaPatchResult =
  | {
      readonly ok: true;
      readonly bot?: {
        readonly botId: string;
        readonly role?: string;
        readonly instructionsMd?: string | null;
      };
    }
  | { readonly ok: false; readonly error: string; readonly statusCode?: number };

export type BotToneSaveResult =
  | { readonly ok: true; readonly tone: BotToneFile }
  | { readonly ok: false; readonly error: string; readonly statusCode?: number };

export type BotToneDeleteResult =
  | { readonly ok: true; readonly removed: boolean }
  | { readonly ok: false; readonly error: string; readonly statusCode?: number };

const UNREACHABLE_ERROR = "Failed to reach AgentFlow server";

async function readErrorMessage(res: Response, fallback: string): Promise<string> {
  const payload = (await res.json().catch(() => null)) as {
    error?: string | { message?: string };
    message?: string;
  } | null;
  if (typeof payload?.error === "string" && payload.error.trim().length > 0) {
    return payload.error;
  }
  if (
    payload?.error &&
    typeof payload.error === "object" &&
    typeof payload.error.message === "string" &&
    payload.error.message.trim().length > 0
  ) {
    return payload.error.message;
  }
  if (typeof payload?.message === "string" && payload.message.trim().length > 0) {
    return payload.message;
  }
  return `${fallback} (HTTP ${res.status})`;
}

function parseToneFile(raw: unknown): BotToneFile | null {
  if (!raw || typeof raw !== "object") return null;
  const obj = raw as Record<string, unknown>;
  if (
    typeof obj.fileName !== "string" ||
    typeof obj.content !== "string" ||
    typeof obj.sha256 !== "string" ||
    typeof obj.bytes !== "number" ||
    typeof obj.updatedAt !== "number"
  ) {
    return null;
  }
  return {
    fileName: obj.fileName,
    content: obj.content,
    sha256: obj.sha256,
    bytes: obj.bytes,
    updatedAt: obj.updatedAt,
  };
}

export async function fetchBotToneFile(
  botId: string,
  signal?: AbortSignal,
): Promise<BotToneFile | null> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}/tone`, {
      credentials: "include",
      signal,
      cache: "no-store",
    });
    if (!res.ok) return null;
    const body = (await res.json().catch(() => null)) as { tone?: unknown } | null;
    return parseToneFile(body?.tone);
  } catch {
    return null;
  }
}

export async function saveBotToneFile(
  botId: string,
  input: { readonly fileName: string; readonly content: string },
): Promise<BotToneSaveResult> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}/tone`, {
      method: "PUT",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        fileName: input.fileName.trim() || "tone.md",
        content: input.content,
      }),
    });
    if (!res.ok) {
      return {
        ok: false,
        error: await readErrorMessage(res, "봇 말투 저장에 실패했습니다"),
        statusCode: res.status,
      };
    }
    const body = (await res.json().catch(() => null)) as { tone?: unknown } | null;
    const tone = parseToneFile(body?.tone);
    if (!tone) {
      return { ok: false, error: "저장된 말투 응답 형식이 올바르지 않습니다", statusCode: 500 };
    }
    return { ok: true, tone };
  } catch {
    return { ok: false, error: UNREACHABLE_ERROR };
  }
}

export async function deleteBotToneFile(botId: string): Promise<BotToneDeleteResult> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}/tone`, {
      method: "DELETE",
      credentials: "include",
    });
    if (!res.ok) {
      return {
        ok: false,
        error: await readErrorMessage(res, "봇 말투 삭제에 실패했습니다"),
        statusCode: res.status,
      };
    }
    const body = (await res.json().catch(() => null)) as { removed?: boolean } | null;
    return { ok: true, removed: Boolean(body?.removed) };
  } catch {
    return { ok: false, error: UNREACHABLE_ERROR };
  }
}

export async function patchBotPersona(
  botId: string,
  patch: { readonly role?: string; readonly instructionsMd?: string | null },
): Promise<BotPersonaPatchResult> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}`, {
      method: "PATCH",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(patch),
    });
    if (!res.ok) {
      return {
        ok: false,
        error: await readErrorMessage(res, "봇 역할·지침 저장에 실패했습니다"),
        statusCode: res.status,
      };
    }
    const body = (await res.json().catch(() => null)) as {
      bot?: { botId: string; role?: string; instructionsMd?: string | null };
    } | null;
    return { ok: true, bot: body?.bot };
  } catch {
    return { ok: false, error: UNREACHABLE_ERROR };
  }
}
