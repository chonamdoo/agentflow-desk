import { InboxItem } from "@codeden/contracts";
import { z } from "zod";
import type { Fetcher } from "./http";

const PrFeedbackFixSchema = z.object({
  ok: z.literal(true),
  duplicate: z.boolean(),
  inboxItem: InboxItem,
  isRunDoneTruth: z.literal(false),
});

export type PrFeedbackFix = z.infer<typeof PrFeedbackFixSchema>;

export interface PrFeedbackFixApi {
  start(inboxItemId: string): Promise<PrFeedbackFix>;
}

export function httpPrFeedbackFixApi(http: Fetcher): PrFeedbackFixApi {
  return {
    start: (inboxItemId) =>
      http.post(`/inbox/${encodeURIComponent(inboxItemId)}/pr-feedback/fix`, {}, (v) =>
        PrFeedbackFixSchema.parse(v),
      ),
  };
}

export function mockPrFeedbackFixApi(): PrFeedbackFixApi {
  return {
    async start() {
      throw new Error("Pull request fix turns need a running server");
    },
  };
}
