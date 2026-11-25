import type { ScenarioPackV1 } from "@codeden/contracts/bots";

export interface BotPackGalleryProps {
  readonly packs: readonly ScenarioPackV1[];
  readonly installingPackId?: string | null;
  readonly estopActive?: boolean;
  readonly onPreviewPack: (pack: ScenarioPackV1) => void;
}

export function BotPackGallery({
  packs,
  installingPackId = null,
  estopActive = false,
  onPreviewPack,
}: BotPackGalleryProps) {
  if (packs.length === 0) return null;

  return (
    <section
      data-testid="bot-pack-gallery"
      className="flex flex-col gap-3 rounded-xl border border-border bg-card p-4"
    >
      <header className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-sm font-semibold text-foreground">Scenario Packs ({packs.length})</h2>
          <p className="text-xs text-muted-foreground">
            Safe L0 import with paused routines, inert scripts, and owner approval.
          </p>
        </div>
        <span className="rounded-full border border-status-waiting/35 bg-status-waiting/15 px-2.5 py-0.5 text-[11px] font-semibold text-status-waiting">
          L0 Safe Import
        </span>
      </header>

      <div className="grid grid-cols-1 gap-2.5 md:grid-cols-2 xl:grid-cols-4">
        {packs.map((pack) => {
          const isLoading = installingPackId === pack.packId;
          return (
            <article
              key={pack.packId}
              data-testid={`scenario-pack-card-${pack.packId}`}
              className="flex flex-col justify-between gap-2.5 rounded-lg border border-border bg-surface p-3"
            >
              <div className="flex flex-col gap-1">
                <div className="flex items-center justify-between gap-1.5">
                  <span className="truncate text-xs font-semibold text-foreground">
                    {pack.title}
                  </span>
                  <span className="shrink-0 rounded border border-border bg-card px-1.5 py-0.5 font-mono text-[10px] text-muted-foreground">
                    T{pack.execTier}
                  </span>
                </div>
                <p className="line-clamp-3 text-[11px] text-muted-foreground">{pack.summary}</p>
              </div>
              <div className="flex items-center justify-between gap-2 pt-1">
                <span className="font-mono text-[10px] text-muted-foreground">
                  {pack.category} · {pack.deliverables.length} deliverables
                </span>
                <button
                  type="button"
                  data-testid={`install-pack-btn-${pack.packId}`}
                  disabled={estopActive || installingPackId !== null}
                  onClick={() => onPreviewPack(pack)}
                  className="shrink-0 rounded-md border border-primary/50 bg-primary/10 px-2.5 py-1 text-[11px] font-medium text-foreground transition-colors hover:bg-primary hover:text-primary-foreground disabled:opacity-50"
                >
                  {isLoading ? "Preparing..." : "Install Pack"}
                </button>
              </div>
            </article>
          );
        })}
      </div>
    </section>
  );
}
