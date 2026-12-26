import { create } from "zustand";

interface FactoryGuideState {
  open: boolean;
  /** The section to show first (a heading anchor such as "the-merge-queue"), or the top. */
  section: string | null;
  opener: HTMLElement | null;
  /** Opens the guide, at `section` when given. */
  show: (section?: string, opener?: HTMLElement | null) => void;
  hide: () => void;
  restoreOpener: (event: Event) => void;
}

/** The "How the factory loop works" sheet: one per window, opened from anywhere. Not persisted. */
export const useFactoryGuideStore = create<FactoryGuideState>()((set, get) => ({
  open: false,
  section: null,
  opener: null,
  show: (section, opener) =>
    set({
      open: true,
      section: section ?? null,
      opener:
        opener ??
        (typeof document !== "undefined" && document.activeElement instanceof HTMLElement
          ? document.activeElement
          : null),
    }),
  hide: () => set({ open: false }),
  restoreOpener: (event) => {
    const opener = get().opener;
    set({ opener: null });
    if (opener?.isConnected) {
      event.preventDefault();
      opener.focus();
    }
  },
}));
