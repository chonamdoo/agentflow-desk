export class FakeBroadcastChannel {
  static open = new Set<FakeBroadcastChannel>();
  static created = 0;
  static reset() {
    FakeBroadcastChannel.open.clear();
    FakeBroadcastChannel.created = 0;
  }
  onmessage: ((event: MessageEvent) => void) | null = null;
  onmessageerror: ((event: MessageEvent) => void) | null = null;
  constructor(readonly name: string) {
    FakeBroadcastChannel.created += 1;
    FakeBroadcastChannel.open.add(this);
  }
  postMessage(data: unknown) {
    for (const peer of [...FakeBroadcastChannel.open])
      if (peer !== this && peer.name === this.name)
        peer.onmessage?.(new MessageEvent("message", { data }));
  }
  close() {
    FakeBroadcastChannel.open.delete(this);
  }
}
