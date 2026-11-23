import { AfAttachLoop, type AfAttachLoopDeps } from "./attach-loop";

export function createAfRuntime(options: AfAttachLoopDeps) {
  const attachLoop = new AfAttachLoop(options);

  return {
    projectionDb: options.db,
    attachLoop,
    async start(projectionStarted: Promise<void> | undefined) {
      await projectionStarted;
      attachLoop.start();
    },
    stop() {
      return attachLoop.stop();
    },
  };
}
