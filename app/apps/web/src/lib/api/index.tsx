import { createContext, type ReactNode, useContext, useMemo } from "react";
import { createFileViewerClient, type FileViewerClient } from "@/lib/file-viewer-api";
import type { CodeDenClient } from "./client";
import { createHttpClient } from "./http-client";
import { createMockClient } from "./mock";
import { serverOrigin } from "./origin";

export type {
  AfCompositionsApi,
  ArchiveSessionResult,
  ArchiveWorktreeCleanupOutcome,
  BotRouteStepRecord,
  BotRouteStepSlot,
  CodeDenClient,
  InboxResolution,
  InstallOriginRecoveryCounts,
  InstallOriginRecoveryInspection,
  InstallOriginRecoveryReport,
  PolicyEvaluateInput,
  SaveAfCompositionBody,
  SendMode,
  SetBotRouteStepInput,
  SetBotRouteStepsBody,
  SwitchBotBindingBody,
  UpsertProviderBindingBody,
} from "./client";
export { ApiRequestError } from "./http";
export { serverOrigin } from "./origin";

/**
 * Mock mode only when `VITE_CODEDEN_MOCK=1` is set explicitly (UI work without a server).
 * Everything else, and every production build, talks to the real server.
 */
export const isMockMode: boolean = import.meta.env.VITE_CODEDEN_MOCK === "1" && import.meta.env.DEV;

export function createClient(): CodeDenClient {
  if (isMockMode) return createMockClient({ ambient: true });
  return createHttpClient(serverOrigin);
}

function originFromClient(client: CodeDenClient | null): string {
  if (!client || typeof client.artifactUrl !== "function") return serverOrigin;
  const probe = client.artifactUrl("probe");
  const match = /^(https?:\/\/[^/?#]+)/i.exec(probe);
  return match?.[1] ?? serverOrigin;
}

const ClientContext = createContext<CodeDenClient | null>(null);
const FileViewerClientContext = createContext<FileViewerClient | null>(null);

export function ClientProvider({
  client,
  fileViewerClient,
  children,
}: {
  client: CodeDenClient;
  fileViewerClient?: FileViewerClient;
  children: ReactNode;
}) {
  const viewerOrigin = originFromClient(client);
  const resolvedViewerClient = useMemo(
    () => fileViewerClient ?? createFileViewerClient({ origin: viewerOrigin }),
    [fileViewerClient, viewerOrigin],
  );
  return (
    <ClientContext.Provider value={client}>
      <FileViewerClientContext.Provider value={resolvedViewerClient}>
        {children}
      </FileViewerClientContext.Provider>
    </ClientContext.Provider>
  );
}

export function useOptionalClient(): CodeDenClient | null {
  return useContext(ClientContext);
}

/** The active API client. */
export function useClient(): CodeDenClient {
  const client = useContext(ClientContext);
  if (!client) throw new Error("useClient must be used inside <ClientProvider>");
  return client;
}

export function useFileViewerClient(): FileViewerClient {
  const client = useClient();
  const viewerClient = useContext(FileViewerClientContext);
  if (viewerClient) return viewerClient;
  return createFileViewerClient({ origin: originFromClient(client) });
}

export function useApiOrigin(): string {
  const client = useOptionalClient();
  return originFromClient(client);
}
