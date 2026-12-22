import {
  type ApproveQaRequestBody,
  type CreateQaRequestBody,
  QA_EVIDENCE_SCHEMA_VERSION,
  QaAttempt,
  type QaEvidenceListQuery,
  QaEvidenceListResponse,
  QaNodeListResponse,
  type QaPlatform,
  QaRequest,
  QaRequestListResponse,
} from "@codeden/contracts";
import { z } from "zod";
import type { Fetcher } from "./http";
import { httpMobileQaApi, type MobileQaApi, mockMobileQaApi } from "./mobile-qa-api";

const QaLocalBrowserSessionSchema = z.object({
  sessionId: z.string(),
  url: z.string(),
  title: z.string(),
  preset: z.enum(["desktop", "iphone", "android", "tablet"]),
  width: z.number().int(),
  height: z.number().int(),
  isMobile: z.boolean(),
  consoleErrorCount: z.number().int(),
  networkErrorCount: z.number().int(),
  frameSeq: z.number().int(),
});

const QaLocalBrowserSessionsResponseSchema = z.object({
  browserAvailable: z.boolean(),
  browserPath: z.string().nullable(),
  sessions: z.array(QaLocalBrowserSessionSchema),
});

const QaLocalBrowserCreateResponseSchema = z.object({
  session: QaLocalBrowserSessionSchema,
});

const QaLocalBrowserCloseResponseSchema = z.object({
  closed: z.literal(true),
  sessionId: z.string(),
});

const QaLocalMobileDeviceSchema = z.object({
  platform: z.enum(["android", "ios"]),
  deviceId: z.string(),
  name: z.string(),
  state: z.string(),
  canTouch: z.boolean(),
  touchBlockedReason: z.string().optional(),
});

const QaLocalMobileDevicesResponseSchema = z.object({
  devices: z.array(QaLocalMobileDeviceSchema),
});

export type QaLocalBrowserSession = z.infer<typeof QaLocalBrowserSessionSchema>;
export type QaLocalBrowserSessionsResponse = z.infer<typeof QaLocalBrowserSessionsResponseSchema>;
export type QaLocalBrowserCreateResponse = z.infer<typeof QaLocalBrowserCreateResponseSchema>;
export type QaLocalBrowserCloseResponse = z.infer<typeof QaLocalBrowserCloseResponseSchema>;
export type QaLocalMobileDevice = z.infer<typeof QaLocalMobileDeviceSchema>;
export type QaLocalMobileDevicesResponse = z.infer<typeof QaLocalMobileDevicesResponseSchema>;

export interface CreateQaBrowserSessionBody {
  readonly url?: string;
  readonly preset?: "desktop" | "iphone" | "android" | "tablet";
  readonly projectId?: string;
}

export interface QaArtifactContent {
  readonly contentType: string;
  readonly sha256: string | null;
  readonly blob: Blob;
  readonly text: string | null;
}

export interface QaApi {
  listNodes(opts?: { readonly signal?: AbortSignal }): Promise<QaNodeListResponse>;
  listBrowserSessions(opts?: {
    readonly signal?: AbortSignal;
  }): Promise<QaLocalBrowserSessionsResponse>;
  createBrowserSession(body?: CreateQaBrowserSessionBody): Promise<QaLocalBrowserCreateResponse>;
  closeBrowserSession(sessionId: string): Promise<QaLocalBrowserCloseResponse>;
  listMobileDevices(opts?: {
    readonly signal?: AbortSignal;
  }): Promise<QaLocalMobileDevicesResponse>;
  listRequests(query?: { projectId?: string; afRun?: string }): Promise<QaRequestListResponse>;
  listEvidence(
    query?: QaEvidenceListQuery,
    opts?: { readonly signal?: AbortSignal },
  ): Promise<QaEvidenceListResponse>;
  getRequest(requestId: string): Promise<QaRequest>;
  createRequest(body: CreateQaRequestBody): Promise<QaRequest>;
  approveRequest(requestId: string, body: ApproveQaRequestBody): Promise<QaRequest>;
  cancelAttempt(requestId: string, platform: QaPlatform, attempt: number): Promise<QaAttempt>;
  rerunPlatform(requestId: string, platform: QaPlatform): Promise<QaAttempt>;
  artifactUrl(requestId: string, platform: QaPlatform, attempt: number, artifactId: string): string;
  fetchArtifact(
    requestId: string,
    platform: QaPlatform,
    attempt: number,
    artifactId: string,
  ): Promise<QaArtifactContent>;
  readonly mobile: MobileQaApi;
}

const enc = encodeURIComponent;

