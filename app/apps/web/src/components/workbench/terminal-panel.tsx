import { useRef, useState } from "react";
import { TerminalView } from "@/components/on-demand";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import type { TerminalActions, TerminalState } from "./terminal-view";

export function TerminalPanel({ sessionId, folder }: { sessionId: string; folder: string }) {
  const { t } = useI18n();
  const actions = useRef<TerminalActions>(null);
  const [attempt, setAttempt] = useState(0);
  const [state, setState] = useState<TerminalState>("opening");
  const stopped = state === "opening" || state === "open" ? null : state;

  return (
    <div data-testid="terminal-panel" className="flex h-full min-h-0 flex-col bg-[var(--s1)]">
      <div className="flex shrink-0 items-center justify-between gap-[var(--s2u)] border-b border-[var(--line)] px-[var(--s3u)] py-[var(--s2u)]">
        <p className="min-w-0 truncate text-xs text-[var(--fg3)]" title={folder}>
          {t("terminal.folder", { folder: folder.split(/[\\/]/).filter(Boolean).at(-1) ?? folder })}
        </p>
        <Button
          type="button"
          variant="ghost"
          size="xs"
          disabled={state !== "open"}
          onClick={() => actions.current?.clear()}
        >
          {t("terminal.clear")}
        </Button>
      </div>
      <div className="min-h-0 flex-1">
        <TerminalView key={attempt} sessionId={sessionId} actions={actions} onState={setState} />
      </div>
      {stopped ? (
        <div
          role="alert"
          data-testid="terminal-stopped"
          className="flex shrink-0 flex-wrap items-center justify-between gap-[var(--s2u)] border-t border-[var(--line)] px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--fg)]"
        >
          <span className="min-w-0">
            {t(`terminal.${stopped}`)}
          </span>
          <Button
            type="button"
            variant="secondary"
            size="xs"
            onClick={() => {
              setState("opening");
              setAttempt((n) => n + 1);
            }}
          >
            {t("terminal.reopen")}
          </Button>
        </div>
      ) : null}
      <p className="shrink-0 border-t border-[var(--line)] px-[var(--s3u)] py-[var(--s2u)] t-2xs font-normal text-[var(--fg3)]">
        {t("terminal.note")}
      </p>
    </div>
  );
}
