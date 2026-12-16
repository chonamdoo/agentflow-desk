import { z } from "zod";

const count = z.int().nonnegative();
const commit = z.string().regex(/^[a-f0-9]{40}$/i);
const digest = z.string().regex(/^[a-f0-9]{64}$/i);
const bucket = z.object({ eligible: count, direct: count, upper: count });
const ratio = z
  .object({
    numerator: count,
    denominator: count,
    ratio: z.number().min(0).max(1).nullable(),
  })
  .refine(
    ({ numerator, denominator, ratio }) =>
      numerator <= denominator &&
      (denominator === 0
        ? ratio === null
        : ratio !== null && Math.abs(numerator / denominator - ratio) < 1e-9),
  );
const score = z.object({
  recall: ratio,
  spot_recall: ratio,
  clean_false_alarm_n3: ratio,
  format_compliance: ratio,
  total_cases: count,
  excluded_from_recall_cases: count,
});
const feedback = z.object({
  true_defect: count,
  false_positive: count,
  non_reviewable_escape: count,
  unclear: count,
});

export const ProjectReviewOutcomes = z.object({
  at: count.max(8640000000000),
  head: commit,
  stats: z.object({ small: bucket, large: bucket, pending: count }),
  feedback,
  needs_case: count,
  links_checked: count,
  review_score: score.nullable(),
  model_scores: z
    .object({
      project: z.string().min(1),
      seal: digest,
      models: z.record(
        z.string(),
        z.object({
          provider: z.string().min(1),
          model: z.string().min(1),
          run: digest,
          at: count.max(8640000000000),
          score,
        }),
      ),
    })
    .nullable(),
  candidates: z
    .array(
      z.object({
        origin: commit,
        fix: commit,
        days: z.number().nonnegative(),
        via_inner_merge: z.boolean(),
        owner_verdict: feedback.keyof().nullable(),
      }),
    )
    .max(10),
});
export type ProjectReviewOutcomes = z.infer<typeof ProjectReviewOutcomes>;
