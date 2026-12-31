import type { Artifact } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { ArrowLeft } from "lucide-react";
import { useMemo, useState } from "react";
import { NaraOut, type NaraOutItem } from "@/components/nara";
import { Button } from "@/components/ui/button";
import { FileViewer } from "@/components/ui/file-viewer";
import { MediaLightbox, type MediaLightboxItem } from "@/components/ui/media-lightbox";
import { useApiOrigin, useClient } from "@/lib/api";
import { useArtifactViewerState } from "@/lib/artifact-viewer-api";
import { isExecutableFile } from "@/lib/executable-file";
import { formatBytes } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useFileViewerI18n } from "@/lib/i18n/messages/file-viewer-messages";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";
import { listSessionArtifacts, sessionArtifactsKey } from "./overview-api";

const INLINE_IMAGE_MEDIA_TYPE = /^image\/(png|jpeg|gif|webp)$/;

function artifactCreatorLabel(kind: Artifact["kind"], lang: "ko" | "en"): string {
  switch (kind) {
    case "image":
      return lang === "ko" ? "이미지" : "Image";
    case "screenshot":
      return lang === "ko" ? "스크린샷" : "Screenshot";
    case "tool_output":
      return lang === "ko" ? "도구 출력" : "Tool output";
    case "evidence":
      return lang === "ko" ? "근거 파일" : "Evidence";
    case "file":
      return lang === "ko" ? "파일" : "File";
  }
}

