import {
  ChannelGatewayError,
  type ChannelPairingStore,
  type ChannelProvider,
  ChannelProviderSchema,
  type ChannelScope,
  type PairedChannelRecord,
} from "./pairing-store";

export type RestrictedHostCapability =
  | "local_files"
  | "computer_use"
  | "host_shell"
  | "vault_reveal"
  | "project_config"
  | "af_ledger_write"
  | "owner_trust_words";

export interface RawInboundChannelPayload {
  readonly provider: ChannelProvider;
  readonly senderId: string;
  readonly channelId: string;
  readonly messageId: string;
  readonly text: string;
}

export interface TaggedChannelMessage {
  readonly source: `channel:${ChannelProvider}`;
  readonly provider: ChannelProvider;
  readonly senderId: string;
  readonly channelId: string;
  readonly messageId: string;
  readonly untrusted: true;
  readonly canAuthorizeOwnerTrustWords: false;
  readonly canUnlockLocalFiles: false;
  readonly canUnlockComputerUse: false;
  readonly rawText: string;
  readonly receivedAt: string;
}

export type ParsedChannelCommand =
  | {
      readonly kind: "board_status";
      readonly requiredScope: "board:read";
      readonly projectId?: string;
    }
  | {
      readonly kind: "request_start";
      readonly requiredScope: "request:start";
      readonly projectId: string;
      readonly task: string;
    }
  | {
      readonly kind: "action_approve";
      readonly requiredScope: "action:approve";
      readonly actionId: string;
    }
  | {
      readonly kind: "run_abort";
      readonly requiredScope: "run:abort";
      readonly runId: string;
      readonly projectId?: string;
    }
  | {
      readonly kind: "untrusted_text";
      readonly text: string;
    }
  | {
      readonly kind: "rejected";
      readonly code: "command_not_allowed" | "invalid_command_arguments";
      readonly reason: string;
    };

export type AllowedChannelCommand = Extract<
  ParsedChannelCommand,
  { readonly requiredScope: ChannelScope }
>;

export interface CommandGateResult {
  readonly allowed: true;
  readonly command: AllowedChannelCommand;
  readonly record: PairedChannelRecord;
  readonly taggedMessage: TaggedChannelMessage;
}

