import type { Activity } from "./Activity";
import { formatAppName } from "./appName.ts";

export const CATEGORY_KANJI: Record<string, string> = {
  FOCUS: "専",
  BUILD: "作",
  STUDY: "学",
  READ: "読",
  LANGUAGE: "語",
  PERSONAL: "己",
};

const CATEGORY_RULES: Array<[string, RegExp]> = [
  [
    "LANGUAGE",
    /\b(language|french|spanish|german|japanese|italian|chinese|korean|arabic|vocab|vocabulary|grammar|duolingo|anki|translation|english)\b/i,
  ],
  ["READ", /\b(read|reading|book|books|novel|literature|essay|poetry|kindle)\b/i],
  [
    "STUDY",
    /\b(study|studying|learn|learning|research|revise|revision|course|lecture|homework|exam|medical|medicine|math|physics|chemistry|biology|science|thesis)\b/i,
  ],
  [
    "BUILD",
    /\b(build|building|code|coding|program|programming|develop|development|software|engineering|project|design|write|writing|draw|drawing|compose|composing)\b/i,
  ],
  [
    "PERSONAL",
    /\b(personal|journal|journaling|plan|planning|meditate|meditation|exercise|workout|health|gym|admin|chores|budget|reflect|reflection)\b/i,
  ],
];

export function categoryFor(name: string) {
  const match = CATEGORY_RULES.find(([, pattern]) => pattern.test(name));
  return match ? match[0] : "FOCUS";
}

export function kanjiForCategory(category: string) {
  return CATEGORY_KANJI[category] ?? "心";
}

export function pad2(value: number) {
  return String(value).padStart(2, "0");
}

export function formatClock(totalSeconds: number) {
  const safe = Math.max(0, Math.floor(totalSeconds));
  return `${pad2(Math.floor(safe / 60))}:${pad2(safe % 60)}`;
}

export function pluralize(count: number, singular: string) {
  return `${count} ${singular}${count === 1 ? "" : "s"}`;
}

/** Short stand-in for the prototype's note line, built from real allowlist data. */
export function accessPreview(activity: Activity) {
  if (activity.allowed_apps.length > 0) {
    const shown = activity.allowed_apps
      .slice(0, 3)
      .map((app) => formatAppName(app))
      .join(", ");
    const extra = activity.allowed_apps.length - 3;
    return extra > 0 ? `${shown} +${extra} more` : shown;
  }
  if (activity.allowed_websites.length > 0) {
    const shown = activity.allowed_websites.slice(0, 2).join(", ");
    const extra = activity.allowed_websites.length - 2;
    return extra > 0 ? `${shown} +${extra} more` : shown;
  }
  return "No apps allowed — everything else closes.";
}

export function describeActivity(activity: Activity) {
  const appPart =
    activity.allowed_apps.length > 0
      ? pluralize(activity.allowed_apps.length, "allowed app")
      : "no allowed apps";
  const sitePart =
    activity.allowed_websites.length > 0
      ? pluralize(activity.allowed_websites.length, "allowed website")
      : "no allowed websites";
  return `Runs with ${appPart} and ${sitePart}.`;
}
