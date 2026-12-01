import { createHash, timingSafeEqual } from "node:crypto";
import type { ClientRequest, IncomingMessage } from "node:http";
import { request as httpsRequest } from "node:https";
import { isIP } from "node:net";
import { redactAndCount } from "@codeden/contracts";
import { z } from "zod";
import { assertNoPlaintextSecrets } from "../security/secret-ingress-guard";
import {
  assertDestinationAllowed,
  assertLexicalDestinationAllowed,
  createSafeEgressGuard,
  type DnsResolveAll,
} from "../security/ssrf-policy";
import type { ChannelActionTicket } from "./action-tickets";
import type { RawInboundChannelPayload } from "./command-gate";
import { decodeStrictUtf8, parseJsonObjectSafe } from "./webhook-crypto";

export const MESSENGER_PROVIDERS = ["telegram", "slack", "discord", "whatsapp"] as const;

export type MessengerProvider = (typeof MESSENGER_PROVIDERS)[number];

export const MessengerProviderSchema = z.enum(MESSENGER_PROVIDERS);

export type MessengerConnectorMode = "webhook" | "polling" | "socket";

export type MessengerAdapterStatusCode = 400 | 401 | 403 | 404 | 409 | 502;

export class MessengerAdapterError extends Error {
  constructor(
    readonly status: MessengerAdapterStatusCode,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "MessengerAdapterError";
  }
}

export interface MessengerHttpRequest {
  readonly url: string;
  readonly method: "GET" | "POST";
  readonly headers: Readonly<Record<string, string>>;
  readonly body?: string;
}

export interface MessengerHttpResponse {
  readonly status: number;
  readonly ok: boolean;
  readonly bodyText: string;
}

export type MessengerHttpTransport = (
  request: MessengerHttpRequest,
) => Promise<MessengerHttpResponse>;

export interface OutboundActionButton {
  readonly label: string;
  readonly actionId: string;
  readonly style?: "primary" | "danger" | "secondary";
}

export interface OutboundChannelCard {
  readonly title: string;
  readonly body: string;
  readonly project?: string;
  readonly run?: string;
  readonly riskLabel?: string;
  readonly expiresAt?: string;
  readonly ticket?: Pick<ChannelActionTicket, "actionId" | "op" | "project" | "run" | "expiresAt">;
  readonly buttons?: readonly OutboundActionButton[];
}

export interface OutboundDeliveryRequest {
  readonly channelId: string;
  readonly text?: string;
  readonly card?: OutboundChannelCard;
  readonly threadId?: string;
}

export type OutboundSuppressionReason = "no_reply" | "empty_after_sanitization";

export type OutboundTextFilterResult =
  | {
      readonly action: "deliver";
      readonly text: string;
    }
  | {
      readonly action: "suppress";
      readonly reason: OutboundSuppressionReason;
    };

export type NormalizedOutboundRequestResult =
  | {
      readonly action: "deliver";
      readonly request: OutboundDeliveryRequest;
    }
  | {
      readonly action: "suppress";
      readonly reason: OutboundSuppressionReason;
    };

export interface OutboundDeliveryResult {
  readonly ok: boolean;
  readonly provider: MessengerProvider;
  readonly channelId: string;
  readonly externalMessageId: string | null;
  readonly status: number;
  readonly deliveredAt: string;
  readonly suppressed?: boolean;
  readonly suppressionReason?: OutboundSuppressionReason;
  readonly errorCode?: string;
  readonly errorMessage?: string;
}

export type NormalizedInboundResult =
  | {
      readonly kind: "message";
      readonly payload: RawInboundChannelPayload;
      readonly replyTarget: {
        readonly channelId: string;
        readonly threadId?: string;
      };
      readonly callbackActionId?: string;
      readonly rawEventType: string;
    }
  | {
      readonly kind: "challenge";
      readonly responseStatus: number;
      readonly responseBody: unknown;
      readonly contentType?: string;
    }
  | {
      readonly kind: "ignored";
      readonly reason: string;
      readonly rawEventType: string;
    };

