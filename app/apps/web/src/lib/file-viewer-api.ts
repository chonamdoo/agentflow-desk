import { useCallback, useMemo, useSyncExternalStore } from "react";
import { z } from "zod";
import { ApiRequestError } from "@/lib/api/http";
import { serverOrigin } from "@/lib/api/origin";
import { useConnectionStore } from "@/stores/connection";

const ViewerKindSchema = z.enum([
  "image",
  "svg",
  "markdown",
  "html",
  "code",
  "json",
  "csv",
  "pdf",
  "audio",
  "video",
  "binary",
  "executable",
]);

export type ViewerKind = z.infer<typeof ViewerKindSchema>;

const FileMetaResponseSchema = z.object({
  exists: z.boolean(),
  path: z.string(),
  name: z.string(),
  sizeBytes: z.number().int().nonnegative(),
  etag: z.string(),
  viewerKind: ViewerKindSchema,
  mimeType: z.string(),
  isExecutable: z.boolean(),
  previewable: z.boolean(),
  maxPreviewBytes: z.number().int().nonnegative(),
});

export type FileMetaResponse = z.infer<typeof FileMetaResponseSchema>;

const GalleryItemSchema = z.object({
  index: z.number().int().nonnegative(),
  path: z.string(),
  name: z.string(),
  sizeBytes: z.number().int().nonnegative(),
  etag: z.string(),
  viewerKind: ViewerKindSchema,
  mimeType: z.string(),
  isExecutable: z.boolean(),
  previewable: z.boolean(),
  maxPreviewBytes: z.number().int().nonnegative(),
});

export type GalleryItem = z.infer<typeof GalleryItemSchema>;

const GalleryResponseSchema = z.object({
  dir: z.string(),
  items: z.array(GalleryItemSchema),
  truncated: z.boolean(),
});

export type GalleryResponse = z.infer<typeof GalleryResponseSchema>;

export interface ViewerRequestToken {
  readonly viewerId: string;
  readonly generation: number;
  readonly path: string;
  readonly etag: string | null;
}

export function isStaleResponse(
  current: ViewerRequestToken,
  response: ViewerRequestToken,
): boolean {
  if (current.viewerId !== response.viewerId) return true;
  if (current.generation !== response.generation) return true;
  if (current.path !== response.path) return true;
  if (response.etag !== null && current.etag !== null && current.etag !== response.etag) {
    return true;
  }
  return false;
}

export const MAX_EXECUTABLE_TEXT_BYTES = 1024 * 1024;

function isUnsafeBlobMime(mime: string): boolean {
  const base = mime.split(";")[0]?.trim().toLowerCase() ?? "";
  return base === "text/html" || base === "image/svg+xml" || base === "application/xhtml+xml";
}

function hasBinaryBytes(bytes: Uint8Array): string | null {
  if (bytes.includes(0)) return null;
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return null;
  }
}

function isBlobBackedKind(kind: ViewerKind): boolean {
  return kind === "image" || kind === "audio" || kind === "video" || kind === "pdf";
}

export function buildFileViewerEndpoint(
  projectId: string,
  endpoint: "meta" | "raw" | "preview" | "gallery",
  queryValue: string,
): string {
  const pid = encodeURIComponent(projectId);
  if (endpoint === "gallery") {
    return queryValue
      ? `/api/projects/${pid}/files/gallery?dir=${encodeURIComponent(queryValue)}`
      : `/api/projects/${pid}/files/gallery`;
  }
  return `/api/projects/${pid}/files/${endpoint}?path=${encodeURIComponent(queryValue)}`;
}

async function parseErrorResponse(res: Response, endpoint: string): Promise<ApiRequestError> {
  const payload = (await res.json().catch(() => null)) as {
    error?: string | { code?: string; message?: string };
  } | null;
  const code =
    typeof payload?.error === "string"
      ? payload.error
      : typeof payload?.error?.code === "string"
        ? payload.error.code
        : res.status === 404
          ? "file_not_found"
          : res.status === 403
            ? "forbidden"
            : res.status === 409 || res.status === 412
              ? "preview_changed"
              : res.status === 413
                ? "preview_too_large"
                : "http_error";
  const message =
    typeof payload?.error === "object" && typeof payload.error?.message === "string"
      ? payload.error.message
      : `GET ${endpoint} failed (${res.status})`;
  return new ApiRequestError(res.status, code, message);
}

