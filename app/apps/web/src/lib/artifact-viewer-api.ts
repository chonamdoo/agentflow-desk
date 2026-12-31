import type { Artifact, HtmlResultPreview } from "@codeden/contracts";
import { useCallback, useMemo, useSyncExternalStore } from "react";
import {
  fetchArtifactHtmlPreview,
  isAttributedHtmlTurnArtifact,
} from "@/components/thread/session-html-artifacts";
import { isExecutableFile } from "@/lib/executable-file";
import {
  type FileMetaResponse,
  type FileViewerLoadStatus,
  MAX_EXECUTABLE_TEXT_BYTES,
  type ViewerKind,
} from "@/lib/file-viewer-api";
import { isNotebookPath, sanitizeSafeSvgMarkup } from "@/lib/file-viewer-parsers";
import { botFetch } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";

const MAX_ARTIFACT_TEXT_BYTES = 2 * 1024 * 1024;
const MAX_SVG_ARTIFACT_BYTES = 1024 * 1024;
const MAX_RASTER_ARTIFACT_BYTES = 20 * 1024 * 1024;
const RASTER_MIMES = new Set(["image/png", "image/jpeg", "image/webp", "image/gif"]);
const TEXT_EXT_RE =
  /\.(txt|log|csv|tsv|md|markdown|mdx|json|jsonl|ipynb|xml|ya?ml|toml|ini|css|js|ts|tsx|jsx|py|rs|go|java|kt|swift|sql)$/i;

function normalizeMime(raw: string): string {
  return (raw.split(";")[0] ?? "").trim().toLowerCase();
}

function decodeStrictUtf8(bytes: Uint8Array): string | null {
  if (bytes.includes(0)) return null;
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return null;
  }
}

function classifyArtifactKind(artifact: Artifact): {
  readonly kind: ViewerKind;
  readonly mimeType: string;
  readonly maxBytes: number;
} {
  const mime = normalizeMime(artifact.mediaType);
  const name = artifact.name.trim().toLowerCase();
  if (isExecutableFile(artifact.name, artifact.isExecutable)) {
    return {
      kind: "executable",
      mimeType: "application/octet-stream",
      maxBytes: MAX_EXECUTABLE_TEXT_BYTES,
    };
  }
  if (mime === "text/html" || name.endsWith(".html") || name.endsWith(".htm")) {
    return { kind: "html", mimeType: "text/html", maxBytes: MAX_ARTIFACT_TEXT_BYTES };
  }
  if (mime === "image/svg+xml" || name.endsWith(".svg")) {
    return { kind: "svg", mimeType: "image/svg+xml", maxBytes: MAX_SVG_ARTIFACT_BYTES };
  }
  if (RASTER_MIMES.has(mime)) {
    return { kind: "image", mimeType: mime, maxBytes: MAX_RASTER_ARTIFACT_BYTES };
  }
  if (isNotebookPath(name) || mime === "application/x-ipynb+json") {
    return {
      kind: "code",
      mimeType: "application/x-ipynb+json",
      maxBytes: MAX_ARTIFACT_TEXT_BYTES,
    };
  }
  if (mime === "text/tab-separated-values" || name.endsWith(".tsv")) {
    return {
      kind: "csv",
      mimeType: "text/tab-separated-values",
      maxBytes: MAX_ARTIFACT_TEXT_BYTES,
    };
  }
  if (mime === "text/csv" || name.endsWith(".csv")) {
    return { kind: "csv", mimeType: "text/csv", maxBytes: MAX_ARTIFACT_TEXT_BYTES };
  }
  if (mime === "text/markdown" || /\.(md|markdown|mdx)$/.test(name)) {
    return { kind: "markdown", mimeType: "text/markdown", maxBytes: MAX_ARTIFACT_TEXT_BYTES };
  }
  if (mime === "application/json" || name.endsWith(".json") || name.endsWith(".jsonl")) {
    return { kind: "json", mimeType: "application/json", maxBytes: MAX_ARTIFACT_TEXT_BYTES };
  }
  if (mime.startsWith("text/") || TEXT_EXT_RE.test(name)) {
    return { kind: "code", mimeType: mime || "text/plain", maxBytes: MAX_ARTIFACT_TEXT_BYTES };
  }
  return { kind: "binary", mimeType: mime || "application/octet-stream", maxBytes: 0 };
}

