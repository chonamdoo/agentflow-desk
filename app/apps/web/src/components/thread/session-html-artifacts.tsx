import {
  type Artifact,
  type ArtifactHtmlPreview,
  ArtifactHtmlPreviewSchema,
} from "@codeden/contracts";
import { QueryClient, QueryClientContext, useQuery } from "@tanstack/react-query";
import { useContext, useMemo, useState } from "react";
import { HtmlResultCard } from "@/components/bots/p45-pages/HtmlResultCard";
import { listSessionArtifacts, sessionArtifactsKey } from "@/components/workbench/overview-api";
import { useApiOrigin, useOptionalClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { botFetch } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";

const TURN_RESULT_ID_RE = /^tres-[a-f0-9]{64}$/;
const SHA256_HEX_RE = /^[a-f0-9]{64}$/;
const EMPTY_HTML_ARTIFACTS: ReadonlyMap<string, readonly Artifact[]> = new Map();

function normalizeMimeType(raw: string): string {
  return (raw.split(";")[0] ?? "").trim().toLowerCase();
}

export function isAttributedHtmlTurnArtifact(
  artifact: Artifact,
  sessionId: string,
  threadId?: string,
): boolean {
  if (!sessionId || !TURN_RESULT_ID_RE.test(artifact.id)) return false;
  if (artifact.kind !== "file") return false;
  if (artifact.sessionId !== sessionId) return false;
  if (!artifact.threadId?.trim()) return false;
  if (threadId && artifact.threadId !== threadId) return false;
  if (!artifact.itemId?.trim()) return false;
  if (normalizeMimeType(artifact.mediaType) !== "text/html") return false;
  if (!artifact.sha256 || !SHA256_HEX_RE.test(artifact.sha256)) return false;
  return true;
}

export function groupHtmlArtifactsByItem(
  artifacts: readonly Artifact[],
  sessionId: string,
  threadId?: string,
): ReadonlyMap<string, readonly Artifact[]> {
  if (!sessionId || artifacts.length === 0) return EMPTY_HTML_ARTIFACTS;
  const grouped = new Map<string, Artifact[]>();
  for (const artifact of artifacts) {
    if (!isAttributedHtmlTurnArtifact(artifact, sessionId, threadId)) continue;
    const itemId = artifact.itemId;
    if (!itemId) continue;
    const list = grouped.get(itemId);
    if (list) {
      list.push(artifact);
    } else {
      grouped.set(itemId, [artifact]);
    }
  }
  return grouped.size === 0 ? EMPTY_HTML_ARTIFACTS : grouped;
}

class ArtifactHtmlPreviewError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
    this.name = "ArtifactHtmlPreviewError";
  }
}

export async function fetchArtifactHtmlPreview(
  artifactId: string,
  sessionId: string,
  itemId: string,
  origin: string,
  signal?: AbortSignal,
): Promise<ArtifactHtmlPreview> {
  const params = new URLSearchParams({
    view: "html-preview",
    sessionId,
    itemId,
  });
  const res = await botFetch(
    `${origin}/api/artifacts/${encodeURIComponent(artifactId)}?${params.toString()}`,
    {
      credentials: "include",
      signal,
      cache: "no-store",
    },
  );
  if (res.status === 401) {
    if (!signal?.aborted) {
      useConnectionStore.getState().setAuth("unauthorized");
    }
    throw new ArtifactHtmlPreviewError(401, "unauthorized");
  }
  if (!res.ok) {
    throw new ArtifactHtmlPreviewError(res.status, `html_preview_http_${res.status}`);
  }
  const raw: unknown = await res.json().catch(() => null);
  const parsed = ArtifactHtmlPreviewSchema.safeParse(raw);
  if (!parsed.success) {
    throw new Error("invalid_html_preview_payload");
  }
  if (
    parsed.data.artifactId !== artifactId ||
    parsed.data.sessionId !== sessionId ||
    parsed.data.itemId !== itemId
  ) {
    throw new Error("html_preview_identity_mismatch");
  }
  return parsed.data;
}

