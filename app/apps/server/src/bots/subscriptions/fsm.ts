import {
  type SubscriptionEvent,
  SubscriptionEventSchema,
  type SubscriptionState,
  SubscriptionStateSchema,
  type SubscriptionStepOutput,
  SubscriptionStepOutputSchema,
} from "@codeden/contracts";
import { stepSubscription } from "@codeden/providers";

export interface SubscriptionStepInput {
  readonly state: SubscriptionState;
  readonly event: SubscriptionEvent;
}

export function subscriptionStep(input: SubscriptionStepInput): SubscriptionStepOutput {
  const state = SubscriptionStateSchema.parse(input.state);
  const event = SubscriptionEventSchema.parse(input.event);
  return SubscriptionStepOutputSchema.parse(stepSubscription({ state, event }));
}
