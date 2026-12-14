import { type EverydayLens, isEverydaySession, type SessionMode } from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { ArrowUp, Lightbulb, Sparkles } from "lucide-react";
import { useRef, useState } from "react";
import { toast } from "sonner";
import { StatusDot } from "@/components/common/status-dot";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { EVERYDAY_LENS_OPTIONS, EVERYDAY_MODE_OPTIONS, everydayLensLabel } from "@/lib/everyday";
import { useI18n } from "@/lib/i18n";
import {
  createOfflineApiError,
  isClientDisconnected,
  offlineActionErrorMessage,
} from "@/lib/offline-guard";
import { useSnapshot } from "@/lib/queries";
import { cn } from "@/lib/utils";

export function ThinkPage() {
  const client = useClient();
  const navigate = useNavigate();
  const { data } = useSnapshot();
  const { lang, t } = useI18n();
  const [sessionMode, setSessionMode] = useState<Exclude<SessionMode, "code">>("ideation");
  const [lens, setLens] = useState<EverydayLens>("free_brainstorm");
  const [prompt, setPrompt] = useState("");
  const startInFlightRef = useRef(false);

  const threads = (data?.sessions ?? [])
    .filter((session) => isEverydaySession(session) && !session.archivedAt)
    .toReversed();

  const start = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: async (text: string) => {
      if (isClientDisconnected()) {
        throw createOfflineApiError(lang);
      }
      return client.startSession({
        projectId: null,
        role: "agent",
        sessionMode,
        lens,
        input: { text },
      });
    },
    onSuccess: (result) => {
      if (result.status === "started" || result.status === "queued" || result.status === "joined") {
        setPrompt("");
        void navigate({ to: "/sessions/$sessionId", params: { sessionId: result.sessionId } });
      }
    },
    onError: (error) => {
      toast.error(t("think.startError"), {
        description: error instanceof Error ? error.message : String(error),
      });
    },
    onSettled: () => {
      startInFlightRef.current = false;
    },
  });

  const submit = () => {
    const text = prompt.trim();
    if (!text || start.isPending || startInFlightRef.current) return;
    if (isClientDisconnected()) {
      toast.error(t("think.startError"), { description: offlineActionErrorMessage(lang) });
      return;
    }
    startInFlightRef.current = true;
    start.mutate(text);
  };

  const activeLens = EVERYDAY_LENS_OPTIONS.find((item) => item.id === lens);

  return (
    <div className="flex min-h-0 flex-1 flex-col" data-testid="think-studio-page">
      <header className="flex h-12 shrink-0 items-center gap-2.5 border-b border-[var(--line,var(--border))] bg-[var(--s1,var(--card))]/80 px-4">
        <MobileNavButton />
        <Lightbulb className="size-4 text-[var(--fg2,var(--foreground))]" />
        <h1 className="text-[14px] font-semibold tracking-[-0.01em] text-[var(--fg,var(--foreground))]">
          {t("think.title")}
        </h1>
        <span className="rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] px-2 py-0.5 text-3xs text-[var(--fg3,var(--muted-foreground))]">
          {t("think.noRepo")}
        </span>
      </header>

      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto px-4 pt-8 pb-14 scroll-pb-14 scroll-thin">
        <div className="mx-auto flex w-full max-w-[736px] flex-col gap-5">
          <div className="seg w-fit" role="tablist" aria-label={t("think.modeAria")}>
            {EVERYDAY_MODE_OPTIONS.map((option) => (
              <button
                key={option.id}
                type="button"
                role="tab"
                aria-selected={sessionMode === option.id}
                data-testid={`everyday-mode-${option.id}`}
                onClick={() => setSessionMode(option.id)}
                className={cn(
                  "h-[28px] rounded-full px-3 text-xs font-medium transition-colors",
                  sessionMode === option.id
                    ? "bg-[var(--s2,var(--card))] text-[var(--fg,var(--foreground))] shadow-[inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%)),0_1px_2px_oklch(0_0_0/24%)]"
                    : "text-[var(--fg3,var(--muted-foreground))] hover:text-[var(--fg,var(--foreground))]",
                )}
              >
                {option.label}
              </button>
            ))}
          </div>

          <div className="flex flex-col gap-2">
            <fieldset
              className="flex flex-wrap gap-1.5 border-0 p-0"
              aria-label={t("think.lensAria")}
            >
              {EVERYDAY_LENS_OPTIONS.map((option) => (
                <button
                  key={option.id}
                  type="button"
                  aria-pressed={lens === option.id}
                  data-testid={`everyday-lens-${option.id}`}
                  onClick={() => setLens(option.id)}
                  className={cn(
                    "inline-flex items-center gap-1.5 rounded-full border px-3 py-1 text-xs transition-colors",
                    lens === option.id
                      ? "border-[var(--line-2,var(--border))] bg-[var(--s2,var(--accent))] font-medium text-[var(--fg,var(--foreground))] shadow-[inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%))]"
                      : "border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] text-[var(--fg3,var(--muted-foreground))] hover:border-[var(--line-2,var(--border))] hover:text-[var(--fg,var(--foreground))]",
                  )}
                >
                  <Sparkles
                    className={cn(
                      "size-3",
                      lens === option.id
                        ? "text-[var(--fg,var(--foreground))]"
                        : "text-[var(--fg4,var(--muted-foreground))]",
                    )}
                  />
                  {option.label}
                </button>
              ))}
            </fieldset>
            {activeLens && (
              <p
                className="truncate text-xs text-[var(--fg3,var(--muted-foreground))]"
                data-testid="everyday-lens-summary"
              >
                {activeLens.description}
              </p>
            )}
          </div>

          <div className="rounded-[var(--r-xl,16px)] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] p-5 shadow-[var(--lift-2,inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%)),0_6px_18px_-6px_oklch(0_0_0/36%))]">
            <textarea
              value={prompt}
              onChange={(event) => setPrompt(event.target.value)}
              onKeyDown={(event) => {
                if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
                  event.preventDefault();
                  submit();
                }
              }}
              placeholder={t("think.placeholder")}
              rows={4}
              data-testid="everyday-prompt-input"
              className="w-full resize-none bg-transparent text-sm text-[var(--fg,var(--foreground))] outline-none placeholder:text-[var(--fg4,var(--muted-foreground))]"
            />
            <div className="mt-3 flex items-center justify-between gap-2 border-t border-[var(--line,var(--border))] pt-3">
              <span className="text-2xs text-[var(--fg3,var(--muted-foreground))]">
                {t("think.workspaceNote")}
              </span>
              <Button
                size="sm"
                onClick={submit}
                disabled={!prompt.trim() || start.isPending}
                data-testid="everyday-start-button"
                className="gap-1.5 bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
              >
                {t("think.start")} <ArrowUp className="size-3.5" />
              </Button>
            </div>
          </div>

          {threads.length > 0 && (
            <section className="flex flex-col gap-2.5" aria-label={t("think.recentAria")}>
              <h2 className="text-3xs font-medium tracking-[0.06em] text-[var(--fg3,var(--muted-foreground))] uppercase">
                {t("think.recentTitle")}
              </h2>
              <div className="lst divide-y divide-[var(--line,var(--border))] overflow-hidden rounded-[var(--r-xl,16px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]">
                {threads.slice(0, 12).map((session) => (
                  <Link
                    key={session.id}
                    to="/sessions/$sessionId"
                    params={{ sessionId: session.id }}
                    className="lrow flex items-center gap-2.5 px-4 py-3 text-sm transition-colors hover:bg-[var(--s2,var(--accent))]"
                  >
                    <StatusDot status={session.status} />
                    <span className="min-w-0 flex-1 truncate font-medium text-[var(--fg,var(--foreground))]">
                      {session.title ?? session.purpose}
                    </span>
                    {session.lens && (
                      <span className="shrink-0 rounded-full bg-[var(--s2,var(--muted))] px-2.5 py-0.5 text-3xs text-[var(--fg3,var(--muted-foreground))] shadow-[inset_0_0_0_1px_var(--line,var(--border))]">
                        {everydayLensLabel(session.lens)}
                      </span>
                    )}
                  </Link>
                ))}
              </div>
            </section>
          )}
        </div>
      </div>
    </div>
  );
}
