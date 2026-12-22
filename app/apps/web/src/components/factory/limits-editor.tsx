import type { FactoryLimits, FactoryTuning } from "@codeden/contracts";
import { useId, useState } from "react";
import { Field } from "@/components/automations/form-bits";
import { NumberField } from "@/components/common/number-field";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { BudgetFields } from "./budget-fields";
import { WIP_HELP } from "./meta";
import { SpotCheckField } from "./spot-check-tuning";

export type TuningDraft = Pick<FactoryTuning, "spotCheckPercent">;

export function tuningDraft(t: FactoryTuning): TuningDraft {
  return { spotCheckPercent: t.spotCheckPercent };
}

/** One GitHub login per line (a leading @ is fine), as the limits store them. */
export function parseLogins(text: string): string[] {
  return [
    ...new Set(
      text
        .split(/[\s,]+/)
        .map((l) => l.trim().replace(/^@/, ""))
        .filter((l) => /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})(?:\[bot\])?$/.test(l)),
    ),
  ];
}

/** True when the limits carry the daily budget factory modes require. */
export function hasBudget(limits: FactoryLimits): boolean {
  return Boolean(limits.dailyBudget.usd);
}

export function LimitsEditor({
  limits,
  onChange,
  tuning,
  onTuningChange,
  githubLogin,
  dark = false,
}: {
  limits: FactoryLimits;
  onChange: (l: FactoryLimits) => void;
  tuning?: TuningDraft;
  onTuningChange?: (t: TuningDraft) => void;
  /** The account CodeDen uses on GitHub (always trusted), when known. */
  githubLogin?: string | null;
  dark?: boolean;
}) {
  const id = useId();
  const [authors, setAuthors] = useState(() => limits.trustedAuthors.join("\n"));
  return (
    <div className="space-y-4" data-testid="limits-editor">
      {tuning && onTuningChange && (
        <SpotCheckField
          value={tuning.spotCheckPercent}
          dark={dark}
          onChange={(spotCheckPercent) => onTuningChange({ ...tuning, spotCheckPercent })}
        />
      )}
      {!dark && (
        <div className="flex items-start gap-2.5 text-xs">
          <Switch
            checked={limits.specApproval}
            aria-label="Approve specs before building"
            onCheckedChange={(specApproval) => onChange({ ...limits, specApproval })}
            className="mt-0.5"
          />
          <span>
            Approve specs before building
            <span className="block text-3xs text-muted-foreground">
              New work waits until you approve it or ask for changes, so a misunderstood request
              doesn't turn into a build. Off: the agent starts at once.
            </span>
          </span>
        </div>
      )}
      <Field
        label="Trusted authors"
        htmlFor={`${id}-authors`}
        help={`GitHub logins, one per line. The factory only takes on issues they open${githubLogin ? `, plus @${githubLogin} (the account AgentFlow uses)` : " and the account AgentFlow uses"}. On a public repository anyone can open an issue: everyone else's are ignored until you let one in.`}
      >
        <Textarea
          id={`${id}-authors`}
          value={authors}
          placeholder={"octocat\nmy-teammate"}
          onChange={(e) => {
            setAuthors(e.target.value);
            onChange({ ...limits, trustedAuthors: parseLogins(e.target.value) });
          }}
          className="min-h-16 font-mono text-[12.5px]"
        />
      </Field>
      <BudgetFields limits={limits} onChange={onChange} />
      <div className="grid gap-3 sm:grid-cols-3">
        <Field
          label="Agents at once"
          htmlFor={`${id}-conc`}
          help="The most work the factory builds at the same time."
        >
          <NumberField
            id={`${id}-conc`}
            min={1}
            value={limits.maxConcurrentSessions}
            onChange={(maxConcurrentSessions) => onChange({ ...limits, maxConcurrentSessions })}
            className="text-[13px]"
          />
        </Field>
        <Field
          label="PRs open at most"
          htmlFor={`${id}-open-prs`}
          hint={WIP_HELP}
          help="No new build starts at this many."
        >
          <NumberField
            id={`${id}-open-prs`}
            min={1}
            value={limits.maxOpenPrs}
            onChange={(maxOpenPrs) => onChange({ ...limits, maxOpenPrs })}
            className="text-[length:var(--t-ui)]"
          />
        </Field>
        <Field
          label="Pause after failures"
          htmlFor={`${id}-fails`}
          hint="The factory pauses after this many failed merge checks or reverts in a row, so a broken setup doesn't keep spending. Resume it from the factory panel."
        >
          <NumberField
            id={`${id}-fails`}
            min={1}
            value={limits.pauseAfterConsecutiveFailures}
            onChange={(pauseAfterConsecutiveFailures) =>
              onChange({ ...limits, pauseAfterConsecutiveFailures })
            }
            className="text-[13px]"
          />
        </Field>
      </div>
      <Field
        label="Protected paths"
        htmlFor={`${id}-paths`}
        help="One glob per line, on top of the vision's protected areas. Changes there always go to you."
      >
        <Textarea
          id={`${id}-paths`}
          value={limits.protectedPaths.join("\n")}
          placeholder={"**/auth/**\ninfra/**"}
          onChange={(e) =>
            onChange({
              ...limits,
              protectedPaths: e.target.value
                .split("\n")
                .map((l) => l.trim())
                .filter(Boolean),
            })
          }
          className="min-h-20 font-mono text-[12.5px]"
        />
      </Field>
      <div className="space-y-3 border-t border-border pt-4" data-testid="merge-check-tuning">
        <div>
          <p className="text-[length:var(--t-ui)] font-medium">Pull request size</p>
          <p className="text-3xs text-muted-foreground">
            A pull request over either number stops and waits for you. Only lines and files a person
            should review count; lockfiles and generated files don't.
          </p>
        </div>
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="Most lines to review" htmlFor={`${id}-lines`}>
            <NumberField
              id={`${id}-lines`}
              min={1}
              value={limits.maxReviewableLines}
              onChange={(maxReviewableLines) => onChange({ ...limits, maxReviewableLines })}
              className="text-[length:var(--t-ui)]"
            />
          </Field>
          <Field label="Most files to review" htmlFor={`${id}-files`}>
            <NumberField
              id={`${id}-files`}
              min={1}
              value={limits.maxReviewableFiles}
              onChange={(maxReviewableFiles) => onChange({ ...limits, maxReviewableFiles })}
              className="text-[length:var(--t-ui)]"
            />
          </Field>
        </div>
      </div>
    </div>
  );
}
