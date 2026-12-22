import { Markdown } from "@/components/thread/markdown";
import { useI18n } from "@/lib/i18n";

const PREVIEW_POLICY =
  "default-src 'none'; img-src data:; style-src 'unsafe-inline'; font-src data:";

function previewDocument(content: string): string {
  return `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${PREVIEW_POLICY}"></head><body>${content}</body></html>`;
}

export function WorkPreview({
  title,
  format,
  content,
}: {
  title: string;
  format: string | null | undefined;
  content: string;
}) {
  const { t } = useI18n();
  if (format === "html" || format === "svg") {
    return (
      <iframe
        title={t("work.preview", { title })}
        sandbox=""
        referrerPolicy="no-referrer"
        srcDoc={previewDocument(content)}
        className="h-72 w-full rounded-[var(--r-md)] border border-line bg-white"
      />
    );
  }
  return (
    <div className="max-h-72 overflow-y-auto rounded-[var(--r-md)] border border-line bg-s2/50 p-3 scroll-thin">
      <Markdown>{content}</Markdown>
    </div>
  );
}