function buildArtifactMeta(
  artifact: Artifact,
  kind: ViewerKind,
  mimeType: string,
  maxBytes: number,
): FileMetaResponse {
  return {
    exists: true,
    path: artifact.id,
    name: artifact.name,
    sizeBytes: artifact.sizeBytes,
    etag: artifact.sha256 ?? artifact.id,
    viewerKind: kind,
    mimeType,
    isExecutable: isExecutableFile(artifact.name, artifact.isExecutable),
    previewable: kind !== "binary" && kind !== "executable" && artifact.sizeBytes <= maxBytes,
    maxPreviewBytes: maxBytes,
  };
}

function createObjectUrlSafe(blob: Blob): string | null {
  if (typeof URL === "undefined" || typeof URL.createObjectURL !== "function") return null;
  return URL.createObjectURL(blob);
}

function revokeObjectUrlSafe(url: string | null): void {
  if (!url) return;
  if (typeof URL === "undefined" || typeof URL.revokeObjectURL !== "function") return;
  URL.revokeObjectURL(url);
}

function isAbortError(err: unknown): boolean {
  return (
    (err instanceof DOMException && err.name === "AbortError") ||
    (err instanceof Error && err.name === "AbortError")
  );
}

export interface ArtifactViewerData {
  readonly meta: FileMetaResponse;
  readonly textContent: string | null;
  readonly previewMarkup: string | null;
  readonly htmlPreview?: HtmlResultPreview | null;
  readonly objectUrl: string | null;
  readonly verifiedMime: string;
}

export interface ArtifactViewerState {
  readonly status: FileViewerLoadStatus;
  readonly data: ArtifactViewerData | null;
  readonly errorMessage: string | null;
  readonly reload: () => void;
  readonly allowExecutableRead: () => void;
  readonly downloadCurrent: () => Promise<void>;
}

interface ArtifactSnapshot {
  readonly status: FileViewerLoadStatus;
  readonly sessionId: string;
  readonly artifactId: string | null;
  readonly data: ArtifactViewerData | null;
  readonly errorMessage: string | null;
}

let globalArtifactGeneration = 0;

