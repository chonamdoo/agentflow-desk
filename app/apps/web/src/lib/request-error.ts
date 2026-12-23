import { ApiRequestError } from "@/lib/api";
import type { MessageKey, MessageParams } from "@/lib/i18n";
import { explainDeviceRefusal } from "@/lib/view-only";

export type Translate = (key: MessageKey, params?: MessageParams) => string;
export type ErrorMessages = Readonly<Partial<Record<string, MessageKey>>>;

const COMMON: ErrorMessages = {
  owner_required: "request.ownerOnly",
};

export function deviceRefusal(error: unknown): string | null {
  if (!(error instanceof ApiRequestError) || !error.response) return null;
  return explainDeviceRefusal(error.response, error.code, error.message);
}

export function describeErrorCode(
  code: string | undefined,
  t: Translate,
  messages: ErrorMessages = {},
): string {
  if (!code) return t("request.failed");
  const known = [messages, COMMON].find((map) => Object.hasOwn(map, code))?.[code];
  return known ? t(known) : `${t("request.failed")} (${code})`;
}

export function describeRequestError(
  error: unknown,
  t: Translate,
  messages: ErrorMessages = {},
): string {
  if (!(error instanceof ApiRequestError)) return t("request.failed");
  if (error.status === 0) return t("request.offline");
  return deviceRefusal(error) ?? describeErrorCode(error.code, t, messages);
}
