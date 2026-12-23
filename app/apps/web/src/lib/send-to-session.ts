import type { Session, UserInputInit } from "@codeden/contracts";
import type { CodeDenClient, SendMode } from "@/lib/api";
import type { SendMessageOptions } from "@/lib/api/client";
import { ApiRequestError } from "@/lib/api/http";

export async function sendToSession(
  client: CodeDenClient,
  session: Session,
  input: UserInputInit,
  mode: SendMode,
  opts?: SendMessageOptions,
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
  await client.orchestration.send(
    session.role,
    session.projectId,
    input,
    mode === "steer" ? "steer" : "queue",
  );
}
