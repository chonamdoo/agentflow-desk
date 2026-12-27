import {
  type EditQueuedMessageRequest,
  QueuedMessage,
  SendQueuedNowResponse,
} from "@codeden/contracts";
import { z } from "zod";
import type { Fetcher } from "./http";

export const WaitingMessage = QueuedMessage.extend({
  state: z.string().optional(),
  deviceName: z.string().nullable().optional(),
});
export type WaitingMessage = z.infer<typeof WaitingMessage>;

const WaitingMessageList = z.object({ messages: z.array(WaitingMessage) });

export const isHeld = (message: WaitingMessage) => message.state === "held";

/**
 * A session's queued messages (`/api/sessions/:id/queue`): sent while a turn runs, delivered
 * one at a time when it ends. Edit, delete and send-now reject with a 409 `already_sent`
 * `ApiRequestError` once delivery has taken the message.
 */
export interface QueueApi {
  list(sessionId: string): Promise<WaitingMessage[]>;
  /** Replace the text; attachments stay. */
  edit(sessionId: string, messageId: string, text: string): Promise<WaitingMessage>;
  remove(sessionId: string, messageId: string): Promise<void>;
  /**
   * Stop the running turn, if any, and send this message next. The others keep their order.
   */
  sendNow(sessionId: string, messageId: string): Promise<SendQueuedNowResponse>;
}

export function httpQueueApi(http: Fetcher): QueueApi {
  const enc = encodeURIComponent;
  const path = (sessionId: string, messageId?: string) =>
    `/sessions/${enc(sessionId)}/queue${messageId ? `/${enc(messageId)}` : ""}`;
  return {
    list: (sessionId) => http.get(path(sessionId), (v) => WaitingMessageList.parse(v).messages),
    edit: (sessionId, messageId, text) =>
      http.call(
        "PATCH",
        path(sessionId, messageId),
        { text } satisfies EditQueuedMessageRequest,
        (v) => WaitingMessage.parse(v),
      ),
    async remove(sessionId, messageId) {
      await http.call("DELETE", path(sessionId, messageId));
    },
    sendNow: (sessionId, messageId) =>
      http.post(`${path(sessionId, messageId)}/send-now`, {}, (v) =>
        SendQueuedNowResponse.parse(v),
      ),
  };
}
