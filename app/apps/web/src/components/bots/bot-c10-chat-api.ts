import {
  type BotPersonaPatchBot,
  type BotPersonaPatchRequest,
  BotPersonaPatchRequestSchema,
  BotPersonaPatchResponseSchema,
  BotToneDeleteResponseSchema,
  type BotToneFile,
  BotToneGetResponseSchema,
  type BotTonePutRequest,
  BotTonePutRequestSchema,
  BotTonePutResponseSchema,
} from "@codeden/contracts";
import { serverOrigin } from "@/lib/api";
import { explainDeviceRefusal, botFetch as fetch } from "@/lib/view-only";

export type { BotPersonaPatchBot, BotPersonaPatchRequest, BotToneFile, BotTonePutRequest };

export type BotPersonaPatchResult =
  | { readonly ok: true; readonly bot: BotPersonaPatchBot }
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
    error?: string | { code?: string; message?: string };
    message?: string;
  } | null;
  if (typeof payload?.error === "string" && payload.error.trim().length > 0) {
    return payload.error;
  }
  const error = typeof payload?.error === "object" ? payload.error : null;
  const refusal = explainDeviceRefusal(res, error?.code, error?.message);
  if (refusal) return refusal;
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

export async function fetchBotToneFile(
  botId: string,
  signal?: AbortSignal,
): Promise<BotToneFile | null> {
  let res: Response;
  try {
    res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}/tone`, {
      credentials: "include",
      signal,
      cache: "no-store",
    });
  } catch (err) {
    if (err instanceof DOMException && err.name === "AbortError") {
      throw err;
    }
    throw new Error(UNREACHABLE_ERROR);
  }
  if (!res.ok) {
    throw new Error(await readErrorMessage(res, "봇 말투를 불러오지 못했습니다"));
  }
  const body: unknown = await res.json().catch(() => null);
  const parsed = BotToneGetResponseSchema.safeParse(body);
  if (!parsed.success) {
    throw new Error("봇 말투 응답 형식이 올바르지 않습니다");
  }
  return parsed.data.tone;
}

export async function saveBotToneFile(
  botId: string,
  input: BotTonePutRequest,
): Promise<BotToneSaveResult> {
  const reqPayload = BotTonePutRequestSchema.safeParse({
    fileName: input.fileName.trim() || "tone.md",
    content: input.content,
  });
  if (!reqPayload.success) {
    return { ok: false, error: "말투 파일명과 내용을 입력해 주세요.", statusCode: 400 };
  }
  try {
    const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}/tone`, {
      method: "PUT",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(reqPayload.data),
    });
    if (!res.ok) {
      return {
        ok: false,
        error: await readErrorMessage(res, "봇 말투 저장에 실패했습니다"),
        statusCode: res.status,
      };
    }
    const body: unknown = await res.json().catch(() => null);
    const parsed = BotTonePutResponseSchema.safeParse(body);
    if (!parsed.success) {
      return { ok: false, error: "저장된 말투 응답 형식이 올바르지 않습니다", statusCode: 500 };
    }
    return { ok: true, tone: parsed.data.tone };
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
    const body: unknown = await res.json().catch(() => null);
    const parsed = BotToneDeleteResponseSchema.safeParse(body);
    if (!parsed.success) {
      return { ok: false, error: "말투 삭제 응답 형식이 올바르지 않습니다", statusCode: 500 };
    }
    return { ok: true, removed: parsed.data.removed };
  } catch {
    return { ok: false, error: UNREACHABLE_ERROR };
  }
}

export async function patchBotPersona(
  botId: string,
  patch: BotPersonaPatchRequest,
): Promise<BotPersonaPatchResult> {
  const reqPayload = BotPersonaPatchRequestSchema.safeParse(patch);
  if (!reqPayload.success) {
    return { ok: false, error: "봇 역할·전용 지침 입력이 올바르지 않습니다.", statusCode: 400 };
  }
  try {
    const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}`, {
      method: "PATCH",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(reqPayload.data),
    });
    if (!res.ok) {
      return {
        ok: false,
        error: await readErrorMessage(res, "봇 역할·지침 저장에 실패했습니다"),
        statusCode: res.status,
      };
    }
    const body: unknown = await res.json().catch(() => null);
    const parsed = BotPersonaPatchResponseSchema.safeParse(body);
    if (!parsed.success) {
      return { ok: false, error: "저장된 봇 응답 형식이 올바르지 않습니다", statusCode: 500 };
    }
    return { ok: true, bot: parsed.data.bot };
  } catch {
    return { ok: false, error: UNREACHABLE_ERROR };
  }
}