export interface MessengerAdapterStatus {
  readonly provider: MessengerProvider;
  readonly configured: boolean;
  readonly enabled: boolean;
  readonly mode: MessengerConnectorMode;
  readonly webhookPath: string;
  readonly signatureAlgorithm: string;
  readonly signatureHeader: string;
  readonly signatureVerified: boolean;
  readonly hasCredentials: boolean;
  readonly credentialFingerprint: string | null;
  readonly lastInboundAt: string | null;
  readonly lastOutboundAt: string | null;
  readonly lastError: string | null;
  readonly pollingActive: boolean;
}

export interface MessengerWebhookInput {
  readonly headers: Readonly<Record<string, string | undefined>>;
  readonly rawBody: Buffer;
  readonly nowMs?: number;
}

export interface MessengerConnector {
  readonly provider: MessengerProvider;
  readonly mode: MessengerConnectorMode;
  readonly signatureAlgorithm: string;
  readonly signatureHeader: string;
  verifyWebhookSignature(input: MessengerWebhookInput): boolean;
  normalizeInboundWebhook(input: MessengerWebhookInput): NormalizedInboundResult;
  formatOutboundPayload(request: OutboundDeliveryRequest): Readonly<Record<string, unknown>>;
  sendMessage(request: OutboundDeliveryRequest): Promise<OutboundDeliveryResult>;
  sendActionTicketCard(
    ticket: ChannelActionTicket,
    opts?: {
      readonly title?: string;
      readonly summary?: string;
      readonly riskLabel?: string;
    },
  ): Promise<OutboundDeliveryResult>;
  getPublicStatus(): MessengerAdapterStatus;
  recordInboundSuccess(atIso: string): void;
  recordError(message: string): void;
}

export const DEFAULT_MAX_WEBHOOK_SKEW_SECONDS = 300;
export const MIN_CONNECTOR_SECRET_BYTES = 16;

export const DEFAULT_PROVIDER_METADATA: Readonly<
  Record<
    MessengerProvider,
    {
      readonly defaultMode: MessengerConnectorMode;
      readonly webhookPath: string;
      readonly signatureAlgorithm: string;
      readonly signatureHeader: string;
    }
  >
> = Object.freeze({
  telegram: Object.freeze({
    defaultMode: "webhook",
    webhookPath: "/api/channels/connectors/telegram/webhook",
    signatureAlgorithm: "X-Telegram-Bot-Api-Secret-Token (timingSafeEqual)",
    signatureHeader: "x-telegram-bot-api-secret-token",
  }),
  slack: Object.freeze({
    defaultMode: "webhook",
    webhookPath: "/api/channels/connectors/slack/webhook",
    signatureAlgorithm: "HMAC-SHA256 v0 (timestamp + rawBody)",
    signatureHeader: "x-slack-signature",
  }),
  discord: Object.freeze({
    defaultMode: "webhook",
    webhookPath: "/api/channels/connectors/discord/webhook",
    signatureAlgorithm: "Ed25519 (timestamp + rawBody)",
    signatureHeader: "x-signature-ed25519",
  }),
  whatsapp: Object.freeze({
    defaultMode: "webhook",
    webhookPath: "/api/channels/connectors/whatsapp/webhook",
    signatureAlgorithm: "HMAC-SHA256 sha256 (Meta X-Hub-Signature-256)",
    signatureHeader: "x-hub-signature-256",
  }),
});

export function normalizeHeadersMap(
  headers: Readonly<Record<string, string | undefined>>,
): ReadonlyMap<string, string> {
  const map = new Map<string, string>();
  for (const [key, value] of Object.entries(headers)) {
    if (typeof value === "string") {
      map.set(key.toLowerCase(), value.trim());
    }
  }
  return map;
}

export function constantTimeEqualUtf8(left: string, right: string): boolean {
  const a = Buffer.from(left, "utf8");
  const b = Buffer.from(right, "utf8");
  if (a.length !== b.length) return false;
  return timingSafeEqual(a, b);
}

export function constantTimeEqualHex(leftHex: string, rightHex: string): boolean {
  if (leftHex.length !== rightHex.length || leftHex.length === 0 || leftHex.length % 2 !== 0) {
    return false;
  }
  if (!/^[0-9a-fA-F]+$/.test(leftHex) || !/^[0-9a-fA-F]+$/.test(rightHex)) {
    return false;
  }
  const a = Buffer.from(leftHex, "hex");
  const b = Buffer.from(rightHex, "hex");
  if (a.length !== b.length) return false;
  return timingSafeEqual(a, b);
}

