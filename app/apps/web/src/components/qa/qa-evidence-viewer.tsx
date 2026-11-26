import type { QaArtifact, QaPlatform } from "@codeden/contracts";
import { Download, FileText, Image as ImageIcon, Lock, X } from "lucide-react";
import { useEffect, useState } from "react";
import { useClient } from "@/lib/api";
import type { QaArtifactContent } from "@/lib/api/qa-api";
import { formatBytes, shortSha } from "./qa-helpers";

export interface SelectedEvidenceTarget {
  readonly requestId: string;
  readonly platform: QaPlatform;
  readonly attempt: number;
  readonly artifact: QaArtifact;
}

export function QaEvidenceViewer({
  target,
  onClose,
}: {
  readonly target: SelectedEvidenceTarget | null;
  readonly onClose: () => void;
}) {
  const client = useClient();
  const [content, setContent] = useState<QaArtifactContent | null>(null);
  const [imageUrl, setImageUrl] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!target) {
      setContent(null);
      setImageUrl(null);
      setError(null);
      setLoading(false);
      return;
    }

    let cancelled = false;
    let objectUrl: string | null = null;
    setLoading(true);
    setError(null);
    setContent(null);
    setImageUrl(null);

    void client.qa
      .fetchArtifact(target.requestId, target.platform, target.attempt, target.artifact.artifactId)
      .then((fetched) => {
        if (cancelled) return;
        setContent(fetched);
        if (fetched.contentType.toLowerCase().startsWith("image/")) {
          objectUrl = URL.createObjectURL(fetched.blob);
          setImageUrl(objectUrl);
        }
      })
      .catch((err: unknown) => {
        if (cancelled) return;
        setError(err instanceof Error ? err.message : "증거를 불러오지 못했습니다.");
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });

    return () => {
      cancelled = true;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [client, target]);

  if (!target) return null;

  const { requestId, platform, attempt, artifact } = target;
  const authUrl = client.qa.artifactUrl(requestId, platform, attempt, artifact.artifactId);
  const isImage = content?.contentType.toLowerCase().startsWith("image/") ?? false;

  return (
    <section
      data-testid="qa-evidence-viewer"
      aria-label="QA 증거 뷰어"
      className="card rise space-y-3 p-4"
    >
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--line)] pb-3">
        <div className="flex min-w-0 items-center gap-2">
          {isImage ? (
            <ImageIcon className="size-4 shrink-0 text-[var(--fg3)]" />
          ) : (
            <FileText className="size-4 shrink-0 text-[var(--fg3)]" />
          )}
          <div className="min-w-0">
            <p className="truncate font-mono text-xs font-semibold text-[var(--fg)]">
              {artifact.artifactId}
            </p>
            <p className="t-3xs ink4 font-mono">
              {platform} · attempt {attempt} · {formatBytes(artifact.bytes)}
            </p>
          </div>
        </div>
        <div className="flex items-center gap-2">
          <span className="chip t-3xs py-0.5">
            <Lock className="size-3" />
            세션 인증 필요
          </span>
          <a
            href={authUrl}
            download={artifact.artifactId}
            className="btn sm"
            data-testid="qa-evidence-download"
          >
            <Download className="size-3.5" />
            <span>내려받기</span>
          </a>
          <button
            type="button"
            className="btn ghost sm"
            aria-label="증거 뷰어 닫기"
            data-testid="qa-evidence-close"
            onClick={onClose}
          >
            <X className="size-3.5" />
          </button>
        </div>
      </div>

      <dl className="kv rounded-[var(--r-md)] bg-[var(--sunk)] px-3 py-2 [box-shadow:inset_0_0_0_1px_var(--line)]">
        <dt>SHA-256</dt>
        <dd className="text-[var(--fg2)]">{shortSha(content?.sha256 ?? artifact.sha256, 24)}</dd>
        <dt>저장 경로</dt>
        <dd className="text-[var(--fg3)]">{artifact.relPath}</dd>
      </dl>

      {loading ? (
        <div className="well p-4 text-center text-xs text-[var(--fg3)]">
          인증된 세션으로 증거를 불러오는 중…
        </div>
      ) : error ? (
        <div
          data-testid="qa-evidence-error"
          className="rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--failed)_38%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,var(--s1))] p-3 text-xs text-[var(--failed)]"
        >
          {error}
        </div>
      ) : isImage && imageUrl ? (
        <div className="well flex justify-center overflow-hidden p-3">
          <img
            src={imageUrl}
            alt={`${platform} attempt ${attempt} ${artifact.artifactId}`}
            className="max-h-[420px] rounded-[var(--r-md)] object-contain [box-shadow:var(--lift-2)]"
          />
        </div>
      ) : content?.text !== null && content?.text !== undefined ? (
        <pre className="code max-h-[320px] overflow-auto text-xs">{content.text}</pre>
      ) : (
        <div className="well p-3 text-xs text-[var(--fg3)]">
          미리보기를 지원하지 않는 형식입니다. 위 내려받기 버튼으로 세션 인증을 거쳐 열어 보세요.
        </div>
      )}
    </section>
  );
}
