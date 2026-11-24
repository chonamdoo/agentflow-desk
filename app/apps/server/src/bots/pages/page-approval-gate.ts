import {
  buildShareApprovalTuple,
  canonicalizeAllowedReaders,
  type PageLineDiffHunk,
  type PageShareApprovalInput,
  PageShareApprovalInputSchema,
} from "../../../../../packages/contracts/src/p45-pages";
import { sha256Hex } from "./sandboxed-page-compiler";

export interface PageApprovalConsumePort {
  consumeShareApproval(params: {
    approvalId: string;
    botId: string;
    ownerId: string;
    actionClass: "write_external";
    payloadSha256: string;
    nowMs: number;
  }): { ok: true } | { ok: false; reason: string };
}

export interface PageShareAuthorizationRequest {
  botId: string;
  ownerId: string;
  approvalId: string;
  approvalInput: PageShareApprovalInput;
  previousCompiledHtml: string | null;
  nextCompiledHtml: string;
  nowMs: number;
}

export type PageShareAuthorizationResult =
  | {
      ok: true;
      payloadSha256: string;
      canonicalAllowedReaders: string[];
      lineDiff: PageLineDiffHunk[];
    }
  | {
      ok: false;
      reason: string;
    };

export function computePageShareApprovalDigest(input: PageShareApprovalInput): string {
  const validated = PageShareApprovalInputSchema.parse(input);
  const tuple = buildShareApprovalTuple(validated);
  return sha256Hex(JSON.stringify(tuple));
}

export function computePageLineDiff(
  previousCompiledHtml: string | null,
  nextCompiledHtml: string,
): PageLineDiffHunk[] {
  const baseText = previousCompiledHtml ?? "";
  const prevLines = baseText.length === 0 ? [] : baseText.split("\n");
  const nextLines = nextCompiledHtml.length === 0 ? [] : nextCompiledHtml.split("\n");
  const maxLen = Math.max(prevLines.length, nextLines.length);
  const hunks: PageLineDiffHunk[] = [];

  for (let i = 0; i < maxLen; i += 1) {
    const prevLine = prevLines[i];
    const nextLine = nextLines[i];
    if (prevLine === nextLine && nextLine !== undefined) {
      hunks.push({ lineNumber: i + 1, kind: "context", text: nextLine });
    } else {
      if (prevLine !== undefined) {
        hunks.push({ lineNumber: i + 1, kind: "removed", text: prevLine });
      }
      if (nextLine !== undefined) {
        hunks.push({ lineNumber: i + 1, kind: "added", text: nextLine });
      }
    }
  }
  return hunks;
}

export function authorizePageShare(
  request: PageShareAuthorizationRequest,
  approvalPort: PageApprovalConsumePort,
): PageShareAuthorizationResult {
  const parsed = PageShareApprovalInputSchema.safeParse(request.approvalInput);
  if (!parsed.success) {
    return { ok: false, reason: "invalid_share_approval_input" };
  }
  const input = parsed.data;
  if (input.visibility === "private") {
    return { ok: false, reason: "private_visibility_does_not_require_share_approval" };
  }
  const canonicalAllowedReaders = canonicalizeAllowedReaders(input.allowedReaders);
  if (input.visibility === "people" && canonicalAllowedReaders.length === 0) {
    return { ok: false, reason: "people_visibility_requires_at_least_one_reader" };
  }
  if (input.version === 1 && input.baseVersion !== 0) {
    return { ok: false, reason: "v1_must_diff_against_base_version_zero" };
  }
  if (input.version > 1 && input.baseVersion >= input.version) {
    return { ok: false, reason: "base_version_must_precede_version" };
  }
  if (request.approvalId.trim().length === 0) {
    return { ok: false, reason: "missing_approval_id" };
  }

  const effectiveBaseHtml = input.version === 1 ? "" : (request.previousCompiledHtml ?? "");
  const lineDiff = computePageLineDiff(effectiveBaseHtml, request.nextCompiledHtml);
  const payloadSha256 = computePageShareApprovalDigest({
    ...input,
    allowedReaders: canonicalAllowedReaders,
  });

  const consumed = approvalPort.consumeShareApproval({
    approvalId: request.approvalId,
    botId: request.botId,
    ownerId: request.ownerId,
    actionClass: "write_external",
    payloadSha256,
    nowMs: request.nowMs,
  });
  if (!consumed.ok) {
    return { ok: false, reason: consumed.reason };
  }

  return {
    ok: true,
    payloadSha256,
    canonicalAllowedReaders,
    lineDiff,
  };
}