export function computeCredentialFingerprint(secret: string): string {
  const digest = createHash("sha256").update(secret, "utf8").digest("hex").slice(0, 8);
  return `sha256:${digest}`;
}

const TELEGRAM_BOT_URL_TOKEN_RE = /(?<=\/bot)\d{5,20}:[A-Za-z0-9_-]{20,128}(?=$|[^A-Za-z0-9_-])/g;
const SECRET_IDENTIFIER_CHAR_RE = /[\p{L}\p{N}_-]/u;
const SHORT_WORD_LIKE_SECRET_RE = /^(?:[a-z]+|[A-Z]+)$/;

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function isShortWordLikeSecret(secret: string): boolean {
  return secret.length < 16 && SHORT_WORD_LIKE_SECRET_RE.test(secret);
}

function isSecretIdentifierChar(char: string | undefined): boolean {
  return char !== undefined && SECRET_IDENTIFIER_CHAR_RE.test(char);
}

function hasStandaloneSecretBoundary(
  text: string,
  start: number,
  end: number,
  excludeDotAdjacentIdentifiers: boolean,
): boolean {
  if (start > 0) {
    const prev = text[start - 1];
    if (isSecretIdentifierChar(prev) || prev === "@") {
      return false;
    }
    if (
      excludeDotAdjacentIdentifiers &&
      prev === "." &&
      start >= 2 &&
      isSecretIdentifierChar(text[start - 2])
    ) {
      return false;
    }
  }
  if (end < text.length) {
    const next = text[end];
    if (isSecretIdentifierChar(next) || next === "@") {
      return false;
    }
    if (
      excludeDotAdjacentIdentifiers &&
      next === "." &&
      end + 1 < text.length &&
      isSecretIdentifierChar(text[end + 1])
    ) {
      return false;
    }
  }
  return true;
}

function replaceExplicitSecretPatterns(text: string, secret: string, replacement: string): string {
  const escaped = escapeRegExp(secret);
  const botPathRe = new RegExp(`(\\/bot)${escaped}(?=$|[^\\p{L}\\p{N}_-])`, "gu");
  let next = text.replace(botPathRe, `$1${replacement}`);
  const credRe = new RegExp(`(?<!\\bmailto)(:)${escaped}(@)`, "g");
  next = next.replace(credRe, `$1${replacement}$2`);
  return next;
}

function replaceStandaloneSecretToken(text: string, secret: string, replacement: string): string {
  const excludeDotAdjacentIdentifiers = isShortWordLikeSecret(secret);
  let result = "";
  let searchFrom = 0;
  let copyFrom = 0;
  while (searchFrom <= text.length - secret.length) {
    const matchIndex = text.indexOf(secret, searchFrom);
    if (matchIndex === -1) break;
    const matchEnd = matchIndex + secret.length;
    if (hasStandaloneSecretBoundary(text, matchIndex, matchEnd, excludeDotAdjacentIdentifiers)) {
      result += text.slice(copyFrom, matchIndex) + replacement;
      copyFrom = matchEnd;
      searchFrom = matchEnd;
    } else {
      searchFrom = matchIndex + 1;
    }
  }
  if (copyFrom === 0) return text;
  return result + text.slice(copyFrom);
}

export function sanitizeSecretError(
  rawMessage: string,
  secrets: readonly (string | undefined)[],
): string {
  let clean = rawMessage.replace(TELEGRAM_BOT_URL_TOKEN_RE, "[redacted]");
  clean = redactAndCount(clean, { mask: "[redacted]" }).text;
  const orderedSecrets = [
    ...new Set(secrets.filter((s): s is string => typeof s === "string" && s.length >= 6)),
  ].sort((a, b) => b.length - a.length);
  for (const secret of orderedSecrets) {
    clean = replaceExplicitSecretPatterns(clean, secret, "[redacted]");
    clean = replaceStandaloneSecretToken(clean, secret, "[redacted]");
  }
  return clean.slice(0, 300);
}

