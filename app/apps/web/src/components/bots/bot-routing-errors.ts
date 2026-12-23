import { ApiRequestError } from "@/lib/api";
import type { MessageKey, MessageParams } from "@/lib/i18n";

export interface LocalizedMessage {
  readonly key: MessageKey;
  readonly params?: MessageParams;
}

export type RoutingError = LocalizedMessage | { readonly text: string };

const SERVER_ERROR_CODE_MAP: Readonly<Record<string, MessageKey>> = {
  invalid_provider_binding: "bots.routing.err.invalidBinding",
  binding_id_mismatch: "bots.routing.err.bindingIdMismatch",
  invalid_provider_endpoint: "bots.routing.err.endpointNotAllowedServer",
  endpoint_not_allowed: "bots.routing.err.endpointNotAllowedServer",
  invalid_route_steps: "bots.routing.err.invalidRouteSteps",
  invalid_route_step: "bots.routing.err.invalidRouteSteps",
  invalid_route_step_slot: "bots.routing.err.invalidRouteSteps",
  duplicate_route_step_seq: "bots.routing.err.invalidRouteSteps",
  invalid_route_step_params: "bots.routing.err.invalidMediaParams",
  invalid_route_step_harness: "bots.routing.err.invalidStepHarness",
  mcp_unsupported_for_harness: "bots.routing.err.mcpUnsupported",
  queued_video_must_be_tail: "bots.routing.videoMustBeLast",
  queued_media_must_be_last_step: "bots.routing.videoMustBeLast",
  binding_not_found: "bots.routing.err.bindingNotFound",
  binding_generation_conflict: "bots.routing.err.changedElsewhere",
  subscription_owner_only_required: "bots.routing.err.ownerOnlyChat",
  direct_api_owner_only_chat_required: "bots.routing.err.ownerOnlyChat",
  bot_not_found: "bots.routing.err.botNotFound",
  keychain_unavailable: "bots.routing.err.keychainUnavailable",
  db_unavailable: "bots.routing.err.dbUnavailable",
  network: "bots.routing.err.network",
};

export function resolveRoutingErrorKey(err: unknown, fallbackKey: MessageKey): MessageKey {
  if (err instanceof ApiRequestError) {
    const mappedKey = SERVER_ERROR_CODE_MAP[err.code];
    if (mappedKey) return mappedKey;
  }
  if (err instanceof Error) {
    const msg = err.message;
    if (msg.includes("must be loopback or owner-allowlisted")) {
      return "bots.routing.err.endpointNotAllowedServer";
    }
    if (msg.includes("Queued video") || msg.includes("queued_video")) {
      return "bots.routing.videoMustBeLast";
    }
    if (msg.includes("Unknown provider binding")) {
      return "bots.routing.err.bindingNotFound";
    }
    if (
      msg.includes("requires 'http-media' harness") ||
      msg.includes("cannot use 'http-media' harness")
    ) {
      return "bots.routing.err.invalidStepHarness";
    }
  }
  return fallbackKey;
}

export function bindingSaveError(err: unknown, fallbackKey: MessageKey): RoutingError {
  return err instanceof ApiRequestError && err.code === "binding_cannot_answer"
    ? { text: err.message }
    : { key: resolveRoutingErrorKey(err, fallbackKey) };
}

export function routingErrorText(
  t: (key: MessageKey, params?: MessageParams) => string,
  error: RoutingError,
): string {
  return "text" in error ? error.text : t(error.key, error.params);
}
