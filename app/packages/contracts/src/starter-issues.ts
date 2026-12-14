import { z } from "zod/v4";

export const StarterIssuesStatus = z.enum([
  "ok",
  "stale",
  "unlinked",
  "sync_failed",
  "never_synced",
]);
export type StarterIssuesStatus = z.infer<typeof StarterIssuesStatus>;

export const StarterIssueRevalidationStatus = z.enum([
  "ok",
  "stale",
  "unlinked",
  "sync_failed",
  "never_synced",
  "repo_mismatch",
  "closed",
  "not_found",
  "not_linked",
]);
export type StarterIssueRevalidationStatus = z.infer<typeof StarterIssueRevalidationStatus>;

export const StarterIssueReasonKind = z.enum(["needs_confirmation", "failed_work", "linked_open"]);
export type StarterIssueReasonKind = z.infer<typeof StarterIssueReasonKind>;

export const StarterIssueLinkSource = z.enum(["session", "work_item", "session_and_work_item"]);
export type StarterIssueLinkSource = z.infer<typeof StarterIssueLinkSource>;

export const StarterIssueItem = z.object({
  repo: z.string().min(1),
  number: z.int().positive(),
  title: z.string(),
  state: z.string().min(1),
  reasonKind: StarterIssueReasonKind,
  lastActivityAt: z.string().min(1),
  latestSessionId: z.string().min(1).nullable(),
  latestSessionTitle: z.string().nullable(),
  linkedSessionCount: z.int().nonnegative(),
  linkSource: StarterIssueLinkSource,
});
export type StarterIssueItem = z.infer<typeof StarterIssueItem>;

export const StarterIssuesListResponse = z.object({
  status: StarterIssuesStatus,
  repo: z.string().nullable(),
  syncedAt: z.string().nullable(),
  staleAfterSec: z.int().nonnegative(),
  items: z.array(StarterIssueItem),
});
export type StarterIssuesListResponse = z.infer<typeof StarterIssuesListResponse>;

export const StarterIssueRevalidationResponse = z.object({
  valid: z.boolean(),
  status: StarterIssueRevalidationStatus,
  repo: z.string().nullable(),
  number: z.int().positive(),
  syncedAt: z.string().nullable(),
  staleAfterSec: z.int().nonnegative(),
  item: StarterIssueItem.nullable(),
});
export type StarterIssueRevalidationResponse = z.infer<typeof StarterIssueRevalidationResponse>;
