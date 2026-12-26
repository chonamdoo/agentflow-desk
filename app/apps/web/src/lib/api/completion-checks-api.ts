import { z } from "zod";
import type { Fetcher } from "./http";

const CompletionCheckCommandSchema = z.object({
  index: z.int().nonnegative(),
  command: z.string(),
  timeoutSec: z.int().positive(),
});

const ProjectCompletionChecksResponseSchema = z.object({
  schema: z.literal(1),
  projectId: z.string(),
  enabled: z.boolean(),
  approval: z.object({
    state: z.enum(["not_approved", "approved", "changed"]),
    approvedHash: z.string().nullable(),
    approvedAt: z.string().nullable(),
  }),
  current: z
    .object({
      source: z.string(),
      hash: z.string(),
      checks: z.array(CompletionCheckCommandSchema),
    })
    .nullable(),
  unavailableReason: z.string().nullable(),
  maxReturns: z.int().positive(),
  duplicateHookNotice: z.boolean(),
});
export type ProjectCompletionChecksResponse = z.infer<typeof ProjectCompletionChecksResponseSchema>;

const DeleteProjectCompletionChecksResponseSchema = z.object({
  schema: z.literal(1),
  projectId: z.string(),
  enabled: z.literal(false),
  approval: z.object({
    state: z.literal("not_approved"),
    approvedHash: z.null(),
    approvedAt: z.null(),
  }),
});
export type DeleteProjectCompletionChecksResponse = z.infer<
  typeof DeleteProjectCompletionChecksResponseSchema
>;

export type PutProjectCompletionChecksBody =
  | { readonly enabled: true; readonly approvedHash: string }
  | { readonly enabled: false };

export interface CompletionChecksApi {
  get(projectId: string): Promise<ProjectCompletionChecksResponse>;
  put(
    projectId: string,
    body: PutProjectCompletionChecksBody,
  ): Promise<ProjectCompletionChecksResponse>;
  revoke(projectId: string): Promise<DeleteProjectCompletionChecksResponse>;
}

function projectChecksPath(projectId: string): string {
  return `/projects/${encodeURIComponent(projectId)}/completion-checks`;
}

export function httpCompletionChecksApi(http: Fetcher): CompletionChecksApi {
  return {
    get: (projectId) =>
      http.get(projectChecksPath(projectId), (value) =>
        ProjectCompletionChecksResponseSchema.parse(value),
      ),
    put: (projectId, body) =>
      http.call("PUT", projectChecksPath(projectId), body, (value) =>
        ProjectCompletionChecksResponseSchema.parse(value),
      ),
    revoke: (projectId) =>
      http.call("DELETE", projectChecksPath(projectId), undefined, (value) =>
        DeleteProjectCompletionChecksResponseSchema.parse(value),
      ),
  };
}

export function mockCompletionChecksApi(): CompletionChecksApi {
  return {
    get: async (projectId) => ({
      schema: 1,
      projectId,
      enabled: false,
      approval: { state: "not_approved", approvedHash: null, approvedAt: null },
      current: null,
      unavailableReason: "no_checks",
      maxReturns: 3,
      duplicateHookNotice: true,
    }),
    put: async (projectId, body) => ({
      schema: 1,
      projectId,
      enabled: body.enabled,
      approval: body.enabled
        ? {
            state: "approved",
            approvedHash: body.approvedHash,
            approvedAt: new Date().toISOString(),
          }
        : { state: "not_approved", approvedHash: null, approvedAt: null },
      current: null,
      unavailableReason: "no_checks",
      maxReturns: 3,
      duplicateHookNotice: true,
    }),
    revoke: async (projectId) => ({
      schema: 1,
      projectId,
      enabled: false,
      approval: { state: "not_approved", approvedHash: null, approvedAt: null },
    }),
  };
}
