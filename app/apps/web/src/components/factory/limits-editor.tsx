import {
  type FactoryLimits,
  type FactoryTuning,
  MAX_FACTORY_FIX_ATTEMPTS,
  NO_SIZE_LIMIT,
} from "@codeden/contracts";
import { useId, useState } from "react";
import { Field } from "@/components/automations/form-bits";
import { NumberField } from "@/components/common/number-field";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { BudgetFields } from "./budget-fields";
import { WIP_HELP } from "./meta";
import { PostMergeWatchEditor } from "./post-merge-watch";
import { SpotCheckField } from "./spot-check-tuning";

export type TuningDraft = Pick<FactoryTuning, "learnFromReviews" | "spotCheckPercent">;

export function tuningDraft(t: FactoryTuning): TuningDraft {
  return { learnFromReviews: t.learnFromReviews, spotCheckPercent: t.spotCheckPercent };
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

const DEFAULT_MAIN_CI_WATCH_SECONDS = 7200;

function sizeLimit(limit: number): number | null {
  return limit === NO_SIZE_LIMIT ? null : limit;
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
  githubLogin?: string | null;
  dark?: boolean;
}) {
  const id = useId();
  const watchAvailable = isCapabilityAvailable(useCapabilities(), "factory.regression_watch");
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
              New work waits until you approve it, so a misunderstood request doesn't turn into a
              build. Off: the agent starts at once.
            </span>
          </span>
        </div>
      )}
      <Field
        label="Trusted authors"
        htmlFor={`${id}-authors`}
        help={`GitHub logins, one per line. The factory only takes on issues they open${githubLogin ? `, plus @${githubLogin} (the account Nara uses)` : " and the account Nara uses"}. On a public repository anyone can open an issue: everyone else's are ignored until you let one in.`}
      >
        <Textarea
          id={`${id}-authors`}
          value={authors}
          placeholder={"octocat\nmy-teammate"}
          onChange={(e) => {
            setAuthors(e.target.value);
            onChange({ ...limits, trustedAuthors: parseLogins(e.target.value) });
          }}
          className="min-h-16 font-mono text-[length:var(--t-2xs)]"
        />
      </Field>
      <BudgetFields limits={limits} onChange={onChange} />
      <div className="grid gap-3 sm:grid-cols-3">
        <Field
          label="Agents at once"
          htmlFor={`${id}-conc`}
          help="The swarm: builders, reviewers and the scout share it."
        >
          <NumberField
            id={`${id}-conc`}
            min={1}
            value={limits.maxConcurrentSessions}
            onChange={(maxConcurrentSessions) => onChange({ ...limits, maxConcurrentSessions })}
            className="text-[length:var(--t-ui)]"
          />
        </Field>
        <Field
          label="Pause after failures"
          htmlFor={`${id}-fails`}
          hint="The factory pauses after this many failed items or red-CI holds in a row, so a broken setup doesn't keep spending. Other holds do not count toward this streak. Resume it from the factory panel."
        >
          <NumberField
            id={`${id}-fails`}
            min={1}
            value={limits.pauseAfterConsecutiveFailures}
            onChange={(pauseAfterConsecutiveFailures) =>
              onChange({ ...limits, pauseAfterConsecutiveFailures })
            }
            className="text-[length:var(--t-ui)]"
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
            max={NO_SIZE_LIMIT}
            value={limits.maxOpenPrs}
            onChange={(maxOpenPrs) => onChange({ ...limits, maxOpenPrs })}
            className="text-[length:var(--t-ui)]"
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
          className="min-h-20 font-mono text-[length:var(--t-2xs)]"
        />
      </Field>
      <div className="space-y-3 border-t border-border pt-4" data-testid="merge-check-tuning">
        <div>
          <p className="text-[length:var(--t-ui)] font-medium">Merge checks</p>
          <p className="text-3xs text-muted-foreground">
            What a pull request must meet before it is ready to merge.
          </p>
        </div>
        <div className="grid gap-3 sm:grid-cols-2">
          <Field
            label="Largest change (lines)"
            htmlFor={`${id}-lines`}
            help="Lockfiles and generated files don't count. Leave empty for no limit."
          >
            <NumberField
              id={`${id}-lines`}
              optional
              min={1}
              max={NO_SIZE_LIMIT}
              value={sizeLimit(limits.maxReviewableLines)}
              placeholder="No limit"
              onChange={(lines) =>
                onChange({ ...limits, maxReviewableLines: lines ?? NO_SIZE_LIMIT })
              }
              className="text-[length:var(--t-ui)]"
            />
          </Field>
          <Field
            label="Most files changed"
            htmlFor={`${id}-files`}
            help="Leave empty for no limit."
          >
            <NumberField
              id={`${id}-files`}
              optional
              min={1}
              max={NO_SIZE_LIMIT}
              value={sizeLimit(limits.maxReviewableFiles)}
              placeholder="No limit"
              onChange={(files) =>
                onChange({ ...limits, maxReviewableFiles: files ?? NO_SIZE_LIMIT })
              }
              className="text-[length:var(--t-ui)]"
            />
          </Field>
        </div>
        <p className="text-3xs text-muted-foreground">
          A pull request over either number stops and waits for you.
        </p>
      </div>
      <div className="grid gap-3 sm:grid-cols-2">
        <Field
          label="Revise rounds"
          htmlFor={`${id}-fixes`}
          hint="When a reviewer asks for changes, the builder revises the pull request at most this many times. After that the item stops and waits for you. 0: it waits for you at once."
        >
          <NumberField
            id={`${id}-fixes`}
            min={0}
            max={MAX_FACTORY_FIX_ATTEMPTS}
            value={limits.maxFixAttempts}
            onChange={(maxFixAttempts) => onChange({ ...limits, maxFixAttempts })}
            className="text-[length:var(--t-ui)]"
          />
        </Field>
        <Field
          label="Watch main CI (minutes)"
          htmlFor={`${id}-watch`}
          hint="After a merge with post-merge watch enabled, how long the factory watches signals. A confirmed failure pauses the factory and prepares a draft revert pull request when conditions pass for you to review and merge."
        >
          <NumberField
            id={`${id}-watch`}
            min={1}
            value={Math.max(
              1,
              Math.round((limits.mainCiWatchSeconds ?? DEFAULT_MAIN_CI_WATCH_SECONDS) / 60),
            )}
            onChange={(minutes) =>
              onChange({ ...limits, mainCiWatchSeconds: Math.max(1, Math.round(minutes)) * 60 })
            }
            data-testid="factory-post-merge-duration"
            className="text-[length:var(--t-ui)]"
          />
        </Field>
      </div>
      {tuning && onTuningChange && (
        <div className="flex items-start gap-2.5 text-xs">
          <Switch
            checked={tuning.learnFromReviews}
            aria-label="Learn from reviews"
            onCheckedChange={(learnFromReviews) => onTuningChange({ ...tuning, learnFromReviews })}
            className="mt-0.5"
          />
          <span>
            Learn from reviews
            <span className="block text-3xs text-muted-foreground">
              Reviewers record general lessons, and new builders and reviewers get them in their
              briefs. Off: none are asked for, kept or briefed.
            </span>
          </span>
        </div>
      )}
      {watchAvailable && <PostMergeWatchEditor limits={limits} onChange={onChange} />}
    </div>
  );
}
