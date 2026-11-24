import { badRequest } from "../errors";
import {
  compareCodeUnits,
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

export interface MergeDiffCommentMutationOptions {
  readonly serverTimestamp?: string;
  readonly now?: () => Date | string;
  readonly actor?: string;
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

function commentsMutableContentEqual(a: DiffComment, b: DiffComment): boolean {
  return (
    a.id === b.id &&
    a.filePath === b.filePath &&
    anchorsEqual(a.anchor, b.anchor) &&
    a.body === b.body &&
    (a.resolved ?? false) === (b.resolved ?? false)
  );
}

function commentsContentEqual(a: DiffComment, b: DiffComment): boolean {
  return commentsMutableContentEqual(a, b) && a.author === b.author;
}

function resolveServerTimestamp(options?: MergeDiffCommentMutationOptions): string {
  if (typeof options?.serverTimestamp === "string" && options.serverTimestamp.trim().length > 0) {
    return options.serverTimestamp;
  }
  if (options?.now) {
    const value = options.now();
    return value instanceof Date ? value.toISOString() : value;
  }
  return new Date().toISOString();
}

function withServerMetadata(
  comment: DiffComment,
  serverTimestamp: string,
  immutableAuthor: string | undefined,
  preserveAuthor: boolean,
): DiffComment {
  const resolved = comment.resolved === true;
  const author = preserveAuthor ? immutableAuthor : comment.author;
  return {
    id: comment.id,
    filePath: comment.filePath,
    anchor: comment.anchor,
    body: comment.body,
    updatedAt: serverTimestamp,
    ...(resolved ? { resolved: true } : {}),
    ...(author !== undefined ? { author } : {}),
  };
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
  serverTimestamp: string,
): { merged: DiffComment; conflictFields: string[] } {
  const conflictFields: string[] = [];
  let appliedRequestedChange = false;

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
    if (!currentChanged && requestedChanged) {
      appliedRequestedChange = true;
      return requestedVal;
    }
    if (eq(currentVal, requestedVal)) return currentVal;
    conflictFields.push(fieldName);
    return currentVal;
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
  const author = current.author ?? base.author;
  const updatedAt = appliedRequestedChange ? serverTimestamp : current.updatedAt;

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

function indexById(list: readonly DiffComment[], label: string): Map<string, DiffComment> {
  const map = new Map<string, DiffComment>();
  for (const item of list) {
    if (map.has(item.id)) {
      throw badRequest(`Duplicate comment id '${item.id}' in ${label}`, "duplicate_comment_id");
    }
    map.set(item.id, item);
  }
  return map;
}

export function mergeDiffCommentMutation(
  base: readonly DiffComment[],
  current: readonly DiffComment[],
  requested: readonly DiffComment[],
  options?: MergeDiffCommentMutationOptions,
): DiffCommentMergeResult {
  const serverTimestamp = resolveServerTimestamp(options);
  const baseMap = indexById(base, "base");
  const currentMap = indexById(current, "current");
  const requestedMap = indexById(requested, "requested");

  const allIds = new Set<string>([...baseMap.keys(), ...currentMap.keys(), ...requestedMap.keys()]);
  const merged: DiffComment[] = [];
  const conflicts: DiffCommentConflict[] = [];
  const preservedConcurrentIds: string[] = [];

  for (const id of [...allIds].sort(compareCodeUnits)) {
    const b = baseMap.get(id);
    const c = currentMap.get(id);
    const r = requestedMap.get(id);

    if (!b && c && !r) {
      merged.push(c);
      preservedConcurrentIds.push(id);
      continue;
    }

    if (!b && !c && r) {
      const hasActor = options?.actor !== undefined;
      merged.push(
        withServerMetadata(r, serverTimestamp, hasActor ? options.actor : r.author, hasActor),
      );
      continue;
    }

    if (!b && c && r) {
      if (commentsContentEqual(c, r)) {
        merged.push(c);
      } else {
        const fields = diffCommentFields(c, r);
        merged.push(c);
        conflicts.push({
          id,
          kind: "add_add",
          fields,
          current: c,
          requested: r,
          resolvedTo: c,
        });
      }
      continue;
    }

    if (b && c && !r) {
      if (commentsContentEqual(b, c)) {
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
      if (commentsMutableContentEqual(b, r)) {
        continue;
      }
      const restored = withServerMetadata(r, serverTimestamp, b.author, true);
      merged.push(restored);
      conflicts.push({
        id,
        kind: "edit_delete",
        fields: ["deleted"],
        base: b,
        requested: r,
        resolvedTo: restored,
      });
      continue;
    }

    if (!b || !c || !r) {
      continue;
    }

    if (commentsMutableContentEqual(c, r)) {
      merged.push(c);
      continue;
    }

    if (commentsMutableContentEqual(b, r)) {
      merged.push(c);
      preservedConcurrentIds.push(id);
      continue;
    }

    if (commentsContentEqual(b, c)) {
      merged.push(withServerMetadata(r, serverTimestamp, b.author, true));
      continue;
    }

    const { merged: combined, conflictFields } = mergeThreeWayComment(b, c, r, serverTimestamp);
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
