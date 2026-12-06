import type { DiffScope } from "@codeden/contracts";
import {
  keepPreviousData,
  QueryClient,
  QueryClientContext,
  useMutation,
  useQuery,
} from "@tanstack/react-query";
import { useContext, useRef } from "react";
import { z } from "zod";
import type { RoomOwnerCard } from "@/components/bots/bot-workspace";
import type { CommitRoomCardPayload, CommitRoomCardResult } from "@/components/bots/bots-api";
import { type CommentPolicyReport, parseCommentPolicyReport } from "@/components/ui/decision-card";

export const decisionKeys = {
  all: ["decisions"] as const,
  roomCards: (roomId: string) => ["decisions", "room-cards", roomId] as const,
  roomCard: (roomId: string, cardId: string) =>
    ["decisions", "room-cards", roomId, cardId] as const,
  diff: (sessionId: string, scope: DiffScope) => ["diff", sessionId, scope] as const,
  sessionDiffs: (sessionId: string) => ["diff", sessionId] as const,
} as const;

export const DECISION_ROOM_CARDS_CACHE = {
  staleTime: Number.POSITIVE_INFINITY,
  gcTime: 30 * 60_000,
} as const;

export const SESSION_DIFF_CACHE = {
  staleTime: 30_000,
  gcTime: 10 * 60_000,
} as const;

const CommentPolicyViolationSchema = z
  .object({
    file: z.string().min(1),
    line: z.int().min(1),
    kind: z.string().min(1),
    rule: z.string().default(""),
    message: z.string().default(""),
  })
  .strict();

export const CommentPolicyReportSchema = z
  .object({
    checked: z.literal(true),
    violations: z.array(CommentPolicyViolationSchema),
    totalCount: z.int().min(0),
    truncated: z.boolean().default(false),
    partialContext: z.boolean().default(false),
  })
  .strict();

export const RoomOwnerCardWireSchema = z
  .object({
    cardId: z.string().min(1),
    kind: z.string().min(1),
    roomId: z.string().min(1),
    chainId: z.string().default(""),
    botId: z.string().nullable().optional(),
    prompt: z.string().nullable().optional(),
    reason: z.string().default(""),
    status: z.string().default("pending"),
    optionsJson: z.union([z.string(), z.unknown()]).nullable().optional(),
    evidenceJson: z
      .union([z.string(), z.record(z.string(), z.unknown())])
      .nullable()
      .optional(),
    committedAction: z.string().nullable().optional(),
    committedRef: z.string().nullable().optional(),
    createdAt: z.number().finite(),
    seqOrder: z.number().finite(),
  })
  .passthrough();

const DecisionEvidenceItemWireSchema = z
  .object({
    kind: z.string().min(1),
    path: z.string().optional(),
    line: z.int().optional(),
    lineEnd: z.int().optional(),
    command: z.string().optional(),
    output: z.string().optional(),
    metric: z.string().optional(),
    value: z.string().optional(),
    url: z.string().optional(),
    title: z.string().optional(),
    note: z.string().optional(),
  })
  .passthrough();

export const DecisionEvidenceEnvelopeSchema = z
  .object({
    recommendation: z
      .object({
        optionId: z.string(),
        reason: z.string(),
        evidence: z.array(DecisionEvidenceItemWireSchema).default([]),
      })
      .optional(),
    unverified: z
      .array(
        z.object({
          text: z.string(),
          optionId: z.string().optional(),
          field: z.string().optional(),
          origin: z.string().optional(),
          code: z.string().optional(),
        }),
      )
      .optional(),
    unverifiedOverflow: z.int().min(0).optional(),
    triangulation: z
      .object({
        mode: z.string(),
        independence: z.string().optional(),
        votes: z
          .array(
            z.object({
              source: z.string(),
              optionId: z.string(),
              reason: z.string(),
              evidenceRefs: z.array(z.string()).default([]),
            }),
          )
          .default([]),
        outcome: z.string(),
        evidenceCheck: z
          .object({
            verified: z.array(z.string()).default([]),
            failed: z.array(z.string()).default([]),
          })
          .optional(),
      })
      .optional(),
  })
  .passthrough();

export const RoomCardRealtimeEventSchema = z.discriminatedUnion("type", [
  z
    .object({
      type: z.literal("room.card_updated"),
      seq: z.int().positive().optional(),
      roomId: z.string().min(1),
      card: RoomOwnerCardWireSchema,
    })
    .strict(),
  z
    .object({
      type: z.literal("room.card_invalidated"),
      seq: z.int().positive().optional(),
      roomId: z.string().min(1),
      cardId: z.string().min(1),
    })
    .strict(),
]);

