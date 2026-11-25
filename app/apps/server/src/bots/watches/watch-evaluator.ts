import { createHash } from "node:crypto";
import {
  P45_WORKFLOW_LIMITS,
  type WatchEvaluationResult,
  type WatchItemDelta,
  type WatchSpec,
  WatchSpecSchema,
} from "@codeden/contracts/bots";
import { SqliteTriggerDedupStore, TriggerPipeline } from "../routines/trigger-pipeline.js";
import { SubscriptionManager } from "../subscriptions/manager.js";
import {
  computeOccurrenceId,
  isRoutineActiveForOutboxDispatch,
  type OccurrenceOutbox,
  runInImmediateSavepoint,
} from "./occurrence-outbox.js";

const FORBIDDEN_POINTER_KEYS = new Set(["__proto__", "constructor", "prototype"]);

export class WatchDepthExceededError extends Error {
  readonly code = "E_WATCH_DEPTH_EXCEEDED" as const;

  constructor(maxDepth: number) {
    super(`JSON nesting depth exceeded maximum allowed depth ${maxDepth}`);
    this.name = "WatchDepthExceededError";
  }
}

function unescapeJsonPointerSegment(segment: string): string {
  return segment.replace(/~1/g, "/").replace(/~0/g, "~");
}

export function assertJsonDepthIterative(root: unknown, maxDepth: number): void {
  const stack: Array<{ value: unknown; depth: number }> = [{ value: root, depth: 0 }];
  while (stack.length > 0) {
    const current = stack.pop();
    if (!current) {
      continue;
    }
    if (current.depth > maxDepth) {
      throw new WatchDepthExceededError(maxDepth);
    }
    const val = current.value;
    if (val === null || typeof val !== "object") {
      continue;
    }
    if (Array.isArray(val)) {
      for (let i = val.length - 1; i >= 0; i -= 1) {
        stack.push({ value: val[i], depth: current.depth + 1 });
      }
      continue;
    }
    const entries = Object.values(val as Record<string, unknown>);
    for (let i = entries.length - 1; i >= 0; i -= 1) {
      stack.push({ value: entries[i], depth: current.depth + 1 });
    }
  }
}

export function resolveJsonPointerIterative(
  root: unknown,
  pointer: string,
  maxDepth: number,
): unknown {
  if (pointer === "" || pointer === "/") {
    return root;
  }
  if (!pointer.startsWith("/")) {
    return undefined;
  }
  const rawSegments = pointer.slice(1).split("/");
  if (rawSegments.length > maxDepth) {
    throw new WatchDepthExceededError(maxDepth);
  }
  let current: unknown = root;
  for (let i = 0; i < rawSegments.length; i += 1) {
    if (current === null || typeof current !== "object") {
      return undefined;
    }
    const rawSegment = rawSegments[i];
    if (rawSegment === undefined) {
      return undefined;
    }
    const segment = unescapeJsonPointerSegment(rawSegment);
    if (FORBIDDEN_POINTER_KEYS.has(segment)) {
      return undefined;
    }
    if (Array.isArray(current)) {
      if (!/^(0|[1-9][0-9]*)$/.test(segment)) {
        return undefined;
      }
      const idx = Number.parseInt(segment, 10);
      current = current[idx];
    } else {
      const record = current as Record<string, unknown>;
      if (!Object.hasOwn(record, segment)) {
        return undefined;
      }
      current = record[segment];
    }
  }
  return current;
}