export interface FileViewerClientOptions {
  readonly origin?: string;
  readonly fetchImpl?: typeof fetch;
}

export function createFileViewerClient(opts: FileViewerClientOptions = {}) {
  const origin = opts.origin ?? serverOrigin;
  const doFetch = opts.fetchImpl ?? fetch;

  async function request(
    path: string,
    init: { signal?: AbortSignal; headers?: Record<string, string>; method?: "GET" | "HEAD" } = {},
  ): Promise<Response> {
    let res: Response;
    try {
      res = await doFetch(`${origin}${path}`, {
        method: init.method ?? "GET",
        credentials: "include",
        redirect: "error",
        cache: "no-store",
        headers: init.headers,
        signal: init.signal,
      });
    } catch (err) {
      if (init.signal?.aborted) throw err;
      throw new ApiRequestError(0, "network", "Network request failed");
    }
    if (!res.ok) {
      throw await parseErrorResponse(res, path);
    }
    return res;
  }

  return {
    async getMeta(
      projectId: string,
      filePath: string,
      signal?: AbortSignal,
    ): Promise<FileMetaResponse> {
      const endpoint = buildFileViewerEndpoint(projectId, "meta", filePath);
      const res = await request(endpoint, { signal, headers: { accept: "application/json" } });
      const json: unknown = await res.json();
      return FileMetaResponseSchema.parse(json);
    },

    async getGallery(projectId: string, dir = "", signal?: AbortSignal): Promise<GalleryResponse> {
      const endpoint = buildFileViewerEndpoint(projectId, "gallery", dir);
      const res = await request(endpoint, { signal, headers: { accept: "application/json" } });
      const json: unknown = await res.json();
      return GalleryResponseSchema.parse(json);
    },

    async getPreview(
      projectId: string,
      filePath: string,
      opts?: { signal?: AbortSignal; ifMatch?: string },
    ): Promise<{ body: string; contentType: string; etag: string | null }> {
      const endpoint = buildFileViewerEndpoint(projectId, "preview", filePath);
      const headers: Record<string, string> = {};
      if (opts?.ifMatch) headers["If-Match"] = opts.ifMatch;
      const res = await request(endpoint, { signal: opts?.signal, headers });
      const body = await res.text();
      return {
        body,
        contentType: res.headers.get("content-type") ?? "text/plain",
        etag: res.headers.get("etag"),
      };
    },

    async getRawBlob(
      projectId: string,
      filePath: string,
      opts?: { signal?: AbortSignal; ifMatch?: string },
    ): Promise<{ blob: Blob; contentType: string; etag: string | null }> {
      const endpoint = buildFileViewerEndpoint(projectId, "raw", filePath);
      const headers: Record<string, string> = {};
      if (opts?.ifMatch) headers["If-Match"] = opts.ifMatch;
      const res = await request(endpoint, { signal: opts?.signal, headers });
      const blob = await res.blob();
      return {
        blob,
        contentType: res.headers.get("content-type") ?? blob.type ?? "application/octet-stream",
        etag: res.headers.get("etag"),
      };
    },

    async getRawText(
      projectId: string,
      filePath: string,
      opts?: { signal?: AbortSignal; ifMatch?: string },
    ): Promise<{ text: string; contentType: string; etag: string | null }> {
      const endpoint = buildFileViewerEndpoint(projectId, "raw", filePath);
      const headers: Record<string, string> = {};
      if (opts?.ifMatch) headers["If-Match"] = opts.ifMatch;
      const res = await request(endpoint, { signal: opts?.signal, headers });
      const text = await res.text();
      return {
        text,
        contentType: res.headers.get("content-type") ?? "text/plain",
        etag: res.headers.get("etag"),
      };
    },
  };
}

