import type { MaterialRef } from "@codeden/contracts";
import { ApiRequestError } from "@/lib/api/http";
import type { Draft } from "@/stores/composer";

const MAX_CLIENT_MESSAGE_ID_LEN = 256;

export function createClientMessageId(): string {
  const cryptoApi = globalThis.crypto;
  if (cryptoApi && typeof cryptoApi.getRandomValues === "function") {
    const bytes = cryptoApi.getRandomValues(new Uint8Array(16));
    let out = "";
    for (const byte of bytes) {
      out += byte.toString(16).padStart(2, "0");
    }
    return out;
  }
  if (cryptoApi && typeof cryptoApi.randomUUID === "function") {
    return cryptoApi.randomUUID();
  }
  return `web-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
}

export function resolveClientMessageId(explicit?: string | null): string {
  const trimmed = explicit?.trim();
  if (trimmed && trimmed.length <= MAX_CLIENT_MESSAGE_ID_LEN) {
    return trimmed;
  }
  return createClientMessageId();
}

export function shouldPreserveClientMessageIdOnError(error: unknown): boolean {
  if (!(error instanceof ApiRequestError)) return true;
  if (error.status === 401) return false;
  if (error.code === "idempotency_key_conflict" || error.code === "invalid_client_message_id") {
    return false;
  }
  return true;
}

export function draftSendFingerprint(draft: Draft, materialRef?: MaterialRef | null): string {
  return JSON.stringify([
    draft.text,
    draft.attachments.map((attachment) => attachment.id),
    materialRef
      ? [materialRef.projectId, materialRef.id, materialRef.sha256, materialRef.kind]
      : null,
    draft.recipient ? [draft.recipient.id, draft.recipient.createdAt] : null,
    draft.pmIssue ? [draft.pmIssue.repo, draft.pmIssue.number] : null,
  ]);
}
