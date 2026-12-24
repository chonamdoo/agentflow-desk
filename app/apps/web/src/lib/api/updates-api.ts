import {
  CODEDEN_VERSION,
  HealthResponse,
  ReleaseNotes,
  ServerDeployment,
  type UpdateInstallRequest,
  UpdateStatus,
} from "@codeden/contracts";
import type { Fetcher } from "./http";

/** One-click self-update (§16): install, restart, roll back, release notes. */
export interface UpdatesApi {
  readonly http?: Fetcher;
  notes(version: string): Promise<ReleaseNotes>;
  /** The version answering `/api/health`, or null while the server is down (restarting). */
  serverVersion(): Promise<string | null>;
}

function parseUpdateStatus(value: unknown): UpdateStatus {
  return UpdateStatus.parse(value);
}

function mockUpdatesUnavailable(): Promise<UpdateStatus> {
  return Promise.reject(
    new Error("You're running AgentFlow from source: pull and rebuild to update."),
  );
}

export function installSelfUpdate(
  api: UpdatesApi,
  req: UpdateInstallRequest = {},
): Promise<UpdateStatus> {
  if (!api.http) return mockUpdatesUnavailable();
  return api.http.post("/updates/install", req, parseUpdateStatus);
}

export function restartSelfUpdate(api: UpdatesApi): Promise<UpdateStatus> {
  if (!api.http) return mockUpdatesUnavailable();
  return api.http.post("/updates/restart", {}, parseUpdateStatus);
}

export function rollbackSelfUpdate(api: UpdatesApi): Promise<UpdateStatus> {
  if (!api.http) return mockUpdatesUnavailable();
  return api.http.post("/updates/rollback", {}, parseUpdateStatus);
}

export function fetchServerDeployment(api: UpdatesApi): Promise<ServerDeployment> {
  if (!api.http) return Promise.reject(new Error("server deployment needs a Desk server"));
  return api.http.get("/updates/deployment", (value) => ServerDeployment.parse(value));
}

export function httpUpdatesApi(http: Fetcher, origin: string): UpdatesApi {
  return {
    http,
    notes: (version) =>
      http.get(`/updates/notes?version=${encodeURIComponent(version)}`, (v) =>
        ReleaseNotes.parse(v),
      ),
    async serverVersion() {
      try {
        const res = await fetch(`${origin}/api/health`, { cache: "no-store" });
        const health = HealthResponse.safeParse(await res.json());
        return health.success ? health.data.version : null;
      } catch {
        return null;
      }
    },
  };
}

/** The mock client is always up to date and running from source. */
export function mockUpdatesApi(): UpdatesApi {
  return {
    notes: async (version) => ({
      version,
      body: `### What's new in ${version}\n\n- Mock release notes.`,
      url: `https://github.com/chonamdoo/agentflow-desk/releases/tag/v${version}`,
    }),
    serverVersion: async () => CODEDEN_VERSION,
  };
}