export type FileViewerClient = ReturnType<typeof createFileViewerClient>;

export type FileViewerLoadStatus =
  | "idle"
  | "loading"
  | "executable_gate"
  | "ready"
  | "forbidden"
  | "changed"
  | "not_found"
  | "too_large"
  | "unsupported"
  | "error";

export interface FileViewerLoadedData {
  readonly meta: FileMetaResponse;
  readonly textContent: string | null;
  readonly previewMarkup: string | null;
  readonly objectUrl: string | null;
  readonly verifiedMime: string;
}

export interface FileViewerState {
  readonly status: FileViewerLoadStatus;
  readonly viewerId: string;
  readonly generation: number;
  readonly path: string | null;
  readonly data: FileViewerLoadedData | null;
  readonly errorMessage: string | null;
  readonly reload: () => void;
  readonly allowExecutableRead: () => void;
  readonly downloadCurrent: () => Promise<void>;
}

const defaultFileViewerClient = createFileViewerClient();

function createObjectUrlSafe(blob: Blob): string | null {
  if (typeof URL === "undefined" || typeof URL.createObjectURL !== "function") return null;
  return URL.createObjectURL(blob);
}

function revokeObjectUrlSafe(url: string | null): void {
  if (!url) return;
  if (typeof URL === "undefined" || typeof URL.revokeObjectURL !== "function") return;
  URL.revokeObjectURL(url);
}

function classifyViewerError(err: unknown): FileViewerLoadStatus {
  if (err instanceof ApiRequestError) {
    if (err.status === 401 || err.status === 403) return "forbidden";
    if (err.status === 409 || err.status === 412 || err.code === "preview_changed")
      return "changed";
    if (err.status === 404 || err.code === "file_not_found") return "not_found";
    if (err.status === 413 || err.code === "preview_too_large") return "too_large";
    if (err.status === 415 || err.code === "preview_unsupported") return "unsupported";
  }
  return "error";
}

function isAbortError(err: unknown): boolean {
  return (
    (err instanceof DOMException && err.name === "AbortError") ||
    (err instanceof Error && err.name === "AbortError")
  );
}

export interface UseFileViewerOptions {
  readonly viewerId: string;
  readonly projectId: string | null;
  readonly path: string | null;
  readonly client?: FileViewerClient;
  readonly allowExecutableOverride?: boolean;
}

interface FileViewerSnapshot {
  readonly status: FileViewerLoadStatus;
  readonly generation: number;
  readonly path: string | null;
  readonly projectId: string | null;
  readonly data: FileViewerLoadedData | null;
  readonly errorMessage: string | null;
}

let globalViewerGeneration = 0;

