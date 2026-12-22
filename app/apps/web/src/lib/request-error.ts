import { ApiRequestError } from "@/lib/api";
import type { MessageKey } from "@/lib/i18n";

type Translate = (key: MessageKey) => string;

export function describeRequestError(
  error: unknown,
  t: Translate,
  messages: Readonly<Partial<Record<string, MessageKey>>> = {},
): string {
  if (error instanceof ApiRequestError) {
    if (error.status === 0) return t("request.offline");
    const key = Object.hasOwn(messages, error.code) ? messages[error.code] : undefined;
    return key ? t(key) : error.message;
  }
  return error instanceof Error ? error.message : String(error);
}
