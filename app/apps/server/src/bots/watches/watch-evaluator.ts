import { createHash } from "node:crypto";
import {
  P45_WORKFLOW_LIMITS,
  type WatchEvaluationResult,
  type WatchItemDelta,
  type WatchSpec,
  WatchSpecSchema,
} from "../../../../../packages/contracts/src/p45-workflows.js";
import type { OccurrenceOutbox } from "./occurrence-outbox.js";

const FORBIDDEN_POINTER_KEYS = new Set(["__proto__", "constructor", "prototype"]);

export const WATCH_TEST_GUARD_SYMBOL: unique symbol = Symbol("p45.watch.testGuard");

export interface WatchTestGuardOverrides {
  disableBaselineQuietSkip?: boolean;
  disableKeyedWatermark?: boolean;
  disableDepthLimit?: boolean;
}

const vitestWatchGuards = new WeakMap<WatchEvaluator, WatchTestGuardOverrides>();

export function setWatchGuardOverrideForVitest(
  evaluator: WatchEvaluator,
  overrides: WatchTestGuardOverrides | null,
): void {
  if (process.env.VITEST !== "true") {
    throw new Error("test_guard_forbidden_outside_vitest");
  }
  if (overrides === null) {
    vitestWatchGuards.delete(evaluator);
    return;
  }
  vitestWatchGuards.set(evaluator, overrides);
}

function getWatchGuardOverrides(evaluator: WatchEvaluator): WatchTestGuardOverrides | undefined {
  if (process.env.VITEST !== "true") {
    return undefined;
  }
  return vitestWatchGuards.get(evaluator);
}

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
      .filter((key) => record[key] !== undefined)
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
  readonly onCreateNeedsYouCard: (input: WatchNeedsYouCardInput) => string;
}

function capWatermark(
  entries: ReadonlyMap<string, string>,
  maxItems: number,
): Record<string, string> {
  const keys = Array.from(entries.keys()).sort();
  const capped = keys.length > maxItems ? keys.slice(keys.length - maxItems) : keys;
  const result: Record<string, string> = {};
  for (const key of capped) {
    const hash = entries.get(key);
    if (hash !== undefined) {
      result[key] = hash;
    }
  }
  return result;
}

