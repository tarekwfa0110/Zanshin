import test from "node:test";
import assert from "node:assert/strict";
import type { Activity, SessionHistoryEntry } from "../src/Activity.ts";
import {
  parseTypicalTimeToMinutes,
  recommendActivities,
  timeFitScore,
  nowFitScore,
} from "../src/recommender.ts";

function makeActivity(id: number, name: string, typical_time: string, duration = 45): Activity {
  return {
    id,
    name,
    typical_time,
    duration_minutes: duration,
    allowed_apps: [],
    allowed_websites: [],
  };
}

function entry(
  activity: Activity,
  endedAt: Date,
  completed = true,
  sessionId = `s-${activity.id}-${endedAt.getTime()}`,
): SessionHistoryEntry {
  const started = new Date(endedAt.getTime() - 30 * 60_000);
  return {
    session_id: sessionId,
    activity_id: activity.id,
    activity_name: activity.name,
    started_at: Math.floor(started.getTime() / 1000),
    ended_at: Math.floor(endedAt.getTime() / 1000),
    planned_end_at: Math.floor(endedAt.getTime() / 1000),
    completed,
    violations: [],
  };
}

test("parses typical_time strictly", () => {
  assert.equal(parseTypicalTimeToMinutes("09:30"), 570);
  assert.equal(parseTypicalTimeToMinutes("00:00"), 0);
  assert.equal(parseTypicalTimeToMinutes("23:59"), 1439);
  assert.equal(parseTypicalTimeToMinutes("24:00"), null);
  assert.equal(parseTypicalTimeToMinutes("09:60"), null);
  assert.equal(parseTypicalTimeToMinutes("09:30:00"), null);
  assert.equal(parseTypicalTimeToMinutes("ab:cd"), null);
});

test("time fit uses a Gaussian and wraps around midnight", () => {
  assert.equal(timeFitScore(540, 540), 1);
  const near = timeFitScore(540, 570);
  const far = timeFitScore(540, 720);
  assert.ok(near > far);
  assert.ok(near < 1);
  // 23:50 and 00:10 are 20 minutes apart, not 23h20m.
  assert.ok(timeFitScore(23 * 60 + 50, 10) > 0.97);
  assert.equal(timeFitScore(null, 540), 0);
});

test("now fit prefers durations that fit the remaining day", () => {
  assert.equal(nowFitScore(30, 120), 1);
  assert.equal(nowFitScore(120, 120), 1);
  assert.ok(nowFitScore(180, 120) < 1);
  assert.equal(nowFitScore(240, 120), 0);
  assert.equal(nowFitScore(60, 0), 0);
});

test("ranks the activity matching the current time first and explains why", () => {
  const morning = makeActivity(1, "Morning study", "09:00");
  const evening = makeActivity(2, "Evening reading", "20:00");
  const now = new Date(2026, 0, 15, 9, 0, 0);

  const ranked = recommendActivities([evening, morning], [], { now });
  assert.equal(ranked[0].activity.id, 1);
  assert.equal(ranked[0].reason, "Usual at this time");
  assert.ok(ranked[0].score > ranked[1].score);
});

test("penalizes the category done most recently", () => {
  const focusA = makeActivity(1, "Deep work A", "09:00");
  const focusB = makeActivity(2, "Deep work B", "09:00");
  const study = makeActivity(3, "Math study", "09:00");
  const now = new Date(2026, 0, 15, 9, 0, 0);
  const history = [entry(focusA, new Date(2026, 0, 15, 8, 30, 0))];

  const ranked = recommendActivities([focusA, focusB, study], history, { now });
  const studyRank = ranked.find((item) => item.activity.id === 3)!;
  const focusBRank = ranked.find((item) => item.activity.id === 2)!;
  assert.equal(studyRank.breakdown.variety, 1);
  assert.equal(focusBRank.breakdown.variety, 0);
  assert.ok(studyRank.score > focusBRank.score);
});

test("rewards completion over abandoned sessions", () => {
  const reliable = makeActivity(1, "Reliable", "09:00");
  const flaky = makeActivity(2, "Flaky", "09:00");
  const now = new Date(2026, 0, 15, 9, 0, 0);
  const past = new Date(2026, 0, 5, 9, 0, 0);
  const history = [
    entry(reliable, past, true),
    entry(flaky, past, false, "flaky-1"),
  ];

  const ranked = recommendActivities([reliable, flaky], history, { now });
  assert.ok(ranked[0].activity.id === 1);
  assert.ok(ranked[0].breakdown.history > ranked[1].breakdown.history);
});

test("mentions how long ago a session ran when history dominates", () => {
  const activity = makeActivity(1, "Rare study", "03:00", 60);
  const now = new Date(2026, 0, 15, 14, 0, 0);
  const history = [entry(activity, new Date(2026, 0, 5, 9, 0, 0))];

  const [result] = recommendActivities([activity], history, { now });
  assert.equal(result.reason, "Not done in 10 days");
});

test("excludes the just-finished activity unless it is the only one", () => {
  const first = makeActivity(1, "Morning study", "09:00");
  const second = makeActivity(2, "Evening reading", "20:00");
  const now = new Date(2026, 0, 15, 9, 0, 0);

  const ranked = recommendActivities([first, second], [], {
    now,
    justFinishedActivityId: 1,
  });
  assert.deepEqual(
    ranked.map((item) => item.activity.id),
    [2],
  );

  const single = recommendActivities([first], [], {
    now,
    justFinishedActivityId: 1,
  });
  assert.deepEqual(
    single.map((item) => item.activity.id),
    [1],
  );
});

test("uses deterministic tie-breaks by name then id", () => {
  const now = new Date(2026, 0, 15, 9, 0, 0);
  const alpha = makeActivity(1, "alpha", "09:00");
  const beta = makeActivity(2, "Beta", "09:00");
  const duplicate = makeActivity(3, "Alpha", "09:00");

  const ranked = recommendActivities([beta, duplicate, alpha], [], { now });
  assert.deepEqual(
    ranked.map((item) => item.activity.id),
    [1, 3, 2],
  );
});
