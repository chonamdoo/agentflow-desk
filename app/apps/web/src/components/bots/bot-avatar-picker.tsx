import { botProfiles } from "@/lib/bot-profiles";
import { BotCharacter } from "./bot-character";

export function BotAvatarPicker({
  avatarSeed,
  setAvatarSeed,
  disabled = false,
}: {
  avatarSeed: string;
  setAvatarSeed: (value: string) => void;
  disabled?: boolean;
}) {
  return (
    <fieldset disabled={disabled} className="min-w-0">
      <legend className="mb-2 font-semibold text-muted-foreground">기본 아바타</legend>
      <div className="grid grid-cols-4 gap-1.5 sm:grid-cols-8">
        {botProfiles.map(({ name, seed }) => (
          <button
            key={seed}
            type="button"
            aria-pressed={avatarSeed === seed}
            aria-label={`아바타 ${name}`}
            onClick={() => setAvatarSeed(seed)}
            className="flex min-w-0 flex-col items-center gap-1 rounded-[var(--r-md)] border border-transparent bg-[var(--s2)] py-2 text-[length:var(--t-3xs)] text-muted-foreground aria-pressed:border-[var(--brand-accent)] aria-pressed:bg-[var(--tile-bg)] aria-pressed:text-[var(--tile-fg)]"
          >
            <BotCharacter seed={seed} state="IDLE" size={36} showPip={false} decorative />
            {name}
          </button>
        ))}
      </div>
    </fieldset>
  );
}
