import { errorMessage } from "../services/errors";
import { AfAttachLoop, type AfAttachLoopDeps } from "./attach-loop";
import { ProjectionDb } from "./projection-db";
import { Projector } from "./projector";

export function createAfRuntime(
  options: Omit<AfAttachLoopDeps, "db"> & { home: string; userHome: string },
) {
  const { home, userHome, invoker, log, ...workerDeps } = options;
  const projectionDb = ProjectionDb.forHome(home);
  const shutdown = new AbortController();
  const projector = new Projector({
    db: projectionDb,
    cwd: userHome,
    invoke: (call) => invoker.af({ ...call, signal: call.signal ?? shutdown.signal }),
    onError: (error) => log?.(`af projector: ${errorMessage(error)}`),
  });
  const attachLoop = new AfAttachLoop({ ...workerDeps, log, invoker, db: projectionDb });

  return {
    projectionDb,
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
