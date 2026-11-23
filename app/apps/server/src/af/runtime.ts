import { AfAttachLoop, type AfAttachLoopDeps } from "./attach-loop";
import type { Projector } from "./projector";

export function createAfRuntime({
  projector,
  shutdown,
  ...attachDeps
}: AfAttachLoopDeps & { projector: Projector; shutdown: AbortController }) {
  const attachLoop = new AfAttachLoop(attachDeps);

  return {
    projectionDb: attachDeps.db,
    attachLoop,
    async start() {
      await projector.start();
      attachLoop.start();
    },
    stop() {
      projector.stop();
      shutdown.abort();
      return attachLoop.stop();
    },
  };
}