export function assertHttpsApiBaseUrl(rawUrl: string, label: string): string {
  const trimmed = rawUrl.trim().replace(/\/+$/, "");
  let validated: ReturnType<typeof assertLexicalDestinationAllowed>;
  try {
    validated = assertLexicalDestinationAllowed(trimmed);
  } catch {
    throw new MessengerAdapterError(
      400,
      "invalid_connector_endpoint",
      `${label} must be a valid public HTTPS endpoint`,
    );
  }
  if (validated.url.protocol !== "https:") {
    throw new MessengerAdapterError(400, "invalid_connector_endpoint", `${label} must use https:`);
  }
  return trimmed;
}

export interface DefaultMessengerTransportOptions {
  readonly resolveAll?: DnsResolveAll;
  readonly timeoutMs?: number;
  readonly maxResponseBytes?: number;
  readonly httpsRequestImpl?: typeof httpsRequest;
  readonly fetchImpl?: typeof fetch;
}

const DEFAULT_MESSENGER_TIMEOUT_MS = 15_000;
const DEFAULT_MESSENGER_MAX_RESPONSE_BYTES = 2 * 1024 * 1024;

function executePinnedHttpsRequest(input: {
  readonly url: URL;
  readonly method: "GET" | "POST";
  readonly headers: Readonly<Record<string, string>>;
  readonly body?: string;
  readonly lookup: ReturnType<typeof createSafeEgressGuard>["lookup"];
  readonly timeoutMs: number;
  readonly maxResponseBytes: number;
  readonly requestImpl: typeof httpsRequest;
}): Promise<MessengerHttpResponse> {
  return new Promise<MessengerHttpResponse>((resolvePromise, rejectPromise) => {
    let settled = false;
    let clientReq: ClientRequest | null = null;
    const deadlineTimer = setTimeout(() => {
      if (settled) return;
      const err = new MessengerAdapterError(
        502,
        "upstream_timeout",
        "Messenger API request timed out",
      );
      clientReq?.destroy(err);
      finishReject(err);
    }, input.timeoutMs);
    deadlineTimer.unref?.();

    const finishResolve = (value: MessengerHttpResponse) => {
      if (settled) return;
      settled = true;
      clearTimeout(deadlineTimer);
      resolvePromise(value);
    };

    const finishReject = (err: Error) => {
      if (settled) return;
      settled = true;
      clearTimeout(deadlineTimer);
      rejectPromise(err);
    };

    const bareHostname =
      input.url.hostname.startsWith("[") && input.url.hostname.endsWith("]")
        ? input.url.hostname.slice(1, -1)
        : input.url.hostname;

    const req = input.requestImpl(
      input.url,
      {
        method: input.method,
        headers: { ...input.headers },
        lookup: input.lookup,
        agent: false,
        timeout: input.timeoutMs,
        ...(isIP(bareHostname) === 0 ? { servername: bareHostname } : {}),
      },
      (res: IncomingMessage) => {
        const status = res.statusCode ?? 502;
        if (status >= 300 && status < 400) {
          const redirectErr = new MessengerAdapterError(
            502,
            "redirect_blocked",
            "Messenger API redirects are strictly rejected",
          );
          res.destroy(redirectErr);
          req.destroy(redirectErr);
          finishReject(redirectErr);
          return;
        }
        const chunks: Buffer[] = [];
        let totalBytes = 0;
        res.on("data", (rawChunk: Buffer | string) => {
          const chunk = Buffer.isBuffer(rawChunk) ? rawChunk : Buffer.from(rawChunk, "utf8");
          totalBytes += chunk.length;
          if (totalBytes > input.maxResponseBytes) {
            const overflowErr = new MessengerAdapterError(
              502,
              "response_too_large",
              `Messenger API response exceeded ${input.maxResponseBytes} bytes`,
            );
            res.destroy(overflowErr);
            req.destroy(overflowErr);
            finishReject(overflowErr);
            return;
          }
          chunks.push(chunk);
        });
        res.on("error", finishReject);
        res.on("end", () => {
          finishResolve({
            status,
            ok: status >= 200 && status < 300,
            bodyText: Buffer.concat(chunks).toString("utf8"),
          });
        });
      },
    );
    clientReq = req;
    req.on("error", finishReject);
    req.on("timeout", () => {
      const timeoutErr = new MessengerAdapterError(
        502,
        "upstream_timeout",
        "Messenger API request timed out",
      );
      req.destroy(timeoutErr);
      finishReject(timeoutErr);
    });
    if (input.body !== undefined) {
      req.write(input.body);
    }
    req.end();
  });
}

