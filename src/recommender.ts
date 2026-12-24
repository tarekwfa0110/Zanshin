import type { Activity, SessionHistoryEntry } from "./Activity.ts";
import { categoryFor } from "./tatami.ts";

/** Weights for the transparent v1 recommendation score (sum to 1). */
export const WEIGHTS = {
  time: 0.45,
  now: 0.2,
  history: 0.25,
  variety: 0.1,
} as const;

/** Standard deviation, in minutes, of the Gaussian fit around typical_time. */
export const TIME_SIGMA_MINUTES = 90;

const MINUTES_PER_DAY = 24 * 60;
const RECENCY_HORIZON_DAYS = 7;

export type Recommendation = {
  activity: Activity;
  score: number;
  reason: string;
  breakdown: {
    time: number;
    now: number;
    history: number;
    variety: number;
  };
};

export type RecommendOptions = {
  now?: Date;
  justFinishedActivityId?: number | null;
};

export function parseTypicalTimeToMinutes(value: string): number | null {
  const [hoursText, minutesText, extra] = value.split(":");
  if (extra !== undefined) return null;
  const hours = Number(hoursText);
  const minutes = Number(minutesText);

  if (
    Number.isNaN(hours) ||
    Number.isNaN(minutes) ||
    hours < 0 ||
    hours > 23 ||
    minutes < 0 ||
    minutes > 59
  ) {
    return null;
  }

  return hours * 60 + minutes;
}

function circularMinuteDistance(first: number, second: number) {
  const difference = Math.abs(first - second);
  return Math.min(difference, MINUTES_PER_DAY - difference);
}

export function timeFitScore(typicalMinutes: number | null, nowMinutes: number) {
  if (typicalMinutes === null) return 0;
  const distance = circularMinuteDistance(typicalMinutes, nowMinutes);
  return Math.exp(-0.5 * (distance / TIME_SIGMA_MINUTES) ** 2);
}

export function nowFitScore(durationMinutes: number, minutesLeftToday: number) {
  const available = Math.max(1, minutesLeftToday);
  if (durationMinutes <= available) return 1;
  // Linear falloff: twice the remaining time scores 0.
  return Math.max(0, 1 - (durationMinutes - available) / available);
}

type ActivityHistoryStats = {
  count: number;
  completed: number;
  lastEndedAt: number | null;
};

function historyStats(history: SessionHistoryEntry[]) {
  const byActivity = new Map<number, ActivityHistoryStats>();
  let lastEntry: SessionHistoryEntry | null = null;

  for (const entry of history) {
    const stats = byActivity.get(entry.activity_id) ?? {
      count: 0,
      completed: 0,
      lastEndedAt: null,
    };
    stats.count += 1;
    if (entry.completed) stats.completed += 1;
    stats.lastEndedAt = Math.max(stats.lastEndedAt ?? 0, entry.ended_at);
    byActivity.set(entry.activity_id, stats);

    if (
      lastEntry === null ||
      entry.ended_at > lastEntry.ended_at ||
      (entry.ended_at === lastEntry.ended_at &&
        entry.started_at > lastEntry.started_at)
    ) {
      lastEntry = entry;
    }
  }

  return { byActivity, lastEntry };
}

function formatReason(
  activity: Activity,
  stats: ActivityHistoryStats | undefined,
  daysSinceLast: number | null,
  nowScore: number,
  minutesLeftToday: number,
  timeScore: number,
  varietyScore: number,
  historyContributions: {
    recency: number;
    frequency: number;
    completion: number;
    score: number;
  },
) {
  const weighted = {
    time: WEIGHTS.time * timeScore,
    now: WEIGHTS.now * nowScore,
    history: WEIGHTS.history * historyContributions.score,
    variety: WEIGHTS.variety * varietyScore,
  };

  const top = (["history", "time", "now", "variety"] as const).reduce((best, key) =>
    weighted[key] > weighted[best] ? key : best,
  );

  if (top === "time") {
    return timeScore >= 0.6 ? "Usual at this time" : "Near your usual time";
  }
  if (top === "now") {
    if (activity.duration_minutes <= 30) return "Short session";
    return activity.duration_minutes <= minutesLeftToday
      ? "Fits the rest of today"
      : "Best remaining fit today";
  }
  if (top === "variety") {
    return "Different from your last session";
  }

  if (!stats || stats.count === 0) {
    return "New activity";
  }
  const { recency, frequency, completion } = historyContributions;
  if (recency >= frequency && recency >= completion) {
    if (daysSinceLast !== null && daysSinceLast >= 1) {
      const days = Math.floor(daysSinceLast);
      return days === 1 ? "Not done since yesterday" : `Not done in ${Math.floor(days)} days`;
    }
    return "Due for another session";
  }
  if (frequency >= completion) {
    return "You come back to this often";
  }
  if (stats.completed === stats.count) {
    return "Always completed";
  }
  return `Completed ${stats.completed} of ${stats.count}`;
}

