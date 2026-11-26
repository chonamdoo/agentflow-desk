import {
  type AgUiEvent,
  AgUiEventSchema,
  type BotRealtimeEvent,
  type JsonPatchOp,
  REDACTED,
  redactSecrets,
} from "@codeden/contracts";
import { GENUI_ACTIVITY_TYPE } from "../bots/genui/genui-content";

const FORBIDDEN_PATCH_KEYS = new Set(["__proto__", "constructor", "prototype"]);

const SAFE_TOKEN_METADATA_KEYS = new Set([
  "tokenbudget",
  "tokensused",
  "chaintokenbudget",
  "maxtokens",
  "tokencount",
  "secretcount",
  "secretname",
  "secretnames",
  "passwordset",
  "haspassword",
]);

const SENSITIVE_EXACT_KEYS = new Set([
  "token",
  "secret",
  "secrets",
  "password",
  "passwd",
  "passphrase",
  "pwd",
  "authorization",
  "bearer",
  "apikey",
  "accesskey",
  "privatekey",
  "secretkey",
  "signingkey",
  "encryptionkey",
  "masterkey",
  "credential",
  "credentials",
  "requeststate",
  "signedurl",
  "signeduri",
  "presignedurl",
  "presigneduri",
  "cookie",
  "setcookie",
]);

const SENSITIVE_WORD_ENDINGS = new Set([
  "token",
  "tokens",
  "secret",
  "secrets",
  "password",
  "passwd",
  "passphrase",
  "pwd",
  "authorization",
  "bearer",
  "credential",
  "credentials",
  "cookie",
]);

const SENSITIVE_KEY_SUFFIXES = new Set([
  "apikey",
  "accesskey",
  "privatekey",
  "secretkey",
  "signingkey",
  "encryptionkey",
  "masterkey",
  "requeststate",
  "signedurl",
  "signeduri",
  "presignedurl",
  "presigneduri",
]);

const SHA_HEX_KEYS = new Set([
  "gitSha",
  "artifactSha256",
  "sealedSha256",
  "bundleSha256",
  "soulSha256",
  "payloadSha256",
]);

const SHA_HEX_VALUE_RE = /^[0-9a-f]{7,64}$/;

const INLINE_SECRET_KV_RE =
  /(?<![\w-])(password|passwd|passphrase|secret|token|api[-_]?key|credential|bearer|authorization)([ \t]*[:=][ \t]*)("[^"\n]*"|'[^'\n]*'|[^\s"',;)\]}]+)/gi;

const INLINE_AUTH_SCHEME_RE = /(?<![\w-])(bearer|basic)([ \t]+)([A-Za-z0-9._~+/=-]{4,})/gi;

const WORKFLOW_DONE_STATES = new Set(["completed", "succeeded", "done", "finished"]);

export interface ReviewAlphaReceiptMetadata {
  readonly gitSha?: string | null;
  readonly verifiedScope?: ReadonlyArray<Record<string, unknown>>;
  readonly unverifiedScope?: ReadonlyArray<Record<string, unknown>>;
}