async function raceWithDeadline<T>(promise: Promise<T>, remainingMs: number): Promise<T> {
  if (remainingMs <= 0) {
    promise.catch(() => undefined);
    throw new MessengerAdapterError(502, "upstream_timeout", "Messenger API request timed out");
  }
  return await new Promise<T>((resolvePromise, rejectPromise) => {
    let settled = false;
    const timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      rejectPromise(
        new MessengerAdapterError(502, "upstream_timeout", "Messenger API request timed out"),
      );
    }, remainingMs);
    timer.unref?.();
    promise.then(
      (value) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        resolvePromise(value);
      },
      (err) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        rejectPromise(err);
      },
    );
  });
}

export function createDefaultMessengerTransport(
  opts: DefaultMessengerTransportOptions = {},
): MessengerHttpTransport {
  const timeoutMs = Math.max(100, opts.timeoutMs ?? DEFAULT_MESSENGER_TIMEOUT_MS);
  const maxResponseBytes = Math.max(
    1024,
    opts.maxResponseBytes ?? DEFAULT_MESSENGER_MAX_RESPONSE_BYTES,
  );
  const requestImpl = opts.httpsRequestImpl ?? httpsRequest;
  return async (request: MessengerHttpRequest): Promise<MessengerHttpResponse> => {
    const deadlineAt = Date.now() + timeoutMs;
    assertHttpsApiBaseUrl(request.url, "Messenger API URL");
    const ssrfOpts = opts.resolveAll ? { resolveAll: opts.resolveAll } : {};
    const validated = await raceWithDeadline(
      assertDestinationAllowed(request.url, ssrfOpts),
      deadlineAt - Date.now(),
    );
    if (validated.url.protocol !== "https:") {
      throw new MessengerAdapterError(
        400,
        "invalid_connector_endpoint",
        "Messenger API URL must use https:",
      );
    }
    const guard = createSafeEgressGuard([validated], ssrfOpts);
    const remainingMs = deadlineAt - Date.now();
    if (remainingMs <= 0) {
      throw new MessengerAdapterError(502, "upstream_timeout", "Messenger API request timed out");
    }
    if (opts.fetchImpl) {
      const response = await opts.fetchImpl(request.url, {
        method: request.method,
        headers: request.headers,
        redirect: "error",
        signal: AbortSignal.timeout(remainingMs),
        ...(request.body !== undefined ? { body: request.body } : {}),
      });
      const bodyText = await response.text();
      return {
        status: response.status,
        ok: response.ok,
        bodyText,
      };
    }
    return executePinnedHttpsRequest({
      url: validated.url,
      method: request.method,
      headers: request.headers,
      body: request.body,
      lookup: guard.lookup,
      timeoutMs: remainingMs,
      maxResponseBytes,
      requestImpl,
    });
  };
}

const NO_REPLY_SENTINEL = "NO_REPLY";
const EMPTY_THINKING_BLOCK_RE = /<(thinking|thought)\s*>\s*<\/\1\s*>/gi;
const THINKING_BLOCK_RE = /<(thinking|thought)\s*>[\s\S]*?<\/\1\s*>/gi;
const BLANK_LINE_RE = /\r?\n[ \t]*\r?\n/g;

