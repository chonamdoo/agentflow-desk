import type { DesktopFirstRunAfNotice } from "@codeden/contracts";
import { AlertTriangle, Copy, Terminal, X } from "lucide-react";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { copyWithFeedback } from "@/lib/copy";
import { platform } from "@/lib/platform";
import { cn } from "@/lib/utils";

export function FirstRunAfBanner({ className }: { className?: string }) {
  const [notice, setNotice] = useState<DesktopFirstRunAfNotice | null>(null);
  const [dismissed, setDismissed] = useState(false);

  useEffect(() => {
    let active = true;
    void platform.firstRunAfNotice().then((value) => {
      if (active) setNotice(value);
    });
    return () => {
      active = false;
    };
  }, []);

  if (dismissed || !notice) return null;
  if (!notice.pathExportLine && !notice.scopeInitPrompt && !notice.toolsResolveError) return null;

  return (
    <div className={cn("@container shrink-0 px-3 pt-2", className)}>
      <div
        role="status"
        data-testid="first-run-af-banner"
        className={cn(
          "relative flex flex-col gap-1.5 rounded-[var(--r-lg,12px)] border bg-[var(--s1,var(--card))] px-3.5 py-2.5 text-xs shadow-[var(--lift-1,0_1px_2px_oklch(0_0_0/22%)),inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]",
          notice.toolsResolveError && "border-status-failed/40",
        )}
      >
        <div className="flex items-start justify-between gap-2">
          <div className="flex min-w-0 flex-1 items-start gap-2">
            {notice.toolsResolveError ? (
              <AlertTriangle className="mt-0.5 size-4 shrink-0 text-status-failed" />
            ) : (
              <Terminal className="mt-0.5 size-4 shrink-0 text-status-running" />
            )}
            <div className="min-w-0 flex-1 space-y-1">
              {notice.toolsResolveError && (
                <div className="text-status-failed" data-testid="first-run-tools-error">
                  af tools resolve failed: {notice.toolsResolveError}
                </div>
              )}
              {notice.pathExportLine && (
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="text-muted-foreground">Add bundled af to PATH:</span>
                  <code
                    data-testid="first-run-path-hint"
                    className="rounded bg-muted px-1.5 py-0.5 font-mono text-[11px]"
                  >
                    {notice.pathExportLine}
                  </code>
                  <Button
                    type="button"
                    size="xs"
                    variant="ghost"
                    aria-label="Copy PATH command"
                    onClick={() =>
                      void copyWithFeedback(notice.pathExportLine ?? "", "PATH copied")
                    }
                  >
                    <Copy className="size-3" />
                    Copy
                  </Button>
                </div>
              )}
              {notice.scopeInitPrompt && (
                <div className="flex flex-wrap items-center gap-1.5">
                  <span data-testid="first-run-scope-init">{notice.scopeInitPrompt}</span>
                  <code className="rounded bg-muted px-1.5 py-0.5 font-mono text-[11px]">
                    af scope init
                  </code>
                </div>
              )}
            </div>
          </div>
          <Button
            type="button"
            size="icon-xs"
            variant="ghost"
            aria-label="Dismiss"
            onClick={() => setDismissed(true)}
          >
            <X />
          </Button>
        </div>
      </div>
    </div>
  );
}
