import { ApiRequestError } from "@/lib/api";
import type { MessageKey, MessageParams } from "@/lib/i18n";

export type Translate = (key: MessageKey, params?: MessageParams) => string;
export type ErrorMessages = Readonly<Partial<Record<string, MessageKey>>>;

const COMMON: ErrorMessages = {
  owner_required: "request.ownerOnly",
  readonly_forbidden: "request.viewOnly",
};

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
  return error.status === 0 ? t("request.offline") : describeErrorCode(error.code, t, messages);
}