function useActiveQueryClient(): QueryClient {
  const contextClient = useContext(QueryClientContext);
  const [fallbackClient] = useState(
    () => new QueryClient({ defaultOptions: { queries: { retry: false } } }),
  );
  return contextClient ?? fallbackClient;
}

function useHtmlPreviewScope(origin: string) {
  const auth = useConnectionStore((s) => s.auth);
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const checkingDrafts = useConnectionStore((s) => s.checkingDrafts);
  const draftScope = useConnectionStore((s) => s.draftScope);
  const storeAccountScope = useConnectionStore((s) => s.accountScope);

  const liveAccountScope = draftScope?.accountScope ?? storeAccountScope;
  const liveDeviceId = draftScope?.deviceId ?? null;
  const liveHostEnvironmentId = draftScope?.hostEnvironmentId ?? null;

  const [scopeState, setScopeState] = useState(() => ({
    wasUnauthorized: auth === "unauthorized",
    epoch: 0,
    confirmedOrigin: origin,
    confirmedHostInstanceId: hostInstanceId,
    confirmedAccountScope: liveAccountScope,
    confirmedDeviceId: liveDeviceId,
    confirmedHostEnvironmentId: liveHostEnvironmentId,
  }));

  const holdConfirmedScope =
    auth === "ok" &&
    checkingDrafts &&
    scopeState.confirmedOrigin === origin &&
    scopeState.confirmedHostInstanceId === hostInstanceId;

  const effectiveAccountScope = holdConfirmedScope
    ? scopeState.confirmedAccountScope
    : liveAccountScope;
  const effectiveDeviceId = holdConfirmedScope ? scopeState.confirmedDeviceId : liveDeviceId;
  const effectiveHostEnvironmentId = holdConfirmedScope
    ? scopeState.confirmedHostEnvironmentId
    : liveHostEnvironmentId;

  if (auth === "unauthorized" && !scopeState.wasUnauthorized) {
    setScopeState({
      wasUnauthorized: true,
      epoch: scopeState.epoch + 1,
      confirmedOrigin: origin,
      confirmedHostInstanceId: hostInstanceId,
      confirmedAccountScope: liveAccountScope,
      confirmedDeviceId: liveDeviceId,
      confirmedHostEnvironmentId: liveHostEnvironmentId,
    });
  } else if (auth !== "unauthorized") {
    const needsUpdate =
      scopeState.wasUnauthorized ||
      (!holdConfirmedScope &&
        (scopeState.confirmedOrigin !== origin ||
          scopeState.confirmedHostInstanceId !== hostInstanceId ||
          scopeState.confirmedAccountScope !== liveAccountScope ||
          scopeState.confirmedDeviceId !== liveDeviceId ||
          scopeState.confirmedHostEnvironmentId !== liveHostEnvironmentId));
    if (needsUpdate) {
      setScopeState({
        wasUnauthorized: false,
        epoch: scopeState.epoch,
        confirmedOrigin: origin,
        confirmedHostInstanceId: hostInstanceId,
        confirmedAccountScope: liveAccountScope,
        confirmedDeviceId: liveDeviceId,
        confirmedHostEnvironmentId: liveHostEnvironmentId,
      });
    }
  }

  const hostScopeKey = useMemo(
    () =>
      JSON.stringify([
        origin,
        hostInstanceId,
        effectiveHostEnvironmentId,
        effectiveAccountScope,
        effectiveDeviceId,
        scopeState.epoch,
      ]),
    [
      origin,
      hostInstanceId,
      effectiveHostEnvironmentId,
      effectiveAccountScope,
      effectiveDeviceId,
      scopeState.epoch,
    ],
  );
  return { auth, hostScopeKey };
}

