import { execFileSync } from "node:child_process";
import {
  type SubscriptionEvent,
  SubscriptionEventSchema,
  type SubscriptionState,
  SubscriptionStateSchema,
  type SubscriptionStepOutput,
  SubscriptionStepOutputSchema,
} from "@codeden/contracts";
import * as providersPkg from "@codeden/providers";

export interface SubscriptionStepInput {
  readonly state: SubscriptionState;
  readonly event: SubscriptionEvent;
}

type ProvidersSubscriptionStepFn = (input: SubscriptionStepInput) => SubscriptionStepOutput;

function resolveProvidersSubscriptionStep(): ProvidersSubscriptionStepFn | null {
  const rec = providersPkg as unknown as Record<string, unknown>;
  return typeof rec.subscriptionStep === "function"
    ? (rec.subscriptionStep as ProvidersSubscriptionStepFn)
    : null;
}

export function subscriptionStepTs(input: SubscriptionStepInput): SubscriptionStepOutput {
  const state = SubscriptionStateSchema.parse(input.state);
  const event = SubscriptionEventSchema.parse(input.event);

  if (state === "open") {
    if (event === "push") {
      return { nextState: "open", action: "deliver", reason: "open_deliver" };
    }
    if (event === "abort") {
      return { nextState: "closing", action: "noop", reason: "abort_closing" };
    }
    return { nextState: "open", action: "noop", reason: "open_handler_settled" };
  }

  if (state === "closing") {
    if (event === "push") {
      return { nextState: "closing", action: "drop_aborted", reason: "closing_drop_push" };
    }
    if (event === "handler_settled") {
      return { nextState: "closed", action: "close_now", reason: "closing_handler_settled" };
    }
    return { nextState: "closing", action: "noop", reason: "already_closing" };
  }

  if (event === "push") {
    return { nextState: "closed", action: "drop_closed", reason: "closed_drop_push" };
  }
  return { nextState: "closed", action: "noop", reason: "already_closed" };
}

export function subscriptionStep(input: SubscriptionStepInput): SubscriptionStepOutput {
  const providerFn = resolveProvidersSubscriptionStep();
  if (providerFn) {
    return SubscriptionStepOutputSchema.parse(providerFn(input));
  }
  const nativePath = providersPkg.resolveNativeProviderExec();
  if (nativePath) {
    try {
      const stdout = execFileSync(nativePath, ["subscription-step", "--stdin"], {
        input: JSON.stringify(input),
        encoding: "utf8",
        timeout: 2_000,
        stdio: ["pipe", "pipe", "pipe"],
        windowsHide: true,
      });
      return SubscriptionStepOutputSchema.parse(JSON.parse(stdout));
    } catch (err) {
      void err;
    }
  }
  return subscriptionStepTs(input);
}