function artifactApiPath(
  requestId: string,
  platform: QaPlatform,
  attempt: number,
  artifactId: string,
): string {
  return `/qa/requests/${enc(requestId)}/jobs/${enc(platform)}/${attempt}/artifacts/${enc(artifactId)}`;
}

function isTextualContentType(contentType: string): boolean {
  const lower = contentType.toLowerCase();
  return (
    lower.startsWith("text/") ||
    lower.includes("application/json") ||
    lower.includes("application/xml")
  );
}

export function httpQaApi(http: Fetcher, origin: string): QaApi {
  return {
    listNodes: (opts) =>
      opts?.signal
        ? http.get("/qa/nodes", QaNodeListResponse.parse, { signal: opts.signal })
        : http.get("/qa/nodes", QaNodeListResponse.parse),
    listBrowserSessions: (opts) =>
      opts?.signal
        ? http.get("/qa/browser/sessions", QaLocalBrowserSessionsResponseSchema.parse, {
            signal: opts.signal,
          })
        : http.get("/qa/browser/sessions", QaLocalBrowserSessionsResponseSchema.parse),
    createBrowserSession: (body = {}) =>
      http.post("/qa/browser/sessions", body, QaLocalBrowserCreateResponseSchema.parse),
    closeBrowserSession: (sessionId) =>
      http.call(
        "DELETE",
        `/qa/browser/sessions/${enc(sessionId)}`,
        undefined,
        QaLocalBrowserCloseResponseSchema.parse,
      ),
    listMobileDevices: (opts) =>
      opts?.signal
        ? http.get("/qa/mobile/devices", QaLocalMobileDevicesResponseSchema.parse, {
            signal: opts.signal,
          })
        : http.get("/qa/mobile/devices", QaLocalMobileDevicesResponseSchema.parse),
    listRequests(query = {}) {
      const params = new URLSearchParams();
      if (query.projectId) params.set("projectId", query.projectId);
      if (query.afRun) params.set("afRun", query.afRun);
      const qs = params.size ? `?${params.toString()}` : "";
      return http.get(`/qa/requests${qs}`, QaRequestListResponse.parse);
    },
    listEvidence(query = {}, opts) {
      const params = new URLSearchParams();
      if (query.projectId) params.set("projectId", query.projectId);
      if (query.runId) params.set("runId", query.runId);
      if (query.layer) params.set("layer", query.layer);
      if (query.currentBuildSha) params.set("currentBuildSha", query.currentBuildSha);
      if (query.currentDeclarationVersion) {
        params.set("currentDeclarationVersion", query.currentDeclarationVersion);
      }
      const qs = params.size ? `?${params.toString()}` : "";
      return opts?.signal
        ? http.get(`/qa-evidence${qs}`, QaEvidenceListResponse.parse, { signal: opts.signal })
        : http.get(`/qa-evidence${qs}`, QaEvidenceListResponse.parse);
    },
    getRequest: (requestId) => http.get(`/qa/requests/${enc(requestId)}`, QaRequest.parse),
    createRequest: (body) => http.post("/qa/requests", body, QaRequest.parse),
    approveRequest: (requestId, body) =>
      http.post(`/qa/requests/${enc(requestId)}/approve`, body, QaRequest.parse),
    cancelAttempt: (requestId, platform, attempt) =>
      http.post(
        `/qa/requests/${enc(requestId)}/jobs/${enc(platform)}/${attempt}/cancel`,
        {},
        QaAttempt.parse,
      ),
    rerunPlatform: (requestId, platform) =>
      http.post(`/qa/requests/${enc(requestId)}/jobs/${enc(platform)}/rerun`, {}, QaAttempt.parse),
    artifactUrl: (requestId, platform, attempt, artifactId) =>
      `${origin}/api${artifactApiPath(requestId, platform, attempt, artifactId)}`,
    async fetchArtifact(requestId, platform, attempt, artifactId) {
      const res = await http.raw("GET", artifactApiPath(requestId, platform, attempt, artifactId));
      const contentType = res.headers.get("content-type") ?? "application/octet-stream";
      const sha256 = res.headers.get("x-content-sha256");
      const blob = await res.blob();
      const text = isTextualContentType(contentType) ? await blob.text() : null;
      return { contentType, sha256, blob, text };
    },
    mobile: httpMobileQaApi(http),
  };
}