const MAX_MESSAGE_BYTES = 4_096;
const SAFE_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/;
const SAFE_ENVELOPE_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._@-]{0,127}$/;
const OPAQUE_ACTION_ID_RE = /^act_[A-Za-z0-9_-]{8,96}$/;
const SHELL_META_RE = /[;&|`$<>]/;
const COMMAND_FORBIDDEN_CHAR_RE = /[\r\n\u2028\u2029\p{Cc}\p{Cf}]/u;
const LEADING_DASH_TOKEN_RE = /^[-\u2212\p{Pd}]/u;

function validateEnvelopeId(value: string, fieldName: string): string {
  const trimmed = value.trim();
  if (!SAFE_ENVELOPE_ID_RE.test(trimmed)) {
    throw new ChannelGatewayError(
      400,
      "invalid_channel_envelope",
      `Channel envelope ${fieldName} must be 1-128 safe identifier characters`,
    );
  }
  return trimmed;
}

export function tagInboundChannelMessage(
  input: RawInboundChannelPayload,
  nowIso = new Date().toISOString(),
): TaggedChannelMessage {
  const provider = ChannelProviderSchema.parse(input.provider);
  const senderId = validateEnvelopeId(input.senderId, "senderId");
  const channelId = validateEnvelopeId(input.channelId, "channelId");
  const messageId = validateEnvelopeId(input.messageId, "messageId");
  if (!Number.isFinite(Date.parse(nowIso))) {
    throw new ChannelGatewayError(
      400,
      "invalid_channel_envelope",
      "Gateway clock timestamp must be a valid ISO timestamp",
    );
  }
  if (typeof input.text !== "string" || Buffer.byteLength(input.text, "utf8") > MAX_MESSAGE_BYTES) {
    throw new ChannelGatewayError(
      400,
      "message_too_large",
      "Channel message exceeds maximum allowed byte length",
    );
  }
  if (input.text.includes("\0")) {
    throw new ChannelGatewayError(
      400,
      "invalid_message_content",
      "Channel message must not contain null bytes",
    );
  }
  return Object.freeze({
    source: `channel:${provider}`,
    provider,
    senderId,
    channelId,
    messageId,
    untrusted: true,
    canAuthorizeOwnerTrustWords: false,
    canUnlockLocalFiles: false,
    canUnlockComputerUse: false,
    rawText: input.text,
    receivedAt: nowIso,
  });
}

export function assertChannelProvenanceBoundary(
  message: TaggedChannelMessage,
  capability: RestrictedHostCapability,
): never {
  throw new ChannelGatewayError(
    403,
    "untrusted_channel_capability_denied",
    `Untrusted provenance ${message.source} cannot access restricted capability: ${capability}`,
  );
}

function isSafeIdentifier(value: string | undefined): value is string {
  if (!value) return false;
  if (value.startsWith("-") || value.includes("..")) return false;
  return SAFE_ID_RE.test(value);
}

export function parseChannelCommand(rawText: string): ParsedChannelCommand {
  if (rawText.includes("\0") || Buffer.byteLength(rawText, "utf8") > MAX_MESSAGE_BYTES) {
    return {
      kind: "rejected",
      code: "invalid_command_arguments",
      reason: "Message contains invalid characters or exceeds size limit",
    };
  }
  const trimmedRaw = rawText.trim();
  const normalizedTrimmed = trimmedRaw.normalize("NFKC").trim();
  if (!trimmedRaw.startsWith("/") && !normalizedTrimmed.startsWith("/")) {
    return { kind: "untrusted_text", text: rawText };
  }
  if (
    COMMAND_FORBIDDEN_CHAR_RE.test(trimmedRaw) ||
    COMMAND_FORBIDDEN_CHAR_RE.test(normalizedTrimmed)
  ) {
    return {
      kind: "rejected",
      code: "invalid_command_arguments",
      reason: "Channel commands must be a single line without control or format characters",
    };
  }
  const firstSpace = normalizedTrimmed.search(/\s/);
  const verb = (
    firstSpace === -1 ? normalizedTrimmed : normalizedTrimmed.slice(0, firstSpace)
  ).toLowerCase();
  const rest = firstSpace === -1 ? "" : normalizedTrimmed.slice(firstSpace).trim();

  if (verb === "/board" || verb === "/status") {
    if (rest.length === 0) {
      return { kind: "board_status", requiredScope: "board:read" };
    }
    const tokens = rest.split(/\s+/);
    if (tokens.length !== 1 || !isSafeIdentifier(tokens[0])) {
      return {
        kind: "rejected",
        code: "invalid_command_arguments",
        reason: "Usage: /board [projectId]",
      };
    }
    return { kind: "board_status", requiredScope: "board:read", projectId: tokens[0] };
  }

  if (verb === "/approve") {
    const tokens = rest ? rest.split(/\s+/) : [];
    const actionId = tokens[0];
    if (tokens.length !== 1 || !actionId || !OPAQUE_ACTION_ID_RE.test(actionId)) {
      return {
        kind: "rejected",
        code: "invalid_command_arguments",
        reason: "Usage: /approve <opaque_action_id>",
      };
    }
    return { kind: "action_approve", requiredScope: "action:approve", actionId };
  }

  if (verb === "/abort") {
    const tokens = rest ? rest.split(/\s+/) : [];
    if (tokens.length === 1) {
      const runId = tokens[0];
      if (!isSafeIdentifier(runId)) {
        return {
          kind: "rejected",
          code: "invalid_command_arguments",
          reason: "Usage: /abort [projectId] <runId>",
        };
      }
      return { kind: "run_abort", requiredScope: "run:abort", runId };
    }
    if (tokens.length === 2) {
      const [projectId, runId] = tokens;
      if (!isSafeIdentifier(projectId) || !isSafeIdentifier(runId)) {
        return {
          kind: "rejected",
          code: "invalid_command_arguments",
          reason: "Usage: /abort [projectId] <runId>",
        };
      }
      return { kind: "run_abort", requiredScope: "run:abort", projectId, runId };
    }
    return {
      kind: "rejected",
      code: "invalid_command_arguments",
      reason: "Usage: /abort [projectId] <runId>",
    };
  }

  if (verb === "/start") {
    const sep = rest.search(/\s/);
    if (sep === -1) {
      return {
        kind: "rejected",
        code: "invalid_command_arguments",
        reason: "Usage: /start <projectId> <task>",
      };
    }
    const projectId = rest.slice(0, sep);
    const task = rest.slice(sep).trim();
    if (!isSafeIdentifier(projectId) || task.length === 0 || task.length > 2_000) {
      return {
        kind: "rejected",
        code: "invalid_command_arguments",
        reason: "Usage: /start <projectId> <task>",
      };
    }
    if (SHELL_META_RE.test(task)) {
      return {
        kind: "rejected",
        code: "invalid_command_arguments",
        reason: "Shell metacharacters are not permitted in /start tasks",
      };
    }
    const taskTokens = task.split(/\s+/);
    if (taskTokens.some((token) => LEADING_DASH_TOKEN_RE.test(token))) {
      return {
        kind: "rejected",
        code: "invalid_command_arguments",
        reason: "Raw CLI flags are not permitted in /start tasks",
      };
    }
    return { kind: "request_start", requiredScope: "request:start", projectId, task };
  }

  return {
    kind: "rejected",
    code: "command_not_allowed",
    reason: `Channel command is not allowed: ${verb}`,
  };
}

export function evaluateCommandGate(opts: {
  readonly pairingStore: ChannelPairingStore;
  readonly token: string | undefined;
  readonly message: TaggedChannelMessage;
  readonly command: AllowedChannelCommand;
  readonly nowMs?: number;
}): CommandGateResult {
  const expectedSource = `channel:${opts.message.provider}`;
  if (
    opts.message.untrusted !== true ||
    opts.message.source !== expectedSource ||
    opts.message.canAuthorizeOwnerTrustWords !== false ||
    opts.message.canUnlockLocalFiles !== false ||
    opts.message.canUnlockComputerUse !== false
  ) {
    throw new ChannelGatewayError(
      403,
      "invalid_channel_provenance",
      "Inbound channel message must carry untrusted channel provenance",
    );
  }
  const record = opts.pairingStore.verifyScopedToken(
    opts.token,
    opts.command.requiredScope,
    opts.nowMs,
  );
  if (record.provider !== opts.message.provider || record.senderId !== opts.message.senderId) {
    throw new ChannelGatewayError(
      403,
      "channel_sender_mismatch",
      "Channel token does not match inbound sender identity",
    );
  }
  return Object.freeze({
    allowed: true,
    command: opts.command,
    record,
    taggedMessage: opts.message,
  });
}
