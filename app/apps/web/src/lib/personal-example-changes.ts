import { serverOrigin } from "@/lib/api";

type ExampleListener = (accountId: string | null) => void;

const listeners = new Set<ExampleListener>();
let channel: BroadcastChannel | null = null;

function openChannel() {
  if (typeof BroadcastChannel === "undefined") return null;
  try {
    return new BroadcastChannel(`agentflow.personal-examples:${serverOrigin}`);
  } catch {
    return null;
  }
}

function notify(accountId: string | null) {
  for (const listener of [...listeners]) listener(accountId);
}

export function onPersonalExamplesChanged(listener: ExampleListener) {
  listeners.add(listener);
  if (!channel) {
    channel = openChannel();
    if (channel) {
      channel.onmessage = () => notify(null);
      channel.onmessageerror = () => notify(null);
    }
  }
  return () => {
    listeners.delete(listener);
    if (listeners.size) return;
    channel?.close();
    channel = null;
  };
}

export function announcePersonalExamplesChanged(accountId: string) {
  notify(accountId);
  const target = channel ?? openChannel();
  if (!target) return;
  try {
    target.postMessage(null);
  } catch (error) {
    reportError(error);
  } finally {
    if (target !== channel) target.close();
  }
}
