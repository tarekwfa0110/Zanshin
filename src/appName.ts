const KNOWN_APP_NAMES = new Map<string, string>([
  ["arc", "Arc"],
  ["brave", "Brave"],
  ["chrome", "Google Chrome"],
  ["code", "Visual Studio Code"],
  ["firefox", "Firefox"],
  ["msedge", "Microsoft Edge"],
  ["opera", "Opera"],
]);

/** Formats an executable value for display without the `.exe` suffix. */
export function formatAppName(value: string): string {
  const trimmed = value.trim();
  if (!trimmed) return value;
  const stem = trimmed.toLowerCase().endsWith(".exe")
    ? trimmed.slice(0, -4).trim()
    : trimmed;
  if (!stem) return trimmed;
  const known = KNOWN_APP_NAMES.get(stem.toLowerCase());
  if (known) return known;
  return `${stem.charAt(0).toUpperCase()}${stem.slice(1)}`;
}
