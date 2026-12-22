import type { FactoryLimits, FactoryTuning } from "@codeden/contracts";
import { useId, useState } from "react";
import { Field } from "@/components/automations/form-bits";
import { NumberField } from "@/components/common/number-field";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { BudgetFields } from "./budget-fields";
import { WIP_HELP } from "./meta";
import { SpotCheckField } from "./spot-check-tuning";

export type SpotCheckTuning = Pick<FactoryTuning, "spotCheckPercent">;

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

/**
 * Factory settings (§10.1): only what the server stores in the project's `limits` and reads on
 * the next pass of the loop, plus the spot-check share.
 */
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
  tuning?: SpotCheckTuning;
  onTuningChange?: (t: SpotCheckTuning) => void;
  /** The account CodeDen uses on GitHub (always trusted), when known. */
  githubLogin?: string | null;
  /** The project is (or becomes) a dark factory. */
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
          onChange={(spotCheckPercent) => onTuningChange({ spotCheckPercent })}
        />
      )}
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
            A feature stops after Analyze until you approve its spec or ask for changes, so a
            misunderstood request costs a short spec instead of a build and a review. Off: the agent
            builds its spec at once.
          </span>
        </span>
      </div>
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
          help="The most builds that run at the same time."
        >
          <NumberField
            id={`${id}-conc`}
            min={1}
            value={limits.maxConcurrentSessions}
            onChange={(maxConcurrentSessions) => onChange({ ...limits, maxConcurrentSessions })}
            className="text-[13px]"
          />
        </Field>
        <Field label="PRs open at most" htmlFor={`${id}-open-prs`} hint={WIP_HELP}>
          <NumberField
            id={`${id}-open-prs`}
            min={1}
            value={limits.maxOpenPrs}
            onChange={(maxOpenPrs) => onChange({ ...limits, maxOpenPrs })}
            className="text-[13px]"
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
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label="Largest change (lines)" htmlFor={`${id}-lines`}>
          <NumberField
            id={`${id}-lines`}
            min={1}
            value={limits.maxReviewableLines}
            onChange={(maxReviewableLines) => onChange({ ...limits, maxReviewableLines })}
            className="t-ui"
          />
        </Field>
        <Field label="Most files changed" htmlFor={`${id}-files`}>
          <NumberField
            id={`${id}-files`}
            min={1}
            value={limits.maxReviewableFiles}
            onChange={(maxReviewableFiles) => onChange({ ...limits, maxReviewableFiles })}
            className="t-ui"
          />
        </Field>
      </div>
      <p className="text-3xs text-muted-foreground">
        A pull request over either limit waits for you instead of being marked ready to merge.
      </p>
    </div>
  );
}