function createArtifactViewerSession({
  sessionId,
  artifact,
  origin,
}: {
  readonly sessionId: string;
  readonly artifact: Artifact | null;
  readonly origin: string;
}) {
  const attributed = Boolean(artifact && artifact.sessionId === sessionId);
  const target = attributed ? artifact : null;
  let generation = ++globalArtifactGeneration;
  let snapshot: ArtifactSnapshot = {
    status: target ? "loading" : "idle",
    sessionId,
    artifactId: target?.id ?? null,
    data: null,
    errorMessage: null,
  };
  let activeUrl: string | null = null;
  let activeDownloadUrl: string | null = null;
  let activeController: AbortController | null = null;
  let downloadController: AbortController | null = null;
  let execApprovedId: string | null = null;
  const listeners = new Set<() => void>();

  const emit = (next: ArtifactSnapshot) => {
    snapshot = next;
    for (const listener of listeners) listener();
  };

  const releaseActiveUrl = () => {
    if (activeUrl) {
      revokeObjectUrlSafe(activeUrl);
      activeUrl = null;
    }
  };

  const releaseDownloadUrl = () => {
    if (activeDownloadUrl) {
      revokeObjectUrlSafe(activeDownloadUrl);
      activeDownloadUrl = null;
    }
  };

  const abortAll = () => {
    activeController?.abort();
    activeController = null;
    downloadController?.abort();
    downloadController = null;
  };

  const revokeUnauthorized = () => {
    execApprovedId = null;
    generation = ++globalArtifactGeneration;
    abortAll();
    releaseActiveUrl();
    releaseDownloadUrl();
    emit({
      status: "forbidden",
      sessionId,
      artifactId: null,
      data: null,
      errorMessage: null,
    });
  };

  const start = (fromSubscribe: boolean) => {
    activeController?.abort();
    activeController = null;
    releaseActiveUrl();

    if (!target) {
      if (!fromSubscribe && snapshot.status !== "idle") {
        emit({ status: "idle", sessionId, artifactId: null, data: null, errorMessage: null });
      }
      return;
    }

    if (useConnectionStore.getState().auth === "unauthorized") {
      revokeUnauthorized();
      return;
    }

    const runGen = fromSubscribe ? generation : ++globalArtifactGeneration;
    generation = runGen;
    const controller = new AbortController();
    activeController = controller;

    const isCurrent = () => !controller.signal.aborted && generation === runGen;

    const classified = classifyArtifactKind(target);
    const meta = buildArtifactMeta(
      target,
      classified.kind,
      classified.mimeType,
      classified.maxBytes,
    );

    if (meta.isExecutable && execApprovedId !== target.id) {
      emit({
        status: "executable_gate",
        sessionId,
        artifactId: target.id,
        data: {
          meta,
          textContent: null,
          previewMarkup: null,
          objectUrl: null,
          verifiedMime: meta.mimeType,
        },
        errorMessage: null,
      });
      return;
    }

    if (classified.kind === "binary") {
      emit({
        status: "ready",
        sessionId,
        artifactId: target.id,
        data: {
          meta,
          textContent: null,
          previewMarkup: null,
          objectUrl: null,
          verifiedMime: meta.mimeType,
        },
        errorMessage: null,
      });
      return;
    }

    if (target.sizeBytes > classified.maxBytes) {
      emit({
        status: "too_large",
        sessionId,
        artifactId: target.id,
        data: {
          meta,
          textContent: null,
          previewMarkup: null,
          objectUrl: null,
          verifiedMime: meta.mimeType,
        },
        errorMessage: null,
      });
      return;
    }

    if (!fromSubscribe) {
      emit({
        status: "loading",
        sessionId,
        artifactId: target.id,
        data: null,
        errorMessage: null,
      });
    }

    void (async () => {
      try {
        if (classified.kind === "html") {
          if (!isAttributedHtmlTurnArtifact(target, sessionId) || !target.itemId) {
            if (!isCurrent()) return;
            emit({
              status: "unsupported",
              sessionId,
              artifactId: target.id,
              data: {
                meta,
                textContent: null,
                previewMarkup: null,
                objectUrl: null,
                verifiedMime: meta.mimeType,
              },
              errorMessage: null,
            });
            return;
          }
          const preview = await fetchArtifactHtmlPreview(
            target.id,
            sessionId,
            target.itemId,
            origin,
            controller.signal,
          );
          if (!isCurrent()) return;
          emit({
            status: "ready",
            sessionId,
            artifactId: target.id,
            data: {
              meta,
              textContent: preview.rawSource,
              previewMarkup: null,
              htmlPreview: preview.htmlPreview,
              objectUrl: null,
              verifiedMime: "text/html",
            },
            errorMessage: null,
          });
          return;
        }

        const res = await botFetch(`${origin}/api/artifacts/${encodeURIComponent(target.id)}`, {
          credentials: "include",
          cache: "no-store",
          signal: controller.signal,
        });
        if (!isCurrent()) return;

        if (res.status === 401) {
          useConnectionStore.getState().setAuth("unauthorized");
          revokeUnauthorized();
          return;
        }
        if (res.status === 403) {
          revokeUnauthorized();
          return;
        }
        if (res.status === 404) {
          emit({
            status: "not_found",
            sessionId,
            artifactId: target.id,
            data: null,
            errorMessage: null,
          });
          return;
        }
        if (res.status === 413) {
          emit({
            status: "too_large",
            sessionId,
            artifactId: target.id,
            data: {
              meta,
              textContent: null,
              previewMarkup: null,
              objectUrl: null,
              verifiedMime: meta.mimeType,
            },
            errorMessage: null,
          });
          return;
        }
        if (!res.ok) {
          emit({
            status: "error",
            sessionId,
            artifactId: target.id,
            data: null,
            errorMessage: `HTTP ${res.status}`,
          });
          return;
        }

        const responseMime = normalizeMime(res.headers.get("content-type") ?? "");

        if (classified.kind === "image") {
          if (!RASTER_MIMES.has(responseMime)) {
            emit({
              status: "unsupported",
              sessionId,
              artifactId: target.id,
              data: {
                meta,
                textContent: null,
                previewMarkup: null,
                objectUrl: null,
                verifiedMime: responseMime || meta.mimeType,
              },
              errorMessage: null,
            });
            return;
          }
          const blob = await res.blob();
          if (!isCurrent()) return;
          if (blob.size > classified.maxBytes) {
            emit({
              status: "too_large",
              sessionId,
              artifactId: target.id,
              data: {
                meta,
                textContent: null,
                previewMarkup: null,
                objectUrl: null,
                verifiedMime: responseMime,
              },
              errorMessage: null,
            });
            return;
          }
          const url = createObjectUrlSafe(blob);
          if (!isCurrent()) {
            revokeObjectUrlSafe(url);
            return;
          }
          releaseActiveUrl();
          activeUrl = url;
          emit({
            status: "ready",
            sessionId,
            artifactId: target.id,
            data: {
              meta,
              textContent: null,
              previewMarkup: null,
              objectUrl: url,
              verifiedMime: responseMime,
            },
            errorMessage: null,
          });
          return;
        }

        const buffer = await res.arrayBuffer();
        if (!isCurrent()) return;
        if (buffer.byteLength > classified.maxBytes) {
          emit({
            status: "too_large",
            sessionId,
            artifactId: target.id,
            data: {
              meta,
              textContent: null,
              previewMarkup: null,
              objectUrl: null,
              verifiedMime: meta.mimeType,
            },
            errorMessage: null,
          });
          return;
        }

        const text = decodeStrictUtf8(new Uint8Array(buffer));
        if (text === null) {
          emit({
            status: meta.isExecutable ? "ready" : "unsupported",
            sessionId,
            artifactId: target.id,
            data: {
              meta,
              textContent: null,
              previewMarkup: null,
              objectUrl: null,
              verifiedMime: responseMime || meta.mimeType,
            },
            errorMessage: null,
          });
          return;
        }

        if (classified.kind === "svg") {
          const clean = sanitizeSafeSvgMarkup(text);
          if (!clean.ok && clean.reason === "too_large") {
            emit({
              status: "too_large",
              sessionId,
              artifactId: target.id,
              data: {
                meta,
                textContent: null,
                previewMarkup: null,
                objectUrl: null,
                verifiedMime: meta.mimeType,
              },
              errorMessage: null,
            });
            return;
          }
          emit({
            status: "ready",
            sessionId,
            artifactId: target.id,
            data: {
              meta,
              textContent: text,
              previewMarkup: clean.ok ? clean.svg : "",
              objectUrl: null,
              verifiedMime: "image/svg+xml",
            },
            errorMessage: null,
          });
          return;
        }

        emit({
          status: "ready",
          sessionId,
          artifactId: target.id,
          data: {
            meta,
            textContent: text,
            previewMarkup: null,
            objectUrl: null,
            verifiedMime: meta.mimeType,
          },
          errorMessage: null,
        });
      } catch (err) {
        if (controller.signal.aborted || isAbortError(err) || !isCurrent()) return;
        const status =
          err instanceof Error && "status" in err && typeof err.status === "number"
            ? err.status
            : null;
        if (status === 401 || status === 403) {
          revokeUnauthorized();
          return;
        }
        if (status === 413) {
          emit({
            status: "too_large",
            sessionId,
            artifactId: target.id,
            data: {
              meta,
              textContent: null,
              previewMarkup: null,
              objectUrl: null,
              verifiedMime: meta.mimeType,
            },
            errorMessage: null,
          });
          return;
        }
        if (status === 404) {
          emit({
            status: "not_found",
            sessionId,
            artifactId: target.id,
            data: null,
            errorMessage: null,
          });
          return;
        }
        emit({
          status: "error",
          sessionId,
          artifactId: target.id,
          data: null,
          errorMessage: err instanceof Error ? err.message : null,
        });
      }
    })();
  };

  const allowExecutableRead = () => {
    if (!target || snapshot.status !== "executable_gate") return;
    execApprovedId = target.id;
    start(false);
  };

  const downloadCurrent = async () => {
    if (!target) return;
    if (isExecutableFile(target.name, target.isExecutable) && execApprovedId !== target.id) {
      return;
    }
    downloadController?.abort();
    releaseDownloadUrl();
    const controller = new AbortController();
    downloadController = controller;
    const dlGen = generation;
    try {
      const res = await botFetch(`${origin}/api/artifacts/${encodeURIComponent(target.id)}`, {
        credentials: "include",
        cache: "no-store",
        signal: controller.signal,
      });
      if (controller.signal.aborted || generation !== dlGen) return;
      if (res.status === 401) {
        useConnectionStore.getState().setAuth("unauthorized");
        revokeUnauthorized();
        return;
      }
      if (res.status === 403) {
        revokeUnauthorized();
        return;
      }
      if (!res.ok) return;
      const rawBlob = await res.blob();
      if (controller.signal.aborted || generation !== dlGen) return;
      const safeBlob = new Blob([rawBlob], { type: "application/octet-stream" });
      const url = createObjectUrlSafe(safeBlob);
      if (!url) return;
      releaseDownloadUrl();
      activeDownloadUrl = url;
      const anchor = document.createElement("a");
      anchor.href = url;
      anchor.download = target.name;
      anchor.rel = "noopener noreferrer";
      document.body.appendChild(anchor);
      anchor.click();
      anchor.remove();
    } catch {
      return;
    } finally {
      if (downloadController === controller) downloadController = null;
      releaseDownloadUrl();
    }
  };

  const reload = () => {
    if (useConnectionStore.getState().auth === "unauthorized") {
      revokeUnauthorized();
      return;
    }
    start(false);
  };

  let unsubConnection: (() => void) | null = null;

  return {
    getSnapshot: () => snapshot,
    allowExecutableRead,
    downloadCurrent,
    reload,
    revokeUnauthorized,
    subscribe: (listener: () => void) => {
      const wasEmpty = listeners.size === 0;
      listeners.add(listener);
      if (wasEmpty) {
        unsubConnection = useConnectionStore.subscribe((state) => {
          if (state.auth === "unauthorized") {
            revokeUnauthorized();
          }
        });
        if (useConnectionStore.getState().auth === "unauthorized") {
          revokeUnauthorized();
        } else {
          start(true);
        }
      }
      return () => {
        listeners.delete(listener);
        if (listeners.size === 0) {
          unsubConnection?.();
          unsubConnection = null;
          execApprovedId = null;
          abortAll();
          releaseActiveUrl();
          releaseDownloadUrl();
        }
      };
    },
  };
}

