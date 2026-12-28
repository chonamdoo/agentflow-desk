import type { AutonomyLevel, ForkOrigin, Session } from "@codeden/contracts";
import { ApiRequestError } from "@/lib/api/http";
import { useLocaleStore } from "@/stores/locale";

/**
 * How a fork describes where it came from (§9): `upTo` finishes "the conversation and the code
 * …" in its empty transcript; `code` and `conversation` are its Details lines. A fork from a
 * turn names it by the source's turn number, never by a checkpoint number (a checkpoint that
 * failed to write takes none, so the two can differ); without one it names no number.
 */
export function forkOriginText(origin: ForkOrigin): {
  upTo: string;
  code: string;
  conversation: string | null;
} {
  const n = origin.turnNumber ?? null;
  if (origin.kind === "side_chat") {
    return {
      upTo: n ? `${n}번째 턴 이후` : "지금까지의",
      code: "코드: 원래 폴더(읽기 전용)",
      conversation: origin.turnId
        ? n
          ? `대화: ${n}번째 턴에서 시작한 읽기 전용 곁대화`
          : "대화: 이전 턴에서 시작한 읽기 전용 곁대화"
        : "대화: 읽기 전용 곁대화",
    };
  }
  if (origin.turnId) {
    return {
      upTo: n ? `${n}번째 턴이 끝난 시점의` : "갈라진 턴이 끝난 시점의",
      code:
        origin.checkpoint === null
          ? "코드: 원래 브랜치"
          : n
            ? `코드: ${n}번째 턴 이후 파일`
            : "코드: 해당 턴 종료 시점 파일",
      conversation: n ? `대화: ${n}번째 턴 끝까지` : "대화: 갈라진 턴 끝까지",
    };
  }
  return {
    upTo: "지금까지의",
    code:
      origin.checkpoint === null
        ? "코드: 원래 브랜치"
        : origin.checkpoint === 0
          ? "코드: 시작 시점 파일"
          : `코드: ${origin.checkpoint}번째 턴 이후 파일`,
    conversation:
      origin.kind === "handoff"
        ? "대화: 작업 요약으로 새로 시작한 대화"
        : origin.kind === "review"
          ? "대화: 검토 요약으로 새로 시작한 읽기 전용 대화"
          : null,
  };
}

/** Whether a session was handed off from another (a new conversation), not forked. */
export const isHandoff = (origin: ForkOrigin) => origin.kind === "handoff";

/** Whether a session is a read-only review of another one's changes (§9). */
export const isReview = (origin: ForkOrigin | null | undefined) => origin?.kind === "review";

/** Whether a session is a read-only side chat started from another session. */
export const isSideChat = (origin: ForkOrigin | null | undefined) => origin?.kind === "side_chat";

export const isReadOnlyChat = (session: Pick<Session, "forkedFrom">) =>
  isReview(session.forkedFrom) || isSideChat(session.forkedFrom);

export const requestedAutonomy = (
  session: Pick<Session, "autonomy" | "forkedFrom">,
): AutonomyLevel => (isReadOnlyChat(session) ? "read_only" : session.autonomy);

export const shownAutonomy = (
  session: Pick<Session, "autonomy" | "effectiveAutonomy" | "forkedFrom">,
): AutonomyLevel =>
  isReadOnlyChat(session) ? "read_only" : (session.effectiveAutonomy ?? session.autonomy);

export const isReadOnlyRefusal = (error: unknown) =>
  error instanceof ApiRequestError && error.code === "session_read_only";

/**
 * How a session made from another one names it: `from` in Details and tooltips, `chip` in the
 * thread header ("Fork of …", "Handed off from …", "Review of …", "Side chat of …").
 */
export function forkOriginLabel(origin: ForkOrigin): { from: string; chip: string } {
  const isKo = useLocaleStore.getState().language === "ko";
  if (origin.kind === "handoff") {
    return isKo
      ? { from: "핸드오프 출발", chip: "핸드오프" }
      : { from: "Handed off from", chip: "Handed off from" };
  }
  if (origin.kind === "review") {
    return isKo ? { from: "리뷰 대상", chip: "리뷰" } : { from: "Review of", chip: "Review of" };
  }
  if (origin.kind === "side_chat") {
    return isKo
      ? { from: "보조 대화 출발", chip: "보조 대화" }
      : { from: "Side chat from", chip: "Side chat of" };
  }
  return isKo ? { from: "분기 출발", chip: "분기" } : { from: "Forked from", chip: "Fork of" };
}

/** How a session is related to the one whose diff is open. */
export type ForkRelation = "source" | "fork" | "handoff" | "sibling";

/** A session whose code the Diff panel can compare with, and how it is related. */
export interface RelatedSession {
  session: Session;
  relation: ForkRelation;
}

const newestFirst = (a: Session, b: Session) => b.createdAt.localeCompare(a.createdAt);

/**
 * The sessions `session`'s code can be compared with (§12.3), in this order: the one it was
 * forked or handed off from, the ones forked or handed off from it, and its siblings (other
 * forks and handoffs of its source), each group newest first. Only the same project's. Reviews
 * are left out: a read-only reviewer has no code of its own, only its source's.
 */
export function relatedSessions(session: Session, all: readonly Session[]): RelatedSession[] {
  if (!session.projectId) return [];
  const candidates = all.filter(
    (s) =>
      s.id !== session.id &&
      s.projectId === session.projectId &&
      !isReview(s.forkedFrom) &&
      !isSideChat(s.forkedFrom),
  );
  const sourceId = session.forkedFrom?.sessionId;
  const source = candidates.find((s) => s.id === sourceId);
  const children = candidates
    .filter((s) => s.forkedFrom?.sessionId === session.id)
    .sort(newestFirst)
    .map(
      (s): RelatedSession => ({
        session: s,
        relation: s.forkedFrom && isHandoff(s.forkedFrom) ? "handoff" : "fork",
      }),
    );
  const siblings = sourceId
    ? candidates
        .filter((s) => s.forkedFrom?.sessionId === sourceId)
        .sort(newestFirst)
        .map((s): RelatedSession => ({ session: s, relation: "sibling" }))
    : [];
  return [
    ...(source ? [{ session: source, relation: "source" as const }] : []),
    ...children,
    ...siblings,
  ];
}
