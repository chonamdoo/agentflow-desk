import { execFileSync } from "node:child_process";
import {
  type SubscriptionEvent,
  SubscriptionEventSchema,
  type SubscriptionState,
  SubscriptionStateSchema,
  type SubscriptionStepOutput,
  SubscriptionStepOutputSchema,
} from "@codeden/contracts";
import {
  resolveNativeProviderExec,
  SubscriptionFsmError,
  stepSubscription,
} from "@codeden/providers";
import { z } from "zod";

export interface SubscriptionStepInput {
  readonly state: SubscriptionState;
  readonly event: SubscriptionEvent;
}

const RustSubscriptionStepWireSchema = z.strictObject({
  next_state: SubscriptionStateSchema,
  action: z.enum(["deliver", "drop_closed", "drop_aborted", "close_now", "noop"]),
  reason: z.string().min(1),
});

const RustSubscriptionStepErrorSchema = z.strictObject({
  ok: z.literal(false).optional(),
  error: z.string().optional(),
  code: z.enum(["invalid_transition", "invalid_envelope"]),
  message: z.string().min(1),
});

export function subscriptionStep(input: SubscriptionStepInput): SubscriptionStepOutput {
  const state = SubscriptionStateSchema.parse(input.state);
  const event = SubscriptionEventSchema.parse(input.event);
  const nativePath = resolveNativeProviderExec();

  if (nativePath) {
    let stdout: string;
    try {
      stdout = execFileSync(nativePath, ["subscription-step", "--stdin"], {
        input: JSON.stringify({ state, event }),
        encoding: "utf8",
        timeout: 2_000,
        stdio: ["pipe", "pipe", "pipe"],
        windowsHide: true,
      });
    } catch (err) {
      const execErr = err as {
        code?: string;
        stdout?: string | Buffer;
        stderr?: string | Buffer;
      };
      if (execErr.code === "ENOENT" || execErr.code === "EACCES") {
        return SubscriptionStepOutputSchema.parse(stepSubscription({ state, event }));
      }
      const rawErr = String(execErr.stdout ?? "") || String(execErr.stderr ?? "");
      if (rawErr.trim().length > 0) {
        const parsedErr = RustSubscriptionStepErrorSchema.safeParse(JSON.parse(rawErr));
        if (parsedErr.success) {
          throw new SubscriptionFsmError(parsedErr.data.code, parsedErr.data.message);
        }
      }
      throw err;
    }

    const wire = RustSubscriptionStepWireSchema.parse(JSON.parse(stdout));
    return SubscriptionStepOutputSchema.parse({
      nextState: wire.next_state,
      action: wire.action,
      reason: wire.reason,
    });
  }

  return SubscriptionStepOutputSchema.parse(stepSubscription({ state, event }));
}