export type CommentPolicyBoundaryResult =
  | { readonly status: "absent" }
  | { readonly status: "ok"; readonly report: CommentPolicyReport }
  | { readonly status: "error"; readonly error: string };

export function parseCommentPolicyBoundary(raw: unknown): CommentPolicyBoundaryResult {
  if (raw === undefined) return { status: "absent" };
  const parsed = CommentPolicyReportSchema.safeParse(raw);
  if (!parsed.success) {
    console.error("[decision-queries] invalid commentPolicy response", parsed.error.issues);
    return { status: "error", error: "주석 규칙 확인 응답 형식을 해석하지 못했습니다." };
  }
  const normalized = parseCommentPolicyReport(parsed.data);
  if (!normalized) {
    console.error("[decision-queries] commentPolicy normalization rejected payload");
    return { status: "error", error: "주석 규칙 확인 응답 형식을 해석하지 못했습니다." };
  }
  return { status: "ok", report: normalized };
}

export function parseRoomOwnerCardsBoundary(raw: unknown): {
  readonly cards: readonly RoomOwnerCard[] | undefined;
  readonly error: string | null;
} {
  if (raw === undefined || raw === null) return { cards: undefined, error: null };
  if (!Array.isArray(raw)) {
    console.error("[decision-queries] invalid ownerCards list (expected array)");
    return { cards: undefined, error: "결정 카드 목록 형식을 해석하지 못했습니다." };
  }
  const cards: RoomOwnerCard[] = [];
  let hadInvalid = false;
  for (const item of raw) {
    const parsed = RoomOwnerCardWireSchema.safeParse(item);
    if (!parsed.success) {
      hadInvalid = true;
      console.error("[decision-queries] invalid room owner card payload", parsed.error.issues);
      continue;
    }
    cards.push(parsed.data as unknown as RoomOwnerCard);
  }
  if (hadInvalid) {
    return {
      cards: cards.length > 0 ? cards : undefined,
      error: "일부 결정 카드 형식을 해석하지 못했습니다.",
    };
  }
  return { cards, error: null };
}

export interface RoomCardsCacheEntry {
  readonly cards: readonly RoomOwnerCard[];
  readonly lastSeqByCardId: Readonly<Record<string, number>>;
  readonly parseError: string | null;
}

const EMPTY_ROOM_CARDS_ENTRY: RoomCardsCacheEntry = {
  cards: [],
  lastSeqByCardId: {},
  parseError: null,
};

function cardSignature(card: RoomOwnerCard): string {
  return JSON.stringify([
    card.status,
    card.committedAction ?? null,
    card.committedRef ?? null,
    card.evidenceJson ?? null,
    card.optionsJson ?? null,
    card.reason,
    card.seqOrder,
  ]);
}

function upsertRoomCardStructurally(
  prev: RoomCardsCacheEntry | undefined,
  nextCard: RoomOwnerCard,
  seq?: number,
): RoomCardsCacheEntry {
  const base = prev ?? EMPTY_ROOM_CARDS_ENTRY;
  const prevSeq = base.lastSeqByCardId[nextCard.cardId];
  if (seq !== undefined && prevSeq !== undefined && seq <= prevSeq) {
    return base;
  }
  const idx = base.cards.findIndex((c) => c.cardId === nextCard.cardId);
  const existing = idx >= 0 ? base.cards[idx] : undefined;
  if (existing && cardSignature(existing) === cardSignature(nextCard)) {
    if (seq === undefined || prevSeq === seq) return base;
    return {
      ...base,
      lastSeqByCardId: { ...base.lastSeqByCardId, [nextCard.cardId]: seq },
    };
  }
  const nextCards =
    idx >= 0 ? base.cards.map((c, i) => (i === idx ? nextCard : c)) : [...base.cards, nextCard];
  return {
    cards: nextCards,
    lastSeqByCardId:
      seq !== undefined
        ? { ...base.lastSeqByCardId, [nextCard.cardId]: seq }
        : base.lastSeqByCardId,
    parseError: null,
  };
}

function isRoomCardRealtimeEnvelope(raw: unknown): boolean {
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) return false;
  const t = (raw as { type?: unknown }).type;
  return t === "room.card_updated" || t === "room.card_invalidated";
}