function collectMarkdownCodeRanges(
  text: string,
): readonly { readonly start: number; readonly end: number }[] {
  const ranges: { readonly start: number; readonly end: number }[] = [];
  let cursor = 0;
  while (cursor < text.length) {
    const atLineStart = cursor === 0 || text[cursor - 1] === "\n";
    if (atLineStart) {
      let indent = 0;
      while (indent < 4 && text[cursor + indent] === " ") {
        indent += 1;
      }
      const fenceStart = cursor + indent;
      if (
        indent <= 3 &&
        (text.startsWith("```", fenceStart) || text.startsWith("~~~", fenceStart))
      ) {
        const fenceChar = text[fenceStart] as string;
        let fenceLen = 0;
        while (text[fenceStart + fenceLen] === fenceChar) {
          fenceLen += 1;
        }
        const headerEnd = text.indexOf("\n", fenceStart + fenceLen);
        const infoString =
          headerEnd === -1
            ? text.slice(fenceStart + fenceLen)
            : text.slice(fenceStart + fenceLen, headerEnd);
        if (!(fenceChar === "`" && infoString.includes("`"))) {
          if (headerEnd === -1) {
            ranges.push({ start: cursor, end: text.length });
            break;
          }
          let search = headerEnd + 1;
          let closeEnd = text.length;
          while (search < text.length) {
            const lineEnd = text.indexOf("\n", search);
            const rawLine = lineEnd === -1 ? text.slice(search) : text.slice(search, lineEnd);
            const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;
            let closeIndent = 0;
            while (closeIndent < 4 && line[closeIndent] === " ") {
              closeIndent += 1;
            }
            if (closeIndent <= 3) {
              let closeLen = 0;
              while (line[closeIndent + closeLen] === fenceChar) {
                closeLen += 1;
              }
              if (closeLen >= fenceLen && /^[ \t]*$/.test(line.slice(closeIndent + closeLen))) {
                closeEnd = lineEnd === -1 ? text.length : lineEnd + 1;
                break;
              }
            }
            if (lineEnd === -1) break;
            search = lineEnd + 1;
          }
          ranges.push({ start: cursor, end: closeEnd });
          cursor = closeEnd;
          continue;
        }
      }
    }
    if (text[cursor] === "`") {
      let tickLen = 0;
      while (text[cursor + tickLen] === "`") {
        tickLen += 1;
      }
      BLANK_LINE_RE.lastIndex = cursor + tickLen;
      const blankMatch = BLANK_LINE_RE.exec(text);
      const paragraphEnd = blankMatch ? blankMatch.index : text.length;
      let scan = cursor + tickLen;
      let closingStart = -1;
      while (scan < paragraphEnd) {
        if (text[scan] === "`") {
          let runLen = 0;
          while (scan + runLen < paragraphEnd && text[scan + runLen] === "`") {
            runLen += 1;
          }
          if (runLen === tickLen) {
            closingStart = scan;
            break;
          }
          scan += runLen;
          continue;
        }
        scan += 1;
      }
      if (closingStart !== -1) {
        const end = closingStart + tickLen;
        ranges.push({ start: cursor, end });
        cursor = end;
        continue;
      }
      cursor += tickLen;
      continue;
    }
    cursor += 1;
  }
  return ranges;
}

function overlapsRanges(
  start: number,
  end: number,
  ranges: readonly { readonly start: number; readonly end: number }[],
): boolean {
  for (const range of ranges) {
    if (start < range.end && end > range.start) {
      return true;
    }
  }
  return false;
}

function stripThinkingBlocksAndLeadingMemos(rawText: string): string {
  let working = rawText;
  while (true) {
    let changed = false;
    const codeRanges = collectMarkdownCodeRanges(working);
    let lastEmptyBlockEnd = -1;
    EMPTY_THINKING_BLOCK_RE.lastIndex = 0;
    for (
      let match = EMPTY_THINKING_BLOCK_RE.exec(working);
      match !== null;
      match = EMPTY_THINKING_BLOCK_RE.exec(working)
    ) {
      const matchStart = match.index;
      const matchEnd = matchStart + match[0].length;
      if (!overlapsRanges(matchStart, matchEnd, codeRanges)) {
        lastEmptyBlockEnd = matchEnd;
      }
    }
    if (lastEmptyBlockEnd > 0) {
      working = working.slice(lastEmptyBlockEnd);
      changed = true;
    }

    const remainingCodeRanges = collectMarkdownCodeRanges(working);
    const parts: string[] = [];
    let cursor = 0;
    THINKING_BLOCK_RE.lastIndex = 0;
    for (
      let match = THINKING_BLOCK_RE.exec(working);
      match !== null;
      match = THINKING_BLOCK_RE.exec(working)
    ) {
      const matchStart = match.index;
      const matchEnd = matchStart + match[0].length;
      if (overlapsRanges(matchStart, matchEnd, remainingCodeRanges)) {
        continue;
      }
      if (matchStart > cursor) {
        parts.push(working.slice(cursor, matchStart));
      }
      cursor = matchEnd;
      changed = true;
    }
    if (cursor > 0) {
      if (cursor < working.length) {
        parts.push(working.slice(cursor));
      }
      working = parts.join("");
    }
    if (!changed) {
      break;
    }
  }
  return working.trim();
}

