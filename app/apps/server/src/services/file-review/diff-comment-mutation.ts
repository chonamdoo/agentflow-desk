import {
  compareDiffComments,
  type DiffComment,
  type DiffCommentAnchor,
} from "./diff-comments-format";

export type DiffCommentConflictKind = "edit_edit" | "delete_edit" | "edit_delete" | "add_add";

export interface DiffCommentConflict {
  readonly id: string;
  readonly kind: DiffCommentConflictKind;
  readonly fields: readonly string[];
  readonly base?: DiffComment;
  readonly current?: DiffComment;
  readonly requested?: DiffComment;
  readonly resolvedTo: DiffComment;
}

export interface DiffCommentMergeResult {
  readonly merged: readonly DiffComment[];
  readonly conflicts: readonly DiffCommentConflict[];
  readonly preservedConcurrentIds: readonly string[];
}

function anchorsEqual(a: DiffCommentAnchor, b: DiffCommentAnchor): boolean {
  if (a.kind !== b.kind) return false;
  if (a.kind === "line" && b.kind === "line") {
    return a.startLine === b.startLine && a.endLine === b.endLine && a.side === b.side;
  }
  if (a.kind === "excerpt" && b.kind === "excerpt") {
    return a.excerpt === b.excerpt && a.heading === b.heading;
  }
  return false;
}

function commentsEqual(a: DiffComment, b: DiffComment): boolean {
  return (
    a.id === b.id &&
    a.filePath === b.filePath &&
    anchorsEqual(a.anchor, b.anchor) &&
    a.body === b.body &&
    (a.resolved ?? false) === (b.resolved ?? false) &&
    a.author === b.author &&
    a.updatedAt === b.updatedAt
  );
}

function commentsContentEqual(a: DiffComment, b: DiffComment): boolean {
  return (
    a.id === b.id &&
    a.filePath === b.filePath &&
    anchorsEqual(a.anchor, b.anchor) &&
    a.body === b.body &&
    (a.resolved ?? false) === (b.resolved ?? false) &&
    a.author === b.author
  );
}

function compareTimestamps(a: string, b: string): number {
  const parsedA = Date.parse(a);
  const parsedB = Date.parse(b);
  if (Number.isFinite(parsedA) && Number.isFinite(parsedB) && parsedA !== parsedB) {
    return parsedA < parsedB ? -1 : 1;
  }
  if (a === b) return 0;
  return a < b ? -1 : 1;
}

function preferRequested(current: DiffComment, requested: DiffComment): boolean {
  return compareTimestamps(requested.updatedAt, current.updatedAt) > 0;
}

function latestTimestamp(a: string, b: string): string {
  return compareTimestamps(b, a) > 0 ? b : a;
}

function diffCommentFields(a: DiffComment, b: DiffComment): string[] {
  const fields: string[] = [];
  if (a.filePath !== b.filePath) fields.push("filePath");
  if (!anchorsEqual(a.anchor, b.anchor)) fields.push("anchor");
  if (a.body !== b.body) fields.push("body");
  if ((a.resolved ?? false) !== (b.resolved ?? false)) fields.push("resolved");
  if (a.author !== b.author) fields.push("author");
  return fields;
}