export function applyRoomCardRealtimeEvent(
  queryClient: QueryClient,
  raw: unknown,
): { readonly handled: boolean; readonly seq?: number } {
  if (!isRoomCardRealtimeEnvelope(raw)) return { handled: false };
  const parsed = RoomCardRealtimeEventSchema.safeParse(raw);
  if (!parsed.success) {
    console.error("[decision-queries] invalid room card realtime event", parsed.error.issues);
    const maybeRoomId =
      typeof (raw as { roomId?: unknown }).roomId === "string"
        ? ((raw as { roomId: string }).roomId || "").trim()
        : "";
    if (maybeRoomId) {
      queryClient.setQueryData<RoomCardsCacheEntry>(
        decisionKeys.roomCards(maybeRoomId),
        (prev) => ({
          ...(prev ?? EMPTY_ROOM_CARDS_ENTRY),
          parseError: "실시간 결정 카드 이벤트 형식을 해석하지 못했습니다.",
        }),
      );
    }
    return { handled: true };
  }
  const event = parsed.data;
  if (event.type === "room.card_updated") {
    const nextCard = event.card as unknown as RoomOwnerCard;
    queryClient.setQueryData<RoomCardsCacheEntry>(decisionKeys.roomCards(event.roomId), (prev) =>
      upsertRoomCardStructurally(prev, nextCard, event.seq),
    );
    return { handled: true, seq: event.seq };
  }
  void queryClient.invalidateQueries({
    queryKey: decisionKeys.roomCard(event.roomId, event.cardId),
  });
  return { handled: true, seq: event.seq };
}

export function seedRoomCardsCache(
  queryClient: QueryClient,
  roomId: string,
  cards: readonly RoomOwnerCard[],
): void {
  queryClient.setQueryData<RoomCardsCacheEntry>(decisionKeys.roomCards(roomId), (prev) => ({
    cards,
    lastSeqByCardId: prev?.lastSeqByCardId ?? {},
    parseError: null,
  }));
}

const fallbackDecisionQueryClient = new QueryClient({
  defaultOptions: { queries: { retry: false } },
});

function useDecisionQueryClient(): QueryClient {
  return useContext(QueryClientContext) ?? fallbackDecisionQueryClient;
}

export function useRoomDecisionCards(
  roomId: string,
  fetcher: () => Promise<readonly RoomOwnerCard[]>,
  enabled = true,
) {
  const queryClient = useDecisionQueryClient();
  return useQuery(
    {
      queryKey: decisionKeys.roomCards(roomId),
      queryFn: async (): Promise<RoomCardsCacheEntry> => {
        const raw = await fetcher();
        const checked = parseRoomOwnerCardsBoundary(raw);
        if (checked.error && !checked.cards) {
          throw new Error(checked.error);
        }
        return {
          cards: checked.cards ?? [],
          lastSeqByCardId: {},
          parseError: checked.error,
        };
      },
      enabled: enabled && roomId.length > 0,
      staleTime: DECISION_ROOM_CARDS_CACHE.staleTime,
      gcTime: DECISION_ROOM_CARDS_CACHE.gcTime,
      placeholderData: keepPreviousData,
    },
    queryClient,
  );
}

export function useRoomDecisionCard(roomId: string, cardId: string): RoomOwnerCard | null {
  const queryClient = useDecisionQueryClient();
  const { data } = useQuery(
    {
      queryKey: decisionKeys.roomCards(roomId),
      queryFn: () =>
        queryClient.getQueryData<RoomCardsCacheEntry>(decisionKeys.roomCards(roomId)) ??
        EMPTY_ROOM_CARDS_ENTRY,
      enabled: roomId.length > 0 && cardId.length > 0,
      staleTime: DECISION_ROOM_CARDS_CACHE.staleTime,
      gcTime: DECISION_ROOM_CARDS_CACHE.gcTime,
      select: (entry) => entry.cards.find((c) => c.cardId === cardId) ?? null,
    },
    queryClient,
  );
  return data ?? null;
}

class RoomCardCommitError extends Error {
  readonly result: Extract<CommitRoomCardResult, { readonly ok: false }>;
  constructor(result: Extract<CommitRoomCardResult, { readonly ok: false }>) {
    super(result.error);
    this.name = "RoomCardCommitError";
    this.result = result;
  }
}

export interface CommitRoomCardVariables {
  readonly roomId: string;
  readonly card: RoomOwnerCard;
  readonly payload: CommitRoomCardPayload;
}

