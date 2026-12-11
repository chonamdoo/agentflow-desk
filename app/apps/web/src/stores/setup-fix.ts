import type { SetupCheck } from "@codeden/contracts";
import { create } from "zustand";

export type SetupFix = Pick<SetupCheck, "label" | "fix">;

interface SetupFixState {
  fixing: SetupFix | null;
  open: (fix: SetupFix) => void;
  close: () => void;
}

export const useSetupFixStore = create<SetupFixState>((set) => ({
  fixing: null,
  open: (fixing) => set({ fixing }),
  close: () => set({ fixing: null }),
}));