function historyComponents(
  stats: ActivityHistoryStats | undefined,
  daysSinceLast: number | null,
  maxFrequency: number,
) {
  if (!stats || stats.count === 0) {
    return {
      recency: 1,
      frequency: 0,
      completion: 0.5,
      score: 0.4 + 0.5 * 0.3,
    };
  }
  const recency =
    daysSinceLast === null
      ? 1
      : Math.min(1, Math.max(0, daysSinceLast) / RECENCY_HORIZON_DAYS);
  const completion = stats.completed / stats.count;
  const frequency = maxFrequency > 0 ? stats.count / maxFrequency : 0;
  return {
    recency,
    frequency,
    completion,
    score: recency * 0.4 + frequency * 0.3 + completion * 0.3,
  };
}

function scoreActivity(
  activity: Activity,
  now: Date,
  stats: ActivityHistoryStats | undefined,
  maxFrequency: number,
  lastCategory: string | null,
): Recommendation {
  const nowMinutes = now.getHours() * 60 + now.getMinutes();
  const minutesLeftToday = Math.max(0, MINUTES_PER_DAY - nowMinutes);
  const typicalMinutes = parseTypicalTimeToMinutes(activity.typical_time);
  const time = timeFitScore(typicalMinutes, nowMinutes);
  const nowFit = nowFitScore(activity.duration_minutes, minutesLeftToday);

  let daysSinceLast: number | null = null;
  if (stats?.lastEndedAt != null) {
    const secondsSince = Math.max(0, now.getTime() / 1000 - stats.lastEndedAt);
    daysSinceLast = secondsSince / 86_400;
  }
  const history = historyComponents(stats, daysSinceLast, maxFrequency);

  const category = categoryFor(activity.name);
  const variety = lastCategory !== null && category === lastCategory ? 0 : 1;

  const score =
    WEIGHTS.time * time +
    WEIGHTS.now * nowFit +
    WEIGHTS.history * history.score +
    WEIGHTS.variety * variety;

  return {
    activity,
    score,
    reason: formatReason(
      activity,
      stats,
      daysSinceLast,
      nowFit,
      minutesLeftToday,
      time,
      variety,
      history,
    ),
    breakdown: {
      time,
      now: nowFit,
      history: history.score,
      variety,
    },
  };
}

/**
 * Rank activities with the transparent weighted scorer. Deterministic
 * tie-breaks: score descending, then name (case-insensitive), then id.
 * The activity that just finished is excluded unless it is the only option.
 */
export function recommendActivities(
  activities: Activity[],
  history: SessionHistoryEntry[],
  options: RecommendOptions = {},
): Recommendation[] {
  const now = options.now ?? new Date();
  const { byActivity, lastEntry } = historyStats(history);

  let candidates = activities;
  const justFinished = options.justFinishedActivityId ?? null;
  if (justFinished !== null && activities.length > 1) {
    const filtered = activities.filter((activity) => activity.id !== justFinished);
    if (filtered.length > 0) candidates = filtered;
  }

  let maxFrequency = 0;
  for (const activity of candidates) {
    maxFrequency = Math.max(maxFrequency, byActivity.get(activity.id)?.count ?? 0);
  }

  const lastCategory = lastEntry
    ? categoryFor(lastEntry.activity_name)
    : null;

  return candidates
    .map((activity) =>
      scoreActivity(
        activity,
        now,
        byActivity.get(activity.id),
        maxFrequency,
        lastCategory,
      ),
    )
    .sort((first, second) => {
      if (second.score !== first.score) return second.score - first.score;
      const byName = first.activity.name.localeCompare(second.activity.name, undefined, {
        sensitivity: "base",
      });
      if (byName !== 0) return byName;
      return first.activity.id - second.activity.id;
    });
}
