type OneShotDeltaListener = (delta: string) => void;

const listenersByRequestId = new Map<string, Set<OneShotDeltaListener>>();

export function subscribeOneShotDelta(
  oneShotRequestId: string,
  listener: OneShotDeltaListener,
): () => void {
  let set = listenersByRequestId.get(oneShotRequestId);
  if (!set) {
    set = new Set<OneShotDeltaListener>();
    listenersByRequestId.set(oneShotRequestId, set);
  }
  set.add(listener);
  return () => {
    const current = listenersByRequestId.get(oneShotRequestId);
    if (!current) return;
    current.delete(listener);
    if (current.size === 0) {
      listenersByRequestId.delete(oneShotRequestId);
    }
  };
}

export function publishOneShotDelta(oneShotRequestId: string, text: string): void {
  if (!text) return;
  const set = listenersByRequestId.get(oneShotRequestId);
  if (!set || set.size === 0) return;
  for (const listener of [...set]) {
    try {
      listener(text);
    } catch (err) {
      console.error("one-shot-delta-bus: listener error", err);
    }
  }
}
