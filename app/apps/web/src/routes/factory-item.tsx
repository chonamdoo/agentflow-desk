import { type FactoryItem, pipelineStep, type ReviewVerdict } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import {
  AlertTriangle,
  Check,
  ChevronLeft,
  CircleDot,
  Factory,
  GitPullRequest,
  Lightbulb,
  ShieldAlert,
  X,
} from "lucide-react";
import type { CSSProperties, ReactNode } from "react";
import { SectionLabel } from "@/components/common/bits";
import { StatusDot } from "@/components/common/status-dot";
import { FollowUps } from "@/components/factory/follow-ups";
import { capText } from "@/components/factory/item-cost";
import {
  CheckRow,
  CostValue,
  EarlierSessions,
  InvestigationCard,
  ItemActions,
  SessionLink,
} from "@/components/factory/item-parts";
import {
  CHECK_LABEL,
  SOURCE_LABEL,
  STAGE_LABEL,
  stepLabel,
  stopReasonText,
  TYPE_LABEL,
  workTypeName,
} from "@/components/factory/meta";
import { SpecApprovalCard } from "@/components/factory/spec-approval";
import { SpotCheckSection } from "@/components/factory/spot-check-section";
import { ItemStageDurationsSection } from "@/components/factory/stage-durations";
import { NaraFlow, type NaraFlowStep, type NaraFlowStepState, NaraNote } from "@/components/nara";
import { Skeleton } from "@/components/ui/skeleton";
import { useFactoryItem } from "@/lib/factory";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { useProject } from "@/lib/queries";
import { PageHeader } from "./page-header";

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <>
      <dt>{label}</dt>
      <dd className="text-right">{children}</dd>
    </>
  );
}

