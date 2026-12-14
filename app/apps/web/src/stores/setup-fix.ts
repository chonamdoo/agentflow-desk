import type { SetupCheck, SetupStatus } from "@codeden/contracts";
import { create } from "zustand";

export type SetupFix = Pick<SetupCheck, "label" | "fix">;

interface SetupFixState {
  fixing: SetupFix | null;
  onRechecked?: (status: SetupStatus) => void;
  open: (fix: SetupFix, onRechecked?: SetupFixState["onRechecked"]) => void;
  close: () => void;
}

export const useSetupFixStore = create<SetupFixState>((set) => ({
  fixing: null,
  open: (fixing, onRechecked) => set({ fixing, onRechecked }),
  close: () => set({ fixing: null, onRechecked: undefined }),
}));