export function useCommitRoomCardMutation(opts: {
  readonly commitFn: (
    roomId: string,
    cardId: string,
    payload: CommitRoomCardPayload,
  ) => Promise<CommitRoomCardResult>;
  readonly onOptimistic?: (roomId: string, cardId: string, card: RoomOwnerCard) => void;
  readonly onRollback?: (
    roomId: string,
    cardId: string,
    previousCard: RoomOwnerCard | undefined,
  ) => void;
  readonly onReconciled?: (
    vars: CommitRoomCardVariables,
    result: Extract<CommitRoomCardResult, { readonly ok: true }>,
    settledCard: RoomOwnerCard,
  ) => void;
  readonly onFailed?: (
    vars: CommitRoomCardVariables,
    result: Extract<CommitRoomCardResult, { readonly ok: false }>,
  ) => void;
  readonly onReleased?: (cardId: string) => void;
}) {
  const queryClient = useDecisionQueryClient();
  const inFlightRef = useRef<Set<string>>(new Set());

  const mutation = useMutation(
    {
      mutationFn: async (vars: CommitRoomCardVariables) => {
        const res = await opts.commitFn(vars.roomId, vars.card.cardId, vars.payload);
        if (!res.ok) throw new RoomCardCommitError(res);
        return res;
      },
      onMutate: async (vars) => {
        const key = decisionKeys.roomCards(vars.roomId);
        await queryClient.cancelQueries({ queryKey: key });
        const previousCache = queryClient.getQueryData<RoomCardsCacheEntry>(key);
        const actionKind = vars.payload.actionKind ?? vars.card.committedAction ?? "";
        const optimisticCard: RoomOwnerCard = {
          ...vars.card,
          status: actionKind === "dismiss" ? "dismissed" : "committed",
          committedAction: actionKind || vars.card.committedAction,
        };
        if (previousCache) {
          queryClient.setQueryData<RoomCardsCacheEntry>(key, (prev) =>
            upsertRoomCardStructurally(prev, optimisticCard),
          );
        }
        opts.onOptimistic?.(vars.roomId, vars.card.cardId, optimisticCard);
        return { previousCache, previousCard: vars.card };
      },
      onError: (err, vars, ctx) => {
        if (ctx?.previousCache !== undefined) {
          queryClient.setQueryData(decisionKeys.roomCards(vars.roomId), ctx.previousCache);
        }
        opts.onRollback?.(vars.roomId, vars.card.cardId, ctx?.previousCard);
        if (err instanceof RoomCardCommitError) {
          opts.onFailed?.(vars, err.result);
        } else {
          opts.onFailed?.(vars, {
            ok: false,
            error: err instanceof Error ? err.message : "제안 카드 실행에 실패했습니다.",
          });
        }
      },
      onSuccess: (result, vars) => {
        const resolvedAction = result.committedAction || vars.payload.actionKind || "";
        const parsedServerCard = result.card
          ? RoomOwnerCardWireSchema.safeParse(result.card)
          : null;
        if (parsedServerCard && !parsedServerCard.success) {
          console.error(
            "[decision-queries] invalid committed room card payload",
            parsedServerCard.error.issues,
          );
        }
        const settledCard: RoomOwnerCard = parsedServerCard?.success
          ? (parsedServerCard.data as unknown as RoomOwnerCard)
          : {
              ...vars.card,
              status: resolvedAction === "dismiss" ? "dismissed" : "committed",
              committedAction: resolvedAction || vars.card.committedAction,
              committedRef: result.committedRef ?? vars.card.committedRef,
            };
        const key = decisionKeys.roomCards(vars.roomId);
        if (queryClient.getQueryData<RoomCardsCacheEntry>(key)) {
          queryClient.setQueryData<RoomCardsCacheEntry>(key, (prev) =>
            upsertRoomCardStructurally(prev, settledCard),
          );
        }
        opts.onReconciled?.(vars, result, settledCard);
      },
      onSettled: (result, _err, vars) => {
        inFlightRef.current.delete(vars.card.cardId);
        opts.onReleased?.(vars.card.cardId);
        if (!result?.card) {
          void queryClient.invalidateQueries({
            queryKey: decisionKeys.roomCard(vars.roomId, vars.card.cardId),
          });
        }
      },
    },
    queryClient,
  );

  const commit = (vars: CommitRoomCardVariables): boolean => {
    if (inFlightRef.current.has(vars.card.cardId)) return false;
    inFlightRef.current.add(vars.card.cardId);
    mutation.mutate(vars);
    return true;
  };

  return { commit, isPending: mutation.isPending, error: mutation.error };
}
