import { Button } from "@/components/ui/design-system";

export interface BotPermissionQuickEnableProps {
  readonly botId: string;
  readonly autonomyLevel: 0 | 1 | 2 | 3;
  readonly disabled: boolean;
  readonly onEnableDraftMode?: (botId: string, level: 0 | 1 | 2 | 3) => void;
}

export function BotPermissionQuickEnable({
  botId,
  autonomyLevel,
  disabled,
  onEnableDraftMode,
}: BotPermissionQuickEnableProps) {
  if (autonomyLevel !== 0 || !onEnableDraftMode) {
    return null;
  }
  return (
    <div
      data-testid="bot-permission-quick-enable"
      className="flex flex-wrap items-center justify-between gap-[var(--s2u)] rounded-[var(--r-md)] border border-line bg-s1 px-[var(--s3u)] py-[var(--s2u)]"
    >
      <span className="text-[length:var(--t-2xs)] text-fg2">매번 확인 모드로 시작했어요</span>
      <Button
        type="button"
        variant="outline"
        size="sm"
        data-testid="bot-quick-enable-draft-btn"
        disabled={disabled}
        onClick={() => onEnableDraftMode(botId, 1)}
        className="max-md:min-h-[var(--sz-control-lg)]"
      >
        위험할 때만 확인 켜기
      </Button>
    </div>
  );
}
