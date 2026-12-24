import type { DiffFile } from "@codeden/contracts";
import type { ReactNode } from "react";
import { changedLines } from "@/lib/diff-patch";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

export function PlainPatch({
  file,
  wrap,
  actions,
  children,
}: {
  file: DiffFile;
  wrap: boolean;
  actions: ReactNode;
  children: ReactNode;
}) {
  const { t } = useI18n();
  const lines = changedLines(file.patch);
  return (
    <>
      {(file.path || actions) && (
        <div className="flex items-center gap-2 py-1.5 pr-1.5 pl-3">
          <span className="min-w-0 flex-1 truncate font-mono text-xs text-muted-foreground">
            {file.path}
          </span>
          {actions}
        </div>
      )}
      {lines.length > 0 ? (
        <pre
          className={cn(
            "overflow-x-auto px-3 py-1.5 font-mono text-xs scroll-thin",
            wrap && "break-all whitespace-pre-wrap",
          )}
        >
          {lines.map(({ at, text }) => (
            <div key={at} className={text.startsWith("+") ? "text-diff-add" : "text-diff-del"}>
              {text}
            </div>
          ))}
        </pre>
      ) : (
        <p className="px-3 py-1.5 text-xs text-muted-foreground">{t("diff.noChangedLines")}</p>
      )}
      {children}
    </>
  );
}
