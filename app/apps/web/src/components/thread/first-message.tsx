import { type Session, UserInput, type UserInputInit } from "@codeden/contracts";
import { useMemo, useState } from "react";
import { UserMessage } from "./messages";
import { WorkingCard } from "./working-card";

/**
 * The first message of a session started from the New session draft, shown the moment the
 * draft becomes the session and laid out as the transcript lays it out, while the worktree is
 * prepared and the turn starts. The transcript's own turn replaces it.
 */
export function FirstMessage({
  input,
  status,
}: {
  input: UserInputInit;
  /** The session's status: a note says what it waits for while it is starting or queued. */
  status: Session["status"];
}) {
  const [startedAt] = useState(() => Date.now());
  const stepLabel =
    status === "starting"
      ? "작업 공간 준비하는 중"
      : status === "queued"
        ? "앞선 작업 끝날 차례 기다리는 중"
        : null;
  const item = useMemo(
    () => ({
      id: "first-message",
      kind: "user_message" as const,
      status: "completed" as const,
      input: UserInput.parse(input),
    }),
    [input],
  );
  return (
    <div className="min-h-0 flex-1 overflow-y-auto scroll-thin [scrollbar-gutter:stable]">
      <div
        className="mx-auto w-full max-w-[46rem] space-y-4 px-6 pt-6 pb-10 wrap-break-word"
        data-testid="first-message"
      >
        <UserMessage item={item} />
        {stepLabel ? (
          <WorkingCard
            stage="thinking"
            status={status === "queued" ? "waiting" : "running"}
            startedAt={startedAt}
            steps={[
              {
                id: "first-message-step",
                label: stepLabel,
                status: status === "queued" ? "skipped" : "running",
                icon: "think",
              },
            ]}
            testId="first-message-working"
          />
        ) : null}
      </div>
    </div>
  );
}
