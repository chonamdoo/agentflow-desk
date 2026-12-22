import type { MaterialRef, Session, UserInputInit } from "@codeden/contracts";
import type { CodeDenClient, SendMode } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import type { MessageKey } from "@/lib/i18n";

export async function sendToSession(
  client: CodeDenClient,
  session: Session,
  input: UserInputInit,
  mode: SendMode,
  opts?: { materialRef?: MaterialRef },
): Promise<string> {
  if (session.role === "agent" || session.role === "worker") {
    await client.sendMessage(session.id, input, mode, opts);
    return session.id;
  }
  if (opts?.materialRef) {
    throw new ApiRequestError(
      501,
      "route_unsupported",
      "Verified material references are not supported on this route",
    );
  }
  const { sessionId } = await client.orchestration.send(
    session.role,
    session.projectId,
    input,
    mode === "steer" ? "steer" : "queue",
  );
  return sessionId;
}

const ARCHIVED_CODES = new Set(["session_archived", "role_session_archived"]);

export const isArchivedRefusal = (error: unknown): boolean =>
  error instanceof ApiRequestError && error.status === 409 && ARCHIVED_CODES.has(error.code);

export const sendErrorText = (error: Error, t: (key: MessageKey) => string): string =>
  isArchivedRefusal(error) ? t("thread.archivedSend") : error.message;
