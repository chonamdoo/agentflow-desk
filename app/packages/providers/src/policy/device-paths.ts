const DEVICE = /^(?:[\\/]{2}[?.]|\\\?\?)[\\/](?:([a-z]:(?:[\\/]|$))|unc[\\/])/i;

export function fromDevicePath(value: string): string {
  const match = DEVICE.exec(value);
  if (!match) return value;
  const rest = value.slice(match[0].length);
  return match[1] ? match[1] + rest : `\\\\${rest}`;
}