function createFileViewerSession({
  viewerId,
  projectId,
  path,
  client,
  allowExecutableOverride,
}: {
  readonly viewerId: string;
  readonly projectId: string | null;
  readonly path: string | null;
  readonly client: FileViewerClient;
  readonly allowExecutableOverride: boolean;
}) {
  const initialStatus: FileViewerLoadStatus = projectId && path ? "loading" : "idle";
  let sessionGeneration = ++globalViewerGeneration;
  let snapshot: FileViewerSnapshot = {
    status: initialStatus,
    generation: sessionGeneration,
    path: projectId && path ? path : null,
    projectId,
    data: null,
    errorMessage: null,
  };
  let activeUrl: string | null = null;
  let activeDownloadUrl: string | null = null;
  let activeController: AbortController | null = null;
  let activeDownloadController: AbortController | null = null;
  let approvedExecEtag: string | null = null;
  const listeners = new Set<() => void>();

  const emit = (next: FileViewerSnapshot) => {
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

  const releaseAllUrls = () => {
    releaseActiveUrl();
    releaseDownloadUrl();
  };

  const abortAll = () => {
    activeController?.abort();
    activeController = null;
    activeDownloadController?.abort();
    activeDownloadController = null;
  };

  const start = (fromSubscribe: boolean) => {
    activeController?.abort();
    activeController = null;
    releaseActiveUrl();

    if (!projectId || !path) {
      approvedExecEtag = null;
      if (!fromSubscribe && snapshot.status !== "idle") {
        emit({
          status: "idle",
          generation: ++globalViewerGeneration,
          path: null,
          projectId: null,
          data: null,
          errorMessage: null,
        });
      }
      return;
    }

    const generation = fromSubscribe ? sessionGeneration : ++globalViewerGeneration;
    sessionGeneration = generation;
    const controller = new AbortController();
    activeController = controller;
    let token: ViewerRequestToken = { viewerId, generation, path, etag: null };

    if (!fromSubscribe) {
      emit({
        status: "loading",
        generation,
        path,
        projectId,
        data: null,
        errorMessage: null,
      });
    } else if (
      snapshot.status !== "loading" ||
      snapshot.path !== path ||
      snapshot.projectId !== projectId
    ) {
      queueMicrotask(() => {
        if (controller.signal.aborted || sessionGeneration !== generation || listeners.size === 0) {
          return;
        }
        emit({
          status: "loading",
          generation,
          path,
          projectId,
          data: null,
          errorMessage: null,
        });
      });
    }

    const commitGuard = (etag: string | null): boolean => {
      if (controller.signal.aborted || sessionGeneration !== generation) return false;
      const incoming: ViewerRequestToken = { viewerId, generation, path, etag };
      return !isStaleResponse(token, incoming);
    };

    void (async () => {
      let loadedMeta: FileMetaResponse | null = null;
      try {
        const meta = await client.getMeta(projectId, path, controller.signal);
        if (!commitGuard(null)) return;
        loadedMeta = meta;
        token = { viewerId, generation, path, etag: meta.etag };

        if (meta.isExecutable) {
          const isApproved =
            allowExecutableOverride ||
            (approvedExecEtag !== null && approvedExecEtag === meta.etag);
          if (!isApproved) {
            approvedExecEtag = null;
            emit({
              status: "executable_gate",
              generation,
              path,
              projectId,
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

          if (meta.sizeBytes > MAX_EXECUTABLE_TEXT_BYTES) {
            emit({
              status: "ready",
              generation,
              path,
              projectId,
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

          const rawExec = await client.getRawBlob(projectId, path, {
            signal: controller.signal,
            ifMatch: meta.etag,
          });
          if (!commitGuard(null)) return;
          if (rawExec.etag && rawExec.etag !== meta.etag) {
            approvedExecEtag = null;
            emit({
              status: "changed",
              generation,
              path,
              projectId,
              data: null,
              errorMessage: null,
            });
            return;
          }
          const bytes = new Uint8Array(await rawExec.blob.arrayBuffer());
          if (!commitGuard(rawExec.etag)) return;
          const decoded =
            bytes.byteLength <= MAX_EXECUTABLE_TEXT_BYTES ? hasBinaryBytes(bytes) : null;
          emit({
            status: "ready",
            generation,
            path,
            projectId,
            data: {
              meta,
              textContent: decoded,
              previewMarkup: null,
              objectUrl: null,
              verifiedMime: rawExec.contentType || meta.mimeType,
            },
            errorMessage: null,
          });
          return;
        }

        if (meta.viewerKind === "binary") {
          emit({
            status: "ready",
            generation,
            path,
            projectId,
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

        if (!meta.previewable) {
          emit({
            status: "too_large",
            generation,
            path,
            projectId,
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

        if (meta.viewerKind === "html" || meta.viewerKind === "svg") {
          const [previewRes, rawRes] = await Promise.all([
            client.getPreview(projectId, path, {
              signal: controller.signal,
              ifMatch: meta.etag,
            }),
            client.getRawText(projectId, path, {
              signal: controller.signal,
              ifMatch: meta.etag,
            }),
          ]);
          if (!commitGuard(null)) return;
          if (
            (previewRes.etag && previewRes.etag !== meta.etag) ||
            (rawRes.etag && rawRes.etag !== meta.etag) ||
            (previewRes.etag && rawRes.etag && previewRes.etag !== rawRes.etag)
          ) {
            emit({
              status: "changed",
              generation,
              path,
              projectId,
              data: null,
              errorMessage: null,
            });
            return;
          }
          emit({
            status: "ready",
            generation,
            path,
            projectId,
            data: {
              meta,
              textContent: rawRes.text,
              previewMarkup: previewRes.body,
              objectUrl: null,
              verifiedMime: meta.mimeType,
            },
            errorMessage: null,
          });
          return;
        }

        if (isBlobBackedKind(meta.viewerKind)) {
          const rawRes = await client.getRawBlob(projectId, path, {
            signal: controller.signal,
            ifMatch: meta.etag,
          });
          if (!commitGuard(null)) return;
          if (rawRes.etag && rawRes.etag !== meta.etag) {
            emit({
              status: "changed",
              generation,
              path,
              projectId,
              data: null,
              errorMessage: null,
            });
            return;
          }
          const verifiedMime = rawRes.contentType || meta.mimeType;
          if (isUnsafeBlobMime(verifiedMime) || isUnsafeBlobMime(rawRes.blob.type)) {
            emit({
              status: "unsupported",
              generation,
              path,
              projectId,
              data: {
                meta,
                textContent: null,
                previewMarkup: null,
                objectUrl: null,
                verifiedMime,
              },
              errorMessage: null,
            });
            return;
          }
          const objectUrl = createObjectUrlSafe(rawRes.blob);
          if (!commitGuard(rawRes.etag)) {
            revokeObjectUrlSafe(objectUrl);
            return;
          }
          releaseActiveUrl();
          activeUrl = objectUrl;
          emit({
            status: "ready",
            generation,
            path,
            projectId,
            data: {
              meta,
              textContent: null,
              previewMarkup: null,
              objectUrl,
              verifiedMime,
            },
            errorMessage: null,
          });
          return;
        }

        const rawRes = await client.getRawText(projectId, path, {
          signal: controller.signal,
          ifMatch: meta.etag,
        });
        if (!commitGuard(null)) return;
        if (rawRes.etag && rawRes.etag !== meta.etag) {
          emit({
            status: "changed",
            generation,
            path,
            projectId,
            data: null,
            errorMessage: null,
          });
          return;
        }
        emit({
          status: "ready",
          generation,
          path,
          projectId,
          data: {
            meta,
            textContent: rawRes.text,
            previewMarkup: null,
            objectUrl: null,
            verifiedMime: rawRes.contentType || meta.mimeType,
          },
          errorMessage: null,
        });
      } catch (err) {
        if (controller.signal.aborted || isAbortError(err)) return;
        if (sessionGeneration !== generation) return;
        const status = classifyViewerError(err);
        if (status === "forbidden") {
          approvedExecEtag = null;
          abortAll();
          releaseAllUrls();
        } else if (status === "changed") {
          approvedExecEtag = null;
          releaseAllUrls();
        }
        emit({
          status,
          generation,
          path: status === "forbidden" ? null : path,
          projectId,
          data:
            status === "unsupported" && loadedMeta
              ? {
                  meta: loadedMeta,
                  textContent: null,
                  previewMarkup: null,
                  objectUrl: null,
                  verifiedMime: loadedMeta.mimeType,
                }
              : null,
          errorMessage: err instanceof Error ? err.message : null,
        });
      }
    })();
  };

  const allowExecutableRead = () => {
    if (
      snapshot.status !== "executable_gate" ||
      !snapshot.data?.meta.isExecutable ||
      !snapshot.data.meta.etag
    ) {
      return;
    }
    approvedExecEtag = snapshot.data.meta.etag;
    start(false);
  };

  const downloadCurrent = async () => {
    const activeData = snapshot.data;
    if (!projectId || !path || !activeData) return;
    const expectedMeta = activeData.meta;
    if (
      expectedMeta.isExecutable &&
      !allowExecutableOverride &&
      approvedExecEtag !== expectedMeta.etag
    ) {
      return;
    }

    activeDownloadController?.abort();
    releaseDownloadUrl();
    const controller = new AbortController();
    activeDownloadController = controller;
    const downloadGeneration = sessionGeneration;

    try {
      const raw = await client.getRawBlob(projectId, path, {
        signal: controller.signal,
        ifMatch: expectedMeta.etag,
      });
      if (controller.signal.aborted || sessionGeneration !== downloadGeneration) return;
      if (raw.etag && raw.etag !== expectedMeta.etag) {
        approvedExecEtag = null;
        releaseAllUrls();
        emit({
          status: "changed",
          generation: downloadGeneration,
          path,
          projectId,
          data: null,
          errorMessage: null,
        });
        return;
      }

      const safeBlob = new Blob([raw.blob], { type: "application/octet-stream" });
      const url = createObjectUrlSafe(safeBlob);
      if (!url) return;
      if (controller.signal.aborted || sessionGeneration !== downloadGeneration) {
        revokeObjectUrlSafe(url);
        return;
      }

      releaseDownloadUrl();
      activeDownloadUrl = url;
      const anchor = document.createElement("a");
      anchor.href = url;
      anchor.download = expectedMeta.name;
      anchor.rel = "noopener noreferrer";
      document.body.appendChild(anchor);
      anchor.click();
      anchor.remove();
    } catch (err) {
      if (controller.signal.aborted || isAbortError(err)) return;
      if (sessionGeneration !== downloadGeneration) return;
      const status = classifyViewerError(err);
      if (status === "forbidden") {
        approvedExecEtag = null;
        abortAll();
        releaseAllUrls();
      } else if (status === "changed") {
        approvedExecEtag = null;
        releaseAllUrls();
      }
      emit({
        status,
        generation: downloadGeneration,
        path: status === "forbidden" ? null : path,
        projectId,
        data: status === "unsupported" ? activeData : null,
        errorMessage: err instanceof Error ? err.message : null,
      });
    } finally {
      if (activeDownloadController === controller) {
        activeDownloadController = null;
      }
      releaseDownloadUrl();
    }
  };

  const revokeUnauthorized = () => {
    approvedExecEtag = null;
    sessionGeneration = ++globalViewerGeneration;
    abortAll();
    releaseAllUrls();
    emit({
      status: "forbidden",
      generation: sessionGeneration,
      path: null,
      projectId,
      data: null,
      errorMessage: null,
    });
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
          approvedExecEtag = null;
          abortAll();
          releaseAllUrls();
        }
      };
    },
  };
}

export function useFileViewerState({
  viewerId,
  projectId,
  path,
  client = defaultFileViewerClient,
  allowExecutableOverride = false,
}: UseFileViewerOptions): FileViewerState {
  const unauthorized = useConnectionStore((s) => s.auth === "unauthorized");

  const session = useMemo(
    () =>
      createFileViewerSession({
        viewerId,
        projectId: unauthorized ? null : projectId,
        path: unauthorized ? null : path,
        client,
        allowExecutableOverride,
      }),
    [viewerId, projectId, path, client, allowExecutableOverride, unauthorized],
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

  const matchesActive = snapshot.projectId === projectId && snapshot.path === path;
  const effectiveStatus =
    unauthorized || snapshot.status === "forbidden"
      ? "forbidden"
      : matchesActive
        ? snapshot.status
        : projectId && path
          ? "loading"
          : "idle";

  return {
    status: effectiveStatus,
    viewerId,
    generation: snapshot.generation,
    path: effectiveStatus === "forbidden" ? null : path,
    data: effectiveStatus === "forbidden" ? null : matchesActive ? snapshot.data : null,
    errorMessage: effectiveStatus === "forbidden" ? null : snapshot.errorMessage,
    reload,
    allowExecutableRead,
    downloadCurrent,
  };
}
