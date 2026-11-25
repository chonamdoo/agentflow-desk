import type { ScenarioPackV1 } from "@codeden/contracts/bots";
import { BotCharacter } from "./bot-character";
import { AF_BTN_SECONDARY, AF_SURFACE_CARD, ToneBadge } from "./bot-design-tokens";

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
      className={`flex flex-col gap-3 p-4 ${AF_SURFACE_CARD}`}
    >
      <header className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-[15px] font-semibold tracking-tight text-foreground">
            추천 봇 팩 ({packs.length})
          </h2>
          <p className="text-xs text-muted-foreground">
            안전 모드로 추가되며 예약 작업은 일시정지 상태로 시작합니다.
          </p>
        </div>
        <ToneBadge tone="needs" glyph="shield">
          안전 모드 추가
        </ToneBadge>
      </header>

      <div className="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-4">
        {packs.map((pack) => {
          const isLoading = installingPackId === pack.packId;
          return (
            <article
              key={pack.packId}
              data-testid={`scenario-pack-card-${pack.packId}`}
              className="flex flex-col justify-between gap-3 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-3.5 shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]"
            >
              <div className="flex flex-col gap-1.5">
                <div className="flex items-center gap-2">
                  <BotCharacter
                    seed={`${pack.packId}:${pack.title}`}
                    state="PAUSED"
                    size={24}
                    ground="var(--s2, var(--secondary))"
                  />
                  <span className="min-w-0 flex-1 truncate text-[12.5px] font-semibold text-foreground">
                    {pack.title}
                  </span>
                </div>
                <p className="line-clamp-3 text-[11.5px] leading-[1.5] text-muted-foreground">
                  {pack.summary}
                </p>
              </div>
              <div className="flex items-center justify-end gap-2 border-t border-[var(--line,var(--border))] pt-2.5">
                <button
                  type="button"
                  data-testid={`install-pack-btn-${pack.packId}`}
                  disabled={estopActive || installingPackId !== null}
                  onClick={() => onPreviewPack(pack)}
                  className={`${AF_BTN_SECONDARY} shrink-0 px-2.5 py-1 text-[11px]`}
                >
                  {isLoading ? "준비 중..." : "추가"}
                </button>
              </div>
            </article>
          );
        })}
      </div>
    </section>
  );
}
