import { describe, expect, it } from "vitest";
import { splitSender, UserInput } from "../src";

describe("message senders", () => {
  it("rejects an unknown sender", () => {
    expect(UserInput.safeParse({ text: "hi", from: "stranger" }).success).toBe(false);
  });

  it("leaves the user's own text alone", () => {
    expect(splitSender("hello")).toEqual({ from: "user", text: "hello" });
    // Only a whole first line counts, and a recorded sender always wins.
    expect(splitSender("Message from the orchestrator: hi")).toEqual({
      from: "user",
      text: "Message from the orchestrator: hi",
    });
    expect(splitSender("Message from the orchestrator:\nhi", "user")).toEqual({
      from: "user",
      text: "Message from the orchestrator:\nhi",
    });
    expect(splitSender("Message from the orchestrator:\nhi", "pm")).toEqual({
      from: "pm",
      text: "Message from the orchestrator:\nhi",
    });
  });
});
