import { create } from "zustand";

interface FailoverNoticesState {
  readonly epoch: number;
  readonly clear: () => void;
}

export const useFailoverNoticesStore = create<FailoverNoticesState>()((set) => ({
  epoch: 0,
  clear: () => set((s) => ({ epoch: s.epoch + 1 })),
}));