export function ArtifactsPanel({ sessionId }: { sessionId: string }) {
  const { lang } = useI18n();
  const { t: vt } = useFileViewerI18n();
  const locale = lang === "ko" ? "ko" : "en";
  const client = useClient();
  const origin = useApiOrigin();
  const unauthorized = useConnectionStore((s) => s.auth === "unauthorized");
  const [selection, setSelection] = useState<{
    readonly sessionId: string;
    readonly artifactId: string;
  } | null>(null);
  const [lightboxOpen, setLightboxOpen] = useState(false);

  const query = useQuery({
    queryKey: sessionArtifactsKey(sessionId),
    queryFn: ({ signal }) => listSessionArtifacts(sessionId, origin, signal),
    enabled: Boolean(sessionId && client.kind === "http" && !unauthorized),
    staleTime: 10_000,
    gcTime: 0,
    retry: false,
  });

  const artifacts = useMemo(() => {
    if (unauthorized || query.isError || !query.data) return [];
    return query.data.filter((artifact) => artifact.sessionId === sessionId);
  }, [unauthorized, query.data, query.isError, sessionId]);

  const activeArtifactId =
    !unauthorized && selection?.sessionId === sessionId ? selection.artifactId : null;
  const selectedArtifact = useMemo(
    () =>
      activeArtifactId ? (artifacts.find((item) => item.id === activeArtifactId) ?? null) : null,
    [artifacts, activeArtifactId],
  );

  const viewerState = useArtifactViewerState({
    sessionId,
    artifact: selectedArtifact,
    origin,
  });

  const lightboxBlocked =
    unauthorized ||
    !selectedArtifact ||
    viewerState.status !== "ready" ||
    viewerState.data?.meta.viewerKind !== "image" ||
    !viewerState.data?.objectUrl;
  if (lightboxOpen && lightboxBlocked) {
    setLightboxOpen(false);
  }

  const lightboxItems = useMemo<MediaLightboxItem[]>(() => {
    if (
      !selectedArtifact ||
      !viewerState.data?.objectUrl ||
      viewerState.data.meta.viewerKind !== "image"
    ) {
      return [];
    }
    return [
      {
        id: selectedArtifact.id,
        src: viewerState.data.objectUrl,
        name: selectedArtifact.name,
        downloadName: selectedArtifact.name,
        mediaKind: "image",
        mimeType: viewerState.data.verifiedMime,
      },
    ];
  }, [selectedArtifact, viewerState.data]);

  if (unauthorized) {
    return (
      <div data-testid="artifacts-panel" className="flex h-full min-h-0 flex-col">
        <FileViewer status="forbidden" />
      </div>
    );
  }

  if (selectedArtifact) {
    return (
      <div data-testid="artifacts-panel" className="flex h-full min-h-0 flex-col">
        <div className="flex shrink-0 items-center gap-1.5 border-b border-[var(--line)] bg-[var(--s1)] px-2 py-1.5">
          <Button
            type="button"
            variant="ghost"
            size="xs"
            data-testid="artifacts-back-to-list"
            onClick={() => {
              setLightboxOpen(false);
              setSelection(null);
            }}
            className="shrink-0"
          >
            <ArrowLeft className="size-3.5" aria-hidden="true" />
            <span>{vt("resultsBackToList")}</span>
          </Button>
          <ul
            aria-label={vt("resultsStripLabel")}
            className="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto scroll-thin"
          >
            {artifacts.map((artifact) => {
              const active = artifact.id === selectedArtifact.id;
              return (
                <li key={artifact.id} className="shrink-0">
                  <button
                    type="button"
                    data-testid={`artifact-strip-${artifact.id}`}
                    aria-current={active ? "true" : "false"}
                    onClick={() => {
                      setLightboxOpen(false);
                      setSelection({ sessionId, artifactId: artifact.id });
                    }}
                    className={cn(
                      "shrink-0 rounded-[var(--r-md)] px-2 py-1 text-[length:var(--t-2xs)] font-medium transition-colors",
                      active
                        ? "bg-[var(--sel)] text-[var(--fg)]"
                        : "text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
                    )}
                  >
                    {artifact.name}
                  </button>
                </li>
              );
            })}
          </ul>
        </div>
        <FileViewer
          status={viewerState.status}
          meta={viewerState.data?.meta}
          textContent={viewerState.data?.textContent}
          previewMarkup={viewerState.data?.previewMarkup}
          htmlPreview={viewerState.data?.htmlPreview}
          objectUrl={viewerState.data?.objectUrl}
          verifiedMime={viewerState.data?.verifiedMime}
          errorMessage={viewerState.errorMessage}
          onReload={viewerState.reload}
          onCancelExecutable={() => setSelection(null)}
          onAllowExecutable={viewerState.allowExecutableRead}
          onOpenLightbox={() => setLightboxOpen(true)}
          onDownload={() => void viewerState.downloadCurrent()}
        />
        <MediaLightbox
          items={lightboxItems}
          index={0}
          open={lightboxOpen && lightboxItems.length > 0}
          onIndexChange={() => {}}
          onOpenChange={setLightboxOpen}
          onDownload={() => void viewerState.downloadCurrent()}
        />
      </div>
    );
  }

  const items: NaraOutItem[] = artifacts.map((artifact) => {
    const url = client.artifactUrl(artifact.id);
    const executable = isExecutableFile(artifact.name, artifact.isExecutable);
    const isImage = INLINE_IMAGE_MEDIA_TYPE.test(artifact.mediaType);
    return {
      id: artifact.id,
      name: artifact.name,
      creator: artifactCreatorLabel(artifact.kind, locale),
      sizeLabel: formatBytes(artifact.sizeBytes),
      thumbnail:
        !executable && isImage ? (
          <img
            src={url}
            alt={artifact.name}
            loading="lazy"
            className="h-full w-full object-cover"
          />
        ) : undefined,
      onOpen: () => {
        setLightboxOpen(false);
        setSelection({ sessionId, artifactId: artifact.id });
      },
    };
  });

  return (
    <div
      data-testid="artifacts-panel"
      data-panel-scroll="artifacts"
      className="flex h-full min-h-0 flex-col overflow-y-auto p-[var(--s3u)] scroll-thin"
    >
      {query.isError ? (
        <p className="text-[length:var(--t-ui)] text-[var(--fg3)]">
          {locale === "ko" ? "결과를 불러오지 못했어요." : "Could not load results."}
        </p>
      ) : !query.isLoading && items.length === 0 ? (
        <p className="text-[length:var(--t-ui)] text-[var(--fg3)]">
          {locale === "ko" ? "아직 만들어진 결과가 없어요." : "No results yet."}
        </p>
      ) : (
        <NaraOut items={items} loading={query.isLoading} className="md:pl-0" />
      )}
    </div>
  );
}
