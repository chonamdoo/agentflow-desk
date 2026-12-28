import type { ItemOf } from "@codeden/contracts";
import { Download, FileText, ShieldAlert } from "lucide-react";
import { useRef, useState } from "react";
import { ExecutableFileAlert } from "@/components/common/executable-file-alert";
import { MediaLightbox } from "@/components/ui/media-lightbox";
import { useClient } from "@/lib/api";
import { isExecutableFile } from "@/lib/executable-file";
import { formatBytes } from "@/lib/format";
import { useI18n } from "@/lib/i18n";

export interface SharedArtifactData {
  artifactId: string;
  name: string;
  mediaType: string;
  sizeBytes?: number;
  isExecutable?: boolean;
}

export function sharedArtifactOf(item: ItemOf<"notice">): SharedArtifactData | null {
  if (item.code !== "shared_artifact") return null;
  const d = item.data as Record<string, unknown> | null | undefined;
  if (!d || typeof d.artifactId !== "string") return null;
  return {
    artifactId: d.artifactId,
    name: typeof d.name === "string" ? d.name : d.artifactId,
    mediaType: typeof d.mediaType === "string" ? d.mediaType : "application/octet-stream",
    sizeBytes: typeof d.sizeBytes === "number" ? d.sizeBytes : undefined,
    isExecutable: typeof d.isExecutable === "boolean" ? d.isExecutable : undefined,
  };
}

const INLINE = /^image\/(png|jpeg|gif|webp)$/;

export function SharedArtifactCard({
  item,
  artifact,
}: {
  item: ItemOf<"notice">;
  artifact: SharedArtifactData;
}) {
  const client = useClient();
  const { t } = useI18n();
  const [guardOpen, setGuardOpen] = useState(false);
  const [lightboxOpen, setLightboxOpen] = useState(false);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const url = client.artifactUrl(artifact.artifactId);
  const caption = item.message && item.message !== artifact.name ? item.message : null;
  const executable = isExecutableFile(artifact.name, artifact.isExecutable);

  if (executable) {
    return (
      <>
        <button
          type="button"
          data-testid="shared-artifact"
          data-executable="true"
          onClick={() => setGuardOpen(true)}
          className="nara-focus-inset flex max-w-md items-center gap-3 rounded-[var(--r-lg)] bg-[var(--card)] px-3.5 py-2.5 text-left shadow-[var(--lift-1)] transition-colors hover:bg-[var(--hov)] max-md:min-h-[var(--sz-control-lg)]"
        >
          <ShieldAlert className="size-5 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <span className="min-w-0 flex-1">
            <span className="block truncate text-[length:var(--t-ui)] font-medium text-[var(--fg)]">
              {artifact.name}
            </span>
            <span className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {caption ?? artifact.mediaType}
              {artifact.sizeBytes !== undefined ? ` · ${formatBytes(artifact.sizeBytes)}` : ""}
            </span>
          </span>
          <span className="shrink-0 rounded-[var(--r-sm)] bg-[var(--hov)] px-1.5 py-0.5 text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {t("thread.files.execBadge")}
          </span>
        </button>
        <ExecutableFileAlert
          open={guardOpen}
          fileName={artifact.name}
          onClose={() => setGuardOpen(false)}
          onViewContent={() => {
            window.open(url, "_blank", "noopener,noreferrer");
          }}
        />
      </>
    );
  }

  if (INLINE.test(artifact.mediaType)) {
    const lightboxItem = {
      src: url,
      name: artifact.name,
      caption: caption ?? undefined,
      downloadName: artifact.name,
      mediaKind: "image" as const,
      mimeType: artifact.mediaType,
    };
    return (
      <>
        <figure className="space-y-1.5" data-testid="shared-artifact">
          <button
            ref={triggerRef}
            type="button"
            aria-label={`View ${artifact.name}`}
            onClick={() => setLightboxOpen(true)}
            className="block w-fit max-w-full cursor-zoom-in rounded-lg outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
          >
            <img
              src={url}
              alt={caption ?? artifact.name}
              loading="lazy"
              className="max-h-[28rem] w-auto max-w-full rounded-lg border border-border bg-muted/30 shadow-sm"
            />
          </button>
          <figcaption className="text-2xs text-muted-foreground">
            {caption ?? artifact.name}
          </figcaption>
        </figure>
        <MediaLightbox
          items={[lightboxItem]}
          index={0}
          open={lightboxOpen}
          onIndexChange={() => {}}
          onOpenChange={setLightboxOpen}
          returnFocus={() => triggerRef.current?.focus()}
        />
      </>
    );
  }
  return (
    <a
      href={url}
      download={artifact.name}
      data-testid="shared-artifact"
      className="flex max-w-md items-center gap-3 rounded-xl border border-border bg-card px-3.5 py-2.5 transition-colors hover:bg-accent/40"
    >
      <FileText className="size-5 shrink-0 text-[var(--fg3)]" />
      <span className="min-w-0 flex-1">
        <span className="block truncate text-[length:var(--t-ui)] font-medium">
          {artifact.name}
        </span>
        <span className="block truncate text-2xs text-muted-foreground">
          {caption ?? artifact.mediaType}
          {artifact.sizeBytes !== undefined ? ` · ${formatBytes(artifact.sizeBytes)}` : ""}
        </span>
      </span>
      <Download className="size-4 shrink-0 text-muted-foreground" />
    </a>
  );
}