export function useArtifactViewerState({
  sessionId,
  artifact,
  origin,
}: {
  readonly sessionId: string;
  readonly artifact: Artifact | null;
  readonly origin: string;
}): ArtifactViewerState {
  const unauthorized = useConnectionStore((s) => s.auth === "unauthorized");

  const session = useMemo(
    () =>
      createArtifactViewerSession({
        sessionId,
        artifact: unauthorized ? null : artifact,
        origin,
      }),
    [sessionId, artifact, origin, unauthorized],
  );

  const snapshot = useSyncExternalStore(
    session.subscribe,
    session.getSnapshot,
    session.getSnapshot,
  );

  const reload = useCallback(() => {
    session.reload();
  }, [session]);

  const allowExecutableRead = useCallback(() => {
    session.allowExecutableRead();
  }, [session]);

  const downloadCurrent = useCallback(async () => {
    await session.downloadCurrent();
  }, [session]);

  const matchesActive =
    snapshot.sessionId === sessionId && snapshot.artifactId === (artifact?.id ?? null);
  const effectiveStatus: FileViewerLoadStatus =
    unauthorized || snapshot.status === "forbidden"
      ? "forbidden"
      : matchesActive
        ? snapshot.status
        : artifact
          ? "loading"
          : "idle";

  return {
    status: effectiveStatus,
    data: effectiveStatus === "forbidden" ? null : matchesActive ? snapshot.data : null,
    errorMessage: effectiveStatus === "forbidden" ? null : snapshot.errorMessage,
    reload,
    allowExecutableRead,
    downloadCurrent,
  };
}