function mergeThreeWayComment(
  base: DiffComment,
  current: DiffComment,
  requested: DiffComment,
): { merged: DiffComment; conflictFields: string[] } {
  const conflictFields: string[] = [];
  const requestedWinsTie = preferRequested(current, requested);

  function mergeField<T>(
    fieldName: string,
    baseVal: T,
    currentVal: T,
    requestedVal: T,
    eq: (x: T, y: T) => boolean,
  ): T {
    const currentChanged = !eq(currentVal, baseVal);
    const requestedChanged = !eq(requestedVal, baseVal);
    if (!currentChanged && !requestedChanged) return baseVal;
    if (currentChanged && !requestedChanged) return currentVal;
    if (!currentChanged && requestedChanged) return requestedVal;
    if (eq(currentVal, requestedVal)) return currentVal;
    conflictFields.push(fieldName);
    return requestedWinsTie ? requestedVal : currentVal;
  }

  const strictEq = <T>(x: T, y: T) => x === y;
  const filePath = mergeField(
    "filePath",
    base.filePath,
    current.filePath,
    requested.filePath,
    strictEq,
  );
  const anchor = mergeField("anchor", base.anchor, current.anchor, requested.anchor, anchorsEqual);
  const body = mergeField("body", base.body, current.body, requested.body, strictEq);
  const resolved = mergeField(
    "resolved",
    base.resolved ?? false,
    current.resolved ?? false,
    requested.resolved ?? false,
    strictEq,
  );
  const author = mergeField("author", base.author, current.author, requested.author, strictEq);
  const updatedAt = latestTimestamp(current.updatedAt, requested.updatedAt);

  const merged: DiffComment = {
    id: base.id,
    filePath,
    anchor,
    body,
    updatedAt,
    ...(resolved ? { resolved: true } : {}),
    ...(author !== undefined ? { author } : {}),
  };

  return { merged, conflictFields };
}

function indexById(list: readonly DiffComment[]): Map<string, DiffComment> {
  const map = new Map<string, DiffComment>();
  for (const item of list) {
    map.set(item.id, item);
  }
  return map;
}

export function mergeDiffCommentMutation(
  base: readonly DiffComment[],
  current: readonly DiffComment[],
  requested: readonly DiffComment[],
): DiffCommentMergeResult {
  const baseMap = indexById(base);
  const currentMap = indexById(current);
  const requestedMap = indexById(requested);

  const allIds = new Set<string>([...baseMap.keys(), ...currentMap.keys(), ...requestedMap.keys()]);
  const merged: DiffComment[] = [];
  const conflicts: DiffCommentConflict[] = [];
  const preservedConcurrentIds: string[] = [];

  for (const id of [...allIds].sort((a, b) => a.localeCompare(b))) {
    const b = baseMap.get(id);
    const c = currentMap.get(id);
    const r = requestedMap.get(id);

    if (!b && c && !r) {
      merged.push(c);
      preservedConcurrentIds.push(id);
      continue;
    }

    if (!b && !c && r) {
      merged.push(r);
      continue;
    }

    if (!b && c && r) {
      if (commentsContentEqual(c, r)) {
        merged.push({ ...c, updatedAt: latestTimestamp(c.updatedAt, r.updatedAt) });
      } else {
        const winner = preferRequested(c, r) ? r : c;
        const fields = diffCommentFields(c, r);
        merged.push(winner);
        conflicts.push({
          id,
          kind: "add_add",
          fields,
          current: c,
          requested: r,
          resolvedTo: winner,
        });
      }
      continue;
    }

    if (b && c && !r) {
      if (commentsEqual(b, c)) {
        continue;
      }
      merged.push(c);
      preservedConcurrentIds.push(id);
      conflicts.push({
        id,
        kind: "delete_edit",
        fields: ["deleted"],
        base: b,
        current: c,
        resolvedTo: c,
      });
      continue;
    }

    if (b && !c && r) {
      if (commentsEqual(b, r)) {
        continue;
      }
      merged.push(r);
      conflicts.push({
        id,
        kind: "edit_delete",
        fields: ["deleted"],
        base: b,
        requested: r,
        resolvedTo: r,
      });
      continue;
    }

    if (!b || !c || !r) {
      continue;
    }

    if (commentsEqual(c, r)) {
      merged.push(c);
      continue;
    }

    if (commentsEqual(b, c)) {
      merged.push(r);
      continue;
    }

    if (commentsEqual(b, r)) {
      merged.push(c);
      preservedConcurrentIds.push(id);
      continue;
    }

    const { merged: combined, conflictFields } = mergeThreeWayComment(b, c, r);
    merged.push(combined);
    if (conflictFields.length > 0) {
      conflicts.push({
        id,
        kind: "edit_edit",
        fields: conflictFields,
        base: b,
        current: c,
        requested: r,
        resolvedTo: combined,
      });
    }
  }

  merged.sort(compareDiffComments);

  return {
    merged,
    conflicts,
    preservedConcurrentIds,
  };
}