function hasTrailingStandaloneNoReply(text: string): boolean {
  const lines = text.split(/\r?\n/);
  for (let i = lines.length - 1; i >= 0; i -= 1) {
    const trimmed = (lines[i] ?? "").trim();
    if (trimmed.length === 0) continue;
    return trimmed === NO_REPLY_SENTINEL;
  }
  return false;
}

export function normalizeOutboundChannelText(rawText: string): OutboundTextFilterResult {
  const cleaned = stripThinkingBlocksAndLeadingMemos(rawText);
  if (cleaned.length === 0) {
    return { action: "suppress", reason: "empty_after_sanitization" };
  }
  if (hasTrailingStandaloneNoReply(cleaned)) {
    return { action: "suppress", reason: "no_reply" };
  }
  return { action: "deliver", text: cleaned };
}

export function prepareOutboundDeliveryRequest(
  request: OutboundDeliveryRequest,
): NormalizedOutboundRequestResult {
  if (!request.card && (request.text === undefined || request.text.trim().length === 0)) {
    return { action: "deliver", request };
  }
  let nextText = request.text;
  if (request.text !== undefined && request.text.trim().length > 0) {
    const filteredText = normalizeOutboundChannelText(request.text);
    if (filteredText.action === "suppress") {
      return filteredText;
    }
    nextText = filteredText.text;
  }
  let nextCard = request.card;
  if (request.card && request.card.body.trim().length > 0) {
    const filteredBody = normalizeOutboundChannelText(request.card.body);
    if (filteredBody.action === "suppress") {
      return filteredBody;
    }
    if (filteredBody.text !== request.card.body) {
      nextCard = { ...request.card, body: filteredBody.text };
    }
  }
  return {
    action: "deliver",
    request: {
      channelId: request.channelId,
      ...(nextText !== undefined ? { text: nextText } : {}),
      ...(nextCard !== undefined ? { card: nextCard } : {}),
      ...(request.threadId !== undefined ? { threadId: request.threadId } : {}),
    },
  };
}

export function createSuppressedDeliveryResult(params: {
  readonly provider: MessengerProvider;
  readonly channelId: string;
  readonly deliveredAt: string;
  readonly reason: OutboundSuppressionReason;
}): OutboundDeliveryResult {
  return {
    ok: true,
    provider: params.provider,
    channelId: params.channelId,
    externalMessageId: null,
    status: 204,
    deliveredAt: params.deliveredAt,
    suppressed: true,
    suppressionReason: params.reason,
  };
}

export function resolveDeliverableOutboundRequest(
  request: OutboundDeliveryRequest,
): OutboundDeliveryRequest {
  const prepared = prepareOutboundDeliveryRequest(request);
  if (prepared.action === "suppress") {
    throw new MessengerAdapterError(
      400,
      "outbound_message_suppressed",
      `Outbound channel delivery suppressed (${prepared.reason})`,
    );
  }
  assertSafeOutboundContent(prepared.request);
  return prepared.request;
}

export function assertSafeOutboundContent(request: OutboundDeliveryRequest): void {
  const parts: string[] = [];
  if (request.text) parts.push(request.text);
  if (request.card) {
    parts.push(request.card.title, request.card.body);
    if (request.card.project) parts.push(request.card.project);
    if (request.card.run) parts.push(request.card.run);
    if (request.card.riskLabel) parts.push(request.card.riskLabel);
    if (request.card.buttons) {
      for (const button of request.card.buttons) {
        parts.push(button.label, button.actionId);
      }
    }
  }
  const combined = parts.join("\n").trim();
  if (combined.length === 0) {
    throw new MessengerAdapterError(
      400,
      "empty_outbound_message",
      "Outbound channel delivery requires text or a card",
    );
  }
  assertNoPlaintextSecrets({ text: combined });
}