export interface MapBotEventOptions {
  readonly botId?: string;
  readonly runId?: string;
  readonly prevState?: Record<string, unknown>;
  readonly reviewAlpha?: ReviewAlphaReceiptMetadata;
  readonly startedTextMessageIds?: Set<string>;
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const proto = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

function escapeJsonPointerSegment(segment: string): string {
  return segment.replaceAll("~", "~0").replaceAll("/", "~1");
}

function joinPointer(basePath: string, segment: string): string {
  return `${basePath}/${escapeJsonPointerSegment(segment)}`;
}

function normalizeKeyWords(key: string): string[] {
  return key
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter(Boolean);
}

function isSensitiveKey(key: string): boolean {
  const words = normalizeKeyWords(key);
  if (words.length === 0) return false;
  const joined = words.join("");
  if (SAFE_TOKEN_METADATA_KEYS.has(joined)) return false;
  if (SENSITIVE_EXACT_KEYS.has(joined)) return true;
  const last = words[words.length - 1];
  if (last && SENSITIVE_WORD_ENDINGS.has(last)) return true;
  for (const suffix of SENSITIVE_KEY_SUFFIXES) {
    if (joined.endsWith(suffix)) return true;
  }
  if (words.length >= 2) {
    const tailPair = `${words[words.length - 2]}${words[words.length - 1]}`;
    if (SENSITIVE_KEY_SUFFIXES.has(tailPair)) return true;
  }
  return false;
}

function scrubStringValue(value: string, keyHint?: string): string {
  if (keyHint && SHA_HEX_KEYS.has(keyHint) && SHA_HEX_VALUE_RE.test(value)) {
    return value;
  }
  let scrubbed = redactSecrets(value);
  scrubbed = scrubbed.replace(
    INLINE_SECRET_KV_RE,
    (full, keyName: string, sep: string, rawVal: string) => {
      const inner =
        rawVal.length >= 2 &&
        ((rawVal.startsWith('"') && rawVal.endsWith('"')) ||
          (rawVal.startsWith("'") && rawVal.endsWith("'")))
          ? rawVal.slice(1, -1)
          : rawVal;
      if (inner === "***" || inner === REDACTED || /^(?:true|false|null|undefined)$/i.test(inner)) {
        return full;
      }
      return `${keyName}${sep}***`;
    },
  );
  scrubbed = scrubbed.replace(
    INLINE_AUTH_SCHEME_RE,
    (full, scheme: string, space: string, tok: string) => {
      if (tok === "***" || tok === REDACTED) return full;
      return `${scheme}${space}***`;
    },
  );
  return scrubbed;
}

function scrubValueInternal(value: unknown, seen: WeakSet<object>, keyHint?: string): unknown {
  if (value === null || value === undefined) return value;
  if (typeof value === "string") return scrubStringValue(value, keyHint);
  if (typeof value === "number" || typeof value === "boolean") return value;
  if (typeof value === "bigint") return value.toString();
  if (typeof value !== "object") return undefined;

  if (seen.has(value)) return "[circular]";
  seen.add(value);

  try {
    if (Array.isArray(value)) {
      const out: unknown[] = [];
      for (const item of value) {
        const cleaned = scrubValueInternal(item, seen);
        out.push(cleaned === undefined ? null : cleaned);
      }
      return out;
    }

    if (value instanceof Date) {
      return value.toISOString();
    }

    const out: Record<string, unknown> = {};
    for (const key of Object.keys(value)) {
      if (FORBIDDEN_PATCH_KEYS.has(key) || isSensitiveKey(key)) {
        continue;
      }
      const rawProp = (value as Record<string, unknown>)[key];
      if (rawProp === undefined) continue;
      const cleaned = scrubValueInternal(rawProp, seen, key);
      if (cleaned !== undefined) {
        out[key] = cleaned;
      }
    }
    return out;
  } finally {
    seen.delete(value);
  }
}

export function scrubAgUiValue(value: unknown): unknown {
  return scrubValueInternal(value, new WeakSet<object>());
}

function toSafeClone(value: unknown): unknown {
  if (value === null || value === undefined || typeof value !== "object") {
    return value;
  }
  if (Array.isArray(value)) {
    return value.map((item) => toSafeClone(item));
  }
  if (!isPlainObject(value)) {
    return value;
  }
  const out: Record<string, unknown> = {};
  for (const key of Object.keys(value)) {
    if (FORBIDDEN_PATCH_KEYS.has(key)) continue;
    const prop = value[key];
    if (prop === undefined) continue;
    out[key] = toSafeClone(prop);
  }
  return out;
}

export function diffToJsonPatch(prev: unknown, next: unknown, basePath = ""): JsonPatchOp[] {
  if (Object.is(prev, next) || prev === next) {
    return [];
  }

  if (prev === undefined && next !== undefined) {
    return [{ op: "add", path: basePath, value: toSafeClone(next) }];
  }

  if (prev !== undefined && next === undefined) {
    return [{ op: "remove", path: basePath }];
  }

  if (prev === null || next === null || typeof prev !== "object" || typeof next !== "object") {
    return [{ op: "replace", path: basePath, value: toSafeClone(next) }];
  }

  const prevIsArray = Array.isArray(prev);
  const nextIsArray = Array.isArray(next);

  if (prevIsArray !== nextIsArray) {
    return [{ op: "replace", path: basePath, value: toSafeClone(next) }];
  }

  if (prevIsArray && nextIsArray) {
    const ops: JsonPatchOp[] = [];
    const commonLen = Math.min(prev.length, next.length);
    for (let i = 0; i < commonLen; i += 1) {
      ops.push(...diffToJsonPatch(prev[i], next[i], joinPointer(basePath, String(i))));
    }
    for (let i = prev.length; i < next.length; i += 1) {
      ops.push({
        op: "add",
        path: joinPointer(basePath, String(i)),
        value: toSafeClone(next[i]),
      });
    }
    for (let i = prev.length - 1; i >= next.length; i -= 1) {
      ops.push({
        op: "remove",
        path: joinPointer(basePath, String(i)),
      });
    }
    return ops;
  }

  if (!isPlainObject(prev) || !isPlainObject(next)) {
    return [{ op: "replace", path: basePath, value: toSafeClone(next) }];
  }

  const ops: JsonPatchOp[] = [];
  const prevKeys = Object.keys(prev).filter(
    (k) => !FORBIDDEN_PATCH_KEYS.has(k) && prev[k] !== undefined,
  );
  const nextKeys = Object.keys(next).filter(
    (k) => !FORBIDDEN_PATCH_KEYS.has(k) && next[k] !== undefined,
  );
  const prevSet = new Set(prevKeys);
  const nextSet = new Set(nextKeys);

  for (const key of prevKeys) {
    if (!nextSet.has(key)) {
      ops.push({ op: "remove", path: joinPointer(basePath, key) });
    }
  }

  for (const key of nextKeys) {
    const pointer = joinPointer(basePath, key);
    if (!prevSet.has(key)) {
      ops.push({ op: "add", path: pointer, value: toSafeClone(next[key]) });
    } else {
      ops.push(...diffToJsonPatch(prev[key], next[key], pointer));
    }
  }

  return ops;
}

function parseEventTimestampMs(ts: string): number {
  const parsed = Date.parse(ts);
  return Number.isFinite(parsed) && parsed >= 0 ? Math.trunc(parsed) : Date.now();
}

function asPlainRecord(value: unknown): Record<string, unknown> {
  return isPlainObject(value) ? value : {};
}

function asNonNegativeInt(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0 ? Math.trunc(value) : 0;
}

export function applyBotEventToAgUiState(
  prevState: Record<string, unknown>,
  event: BotRealtimeEvent,
): Record<string, unknown> {
  const base = scrubAgUiValue(prevState) as Record<string, unknown>;
  const existingBot = asPlainRecord(base.bot);
  const existingRun = isPlainObject(base.activeRun) ? base.activeRun : null;

  switch (event.type) {
    case "bot.updated": {
      const p = event.payload;
      return scrubAgUiValue({
        ...base,
        bot: {
          ...existingBot,
          botId: p.botId,
          ...(p.slug !== undefined ? { slug: p.slug } : {}),
          ...(p.displayName !== undefined ? { displayName: p.displayName } : {}),
          ...(p.state !== undefined ? { state: p.state } : {}),
          ...(p.policyEpoch !== undefined ? { policyEpoch: p.policyEpoch } : {}),
          lastAction: p.action,
        },
      }) as Record<string, unknown>;
    }
    case "bot.status_changed": {
      const p = event.payload;
      return scrubAgUiValue({
        ...base,
        status: {
          state: p.state,
          previousState: p.previousState ?? null,
          computerState: p.computerState ?? null,
          reason: p.reason ?? null,
          runId: p.runId ?? null,
        },
        ...(p.runId
          ? {
              activeRun: {
                ...(existingRun ?? {}),
                runId: p.runId,
                state: p.state,
              },
            }
          : {}),
      }) as Record<string, unknown>;
    }
    case "bot.approval_created": {
      const p = event.payload;
      return scrubAgUiValue({
        ...base,
        pendingApprovalCount: asNonNegativeInt(base.pendingApprovalCount) + 1,
        lastApproval: {
          approvalId: p.approvalId,
          runId: p.runId,
          actionId: p.actionId ?? null,
          actionClass: p.actionClass,
          policyEpoch: p.policyEpoch,
          status: "pending",
          expiresAt: p.expiresAt,
        },
      }) as Record<string, unknown>;
    }
    case "bot.approval_resolved": {
      const p = event.payload;
      return scrubAgUiValue({
        ...base,
        pendingApprovalCount: Math.max(0, asNonNegativeInt(base.pendingApprovalCount) - 1),
        lastApproval: {
          approvalId: p.approvalId,
          runId: p.runId,
          status: p.status,
          channel: p.channel ?? null,
          resolvedBy: p.resolvedBy ?? null,
          policyEpoch: p.policyEpoch ?? null,
        },
      }) as Record<string, unknown>;
    }
    case "bot.estop_changed": {
      const p = event.payload;
      return scrubAgUiValue({
        ...base,
        estop: {
          active: p.active,
          estopEpoch: p.estopEpoch,
          channel: p.channel ?? null,
          reason: p.reason ?? null,
        },
      }) as Record<string, unknown>;
    }
    case "bot.deliverable_sealed": {
      const p = event.payload;
      return scrubAgUiValue({
        ...base,
        sealedDeliverableCount: asNonNegativeInt(base.sealedDeliverableCount) + 1,
        lastDeliverable: {
          deliverableId: p.deliverableId,
          runId: p.runId,
          stepId: p.stepId ?? null,
          type: p.type,
          artifactSha256: p.artifactSha256,
          sealedSha256: p.sealedSha256,
          sealedAt: p.sealedAt,
        },
      }) as Record<string, unknown>;
    }
    case "bot.workflow_updated": {
      const p = event.payload;
      return scrubAgUiValue({
        ...base,
        workflow: {
          workflowId: p.workflowId,
          runId: p.runId ?? null,
          state: p.state,
          stepId: p.stepId ?? null,
          updatedAt: p.updatedAt,
        },
      }) as Record<string, unknown>;
    }
    case "bot.genui_block":
    case "bot.chat.delta":
    case "bot.chat.done":
    case "bot.browser.step":
    case "bot.browser.screenshot":
    case "bot.browser.wall":
      return base;
    case "bot.page_updated": {
      const p = event.payload;
      return scrubAgUiValue({
        ...base,
        lastPageUpdate: {
          pageId: p.pageId,
          title: p.title ?? null,
          visibility: p.visibility ?? null,
          action: p.action,
          bundleSha256: p.bundleSha256 ?? null,
          updatedAt: p.updatedAt,
        },
      }) as Record<string, unknown>;
    }
  }
}

function validatedEvent(event: AgUiEvent): AgUiEvent {
  return AgUiEventSchema.parse(scrubAgUiValue(event));
}

function buildStateDeltaEvent(
  prevState: Record<string, unknown>,
  nextState: Record<string, unknown>,
  timestamp: number,
): AgUiEvent | null {
  const delta = diffToJsonPatch(prevState, nextState);
  if (delta.length === 0) return null;
  return validatedEvent({
    type: "STATE_DELTA",
    delta,
    timestamp,
  });
}

export function mapBotEventToAgUiEvents(
  event: BotRealtimeEvent,
  opts?: MapBotEventOptions,
): AgUiEvent[] {
  const timestamp = parseEventTimestampMs(event.ts);
  const prevState = (opts?.prevState ? scrubAgUiValue(opts.prevState) : {}) as Record<
    string,
    unknown
  >;
  const nextState = applyBotEventToAgUiState(prevState, event);
  const deltaEvent = buildStateDeltaEvent(prevState, nextState, timestamp);

  switch (event.type) {
    case "bot.updated": {
      return deltaEvent ? [deltaEvent] : [];
    }
    case "bot.status_changed": {
      const p = event.payload;
      const runId = p.runId ?? opts?.runId ?? `bot:${p.botId}`;
      const out: AgUiEvent[] = [];
      if (p.state === "RUNNING" && p.previousState !== "RUNNING") {
        out.push(
          validatedEvent({
            type: "RUN_STARTED",
            threadId: p.botId,
            runId,
            timestamp,
          }),
        );
      }
      if (deltaEvent) out.push(deltaEvent);
      if (p.state === "DONE") {
        out.push(
          validatedEvent({
            type: "RUN_FINISHED",
            threadId: p.botId,
            runId,
            timestamp,
            outcome: "success",
          }),
        );
      } else if (p.state === "FAILED" || p.state === "CANCELLED" || p.state === "ESTOPPED") {
        const message = p.reason && p.reason.trim().length > 0 ? p.reason : `Run ${p.state}`;
        out.push(
          validatedEvent({
            type: "RUN_ERROR",
            threadId: p.botId,
            runId,
            timestamp,
            message,
            code: p.state,
          }),
        );
      }
      return out;
    }
    case "bot.approval_created": {
      const p = event.payload;
      const runId = p.runId || opts?.runId || `bot:${p.botId}`;
      const out: AgUiEvent[] = [];
      if (deltaEvent) out.push(deltaEvent);
      const approvalContent = scrubAgUiValue({
        approvalId: p.approvalId,
        botId: p.botId,
        runId,
        actionId: p.actionId ?? null,
        actionClass: p.actionClass,
        reversible: p.reversible ?? false,
        tainted: p.tainted ?? true,
        policyEpoch: p.policyEpoch,
        expiresAt: p.expiresAt,
        status: "pending",
      }) as Record<string, unknown>;
      out.push(
        validatedEvent({
          type: "ACTIVITY_SNAPSHOT",
          messageId: `approval:${p.approvalId}`,
          activityType: "NEEDS_YOU",
          content: approvalContent,
          replace: true,
          timestamp,
        }),
        validatedEvent({
          type: "RUN_FINISHED",
          threadId: p.botId,
          runId,
          timestamp,
          outcome: "interrupt",
          interrupt: {
            id: p.approvalId,
            reason: `approval_required:${p.actionClass}`,
            payload: approvalContent,
          },
        }),
      );
      return out;
    }
    case "bot.approval_resolved": {
      const p = event.payload;
      const runId = p.runId || opts?.runId || `bot:${p.botId}`;
      const out: AgUiEvent[] = [
        validatedEvent({
          type: "STEP_FINISHED",
          threadId: p.botId,
          runId,
          stepName: `approval:${p.approvalId}`,
          timestamp,
        }),
      ];
      if (deltaEvent) out.push(deltaEvent);
      return out;
    }
    case "bot.estop_changed": {
      const p = event.payload;
      const threadId = opts?.botId ?? "desk";
      const runId = opts?.runId ?? `estop:${p.estopEpoch}`;
      const out: AgUiEvent[] = [];
      if (deltaEvent) out.push(deltaEvent);
      if (p.active) {
        const message =
          p.reason && p.reason.trim().length > 0 ? p.reason : "Emergency stop engaged";
        out.push(
          validatedEvent({
            type: "RUN_ERROR",
            threadId,
            runId,
            timestamp,
            message,
            code: "ESTOP",
          }),
        );
      }
      return out;
    }
    case "bot.deliverable_sealed": {
      const p = event.payload;
      const runId = p.runId || opts?.runId || `bot:${p.botId}`;
      const out: AgUiEvent[] = [];
      if (deltaEvent) out.push(deltaEvent);
      const deliverableContent = scrubAgUiValue({
        deliverableId: p.deliverableId,
        botId: p.botId,
        runId,
        stepId: p.stepId ?? null,
        type: p.type,
        artifactSha256: p.artifactSha256,
        sealedSha256: p.sealedSha256,
        sealedAt: p.sealedAt,
      }) as Record<string, unknown>;
      const verifiedScope = opts?.reviewAlpha?.verifiedScope ?? [
        {
          check: `deliverable.sealed:${p.deliverableId}`,
          result: "sealed",
          artifactSha256: p.artifactSha256,
          sealedSha256: p.sealedSha256,
        },
      ];
      const unverifiedScope = opts?.reviewAlpha?.unverifiedScope ?? [];
      out.push(
        validatedEvent({
          type: "ACTIVITY_SNAPSHOT",
          messageId: `deliverable:${p.deliverableId}`,
          activityType: "DELIVERABLE_SEALED",
          content: deliverableContent,
          replace: true,
          timestamp,
        }),
        validatedEvent({
          type: "CUSTOM",
          name: "agentflow.review_alpha",
          value: scrubAgUiValue({
            botId: p.botId,
            runId,
            deliverableId: p.deliverableId,
            deliverableType: p.type,
            artifactSha256: p.artifactSha256,
            sealedSha256: p.sealedSha256,
            sealedAt: p.sealedAt,
            ...(opts?.reviewAlpha?.gitSha ? { gitSha: opts.reviewAlpha.gitSha } : {}),
            verifiedScope,
            unverifiedScope,
          }),
          timestamp,
        }),
        validatedEvent({
          type: "RUN_FINISHED",
          threadId: p.botId,
          runId,
          timestamp,
          outcome: "success",
          result: deliverableContent,
        }),
      );
      return out;
    }
    case "bot.workflow_updated": {
      const p = event.payload;
      const runId = p.runId ?? opts?.runId ?? `workflow:${p.workflowId}`;
      const out: AgUiEvent[] = [];
      if (p.stepId) {
        const isDone = WORKFLOW_DONE_STATES.has(p.state.toLowerCase());
        out.push(
          validatedEvent({
            type: isDone ? "STEP_FINISHED" : "STEP_STARTED",
            threadId: p.botId,
            runId,
            stepName: p.stepId,
            timestamp,
          }),
        );
      }
      if (deltaEvent) out.push(deltaEvent);
      return out;
    }
    case "bot.genui_block": {
      const p = event.payload;
      return [
        validatedEvent({
          type: "ACTIVITY_SNAPSHOT",
          messageId: `genui:${p.blockId}`,
          activityType: GENUI_ACTIVITY_TYPE,
          content: scrubAgUiValue(p.content) as Record<string, unknown>,
          replace: true,
          timestamp,
        }),
      ];
    }
    case "bot.chat.delta": {
      const p = event.payload;
      const out: AgUiEvent[] = [];
      const started = opts?.startedTextMessageIds;
      const shouldEmitStart = started ? !started.has(p.messageId) : p.seq === 1;
      if (shouldEmitStart) {
        started?.add(p.messageId);
        out.push(
          validatedEvent({
            type: "TEXT_MESSAGE_START",
            messageId: p.messageId,
            role: "assistant",
            timestamp,
          }),
        );
      }
      out.push(
        validatedEvent({
          type: "TEXT_MESSAGE_CONTENT",
          messageId: p.messageId,
          delta: p.delta,
          timestamp,
        }),
      );
      return out;
    }
    case "bot.chat.done": {
      const p = event.payload;
      opts?.startedTextMessageIds?.delete(p.messageId);
      return [
        validatedEvent({
          type: "TEXT_MESSAGE_END",
          messageId: p.messageId,
          timestamp,
        }),
      ];
    }
    case "bot.page_updated": {
      const p = event.payload;
      const out: AgUiEvent[] = [
        validatedEvent({
          type: "ACTIVITY_SNAPSHOT",
          messageId: `page:${p.pageId}`,
          activityType: "PAGE_UPDATED",
          content: scrubAgUiValue({
            pageId: p.pageId,
            botId: p.botId,
            title: p.title ?? null,
            visibility: p.visibility ?? null,
            action: p.action,
            bundleSha256: p.bundleSha256 ?? null,
            updatedAt: p.updatedAt,
          }) as Record<string, unknown>,
          replace: true,
          timestamp,
        }),
      ];
      if (deltaEvent) out.push(deltaEvent);
      return out;
    }
    case "bot.browser.step": {
      const p = event.payload;
      return [
        validatedEvent({
          type: "ACTIVITY_SNAPSHOT",
          messageId: `browser-step:${p.stepId}`,
          activityType: "BOT_BROWSER_STEP",
          content: scrubAgUiValue({
            botId: p.botId,
            runId: p.runId ?? null,
            stepId: p.stepId,
            kind: p.kind,
            url: p.url,
            origin: p.origin,
            title: p.title ?? null,
            status: p.status,
            summary: p.summary ?? null,
            artifactId: p.artifactId ?? null,
            wallKind: p.wallKind ?? null,
            at: p.at,
          }) as Record<string, unknown>,
          replace: true,
          timestamp,
        }),
      ];
    }
    case "bot.browser.screenshot": {
      const p = event.payload;
      return [
        validatedEvent({
          type: "ACTIVITY_SNAPSHOT",
          messageId: `browser-shot:${p.artifactId}`,
          activityType: "BOT_BROWSER_SCREENSHOT",
          content: scrubAgUiValue({
            botId: p.botId,
            runId: p.runId ?? null,
            artifactId: p.artifactId,
            url: p.url,
            origin: p.origin,
            width: p.width,
            height: p.height,
            redacted: p.redacted,
            capturedAt: p.capturedAt,
          }) as Record<string, unknown>,
          replace: true,
          timestamp,
        }),
      ];
    }
    case "bot.browser.wall": {
      const p = event.payload;
      return [
        validatedEvent({
          type: "ACTIVITY_SNAPSHOT",
          messageId: `browser-wall:${p.botId}:${p.runId ?? "session"}`,
          activityType: "BOT_BROWSER_WALL",
          content: scrubAgUiValue({
            botId: p.botId,
            runId: p.runId ?? null,
            wallKind: p.wallKind,
            url: p.url,
            origin: p.origin,
            siteEtld1: p.siteEtld1,
            signal: p.signal,
            artifactId: p.artifactId ?? null,
            message: p.message,
            at: p.at,
          }) as Record<string, unknown>,
          replace: true,
          timestamp,
        }),
      ];
    }
  }
}

export function encodeAgUiSseEvent(event: AgUiEvent): string {
  const scrubbed = validatedEvent(event);
  return `data: ${JSON.stringify(scrubbed)}\n\n`;
}

export function encodeAgUiComment(text: string): string {
  const singleLine = text.replace(/[\r\n]+/g, " ").trim();
  const scrubbed = scrubStringValue(singleLine);
  return `: ${scrubbed}\n\n`;
}
