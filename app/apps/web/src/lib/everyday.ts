import type { EverydayLens, SessionMode } from "@codeden/contracts";

export interface EverydayLensOption {
  id: EverydayLens;
  label: string;
  description: string;
}

export const EVERYDAY_LENS_OPTIONS: readonly EverydayLensOption[] = [
  {
    id: "free_brainstorm",
    label: "Free Brainstorm",
    description: "Divergent angles and analogies without flattery.",
  },
  {
    id: "devils_advocate",
    label: "Devil's Advocate",
    description: "Red-team assumptions, blind spots, and counter-positions.",
  },
  {
    id: "decision_2x2",
    label: "Decision 2x2",
    description: "Criteria, 2x2 trade-off matrix, and next-fact call.",
  },
  {
    id: "writing_planning",
    label: "Writing / Planning",
    description: "Sharp outlines, memos, and clean Markdown plans.",
  },
  {
    id: "life_career_ops",
    label: "Life / Career / Ops",
    description: "First-principles strategy and 48-hour next actions.",
  },
];

export const EVERYDAY_MODE_OPTIONS: ReadonlyArray<{
  id: Exclude<SessionMode, "code">;
  label: string;
}> = [
  { id: "ideation", label: "Ideation" },
  { id: "general", label: "General" },
  { id: "doc", label: "Doc" },
];

export function everydayLensLabel(lens: EverydayLens | null | undefined): string | null {
  if (!lens) return null;
  return EVERYDAY_LENS_OPTIONS.find((item) => item.id === lens)?.label ?? lens;
}