export function useSessionHtmlArtifacts(
  sessionId: string,
  threadId?: string,
): ReadonlyMap<string, readonly Artifact[]> {
  const client = useOptionalClient();
  const origin = useApiOrigin();
  const queryClient = useActiveQueryClient();
  const { auth, hostScopeKey } = useHtmlPreviewScope(origin);
  const enabled = Boolean(sessionId && client?.kind === "http" && auth !== "unauthorized");

  const query = useQuery(
    {
      queryKey: [...sessionArtifactsKey(sessionId), hostScopeKey] as const,
      queryFn: ({ signal }) => listSessionArtifacts(sessionId, origin, signal),
      enabled,
      staleTime: 10_000,
      gcTime: 0,
      retry: false,
    },
    queryClient,
  );

  return useMemo(() => {
    if (!enabled || query.isError || !query.data) {
      return EMPTY_HTML_ARTIFACTS;
    }
    return groupHtmlArtifactsByItem(query.data, sessionId, threadId);
  }, [enabled, query.data, query.isError, sessionId, threadId]);
}

function SessionArtifactHtmlCard({
  artifact,
  sessionId,
  itemId,
  origin,
  scopeKey,
}: {
  artifact: Artifact;
  sessionId: string;
  itemId: string;
  origin: string;
  scopeKey: string;
}) {
  const { lang } = useI18n();
  const ko = lang !== "en";
  const queryClient = useActiveQueryClient();
  const auth = useConnectionStore((s) => s.auth);
  const enabled = Boolean(auth !== "unauthorized" && sessionId && itemId && artifact.id);

  const query = useQuery(
    {
      queryKey: ["artifact-html-preview", scopeKey],
      enabled,
      queryFn: ({ signal }) =>
        fetchArtifactHtmlPreview(artifact.id, sessionId, itemId, origin, signal),
      networkMode: "always",
      staleTime: 0,
      gcTime: 0,
      refetchOnMount: "always",
      refetchInterval: false,
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
      retry: false,
    },
    queryClient,
  );

  if (!enabled) return null;
  if (query.isError) {
    const tooLarge = query.error instanceof ArtifactHtmlPreviewError && query.error.status === 413;
    return (
      <p
        data-testid="session-html-artifact-error"
        role="status"
        className="mt-(--s3u) max-w-[540px] rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] px-(--s3u) py-(--s2u) text-[length:var(--t-2xs)] text-[var(--fg3)]"
      >
        {tooLarge
          ? ko
            ? "파일이 커서 미리 볼 수 없어요. 결과 탭에서 원문을 받으세요."
            : "This HTML file is too large to preview. Download the original from the Results tab."
          : ko
            ? "HTML 결과를 불러오지 못했어요."
            : "Could not load the HTML result."}
      </p>
    );
  }
  const visible = query.isFetchedAfterMount ? (query.data ?? null) : null;
  if (!visible) {
    return (
      <p
        data-testid="session-html-artifact-loading"
        role="status"
        className="mt-(--s3u) text-[length:var(--t-2xs)] text-[var(--fg3)]"
      >
        {ko ? "HTML 결과를 확인하고 있어요…" : "Loading HTML result…"}
      </p>
    );
  }
  return (
    <div data-testid="session-html-artifact" className="mt-(--s3u)">
      <HtmlResultCard
        key={scopeKey}
        title={visible.title}
        rawSource={visible.rawSource}
        htmlPreview={visible.htmlPreview}
      />
    </div>
  );
}

export function SessionHtmlArtifactCards({
  sessionId,
  threadId,
  itemId,
  artifacts,
}: {
  sessionId: string;
  threadId?: string;
  itemId: string;
  artifacts: readonly Artifact[];
}) {
  const origin = useApiOrigin();
  const { auth, hostScopeKey } = useHtmlPreviewScope(origin);
  if (auth === "unauthorized" || !sessionId || !itemId || artifacts.length === 0) {
    return null;
  }
  const valid = artifacts.filter((artifact) =>
    isAttributedHtmlTurnArtifact(artifact, sessionId, threadId),
  );
  if (valid.length === 0) return null;
  return (
    <div data-testid="session-html-artifacts" className="space-y-(--s3u)">
      {valid.map((artifact) => {
        const scopeKey = JSON.stringify([
          hostScopeKey,
          sessionId,
          threadId ?? "",
          itemId,
          artifact.id,
        ]);
        return (
          <SessionArtifactHtmlCard
            key={scopeKey}
            artifact={artifact}
            sessionId={sessionId}
            itemId={itemId}
            origin={origin}
            scopeKey={scopeKey}
          />
        );
      })}
    </div>
  );
}
