interface AfCall {
  kind: "read" | "write";
  argv: string[];
  human: boolean;
}

export function requestedAfWrites<T extends AfCall>(calls: T[]): T[] {
  return calls.filter(
    (call) =>
      call.kind === "write" &&
      (call.human || call.argv.join(" ") !== "reconcile --all --timeout 5"),
  );
}
