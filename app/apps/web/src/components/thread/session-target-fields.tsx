import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { useI18n } from "@/lib/i18n";
import { useRecheckSetup } from "@/lib/queries";
import { matchesCombo } from "@/lib/shortcuts";

export interface SessionTargetFieldsProps {
  id: string;
  label: string;
  value: string;
  maxLength: number;
  placeholder: string;
  disabled: boolean;
  onChange: (value: string) => void;
  onSubmit: () => void;
  problem: string | null;
  showRecheck: boolean;
  recheckCommand: string | null;
}

export function SessionTargetFields({
  id,
  label,
  value,
  maxLength,
  placeholder,
  disabled,
  onChange,
  onSubmit,
  problem,
  showRecheck,
  recheckCommand,
}: SessionTargetFieldsProps) {
  const { lang } = useI18n();
  const recheck = useRecheckSetup();

  return (
    <>
      <div className="flex flex-col gap-1.5">
        <Label htmlFor={id}>
          {label}{" "}
          <span className="font-normal text-muted-foreground">
            {lang === "ko" ? "선택" : "Optional"}
          </span>
        </Label>
        <Textarea
          id={id}
          value={value}
          maxLength={maxLength}
          rows={3}
          placeholder={placeholder}
          disabled={disabled}
          onChange={(e) => onChange(e.target.value)}
          onKeyDown={(e) => {
            if (matchesCombo(e.nativeEvent, "mod+enter")) {
              e.preventDefault();
              if (e.repeat) return;
              onSubmit();
            }
          }}
        />
      </div>
      {problem && (
        <p className="text-xs text-status-waiting" role="status">
          {problem}
        </p>
      )}
      {showRecheck && (
        <div className="flex items-center justify-between gap-3 text-xs text-muted-foreground">
          <span>
            {recheckCommand ? (
              <>
                Run <code className="rounded bg-muted px-1 py-0.5 font-mono">{recheckCommand}</code>{" "}
                in a terminal, then check again.
              </>
            ) : (
              "Set it up, then check again."
            )}
          </span>
          <Button
            variant="outline"
            size="xs"
            disabled={recheck.isPending}
            onClick={() => recheck.mutate()}
          >
            {recheck.isPending ? "Checking…" : "Check again"}
          </Button>
        </div>
      )}
    </>
  );
}
