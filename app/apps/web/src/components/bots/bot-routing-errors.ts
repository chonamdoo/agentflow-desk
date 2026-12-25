import { ApiRequestError } from "@/lib/api";
import type { MessageKey, MessageParams } from "@/lib/i18n";

export interface LocalizedMessage {
  readonly key: MessageKey;
  readonly params?: MessageParams;
}

const BINDING_REFUSALS = {
  binding_has_no_chat: "bots.answer.blocked.noChat",
  binding_key_needs_account: "bots.answer.blocked.keyNeedsAccount",
  binding_account_mismatch: "bots.answer.blocked.accountMismatch",
} satisfies Readonly<Record<string, MessageKey>>;

const ANSWER_BLOCKS: Readonly<Record<string, MessageKey>> = {
  ...BINDING_REFUSALS,
  read_only_unsupported: "bots.answer.blocked.readOnly",
  model_not_allowed: "bots.answer.blocked.modelNotAllowed",
  provider_disabled: "bots.answer.blocked.providerDisabled",
  account_unavailable: "bots.answer.blocked.accountUnavailable",
  binding_selection_conflict: "bots.answer.blocked.selectionConflict",
  capability_unavailable: "bots.answer.blocked.directApiOff",
  direct_api_host_not_allowed: "bots.answer.blocked.hostNotAllowed",
  bot_model_unreadable: "bots.answer.blocked.botModelUnreadable",
};

const SERVER_ERROR_CODE_MAP: Readonly<Record<string, MessageKey>> = {
  ...BINDING_REFUSALS,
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
  project_forbidden: "bots.routing.err.sharedOutOfScope",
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

export function bindingFailure(err: unknown, fallbackKey: MessageKey): LocalizedMessage {
  const key = resolveRoutingErrorKey(err, fallbackKey);
  if (key !== fallbackKey || !(err instanceof ApiRequestError) || err.status !== 409) {
    return { key };
  }
  const message = err.message.trim();
  return message ? { key: "bots.answer.refused", params: { message } } : { key };
}

export function answerBlockMessage(code: string): LocalizedMessage {
  const key = ANSWER_BLOCKS[code];
  return key ? { key } : { key: "bots.answer.blocked.other", params: { code } };
}
