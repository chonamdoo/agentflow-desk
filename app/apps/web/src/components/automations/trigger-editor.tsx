import type { AutomationEventName, AutomationTrigger } from "@codeden/contracts";
import { CalendarClock, Hand, Zap } from "lucide-react";
import { useId } from "react";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { Field } from "./form-bits";
import { describeEventOption, EVENT_LABEL } from "./meta";
import { SchedulePicker } from "./schedule-picker";

type EventTrigger = Extract<AutomationTrigger, { type: "event" }>;
type Filter = NonNullable<EventTrigger["filter"]>;

const list = (v: string[] | undefined) => (v ?? []).join(", ");
const parseList = (s: string) =>
  s
    .split(",")
    .map((x) => x.trim())
    .filter(Boolean);

/** Which filters make sense for an event (labels for issues, branches for PRs, ...). */
function filtersFor(event: AutomationEventName): (keyof Filter)[] {
  if (event.startsWith("issue.")) return ["labels", "authors"];
  if (event.startsWith("pr.")) return ["branches", "authors", "labels"];
  return [];
}

function EventFields({
  trigger,
  onChange,
  disabled,
}: {
  trigger: EventTrigger;
  onChange: (t: AutomationTrigger) => void;
  disabled?: boolean;
}) {
  const id = useId();
  const { lang, t } = useI18n();
  const setFilter = (key: keyof Filter, value: string) => {
    const next: Filter = { ...trigger.filter, [key]: parseList(value) };
    if (next[key]?.length === 0) delete next[key];
    onChange({ ...trigger, filter: Object.keys(next).length ? next : undefined });
  };
  return (
    <div className="space-y-3">
      <Field label={t("automations.trigger.when")}>
        <Select
          value={trigger.event}
          disabled={disabled}
          onValueChange={(event) =>
            onChange({ type: "event", event: event as AutomationEventName, filter: trigger.filter })
          }
        >
          <SelectTrigger
            className="w-full max-w-80"
            aria-label={t("automations.trigger.eventLabel")}
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {(Object.keys(EVENT_LABEL) as AutomationEventName[]).map((e) => (
              <SelectItem key={e} value={e}>
                {describeEventOption(e, lang)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </Field>
      {filtersFor(trigger.event).map((key) => (
        <Field
          key={key}
          label={t(`automations.trigger.filter.${key}`)}
          htmlFor={`${id}-${key}`}
          help={t(`automations.trigger.filterHelp.${key}`)}
        >
          <Input
            id={`${id}-${key}`}
            defaultValue={list(trigger.filter?.[key])}
            disabled={disabled}
            placeholder={t("automations.trigger.filterPlaceholder")}
            onBlur={(e) => setFilter(key, e.target.value)}
            className="t-ui"
          />
        </Field>
      ))}
    </div>
  );
}

const KINDS: { id: AutomationTrigger["type"]; icon: typeof CalendarClock }[] = [
  { id: "cron", icon: CalendarClock },
  { id: "event", icon: Zap },
  { id: "manual", icon: Hand },
];

/**
 * When an automation runs (§10): on a schedule (human choices, a plain-English summary and the
 * next runs), when something happens (an event, in plain words), or only when run by hand.
 */
export function TriggerEditor({
  trigger,
  onChange,
  disabled,
  projectTimezone,
  projectTimezoneUnset = false,
  allowCron = true,
  showTimezoneRule = false,
  previewTargetKey,
}: {
  trigger: AutomationTrigger;
  onChange: (t: AutomationTrigger) => void;
  disabled?: boolean;
  projectTimezone: string;
  projectTimezoneUnset?: boolean;
  /** Triage runs on issue events only. */
  allowCron?: boolean;
  showTimezoneRule?: boolean;
  previewTargetKey?: string;
}) {
  const { t } = useI18n();
  const switchTo = (type: AutomationTrigger["type"]) => {
    if (type === trigger.type) return;
    if (type === "cron")
      onChange({ type: "cron", expression: "0 9 * * 1-5", timezoneRule: "local" });
    else if (type === "event") onChange({ type: "event", event: "pr.checks_failed" });
    else onChange({ type: "manual" });
  };
  return (
    <div className="space-y-4">
      <fieldset className="grid gap-2.5 sm:grid-cols-3" aria-label={t("automations.form.when")}>
        {KINDS.filter((k) => allowCron || k.id !== "cron").map((k) => (
          <button
            key={k.id}
            type="button"
            aria-pressed={trigger.type === k.id}
            disabled={disabled}
            onClick={() => switchTo(k.id)}
            className={cn(
              "pick !flex items-start gap-2.5 !px-3.5 !py-3 transition-colors hover:bg-[var(--s2)] disabled:pointer-events-none disabled:opacity-55",
            )}
          >
            <k.icon
              className={cn(
                "ic mt-0.5 size-4 shrink-0",
                trigger.type === k.id ? "text-[var(--ember)]" : "text-fg4",
              )}
            />
            <span className="min-w-0">
              <span className="block t-ui font-medium text-fg">
                {t(`automations.trigger.${k.id}`)}
              </span>
              <span className="block t-3xs ink3">{t(`automations.trigger.${k.id}Help`)}</span>
            </span>
          </button>
        ))}
      </fieldset>
      {trigger.type === "cron" && (
        <SchedulePicker
          trigger={trigger}
          onChange={onChange}
          disabled={disabled}
          projectTimezone={projectTimezone}
          projectTimezoneUnset={projectTimezoneUnset}
          showTimezoneRule={showTimezoneRule}
          previewTargetKey={previewTargetKey}
        />
      )}
      {trigger.type === "event" && (
        <EventFields trigger={trigger} onChange={onChange} disabled={disabled} />
      )}
      {trigger.type === "manual" && (
        <p className="text-2xs text-muted-foreground">{t("automations.trigger.manualNote")}</p>
      )}
    </div>
  );
}