function Verdict({ review, item }: { review: ReviewVerdict; item: FactoryItem }) {
  const toneVar =
    review.verdict === "approve"
      ? "var(--done)"
      : review.verdict === "reject"
        ? "var(--failed)"
        : "var(--needs)";
  const VerdictIcon =
    review.verdict === "approve" ? Check : review.verdict === "reject" ? X : AlertTriangle;
  const yes = (ok: boolean) =>
    ok ? (
      <Check className="size-3.5 text-[var(--done)]" aria-hidden />
    ) : (
      <X className="size-3.5 text-[var(--failed)]" aria-hidden />
    );
  return (
    <div className="card p-4" data-testid="review-verdict">
      <div className="flex flex-wrap items-center gap-2 text-[13px]">
        <span className="badge capitalize" style={{ "--tone": toneVar } as CSSProperties}>
          <VerdictIcon className="size-3" aria-hidden />
          {review.verdict.replace("_", " ")}
        </span>
        <span className="text-2xs text-fg3">
          by the reviewer on {item.reviewerProvider ?? "another provider"}
          {item.reviewerNote && ` · ${item.reviewerNote}`}
        </span>
      </div>
      <p className="mt-2.5 text-[13px] leading-relaxed text-fg2">{review.summary}</p>
      <div className="mt-3 grid gap-1.5 text-2xs sm:grid-cols-3">
        <span className="flex items-center gap-1.5">
          {yes(review.vision.aligned)} Fits the vision
        </span>
        <span className="flex items-center gap-1.5">
          {yes(review.tests.adequate)}{" "}
          {review.tests.notNeeded ? "No tests needed" : "Tests adequate"}
        </span>
        <span className="flex items-center gap-1.5">
          {yes(review.security.concerns.length === 0)}{" "}
          {review.security.concerns.length
            ? `${review.security.concerns.length} security concerns`
            : "No security concerns"}
        </span>
      </div>
      {review.security.concerns.length > 0 && (
        <ul className="mt-2 list-disc pl-5 text-2xs text-[var(--failed)]">
          {review.security.concerns.map((c) => (
            <li key={c}>{c}</li>
          ))}
        </ul>
      )}
      {review.lessons.length > 0 && (
        <div className="mt-3 text-2xs" data-testid="review-lessons">
          <p className="flex items-center gap-1.5 font-medium text-fg3">
            <Lightbulb className="size-3.5" aria-hidden />{" "}
            {item.lessonsNote ? "Lessons not kept" : "Lessons recorded"}
          </p>
          {item.lessonsNote && (
            <p className="mt-0.5 text-[var(--needs)]" data-testid="review-lessons-note">
              {item.lessonsNote}
            </p>
          )}
          <ul className="mt-1 list-disc space-y-0.5 pl-5 text-fg2">
            {review.lessons.map((l) => (
              <li key={l}>{l}</li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}

export function buildItemFlowSteps(
  item: Pick<
    FactoryItem,
    | "stage"
    | "type"
    | "reason"
    | "investigation"
    | "checks"
    | "review"
    | "pr"
    | "specApproval"
    | "builderProvider"
    | "reviewerProvider"
  >,
  step: ReturnType<typeof pipelineStep>,
): NaraFlowStep[] {
  if (
    item.stage === "ignored" ||
    item.stage === "failed" ||
    item.stage === "reverted" ||
    item.stage === "rejected" ||
    step === "stopped" ||
    step === "ignored"
  ) {
    return [];
  }
  const ordered: readonly ReturnType<typeof pipelineStep>[] =
    item.type === "bug"
      ? ["intake", "reproduce", "implement", "review", "merge"]
      : item.type === "docs"
        ? ["intake", "implement", "review", "merge"]
        : ["intake", "analyze", "implement", "review", "merge"];
  const ownerOf = (node: ReturnType<typeof pipelineStep>) =>
    node === "merge"
      ? "Human / Auto"
      : node === "review"
        ? (item.reviewerProvider ?? "Reviewer")
        : node === "intake"
          ? "Factory"
          : (item.builderProvider ?? "Builder");

  if (item.stage === "merged" || item.stage === "watching") {
    return ordered.map((node) => ({
      id: node,
      label: stepLabel(node, item.type),
      owner: ownerOf(node),
      state: "ok",
    }));
  }

  if (item.stage === "backlog" || step === "queued") {
    return ordered.map((node) => ({
      id: node,
      label: stepLabel(node, item.type),
      owner: ownerOf(node),
      state: node === "intake" ? "ok" : "pending",
    }));
  }

  let activeStep: ReturnType<typeof pipelineStep> = step;
  let activeState: NaraFlowStepState = "now";
  if (item.stage === "escalated") {
    activeState = "mine";
    const allChecksPassed =
      item.checks.length > 0 &&
      item.checks.every((c) => c.state === "pass" || c.state === "skipped");
    const hasFailedOrHeldCheck =
      item.reason === "ci_red" ||
      item.reason === "protected_path" ||
      item.reason === "too_large" ||
      item.reason === "diff_incomplete" ||
      item.reason === "comment_policy" ||
      item.checks.some((c) => c.state === "fail" || c.escalate === true);
    if (!item.investigation && item.type === "bug") {
      activeStep = "reproduce";
    } else if (!item.investigation && item.type === "feature") {
      activeStep = "analyze";
    } else if (!item.pr || item.reason === "item_budget") {
      activeStep = "implement";
    } else if (hasFailedOrHeldCheck || !allChecksPassed) {
      activeStep = "review";
    } else {
      activeStep = "merge";
    }
  } else if (step === "merge") {
    activeState = "mine";
  }

  const currentIndex = ordered.indexOf(activeStep);
  return ordered.map((node, index) => {
    let state: NaraFlowStepState = "pending";
    if (currentIndex >= 0 && index < currentIndex) state = "ok";
    else if (node === activeStep) state = activeState;
    return {
      id: node,
      label: stepLabel(node, item.type),
      owner: ownerOf(node),
      state,
    };
  });
}

export function FactoryItemPage({ projectId, itemId }: { projectId: string; itemId: string }) {
  useI18n();
  const project = useProject(projectId);
  const { data, error } = useFactoryItem(projectId, itemId);
  if (!data && error) return <div className="p-8 text-sm text-fg3">{error.message}</div>;
  if (!data || !project) return <Skeleton className="m-6 h-64 rounded-xl" />;
  const { item, cost } = data;
  const cap = capText(cost);
  const stage = STAGE_LABEL[item.stage];
  const step = pipelineStep(item);
  const met = new Map(item.review?.criteria.map((c) => [c.criterion, c]) ?? []);
  const passedCount = item.checks.filter((c) => c.state === "pass").length;
  const skippedCount = item.checks.filter((c) => c.state === "skipped").length;
  const boundaryCount = item.checks.filter(
    (c) => c.name === "protected_paths" && (c.state === "fail" || c.escalate === true),
  ).length;
  const failedCount = item.checks.filter(
    (c) =>
      c.state === "fail" && !(c.name === "protected_paths" && (c.state === "fail" || c.escalate)),
  ).length;

  return (
    <>
      <PageHeader
        icon={<Factory />}
        title={
          <span className="flex items-center gap-1.5">
            <Link
              to="/projects/$projectId"
              params={{ projectId }}
              className="flex items-center text-fg3 hover:text-fg"
            >
              <ChevronLeft className="size-4" /> {project.name}
            </Link>
            <span className="text-fg4">/</span> {item.title}
          </span>
        }
        meta={
          <span className="flex items-center gap-1.5" data-testid="factory-item-stage">
            <StatusDot tone={stage.tone} /> {stage.label}
            {item.type && (
              <span className="text-fg3">
                · {TYPE_LABEL[item.type]} pipeline · {stepLabel(step, item.type)}
              </span>
            )}
          </span>
        }
      />
      <div className="min-h-0 flex-1 overflow-y-auto scroll-pb-14 scroll-thin">
        <div className="mx-auto grid w-full max-w-6xl gap-6 px-6 pt-6 pb-14 lg:grid-cols-[minmax(0,1fr)_300px]">
          <div className="min-w-0 space-y-5">
            {(item.reason || item.note) && item.trust !== "untrusted" && (
              <div className="rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--needs)_36%,transparent)] bg-[color-mix(in_oklch,var(--needs)_8%,var(--s1))] px-3.5 py-2.5 text-2xs text-fg2">
                {stopReasonText(item.stage, item.reason) ?? item.note}
              </div>
            )}
            {item.trust !== "trusted" && (
              <div className="flex items-start gap-2 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--refusal)_40%,transparent)] bg-[color-mix(in_oklch,var(--refusal)_10%,var(--s1))] px-3.5 py-2.5 text-2xs text-fg2">
                <ShieldAlert
                  className="mt-px size-3.5 shrink-0 text-[var(--refusal)]"
                  aria-hidden
                />
                <span>
                  {item.trust === "untrusted"
                    ? `@${item.author ?? "unknown"} is not a trusted author, so the factory ignores this issue. Let it in only if you want it done; a person then merges the result.`
                    : `Let in by ${item.admittedBy === "pm" ? "the PM" : "you"} from an untrusted author: it is never merged automatically.`}
                </span>
              </div>
            )}
            {(() => {
              const flowSteps = buildItemFlowSteps(item, step);
              if (flowSteps.length > 1) {
                return (
                  <section className="rounded-[var(--r-lg)] bg-[var(--card)] p-3 shadow-[var(--lift-1)]">
                    <NaraFlow steps={flowSteps} />
                  </section>
                );
              }
              if (
                item.stage === "failed" ||
                item.stage === "reverted" ||
                item.stage === "rejected"
              ) {
                return (
                  <NaraNote
                    tone="failed"
                    title={stage.label}
                    reason={stopReasonText(item.stage, item.reason) ?? item.note ?? undefined}
                  />
                );
              }
              return null;
            })()}
            <section>
              <SectionLabel className="mb-2">The issue</SectionLabel>
              <p className="text-[13px] leading-relaxed whitespace-pre-wrap text-fg2">
                {item.summary || item.title}
              </p>
            </section>
            <InvestigationCard item={item} />
            {item.acceptanceCriteria.length > 0 && (
              <section>
                <SectionLabel className="mb-2">Acceptance criteria</SectionLabel>
                <ul className="space-y-1.5">
                  {item.acceptanceCriteria.map((c) => {
                    const r = met.get(c);
                    return (
                      <li key={c} className="flex items-start gap-2 text-[13px]">
                        {r ? (
                          r.met ? (
                            <Check
                              className="mt-0.5 size-3.5 shrink-0 text-[var(--done)]"
                              aria-hidden
                            />
                          ) : (
                            <X
                              className="mt-0.5 size-3.5 shrink-0 text-[var(--failed)]"
                              aria-hidden
                            />
                          )
                        ) : (
                          <span className="mt-1.5 size-1.5 shrink-0 rounded-full bg-fg4" />
                        )}
                        <span>
                          {c}
                          {r?.note && <span className="block text-2xs text-fg3">{r.note}</span>}
                        </span>
                      </li>
                    );
                  })}
                </ul>
              </section>
            )}
            <SpecApprovalCard item={item} projectId={projectId} />
            {item.stage !== "ignored" && (
              <section>
                <SectionLabel className="mb-2">
                  Merge checks · {passedCount} passed
                  {skippedCount > 0 && `, ${skippedCount} skipped`}
                  {boundaryCount > 0 && `, ${boundaryCount} authority boundary`}
                  {failedCount > 0 && `, ${failedCount} failed`}
                </SectionLabel>
                {item.checks.length === 0 ? (
                  <p className="text-2xs text-fg3">
                    Checks run once the builder opens a pull request:{" "}
                    {Object.values(CHECK_LABEL).join(", ")}.
                  </p>
                ) : (
                  <div className="lst" data-testid="item-checks">
                    {item.checks.map((c) => (
                      <CheckRow key={c.name} check={c} />
                    ))}
                  </div>
                )}
              </section>
            )}
            {item.review && (
              <section>
                <SectionLabel className="mb-2">Independent review</SectionLabel>
                <Verdict review={item.review} item={item} />
              </section>
            )}
            <SpotCheckSection item={item} projectId={projectId} />
            <FollowUps item={item} projectId={projectId} mode={project.autonomyMode} />
          </div>
          <aside className="card space-y-3.5 self-start p-4">
            <ItemActions item={item} projectId={projectId} />
            <dl className="kv gap-y-2">
              <Fact label="Source">
                {SOURCE_LABEL[item.source]}
                {item.area && ` · ${item.area.replace("_", " ")}`}
              </Fact>
              <Fact label="Pipeline">
                {item.type || item.workType
                  ? workTypeName(item.workType ?? item.type)
                  : "Not classified yet"}
                {item.classification && (
                  <span className="text-fg3"> · by {item.classification.by}</span>
                )}
              </Fact>
              <Fact label="Author">
                {item.author ? `@${item.author}` : "—"}
                <span className="text-fg3"> · {item.trust}</span>
              </Fact>
              {item.score !== null && <Fact label="Priority">{item.score.toFixed(2)}</Fact>}
              <Fact label="Work key">
                <code className="font-mono text-2xs">{item.workKey}</code>
              </Fact>
              <Fact label="Issue">
                {item.issue ? (
                  <button
                    type="button"
                    className="inline-flex items-center gap-1 text-fg underline decoration-[var(--line-2)] underline-offset-2 hover:decoration-current"
                    onClick={() => item.issue && platform.openExternal(item.issue.url)}
                  >
                    <CircleDot className="size-3" />#{item.issue.number}
                  </button>
                ) : (
                  "—"
                )}
              </Fact>
              <Fact label="Pull request">
                {item.pr ? (
                  <button
                    type="button"
                    className="inline-flex items-center gap-1 text-fg underline decoration-[var(--line-2)] underline-offset-2 hover:decoration-current"
                    onClick={() => item.pr && platform.openExternal(item.pr.url)}
                  >
                    <GitPullRequest className="size-3" />#{item.pr.number} · {item.pr.state}
                  </button>
                ) : (
                  "—"
                )}
              </Fact>
              <Fact label="Builder">
                <SessionLink id={item.builderSessionId} label={item.builderProvider ?? "session"} />
              </Fact>
              <Fact label="Reviewer">
                <SessionLink
                  id={item.reviewerSessionId}
                  label={item.reviewerProvider ?? "session"}
                />
              </Fact>
              <Fact label="Revise rounds">{item.attempts}</Fact>
              <Fact label="Cost">
                <CostValue cost={cost} />
              </Fact>
              {cap && <Fact label="Spend cap">{cap}</Fact>}
              {item.mergeSha && (
                <Fact label="Merge commit">
                  <code className="font-mono text-2xs">{item.mergeSha.slice(0, 10)}</code>
                </Fact>
              )}
              {item.revertOf && (
                <Fact label="Reverts">
                  <Link
                    to="/projects/$projectId/factory/$itemId"
                    params={{ projectId, itemId: item.revertOf }}
                    className="text-fg underline decoration-[var(--line-2)] underline-offset-2 hover:decoration-current"
                  >
                    the original item
                  </Link>
                </Fact>
              )}
            </dl>
            <EarlierSessions item={item} />
            <ItemStageDurationsSection
              stageDurations={data.stageDurations ?? []}
              totalDurationMs={data.totalDurationMs ?? null}
            />
            <div className="space-y-1 border-t border-[var(--line)] pt-3 text-3xs text-fg4">
              <p>Found {ago(item.createdAt, "en")}</p>
              {item.mergedAt && <p>Merged {ago(item.mergedAt, "en")}</p>}
              {item.finishedAt && <p>Finished {ago(item.finishedAt, "en")}</p>}
            </div>
          </aside>
        </div>
      </div>
    </>
  );
}