export function canonicalJsonIterative(root: unknown, maxDepth: number): string {
  type Frame = { kind: "value"; value: unknown; depth: number } | { kind: "literal"; text: string };
  const stack: Frame[] = [{ kind: "value", value: root, depth: 0 }];
  const out: string[] = [];

  while (stack.length > 0) {
    const frame = stack.pop();
    if (!frame) {
      continue;
    }
    if (frame.kind === "literal") {
      out.push(frame.text);
      continue;
    }
    if (frame.depth > maxDepth) {
      throw new WatchDepthExceededError(maxDepth);
    }
    const val = frame.value;
    if (val === null || typeof val === "boolean" || typeof val === "string") {
      out.push(JSON.stringify(val));
      continue;
    }
    if (typeof val === "number") {
      out.push(Number.isFinite(val) ? String(val) : "null");
      continue;
    }
    if (typeof val !== "object") {
      out.push("null");
      continue;
    }
    if (Array.isArray(val)) {
      stack.push({ kind: "literal", text: "]" });
      for (let i = val.length - 1; i >= 0; i -= 1) {
        stack.push({ kind: "value", value: val[i], depth: frame.depth + 1 });
        if (i > 0) {
          stack.push({ kind: "literal", text: "," });
        }
      }
      out.push("[");
      continue;
    }
    const record = val as Record<string, unknown>;
    const keys = Object.keys(record)
      .filter((key) => !FORBIDDEN_POINTER_KEYS.has(key) && record[key] !== undefined)
      .sort();
    stack.push({ kind: "literal", text: "}" });
    for (let i = keys.length - 1; i >= 0; i -= 1) {
      const key = keys[i];
      if (key === undefined) {
        continue;
      }
      stack.push({ kind: "value", value: record[key], depth: frame.depth + 1 });
      stack.push({ kind: "literal", text: `${JSON.stringify(key)}:` });
      if (i > 0) {
        stack.push({ kind: "literal", text: "," });
      }
    }
    out.push("{");
  }
  return out.join("");
}

