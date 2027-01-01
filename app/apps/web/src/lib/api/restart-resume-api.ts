import { z } from "zod";

export const ResumableSessionsSchema = z.object({
  sessions: z.array(z.object({ id: z.string() })),
});

export interface RestartResumeApi {
  isResumable(sessionId: string): Promise<boolean>;
  resume(sessionId: string): Promise<void>;
}