export function mockQaApi(): QaApi {
  const requests = new Map<string, QaRequest>();
  return {
    listNodes: async () => ({ nodes: [], anyOnline: false }),
    listBrowserSessions: async () => ({ browserAvailable: false, browserPath: null, sessions: [] }),
    createBrowserSession: async (body = {}) => ({
      session: {
        sessionId: "mock-browser-1",
        url: body.url ?? "about:blank",
        title: "Mock",
        preset: body.preset ?? "desktop",
        width: 1280,
        height: 800,
        isMobile: false,
        consoleErrorCount: 0,
        networkErrorCount: 0,
        frameSeq: 1,
      },
    }),
    closeBrowserSession: async (sessionId) => ({ closed: true, sessionId }),
    listMobileDevices: async () => ({ devices: [] }),
    listRequests: async (query = {}) => {
      const list = Array.from(requests.values()).filter((req) => {
        if (query.projectId && req.projectId !== query.projectId) return false;
        if (query.afRun && req.afRun !== query.afRun) return false;
        return true;
      });
      return { requests: structuredClone(list) };
    },
    listEvidence: async () => ({
      schema: QA_EVIDENCE_SCHEMA_VERSION,
      generatedAt: new Date().toISOString(),
      records: [],
      countsByLayer: {
        release_build: 0,
        android_qa_observation: 0,
        static_preflight: 0,
        manual_verification: 0,
        store_decision: 0,
      },
    }),
    getRequest: async (requestId) => {
      const found = requests.get(requestId);
      if (!found) throw new Error(`QA request not found: ${requestId}`);
      return structuredClone(found);
    },
    createRequest: async (body) => {
      const existing = requests.get(body.requestId);
      if (existing) return structuredClone(existing);
      const created: QaRequest = {
        requestId: body.requestId,
        projectId: body.projectId,
        afRun: body.afRun,
        cardKey: `run:${body.afRun}`,
        afRequestId: null,
        commitSha: "0".repeat(40),
        suiteId: body.suiteId,
        suiteVersion: "v1",
        requiredPlatforms: [...body.requiredPlatforms],
        payloadSha256: "0".repeat(64),
        state: "draft",
        approvedBy: null,
        approvedAt: null,
        attempts: [],
        isAfRunDone: false,
      };
      requests.set(created.requestId, created);
      return structuredClone(created);
    },
    approveRequest: async (requestId) => {
      const found = requests.get(requestId);
      if (!found) throw new Error(`QA request not found: ${requestId}`);
      const next: QaRequest = {
        ...found,
        state: "approved",
        approvedBy: "local-human",
        approvedAt: new Date().toISOString(),
        attempts:
          found.attempts.length > 0
            ? found.attempts
            : found.requiredPlatforms.map((platform) => ({
                requestId: found.requestId,
                platform,
                attempt: 1,
                state: "queued" as const,
                cause: "initial" as const,
                cancelRequestedAt: null,
                result: null,
                artifacts: [],
                isAfRunDone: false as const,
              })),
      };
      requests.set(requestId, next);
      return structuredClone(next);
    },
    cancelAttempt: async (requestId, platform, attempt) => {
      const found = requests.get(requestId);
      if (!found) throw new Error(`QA request not found: ${requestId}`);
      let updatedAttempt: QaAttempt | undefined;
      const next: QaRequest = {
        ...found,
        attempts: found.attempts.map((item) => {
          if (item.platform !== platform || item.attempt !== attempt) return item;
          updatedAttempt = {
            ...item,
            state: item.state === "queued" || item.state === "leased" ? "cancelled" : item.state,
            cancelRequestedAt: item.cancelRequestedAt ?? new Date().toISOString(),
          };
          return updatedAttempt;
        }),
      };
      if (!updatedAttempt) throw new Error(`QA attempt not found: ${platform}#${attempt}`);
      requests.set(requestId, next);
      return structuredClone(updatedAttempt);
    },
    rerunPlatform: async (requestId, platform) => {
      const found = requests.get(requestId);
      if (!found) throw new Error(`QA request not found: ${requestId}`);
      const maxAttempt = found.attempts
        .filter((item) => item.platform === platform)
        .reduce((acc, item) => Math.max(acc, item.attempt), 0);
      const createdAttempt: QaAttempt = {
        requestId,
        platform,
        attempt: maxAttempt + 1,
        state: "queued",
        cause: "human_rerun",
        cancelRequestedAt: null,
        result: null,
        artifacts: [],
        isAfRunDone: false,
      };
      const next: QaRequest = {
        ...found,
        attempts: [...found.attempts, createdAttempt],
      };
      requests.set(requestId, next);
      return structuredClone(createdAttempt);
    },
    artifactUrl: (requestId, platform, attempt, artifactId) =>
      `/api${artifactApiPath(requestId, platform, attempt, artifactId)}`,
    fetchArtifact: async (_requestId, _platform, _attempt, artifactId) => {
      const text = JSON.stringify({ artifactId, mock: true }, null, 2);
      return {
        contentType: "application/json; charset=utf-8",
        sha256: null,
        blob: new Blob([text], { type: "application/json" }),
        text,
      };
    },
    mobile: mockMobileQaApi(),
  };
}
