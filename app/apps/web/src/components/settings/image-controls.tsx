import {
  ImageEngineSetting,
  type ImageEngineStatus,
  type ImageTestResponse,
} from "@codeden/contracts";
import { FlaskConical } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";

export function EngineSelect({
  engines,
  value,
  onChange,
  inherit,
  label,
}: {
  engines: ImageEngineStatus[];
  value: ImageEngineSetting | "inherit";
  onChange: (v: ImageEngineSetting | "inherit") => void;
  inherit?: boolean;
  label: string;
}) {
  const { t } = useI18n();
  const selectable = engines.flatMap((engine) => {
    const id = ImageEngineSetting.safeParse(engine.id);
    return id.success ? [{ value: id.data, label: engine.label }] : [];
  });
  const options: { value: ImageEngineSetting; label: string }[] = [
    { value: "auto", label: t("settings.images.engineAuto") },
    ...selectable,
    { value: "none", label: t("settings.images.engineNone") },
  ];
  if (value !== "inherit" && !options.some((option) => option.value === value)) {
    options.push({ value, label: value });
  }
  return (
    <Select value={value} onValueChange={(v) => onChange(v as ImageEngineSetting | "inherit")}>
      <SelectTrigger size="sm" className="w-48" aria-label={label}>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {inherit && <SelectItem value="inherit">{t("settings.images.engineInherit")}</SelectItem>}
        {options.map((o) => (
          <SelectItem key={o.value} value={o.value}>
            {o.label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

export function TestResult({
  result,
  engineLabel,
  pending,
  onTest,
}: {
  result: ImageTestResponse | null;
  engineLabel: string;
  pending: boolean;
  onTest: () => void;
}) {
  const client = useClient();
  const { t } = useI18n();
  return (
    <div className="space-y-3" data-testid="image-test">
      <Button size="sm" variant="outline" onClick={onTest} disabled={pending}>
        <FlaskConical /> {pending ? t("settings.images.testRunning") : t("settings.images.test")}
      </Button>
      {result && !result.ok && (
        <p role="alert" className="text-2xs text-status-failed">
          {result.error?.message ?? t("settings.images.testFailed")}
        </p>
      )}
      {result?.ok && (
        <div className="flex items-start gap-3">
          {result.artifact && (
            <img
              src={client.artifactUrl(result.artifact.id)}
              alt={t("settings.images.testAlt")}
              className="size-40 rounded-lg border border-border object-cover"
            />
          )}
          <div className="text-2xs text-muted-foreground">
            <div className="font-medium text-foreground">
              {t("settings.images.testDone", { label: engineLabel })}
            </div>
            {result.model && <div className="font-mono">{result.model}</div>}
            <div>
              {t("settings.images.testSeconds", { seconds: (result.durationMs / 1000).toFixed(1) })}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
