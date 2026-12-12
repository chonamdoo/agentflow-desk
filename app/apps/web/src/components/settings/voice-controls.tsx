import { Keyboard, X } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { useI18n } from "@/lib/i18n";
import { formatCombo, leavesTypingAlone } from "@/lib/shortcuts";
import { SettingRow, useSettings } from "./settings-ui";

/** A combo from a key event, e.g. `mod+shift+space` (modifier-only presses return null). */
export function comboFromEvent(e: KeyboardEvent | React.KeyboardEvent): string | null {
  if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) return null;
  const parts: string[] = [];
  if (e.ctrlKey || e.metaKey) parts.push("mod");
  if (e.altKey) parts.push("alt");
  if (e.shiftKey) parts.push("shift");
  const key =
    e.key === " " ? "space" : e.key.length === 1 ? e.key.toLowerCase() : e.key.toLowerCase();
  parts.push(key);
  return parts.join("+");
}

export function ShortcutRecorder({
  value,
  onChange,
}: {
  value: string | null;
  onChange: (v: string | null) => void;
}) {
  // `needsModifier` after a key on its own (Space, a letter, Enter): it would take that key over
  // in every text field, so the recorder asks for Ctrl/⌘ or Alt with it.
  const [recording, setRecording] = useState<false | "keys" | "needsModifier">(false);
  const label =
    recording === "keys"
      ? "Press keys…"
      : recording === "needsModifier"
        ? `Add ${formatCombo("mod")} or ${formatCombo("alt")}…`
        : value
          ? formatCombo(value)
          : "Not set";
  return (
    <div className="flex items-center gap-2">
      <Button
        size="sm"
        variant="outline"
        aria-label="Push-to-talk shortcut"
        className="min-w-36 font-mono text-xs"
        onClick={() => setRecording("keys")}
        onBlur={() => setRecording(false)}
        onKeyDown={(e) => {
          if (!recording) return;
          e.preventDefault();
          if (e.key === "Escape") return setRecording(false);
          const combo = comboFromEvent(e);
          if (!combo) return;
          if (!leavesTypingAlone(combo)) return setRecording("needsModifier");
          onChange(combo);
          setRecording(false);
        }}
      >
        <Keyboard /> {label}
      </Button>
      {value && (
        <Button
          size="icon-sm"
          variant="ghost"
          aria-label="Clear push-to-talk"
          onClick={() => onChange(null)}
        >
          <X />
        </Button>
      )}
    </div>
  );
}

export function QuietHoursRow() {
  const { settings, updateAsync, isPending } = useSettings();
  const { t } = useI18n();
  const quiet = settings.voice.readAloud.quietHours;
  const [open, setOpen] = useState(false);
  const [enabled, setEnabled] = useState(false);
  const [start, setStart] = useState("");
  const [end, setEnd] = useState("");
  const [failed, setFailed] = useState(false);
  const changeOpen = (next: boolean) => {
    if (isPending) return;
    if (next) {
      setEnabled(quiet !== null);
      setStart(quiet?.start ?? "22:00");
      setEnd(quiet?.end ?? "07:00");
      setFailed(false);
    }
    setOpen(next);
  };
  return (
    <SettingRow label={t("settings.quiet")} help={t("settings.quietHelp")}>
      <Dialog open={open} onOpenChange={changeOpen}>
        <DialogTrigger asChild>
          <Button type="button" variant="outline" data-testid="quiet-hours-edit">
            {quiet ? `${quiet.start} – ${quiet.end}` : t("settings.quietOff")}
          </Button>
        </DialogTrigger>
        <DialogContent className="max-h-[90dvh] overflow-y-auto sm:max-w-md">
          <DialogHeader>
            <DialogTitle>{t("settings.quiet")}</DialogTitle>
            <DialogDescription>{t("settings.quietHelp")}</DialogDescription>
          </DialogHeader>
          <Switch aria-label={t("settings.quiet")} checked={enabled} onCheckedChange={setEnabled} disabled={isPending} />
          <div className="grid grid-cols-2 gap-3">
            <label className="min-w-0 text-sm">
              {t("settings.quietStart")}
              <Input type="time" disabled={!enabled || isPending} value={start} onChange={(e) => setStart(e.target.value)} />
            </label>
            <label className="min-w-0 text-sm">
              {t("settings.quietEnd")}
              <Input type="time" disabled={!enabled || isPending} value={end} onChange={(e) => setEnd(e.target.value)} />
            </label>
          </div>
          {failed && <p role="alert">{t("settings.saveError")}</p>}
          <DialogFooter>
            <Button variant="outline" disabled={isPending} onClick={() => changeOpen(false)}>
              {t("settings.quietCancel")}
            </Button>
            <Button
              disabled={isPending || (enabled && (!start || !end || start === end))}
              onClick={async () => {
                setFailed(false);
                try {
                  await updateAsync({ voice: { readAloud: { quietHours: enabled ? { start, end } : null } } });
                  setOpen(false);
                } catch {
                  setFailed(true);
                }
              }}
            >
              {t("settings.quietSave")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </SettingRow>
  );
}
