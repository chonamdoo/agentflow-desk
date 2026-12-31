import type { Artifact } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { ExecutableFileAlert } from "@/components/common/executable-file-alert";
import { NaraOut, type NaraOutItem } from "@/components/nara";
import { MediaLightbox } from "@/components/ui/media-lightbox";
import { useClient } from "@/lib/api";
import { isExecutableFile } from "@/lib/executable-file";
import { formatBytes } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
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
  const locale = lang === "ko" ? "ko" : "en";
  const client = useClient();
  const [execTarget, setExecTarget] = useState<Artifact | null>(null);
  const [lightboxArtifact, setLightboxArtifact] = useState<Artifact | null>(null);

  const query = useQuery({
    queryKey: sessionArtifactsKey(sessionId),
    queryFn: () => listSessionArtifacts(sessionId),
    enabled: Boolean(sessionId && client.kind === "http"),
    staleTime: 10_000,
    retry: false,
  });

  const artifacts = query.data ?? [];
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
        if (executable) {
          setExecTarget(artifact);
          return;
        }
        if (isImage) {
          setLightboxArtifact(artifact);
          return;
        }
        window.open(url, "_blank", "noopener,noreferrer");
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
      {execTarget && (
        <ExecutableFileAlert
          open
          fileName={execTarget.name}
          onClose={() => setExecTarget(null)}
          onViewContent={() => {
            const url = client.artifactUrl(execTarget.id);
            setExecTarget(null);
            window.open(url, "_blank", "noopener,noreferrer");
          }}
        />
      )}
      {lightboxArtifact && (
        <MediaLightbox
          items={[
            {
              src: client.artifactUrl(lightboxArtifact.id),
              name: lightboxArtifact.name,
              downloadName: lightboxArtifact.name,
              mediaKind: "image",
              mimeType: lightboxArtifact.mediaType,
            },
          ]}
          index={0}
          open
          onIndexChange={() => {}}
          onOpenChange={(open) => {
            if (!open) setLightboxArtifact(null);
          }}
        />
      )}
    </div>
  );
}
