import type { ApprovalPush } from "./push-message";
import type { PushPlatform } from "./push-store";

/** `invalid_token`: the provider says the device is gone, so the stored token can be dropped. */
export type PushSendOutcome = "sent" | "invalid_token" | "failed";

export interface PushSender {
  readonly platform: PushPlatform;
  send(token: string, push: ApprovalPush): Promise<PushSendOutcome>;
}
