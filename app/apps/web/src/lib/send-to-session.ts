import type { MaterialRef, Session, UserInputInit } from "@codeden/contracts";
import type { CodeDenClient, SendMode } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";

export async function sendToSession(
  client: CodeDenClient,
  session: Session,
  input: UserInputInit,
  mode: SendMode,
  opts?: { materialRef?: MaterialRef; clientMessageId?: string; serviceTier?: string | null },
): Promise<void> {
  if (session.role === "agent" || session.role === "worker") {
    return client.sendMessage(session.id, input, mode, opts);
  }
  if (opts?.materialRef) {
    throw new ApiRequestError(
      501,
      "route_unsupported",
      "Verified material references are not supported on this route",
    );
  }
  const whenBusy = mode === "steer" ? "steer" : "queue";
  if (opts?.clientMessageId) {
    await client.orchestration.send(session.role, session.projectId, input, whenBusy, {
      clientMessageId: opts.clientMessageId,
    });
  } else {
    await client.orchestration.send(session.role, session.projectId, input, whenBusy);
  }
}
