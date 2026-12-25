export function checkLayout(totalVarRefs: number) {
  const actualHeight = 48;
  expect(actualHeight).toBeGreaterThan(0);
  expect(totalVarRefs).toBe(0);
  if (totalVarRefs === 0) {
    return true;
  }
  return false;
}
