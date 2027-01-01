import { increment } from "../Counter"

test("increment increments number by 1", () => {
  expect(increment(0)).toBe(1)
  expect(increment(41)).toBe(42)
})
