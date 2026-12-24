import { afterEach, beforeEach, vi } from "vitest";
import { useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";

beforeEach(() => {
  useTranscriptsStore.setState({ byId: {} });
  useLayoutStore.setState({ childThread: null, rightOpen: false, rightSheetOpen: false });
  if (!Element.prototype.scrollTo) {
    Element.prototype.scrollTo = () => {};
  }
  vi.spyOn(window, "scrollTo").mockImplementation(() => {});
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(800);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(800);
});

afterEach(() => {
  vi.restoreAllMocks();
});
