import type {
  SubscriptionEvent,
  SubscriptionState,
  SubscriptionStepOutput,
} from "@codeden/contracts";

export type SubscriptionFsmErrorCode = "invalid_transition" | "invalid_envelope";
export type SubscriptionStepAction = SubscriptionStepOutput["action"];

export interface SubscriptionStepInput {
  readonly state: SubscriptionState;
  readonly event: SubscriptionEvent;
}

export interface SubscriptionStepWireOutput {
  readonly next_state: SubscriptionState;
  readonly action: SubscriptionStepAction;
  readonly reason: string;
}

export class SubscriptionFsmError extends Error {
  readonly code: SubscriptionFsmErrorCode;

  constructor(code: SubscriptionFsmErrorCode, message: string) {
    super(message);
    this.name = "SubscriptionFsmError";
    this.code = code;
  }
}

const VALID_STATES: ReadonlySet<string> = new Set<SubscriptionState>(["open", "closing", "closed"]);

const VALID_EVENTS: ReadonlySet<string> = new Set<SubscriptionEvent>([
  "push",
  "abort",
  "handler_settled",
]);

export function toSubscriptionStepWire(output: SubscriptionStepOutput): SubscriptionStepWireOutput {
  return {
    next_state: output.nextState,
    action: output.action,
    reason: output.reason,
  };
}

export function fromSubscriptionStepWire(
  wire: SubscriptionStepWireOutput | SubscriptionStepOutput,
): SubscriptionStepOutput {
  if ("nextState" in wire) {
    return {
      nextState: wire.nextState,
      action: wire.action,
      reason: wire.reason,
    };
  }
  return {
    nextState: wire.next_state,
    action: wire.action,
    reason: wire.reason,
  };
}

export function stepSubscription(input: SubscriptionStepInput): SubscriptionStepOutput {
  if (!input || typeof input !== "object" || Array.isArray(input)) {
    throw new SubscriptionFsmError(
      "invalid_envelope",
      "subscription step input must be a json object",
    );
  }
  const { state, event } = input;
  if (typeof state !== "string" || !VALID_STATES.has(state)) {
    throw new SubscriptionFsmError(
      "invalid_envelope",
      `invalid subscription state '${String(state)}'`,
    );
  }
  if (typeof event !== "string" || !VALID_EVENTS.has(event)) {
    throw new SubscriptionFsmError(
      "invalid_envelope",
      `invalid subscription event '${String(event)}'`,
    );
  }

  switch (state) {
    case "open":
      switch (event) {
        case "push":
          return { nextState: "open", action: "deliver", reason: "open" };
        case "abort":
          return { nextState: "closing", action: "close_now", reason: "aborted" };
        case "handler_settled":
          return { nextState: "closed", action: "noop", reason: "handler_settled" };
      }
      break;
    case "closing":
      switch (event) {
        case "push":
          return { nextState: "closing", action: "drop_aborted", reason: "closing_aborted" };
        case "abort":
          return { nextState: "closing", action: "noop", reason: "already_closing" };
        case "handler_settled":
          return { nextState: "closed", action: "noop", reason: "handler_settled" };
      }
      break;
    case "closed":
      switch (event) {
        case "push":
          return { nextState: "closed", action: "drop_closed", reason: "closed" };
        case "abort":
          return { nextState: "closed", action: "noop", reason: "already_closed" };
        case "handler_settled":
          throw new SubscriptionFsmError(
            "invalid_transition",
            "cannot settle subscription that is already closed",
          );
      }
      break;
  }

  throw new SubscriptionFsmError(
    "invalid_envelope",
    `invalid subscription state '${state}' or event '${event}'`,
  );
}

export const subscriptionStep = stepSubscription;
