export function noAutoMaintenanceOverrides(
  env: Record<string, string | undefined>,
): Record<string, string> {
  const rawCount = Number.parseInt(env.GIT_CONFIG_COUNT ?? "", 10);
  const count = Number.isInteger(rawCount) && rawCount > 0 ? rawCount : 0;
  const hasEntry = (key: string, value: string): boolean => {
    for (let i = count - 1; i >= 0; i -= 1) {
      if (env[`GIT_CONFIG_KEY_${i}`]?.toLowerCase() === key) {
        return env[`GIT_CONFIG_VALUE_${i}`] === value;
      }
    }
    return false;
  };
  const additions: Array<[string, string]> = [];
  if (!hasEntry("maintenance.auto", "false")) additions.push(["maintenance.auto", "false"]);
  if (!hasEntry("gc.auto", "0")) additions.push(["gc.auto", "0"]);
  if (additions.length === 0) return {};
  const overrides: Record<string, string> = {};
  let idx = count;
  for (const [key, value] of additions) {
    overrides[`GIT_CONFIG_KEY_${idx}`] = key;
    overrides[`GIT_CONFIG_VALUE_${idx}`] = value;
    idx += 1;
  }
  overrides.GIT_CONFIG_COUNT = String(idx);
  return overrides;
}

export function withNoAutoMaintenanceEnv(
  env: Record<string, string | undefined>,
): Record<string, string | undefined> {
  const overrides = noAutoMaintenanceOverrides(env);
  return Object.keys(overrides).length === 0 ? env : { ...env, ...overrides };
}