function buildBoundedDeltaPayload(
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

  const baseEnvelope = () => ({
    addedItems: includedAdded,
    updatedItems: includedUpdated,
    truncatedCount,
  });

  const tryPush = (target: WatchItemDelta[], entry: WatchItemDelta): void => {
    target.push(entry);
    const candidate = JSON.stringify(baseEnvelope());
    if (Buffer.byteLength(candidate, "utf8") <= maxDeltaBytes) {
      return;
    }
    target.pop();
    const compactEntry: WatchItemDelta = {
      itemKey: entry.itemKey,
      itemSha256: entry.itemSha256,
      item: null,
    };
    target.push(compactEntry);
    const compactCandidate = JSON.stringify(baseEnvelope());
    if (Buffer.byteLength(compactCandidate, "utf8") <= maxDeltaBytes) {
      return;
    }
    target.pop();
    truncatedCount += 1;
  };

  for (const entry of addedItems) {
    tryPush(includedAdded, entry);
  }
  for (const entry of updatedItems) {
    tryPush(includedUpdated, entry);
  }

  let payload = baseEnvelope();
  let serialized = JSON.stringify(payload);
  let bytes = Buffer.byteLength(serialized, "utf8");
  while (bytes > maxDeltaBytes && (includedUpdated.length > 0 || includedAdded.length > 0)) {
    if (includedUpdated.length > 0) {
      includedUpdated.pop();
    } else {
      includedAdded.pop();
    }
    truncatedCount += 1;
    payload = baseEnvelope();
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
  readonly [WATCH_TEST_GUARD_SYMBOL] = true;
  private readonly outbox: OccurrenceOutbox;
  private readonly fetcher: WatchFetchPort;
  private readonly onCreateNeedsYouCard: (input: WatchNeedsYouCardInput) => string;

  constructor(options: WatchEvaluatorOptions) {
    this.outbox = options.outbox;
    this.fetcher = options.fetcher;
    this.onCreateNeedsYouCard = options.onCreateNeedsYouCard;
  }

  async evaluateTick(rawSpec: WatchSpec, nowMs: number): Promise<WatchEvaluationResult> {
    const spec = WatchSpecSchema.parse(rawSpec);
    const guards = getWatchGuardOverrides(this);
    const priorCursor = this.outbox.getWatchCursor(spec.watchId);

    let rawText: string;
    try {
      rawText = await this.fetcher.fetchText(spec.sourceUrl);
    } catch {
      return this.handleError(spec, priorCursor, "E_WATCH_FETCH_FAILED", nowMs);
    }

    let parsed: unknown;
    try {
      parsed = JSON.parse(rawText);
    } catch {
      return this.handleError(spec, priorCursor, "E_WATCH_PARSE_FAILED", nowMs);
    }

    const effectiveMaxDepth = guards?.disableDepthLimit ? 10_000 : spec.maxDepth;
    let selected: unknown;
    try {
      assertJsonDepthIterative(parsed, effectiveMaxDepth);
      selected = resolveJsonPointerIterative(parsed, spec.jsonPointer, effectiveMaxDepth);
    } catch (error) {
      if (error instanceof WatchDepthExceededError) {
        return this.handleError(spec, priorCursor, "E_WATCH_DEPTH_EXCEEDED", nowMs);
      }
      return this.handleError(spec, priorCursor, "E_WATCH_PARSE_FAILED", nowMs);
    }

    const useKeyedSet =
      Boolean(spec.itemKeyPointer) && Array.isArray(selected) && !guards?.disableKeyedWatermark;

    const nextWatermarkMap = new Map<string, string>();
    const addedItems: WatchItemDelta[] = [];
    const updatedItems: WatchItemDelta[] = [];
    let digestSha256: string;
    let itemCount: number;

    if (useKeyedSet && Array.isArray(selected) && spec.itemKeyPointer) {
      const priorWatermark = priorCursor?.watermark ?? {};
      const itemPairs: Array<[string, string]> = [];
      for (let i = 0; i < selected.length; i += 1) {
        const entry = selected[i];
        const rawKey = resolveJsonPointerIterative(entry, spec.itemKeyPointer, effectiveMaxDepth);
        const keyStr =
          rawKey === undefined || rawKey === null ? `__idx_${i}` : String(rawKey).slice(0, 256);
        const canonicalEntry = canonicalJsonIterative(entry, effectiveMaxDepth);
        const entrySha = sha256Hex(canonicalEntry);
        nextWatermarkMap.set(keyStr, entrySha);
        itemPairs.push([keyStr, entrySha]);

        if (priorCursor?.baselineRecorded) {
          const prevSha = Object.hasOwn(priorWatermark, keyStr)
            ? priorWatermark[keyStr]
            : undefined;
          if (prevSha === undefined) {
            addedItems.push({ itemKey: keyStr, itemSha256: entrySha, item: entry });
          } else if (prevSha !== entrySha) {
            updatedItems.push({ itemKey: keyStr, itemSha256: entrySha, item: entry });
          }
        }
      }
      itemPairs.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
      digestSha256 = sha256Hex(JSON.stringify(itemPairs));
      itemCount = nextWatermarkMap.size;
    } else {
      const canonicalSelected = canonicalJsonIterative(selected, effectiveMaxDepth);
      digestSha256 = sha256Hex(canonicalSelected);
      nextWatermarkMap.set("__root__", digestSha256);
      itemCount = Array.isArray(selected) ? selected.length : 1;
      if (priorCursor?.baselineRecorded && priorCursor.lastDigestSha256 !== digestSha256) {
        updatedItems.push({
          itemKey: "__root__",
          itemSha256: digestSha256,
          item: selected,
        });
      }
    }

    const cappedWatermark = capWatermark(nextWatermarkMap, spec.maxWatermarkItems);

    if (!priorCursor?.baselineRecorded && !guards?.disableBaselineQuietSkip) {
      this.outbox.recordWatchCursorOnly(
        {
          watchId: spec.watchId,
          botId: spec.botId,
          routineId: spec.routineId,
          baselineRecorded: true,
          lastDigestSha256: digestSha256,
          watermark: cappedWatermark,
          consecutiveErrors: 0,
          needsYouCardId: null,
        },
        "baseline",
        nowMs,
      );
      return {
        outcome: "baseline_recorded",
        watchId: spec.watchId,
        tickResult: "quiet_skip",
        itemCount,
        digestSha256,
        llmRunsTriggered: 0,
      };
    }

    const hasChange =
      addedItems.length > 0 ||
      updatedItems.length > 0 ||
      (guards?.disableBaselineQuietSkip === true && !priorCursor?.baselineRecorded);

    if (!hasChange) {
      this.outbox.recordWatchCursorOnly(
        {
          watchId: spec.watchId,
          botId: spec.botId,
          routineId: spec.routineId,
          baselineRecorded: true,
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

    addedItems.sort((a, b) => (a.itemKey < b.itemKey ? -1 : a.itemKey > b.itemKey ? 1 : 0));
    updatedItems.sort((a, b) => (a.itemKey < b.itemKey ? -1 : a.itemKey > b.itemKey ? 1 : 0));

    const bounded = buildBoundedDeltaPayload(addedItems, updatedItems, spec.maxDeltaBytes);
    const deltaKey = sha256Hex(`${spec.watchId}:${digestSha256}:${bounded.serialized}`);
    const clampedCeiling = Math.min(spec.authorityCeiling, 1);

    const enqueued = this.outbox.enqueueOccurrenceAtomic({
      botId: spec.botId,
      routineId: spec.routineId,
      routineRev: spec.routineRev,
      source: "watch",
      externalOccurrenceKey: deltaKey,
      taint: 1,
      authorityCeiling: clampedCeiling,
      payload: {
        watchId: spec.watchId,
        source: "watch",
        taint: 1,
        authorityCeiling: clampedCeiling,
        digestSha256,
        delta: bounded.payload,
      },
      nowMs,
      cursorUpdate: {
        watchId: spec.watchId,
        botId: spec.botId,
        routineId: spec.routineId,
        baselineRecorded: true,
        lastDigestSha256: digestSha256,
        watermark: cappedWatermark,
        consecutiveErrors: 0,
        needsYouCardId: null,
      },
    });

    return {
      outcome: "changed",
      watchId: spec.watchId,
      source: "watch",
      taint: 1,
      authorityCeiling: clampedCeiling,
      occurrenceId: enqueued.occurrenceId,
      runId: enqueued.runId,
      deduplicated: enqueued.deduplicated,
      addedCount: addedItems.length,
      updatedCount: updatedItems.length,
      deltaBytes: bounded.bytes,
      truncated: bounded.truncated,
    };
  }

  private handleError(
    spec: WatchSpec,
    priorCursor: ReturnType<OccurrenceOutbox["getWatchCursor"]>,
    code: "E_WATCH_FETCH_FAILED" | "E_WATCH_PARSE_FAILED" | "E_WATCH_DEPTH_EXCEEDED",
    nowMs: number,
  ): WatchEvaluationResult {
    const nextErrors = (priorCursor?.consecutiveErrors ?? 0) + 1;
    let needsYouCardId = priorCursor?.needsYouCardId ?? null;
    let needsYouCardCreated = false;

    if (nextErrors >= P45_WORKFLOW_LIMITS.maxWatchConsecutiveErrors && needsYouCardId === null) {
      needsYouCardId = this.onCreateNeedsYouCard({
        watchId: spec.watchId,
        botId: spec.botId,
        routineId: spec.routineId,
        consecutiveErrors: nextErrors,
        lastErrorCode: code,
        nowMs,
      });
      needsYouCardCreated = true;
    }

    this.outbox.recordWatchCursorOnly(
      {
        watchId: spec.watchId,
        botId: spec.botId,
        routineId: spec.routineId,
        baselineRecorded: priorCursor?.baselineRecorded ?? false,
        lastDigestSha256: priorCursor?.lastDigestSha256 ?? null,
        watermark: priorCursor?.watermark ?? {},
        consecutiveErrors: nextErrors,
        needsYouCardId,
      },
      "error",
      nowMs,
    );

    return {
      outcome: "error",
      watchId: spec.watchId,
      code,
      consecutiveErrors: nextErrors,
      needsYouCardCreated,
      needsYouCardId,
    };
  }
}
