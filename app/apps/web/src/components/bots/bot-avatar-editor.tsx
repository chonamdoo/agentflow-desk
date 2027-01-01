import { useRef, useState } from "react";
import { ActionSheetDialog } from "@/components/ui/action-sheet-dialog";
import { Button } from "@/components/ui/button";
import { botProfile, resolveBotProfile } from "@/lib/bot-profiles";
import { BotAvatarPicker } from "./bot-avatar-picker";
import { BotCharacter } from "./bot-character";
import { patchBot } from "./bots-api";

export function BotAvatarEditor({
  botId,
  name,
  seed,
  locked,
  onSaved,
}: {
  botId: string;
  name: string;
  seed: string;
  locked: boolean;
  onSaved?: () => void;
}) {
  const trigger = useRef<HTMLButtonElement>(null);
  const [draft, setDraft] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [failed, setFailed] = useState(false);
  const current = resolveBotProfile(seed, botId);
  const selected = botProfile(draft);
  const disabled = locked || saving || !selected || draft === current.seed;
  const changeOpen = (open: boolean) => {
    if (saving) return;
    setFailed(false);
    setDraft(open ? current.seed : null);
  };
  const apply = async () => {
    if (disabled || !selected) return;
    setSaving(true);
    setFailed(false);
    const result = await patchBot(botId, { avatarSeed: selected.seed });
    setSaving(false);
    if (!result.ok || result.bot?.botId !== botId || result.bot.avatarSeed !== selected.seed) {
      setFailed(true);
      return;
    }
    setDraft(null);
    onSaved?.();
  };
  return (
    <>
      <Button
        ref={trigger}
        data-testid="edit-bot-avatar"
        size="sm"
        type="button"
        variant="outline"
        disabled={locked}
        onClick={() => changeOpen(true)}
      >
        아바타 변경
      </Button>
      <ActionSheetDialog
        title="봇 프로필 편집"
        open={draft !== null}
        onOpenChange={changeOpen}
        returnFocusTo={trigger}
        footer={
          <>
            <Button
              type="button"
              variant="ghost"
              disabled={saving}
              onClick={() => changeOpen(false)}
            >
              취소
            </Button>
            <Button type="button" disabled={disabled} onClick={() => void apply()}>
              {saving ? "저장 중…" : "적용"}
            </Button>
          </>
        }
      >
        <div className="space-y-[var(--s4u)]">
          <div className="flex items-center gap-[var(--s3u)] rounded-[var(--r-lg)] bg-muted p-[var(--s4u)]">
            <BotCharacter
              seed={draft ?? current.seed}
              fallbackKey={botId}
              size={56}
              state="IDLE"
              showPip={false}
              decorative
            />
            <div className="min-w-0">
              <p className="truncate font-semibold">{name}</p>
              <p className="text-xs text-muted-foreground">{selected?.name ?? current.name}</p>
            </div>
          </div>
          <BotAvatarPicker
            avatarSeed={draft ?? current.seed}
            setAvatarSeed={(value) => {
              setFailed(false);
              setDraft(value);
            }}
            disabled={locked || saving}
          />
          {failed && (
            <p role="alert" className="text-sm text-destructive">
              아바타 변경을 확인하지 못했습니다. 다시 시도해 주세요.
            </p>
          )}
        </div>
      </ActionSheetDialog>
    </>
  );
}