function sha256Hex(text: string): string {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

export interface WatchFetchPort {
  fetchText: (url: string) => Promise<string> | string;
}

export interface WatchNeedsYouCardInput {
  readonly cardId: string;
  readonly watchId: string;
  readonly botId: string;
  readonly routineId: string;
  readonly consecutiveErrors: number;
  readonly lastErrorCode: string;
  readonly nowMs: number;
}

export interface WatchEvaluatorOptions {
  readonly outbox: OccurrenceOutbox;
  readonly fetcher: WatchFetchPort;
  readonly onCreateNeedsYouCard: (input: WatchNeedsYouCardInput) => void;
  readonly subscriptions?: SubscriptionManager;
  readonly pipeline?: TriggerPipeline;
}

function capWatermarkSafe(
  currentItems: ReadonlyMap<string, string>,
  priorWatermark: Readonly<Record<string, string>>,
  maxItems: number,
): Record<string, string> {
  const result = Object.create(null) as Record<string, string>;
  let count = 0;

  const currentKeys = Array.from(currentItems.keys())
    .filter((k) => !FORBIDDEN_POINTER_KEYS.has(k))
    .sort();
  for (const key of currentKeys) {
    if (count >= maxItems) {
      break;
    }
    const hash = currentItems.get(key);
    if (hash !== undefined) {
      result[key] = hash;
      count += 1;
    }
  }

  if (count < maxItems) {
    const priorKeys = Object.keys(priorWatermark)
      .filter((k) => !FORBIDDEN_POINTER_KEYS.has(k) && !Object.hasOwn(result, k))
      .sort();
    const keepStart = Math.max(0, priorKeys.length - (maxItems - count));
    for (let i = keepStart; i < priorKeys.length; i += 1) {
      const key = priorKeys[i];
      if (!key) {
        continue;
      }
      const hash = priorWatermark[key];
      if (hash !== undefined) {
        result[key] = hash;
        count += 1;
      }
    }
  }

  return result;
}

function buildBoundedDeltaPayloadLinear(
  addedItems: ReadonlyArray<WatchItemDelta>,
  updatedItems: ReadonlyArray<WatchItemDelta>,
  maxDeltaBytes: number,
): {
  readonly payload: {
    readonly addedItems: WatchItemDelta[];
    readonly updatedItems: WatchItemDelta[];
    readonly truncatedCount: number;
  };
  readonly serialized: string;
  readonly bytes: number;
  readonly truncated: boolean;
} {
  const includedAdded: WatchItemDelta[] = [];
  const includedUpdated: WatchItemDelta[] = [];
  let truncatedCount = 0;
  const overheadBytes = Buffer.byteLength(
    '{"addedItems":[],"updatedItems":[],"truncatedCount":999999}',
    "utf8",
  );
  let usedBytes = overheadBytes;

  const tryAppend = (target: WatchItemDelta[], entry: WatchItemDelta): void => {
    const commaBytes = target.length > 0 ? 1 : 0;
    const fullBytes = Buffer.byteLength(JSON.stringify(entry), "utf8") + commaBytes;
    if (usedBytes + fullBytes <= maxDeltaBytes) {
      target.push(entry);
      usedBytes += fullBytes;
      return;
    }
    const compactEntry: WatchItemDelta = {
      itemKey: entry.itemKey,
      itemSha256: entry.itemSha256,
      item: null,
    };
    const compactBytes = Buffer.byteLength(JSON.stringify(compactEntry), "utf8") + commaBytes;
    if (usedBytes + compactBytes <= maxDeltaBytes) {
      target.push(compactEntry);
      usedBytes += compactBytes;
      return;
    }
    truncatedCount += 1;
  };

  for (const entry of addedItems) {
    tryAppend(includedAdded, entry);
  }
  for (const entry of updatedItems) {
    tryAppend(includedUpdated, entry);
  }

  let payload = {
    addedItems: includedAdded,
    updatedItems: includedUpdated,
    truncatedCount,
  };
  let serialized = JSON.stringify(payload);
  let bytes = Buffer.byteLength(serialized, "utf8");
  while (bytes > maxDeltaBytes && (includedUpdated.length > 0 || includedAdded.length > 0)) {
    if (includedUpdated.length > 0) {
      includedUpdated.pop();
    } else {
      includedAdded.pop();
    }
    truncatedCount += 1;
    payload = {
      addedItems: includedAdded,
      updatedItems: includedUpdated,
      truncatedCount,
    };
    serialized = JSON.stringify(payload);
    bytes = Buffer.byteLength(serialized, "utf8");
  }

  return {
    payload,
    serialized,
    bytes,
    truncated: truncatedCount > 0,
  };
}

export class WatchEvaluator {
  private readonly outbox: OccurrenceOutbox;
  private readonly fetcher: WatchFetchPort;
  private readonly onCreateNeedsYouCard: (input: WatchNeedsYouCardInput) => void;
  private readonly subscriptions: SubscriptionManager;
  private readonly pipeline: TriggerPipeline | undefined;

  constructor(options: WatchEvaluatorOptions) {
    this.outbox = options.outbox;
    this.fetcher = options.fetcher;
    this.onCreateNeedsYouCard = options.onCreateNeedsYouCard;
    if (options.subscriptions) {
      this.subscriptions = options.subscriptions;
      this.pipeline = options.pipeline;
    } else {
      const store = new SqliteTriggerDedupStore(this.outbox.db);
      this.pipeline = new TriggerPipeline({ store, outbox: this.outbox });
      this.subscriptions = new SubscriptionManager(this.pipeline);
    }
  }

  async evaluateTick(rawSpec: WatchSpec, nowMs: number): Promise<WatchEvaluationResult> {
    const spec = WatchSpecSchema.parse(rawSpec);
    const existingCursor = this.outbox.getWatchCursor(spec.watchId);
    if (existingCursor?.watchDisabled === true) {
      return {
        outcome: "quiet_skip",
        watchId: spec.watchId,
        tickResult: "quiet_skip",
        itemCount: 0,
        digestSha256: existingCursor.lastDigestSha256 ?? "0".repeat(64),
        llmRunsTriggered: 0,
      };
    }

    let rawText: string;
    try {
      rawText = await this.fetcher.fetchText(spec.sourceUrl);
    } catch {
      return this.handleError(spec, "E_WATCH_FETCH_FAILED", nowMs);
    }

    if (Buffer.byteLength(rawText, "utf8") > P45_WORKFLOW_LIMITS.maxWatchRawBytes) {
      return this.handleError(spec, "E_WATCH_PAYLOAD_TOO_LARGE", nowMs);
    }

    let parsed: unknown;
    try {
      parsed = JSON.parse(rawText);
    } catch {
      return this.handleError(spec, "E_WATCH_PARSE_FAILED", nowMs);
    }

    let selected: unknown;
    try {
      assertJsonDepthIterative(parsed, spec.maxDepth);
      selected = resolveJsonPointerIterative(parsed, spec.jsonPointer, spec.maxDepth);
    } catch (error) {
      if (error instanceof WatchDepthExceededError) {
        return this.handleError(spec, "E_WATCH_DEPTH_EXCEEDED", nowMs);
      }
      return this.handleError(spec, "E_WATCH_PARSE_FAILED", nowMs);
    }

    if (Array.isArray(selected) && selected.length > P45_WORKFLOW_LIMITS.maxWatchFeedItems) {
      return this.handleError(spec, "E_WATCH_PAYLOAD_TOO_LARGE", nowMs);
    }

    const useKeyedSet = Boolean(spec.itemKeyPointer) && Array.isArray(selected);
    const currentItemsMap = new Map<string, string>();
    const currentEntriesByKey = new Map<string, unknown>();
    let digestSha256: string;
    let itemCount: number;

    if (useKeyedSet && Array.isArray(selected) && spec.itemKeyPointer) {
      const itemPairs: Array<[string, string]> = [];
      for (let i = 0; i < selected.length; i += 1) {
        const entry = selected[i];
        const rawKey = resolveJsonPointerIterative(entry, spec.itemKeyPointer, spec.maxDepth);
        const keyStr =
          rawKey === undefined || rawKey === null ? `__idx_${i}` : String(rawKey).slice(0, 256);
        if (FORBIDDEN_POINTER_KEYS.has(keyStr)) {
          continue;
        }
        const canonicalEntry = canonicalJsonIterative(entry, spec.maxDepth);
        const entrySha = sha256Hex(canonicalEntry);
        currentItemsMap.set(keyStr, entrySha);
        currentEntriesByKey.set(keyStr, entry);
        itemPairs.push([keyStr, entrySha]);
      }
      itemPairs.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
      digestSha256 = sha256Hex(JSON.stringify(itemPairs));
      itemCount = currentItemsMap.size;
    } else {
      const canonicalSelected = canonicalJsonIterative(selected, spec.maxDepth);
      digestSha256 = sha256Hex(canonicalSelected);
      currentItemsMap.set("__root__", digestSha256);
      currentEntriesByKey.set("__root__", selected);
      itemCount = Array.isArray(selected) ? selected.length : 1;
    }

    const txStage = runInImmediateSavepoint(this.outbox.db, "watch_eval", () => {
      const priorCursor = this.outbox.getWatchCursor(spec.watchId);
      const priorWatermark =
        priorCursor?.watermark ?? (Object.create(null) as Record<string, string>);
      const cappedWatermark = capWatermarkSafe(
        currentItemsMap,
        priorWatermark,
        spec.maxWatermarkItems,
      );

      if (!priorCursor?.baselineRecorded) {
        this.outbox.recordWatchCursorOnly(
          {
            watchId: spec.watchId,
            botId: spec.botId,
            routineId: spec.routineId,
            baselineRecorded: true,
            changeSeq: 0,
            lastDigestSha256: digestSha256,
            watermark: cappedWatermark,
            consecutiveErrors: 0,
            needsYouCardId: null,
          },
          "baseline",
          nowMs,
        );
        const result: WatchEvaluationResult = {
          outcome: "baseline_recorded",
          watchId: spec.watchId,
          tickResult: "quiet_skip",
          itemCount,
          digestSha256,
          llmRunsTriggered: 0,
        };
        return {
          kind: "done" as const,
          result,
        };
      }

      const addedItems: WatchItemDelta[] = [];
      const updatedItems: WatchItemDelta[] = [];

      if (useKeyedSet) {
        for (const [keyStr, entrySha] of currentItemsMap.entries()) {
          const prevSha = Object.hasOwn(priorWatermark, keyStr)
            ? priorWatermark[keyStr]
            : undefined;
          if (prevSha === undefined) {
            addedItems.push({
              itemKey: keyStr,
              itemSha256: entrySha,
              item: currentEntriesByKey.get(keyStr),
            });
          } else if (prevSha !== entrySha) {
            updatedItems.push({
              itemKey: keyStr,
              itemSha256: entrySha,
              item: currentEntriesByKey.get(keyStr),
            });
          }
        }
      } else if (priorCursor.lastDigestSha256 !== digestSha256) {
        updatedItems.push({
          itemKey: "__root__",
          itemSha256: digestSha256,
          item: selected,
        });
      }

      if (addedItems.length === 0 && updatedItems.length === 0) {
        this.outbox.recordWatchCursorOnly(
          {
            watchId: spec.watchId,
            botId: spec.botId,
            routineId: spec.routineId,
            baselineRecorded: true,
            changeSeq: priorCursor.changeSeq,
            lastDigestSha256: digestSha256,
            watermark: cappedWatermark,
            consecutiveErrors: 0,
            needsYouCardId: null,
          },
          "quiet_skip",
          nowMs,
        );
        const result: WatchEvaluationResult = {
          outcome: "quiet_skip",
          watchId: spec.watchId,
          tickResult: "quiet_skip",
          itemCount,
          digestSha256,
          llmRunsTriggered: 0,
        };
        return {
          kind: "done" as const,
          result,
        };
      }

      return {
        kind: "changed" as const,
        priorCursor,
        cappedWatermark,
        addedItems,
        updatedItems,
      };
    });

    if (txStage.kind === "done") {
      return txStage.result;
    }

    const { priorCursor, cappedWatermark, addedItems, updatedItems } = txStage;
    addedItems.sort((a, b) => (a.itemKey < b.itemKey ? -1 : a.itemKey > b.itemKey ? 1 : 0));
    updatedItems.sort((a, b) => (a.itemKey < b.itemKey ? -1 : a.itemKey > b.itemKey ? 1 : 0));

    const bounded = buildBoundedDeltaPayloadLinear(addedItems, updatedItems, spec.maxDeltaBytes);
    const nextChangeSeq = priorCursor.changeSeq + 1;
    const deltaKey = sha256Hex(
      JSON.stringify([
        spec.watchId,
        priorCursor.changeSeq,
        priorCursor.lastDigestSha256 ?? "",
        digestSha256,
        bounded.serialized,
      ]),
    );
    const clampedCeiling = Math.min(spec.authorityCeiling, 1);

    if (!isRoutineActiveForOutboxDispatch(this.outbox.db, spec.botId, spec.routineId)) {
      return {
        outcome: "quiet_skip",
        watchId: spec.watchId,
        tickResult: "quiet_skip",
        itemCount,
        digestSha256: priorCursor.lastDigestSha256 ?? digestSha256,
        llmRunsTriggered: 0,
      };
    }

    if (this.pipeline && !this.pipeline.getRoutine(spec.routineId)) {
      this.pipeline.registerRoutine({
        routineId: spec.routineId,
        botId: spec.botId,
        routineRev: spec.routineRev,
        state: "enabled",
        instruction: `Evaluate watch '${spec.watchId}' changes`,
        authorityCeiling: clampedCeiling,
      });
    }

    const subscription = this.subscriptions.open({
      subscriptionId: `watch:${spec.watchId}`,
      botId: spec.botId,
      routineId: spec.routineId,
      source: "watch",
    });
    const triggerId = `trig_${spec.watchId}_${nextChangeSeq}`;
    const dispatchRes = await subscription.push({
      triggerId,
      dedupKey: deltaKey,
      payloadText: JSON.stringify({
        watchId: spec.watchId,
        changeSeq: nextChangeSeq,
        priorDigestSha256: priorCursor.lastDigestSha256,
        digestSha256,
        delta: bounded.payload,
      }),
    });

    if (!dispatchRes.delivered) {
      return {
        outcome: "quiet_skip",
        watchId: spec.watchId,
        tickResult: "quiet_skip",
        itemCount,
        digestSha256: priorCursor.lastDigestSha256 ?? digestSha256,
        llmRunsTriggered: 0,
      };
    }

    if (!dispatchRes.outcome.accepted) {
      if (dispatchRes.outcome.code === "deduped") {
        const occId = computeOccurrenceId({
          botId: spec.botId,
          routineId: spec.routineId,
          routineRev: spec.routineRev,
          source: "watch",
          externalOccurrenceKey: `${triggerId}:${deltaKey}`,
        });
        const existingOcc = this.outbox.db
          .prepare("SELECT run_id FROM bot_occurrences WHERE occurrence_id = ?")
          .get(occId) as { readonly run_id?: string } | undefined;
        return {
          outcome: "changed",
          watchId: spec.watchId,
          source: "watch",
          taint: 1,
          authorityCeiling: clampedCeiling,
          occurrenceId: occId,
          runId: existingOcc?.run_id ?? `run_${occId}`,
          deduplicated: true,
          addedCount: addedItems.length,
          updatedCount: updatedItems.length,
          deltaBytes: bounded.bytes,
          truncated: bounded.truncated,
        };
      }
      return {
        outcome: "quiet_skip",
        watchId: spec.watchId,
        tickResult: "quiet_skip",
        itemCount,
        digestSha256: priorCursor.lastDigestSha256 ?? digestSha256,
        llmRunsTriggered: 0,
      };
    }

    if (dispatchRes.outcome.result === "quiet_skip") {
      this.outbox.recordWatchCursorOnly(
        {
          watchId: spec.watchId,
          botId: spec.botId,
          routineId: spec.routineId,
          baselineRecorded: true,
          changeSeq: nextChangeSeq,
          lastDigestSha256: digestSha256,
          watermark: cappedWatermark,
          consecutiveErrors: 0,
          needsYouCardId: null,
        },
        "quiet_skip",
        nowMs,
      );
      return {
        outcome: "quiet_skip",
        watchId: spec.watchId,
        tickResult: "quiet_skip",
        itemCount,
        digestSha256,
        llmRunsTriggered: 0,
      };
    }

    const runId = dispatchRes.outcome.runId;
    const occRow = this.outbox.db
      .prepare("SELECT occurrence_id FROM bot_occurrences WHERE run_id = ? LIMIT 1")
      .get(runId) as { readonly occurrence_id?: string } | undefined;
    const occurrenceId =
      occRow?.occurrence_id ??
      computeOccurrenceId({
        botId: spec.botId,
        routineId: spec.routineId,
        routineRev: spec.routineRev,
        source: "watch",
        externalOccurrenceKey: `${triggerId}:${deltaKey}`,
      });

    this.outbox.db
      .prepare(
        `INSERT INTO bot_watch_cursors (
          watch_id, bot_id, routine_id, baseline_recorded, change_seq, last_digest_sha256,
          watermark_json, consecutive_errors, needs_you_card_id, watch_disabled, updated_at
        ) VALUES (?, ?, ?, 1, ?, ?, ?, 0, NULL, 0, ?)
        ON CONFLICT(watch_id) DO UPDATE SET
          baseline_recorded = 1,
          change_seq = excluded.change_seq,
          last_digest_sha256 = excluded.last_digest_sha256,
          watermark_json = excluded.watermark_json,
          consecutive_errors = 0,
          needs_you_card_id = NULL,
          updated_at = excluded.updated_at`,
      )
      .run(
        spec.watchId,
        spec.botId,
        spec.routineId,
        nextChangeSeq,
        digestSha256,
        JSON.stringify(cappedWatermark),
        nowMs,
      );

    return {
      outcome: "changed",
      watchId: spec.watchId,
      source: "watch",
      taint: 1,
      authorityCeiling: clampedCeiling,
      occurrenceId,
      runId,
      deduplicated: false,
      addedCount: addedItems.length,
      updatedCount: updatedItems.length,
      deltaBytes: bounded.bytes,
      truncated: bounded.truncated,
    };
  }

  private handleError(
    spec: WatchSpec,
    code:
      | "E_WATCH_FETCH_FAILED"
      | "E_WATCH_PARSE_FAILED"
      | "E_WATCH_DEPTH_EXCEEDED"
      | "E_WATCH_PAYLOAD_TOO_LARGE",
    nowMs: number,
  ): WatchEvaluationResult {
    const errRes = this.outbox.recordWatchErrorAtomic({
      watchId: spec.watchId,
      botId: spec.botId,
      routineId: spec.routineId,
      errorThreshold: P45_WORKFLOW_LIMITS.maxWatchConsecutiveErrors,
      nowMs,
    });

    if (errRes.needsYouCardCreated && errRes.needsYouCardId !== null) {
      this.onCreateNeedsYouCard({
        cardId: errRes.needsYouCardId,
        watchId: spec.watchId,
        botId: spec.botId,
        routineId: spec.routineId,
        consecutiveErrors: errRes.consecutiveErrors,
        lastErrorCode: code,
        nowMs,
      });
    }

    return {
      outcome: "error",
      watchId: spec.watchId,
      code,
      consecutiveErrors: errRes.consecutiveErrors,
      needsYouCardCreated: errRes.needsYouCardCreated,
      needsYouCardId: errRes.needsYouCardId,
    };
  }
}