export function buildActionTicketCard(
  ticket: ChannelActionTicket,
  opts?: {
    readonly title?: string;
    readonly summary?: string;
    readonly riskLabel?: string;
  },
): OutboundChannelCard {
  const title = opts?.title?.trim() || `Action Approval Required (${ticket.op})`;
  const summaryLines = [
    opts?.summary?.trim() || `Project ${ticket.project} · Run ${ticket.run}`,
    `Action: ${ticket.op} (${ticket.actionId})`,
    `Expires: ${ticket.expiresAt}`,
  ];
  return Object.freeze({
    title,
    body: summaryLines.join("\n"),
    project: ticket.project,
    run: ticket.run,
    ...(opts?.riskLabel ? { riskLabel: opts.riskLabel } : {}),
    expiresAt: ticket.expiresAt,
    ticket: Object.freeze({
      actionId: ticket.actionId,
      op: ticket.op,
      project: ticket.project,
      run: ticket.run,
      expiresAt: ticket.expiresAt,
    }),
    buttons: Object.freeze([
      Object.freeze({
        label: ticket.op === "decide" ? "Confirm Decision" : "Approve Action",
        actionId: ticket.actionId,
        style: "primary" as const,
      }),
    ]),
  });
}

export function renderCardFallbackText(card: OutboundChannelCard): string {
  const lines = [card.title, card.body];
  if (card.riskLabel) {
    lines.push(`Risk: ${card.riskLabel}`);
  }
  if (card.ticket) {
    lines.push(`Command: /approve ${card.ticket.actionId}`);
  }
  return lines.join("\n");
}

export function parseWebhookJsonBody(rawBody: Buffer): Readonly<Record<string, unknown>> {
  const text = decodeStrictUtf8(rawBody);
  try {
    return parseJsonObjectSafe(text);
  } catch {
    throw new MessengerAdapterError(
      400,
      "invalid_webhook_payload",
      "Webhook body must be a valid JSON object",
    );
  }
}

export function toSafeEnvelopeId(raw: string, prefix: string): string {
  const trimmed = raw.trim();
  if (/^[A-Za-z0-9][A-Za-z0-9._@-]{0,127}$/.test(trimmed)) {
    return trimmed;
  }
  const cleaned = trimmed.replace(/[^A-Za-z0-9._@-]/g, "_").replace(/^[^A-Za-z0-9]+/, "");
  if (cleaned.length > 0 && cleaned.length <= 100) {
    return `${prefix}_${cleaned}`.slice(0, 128);
  }
  const digest = createHash("sha256").update(trimmed, "utf8").digest("hex").slice(0, 24);
  return `${prefix}_${digest}`;
}

export function extractActionCommandFromCallback(rawCallback: string): {
  readonly text: string;
  readonly callbackActionId?: string;
} {
  const trimmed = rawCallback.trim();
  if (trimmed.startsWith("/approve ")) {
    const id = trimmed.slice("/approve ".length).trim();
    return { text: trimmed, ...(id ? { callbackActionId: id } : {}) };
  }
  if (trimmed.startsWith("approve:")) {
    const id = trimmed.slice("approve:".length).trim();
    return { text: `/approve ${id}`, ...(id ? { callbackActionId: id } : {}) };
  }
  if (trimmed.startsWith("af_t:")) {
    const id = trimmed.slice("af_t:".length).trim();
    return { text: `/approve ${id}`, ...(id ? { callbackActionId: id } : {}) };
  }
  return { text: trimmed };
}

export function isTimestampWithinWindow(
  timestampSec: number,
  nowMs: number,
  maxSkewSeconds = DEFAULT_MAX_WEBHOOK_SKEW_SECONDS,
): boolean {
  if (!Number.isInteger(timestampSec) || timestampSec <= 0) return false;
  const nowSec = Math.floor(nowMs / 1_000);
  return Math.abs(nowSec - timestampSec) <= maxSkewSeconds;
}
