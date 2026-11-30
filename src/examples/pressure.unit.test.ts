import { describe, expect, it } from "vitest";
import { agePressure, due, elapsed, noticeInterval } from "./pressure.ts";

const SHORTEST = 10;
const LONGEST = 100;
const FLOOR = 1000;
const FULL = 1;
const LOW = 0.2;
const HIGH = 0.8;
/* Moments relative to a first notice at the start: inside the wait at no pressure, past the shortest wait, past the longest, and far beyond any. */
const START = 1000;
const INSIDE = START + LONGEST / 2;
const PAST_SHORTEST = START + SHORTEST + 1;
const PAST_LONGEST = PAST_SHORTEST + LONGEST;
const LONG_AFTER = START * START * START;
/* For findings under a floor: past the throttle but inside the floor, then a change, and the same again before and after the floor. */
const PAST_THROTTLE = START + LONGEST + LONGEST;
const CHANGED = PAST_THROTTLE + LONGEST;
const CHANGED_AGAIN = CHANGED + LONGEST + LONGEST;
const PAST_FLOOR = CHANGED + FLOOR + LONGEST;
const GAP = 100;
const HALF = 0.5;
const OLDER = GAP * SHORTEST;
const FASTER = GAP / SHORTEST;
const SLOWER = GAP * SHORTEST;

/* A session's record of what it was told, asked one notice at a time. */
function session(sameFindingsFloor: number) {
  let told: { at: number; fingerprint: string } | undefined;

  return (fingerprint: string, now: number, pressure = 0): boolean => {
    const answer = due(told, { fingerprint, now, pressure }, { shortest: SHORTEST, longest: LONGEST, sameFindingsFloor });
    if (answer) told = { at: now, fingerprint };

    return answer;
  };
}

describe("throttling a notice", () => {
  it("waits longest at no pressure and shortest at full pressure", () => {
    expect(noticeInterval(0, SHORTEST, LONGEST)).toBe(LONGEST);
    expect(noticeInterval(FULL, SHORTEST, LONGEST)).toBe(SHORTEST);
    expect(noticeInterval(LOW, SHORTEST, LONGEST)).toBeGreaterThan(noticeInterval(HIGH, SHORTEST, LONGEST));
  });

  it("is due once per interval and sooner under pressure", () => {
    const told = session(0);
    expect([told("a", START), told("a", INSIDE), told("a", PAST_SHORTEST, FULL), told("a", PAST_LONGEST), told("a", LONG_AFTER)]).toEqual([true, false, true, true, true]);
  });

  it("tells unchanged findings once per floor and changed ones as soon as the throttle allows", () => {
    const told = session(FLOOR);
    expect([told("a", START), told("a", PAST_THROTTLE), told("b", CHANGED), told("b", CHANGED_AGAIN), told("b", PAST_FLOOR)]).toEqual([true, false, true, false, true]);
  });

  it("holds findings changed inside the throttle and tells them later", () => {
    const told = session(FLOOR);
    expect([told("a", START), told("b", INSIDE), told("b", PAST_LONGEST)]).toEqual([true, false, true]);
  });
});

describe("judging how long something has waited", () => {
  it("is half after one typical gap, nothing at no age, and rises with age and with pace", () => {
    expect(agePressure(GAP, GAP)).toBe(HALF);
    expect(agePressure(0, GAP)).toBe(0);
    expect(agePressure(GAP, GAP)).toBeLessThan(agePressure(OLDER, GAP));
    expect(agePressure(GAP, FASTER)).toBeGreaterThan(agePressure(GAP, SLOWER));
  });

  /* A minute and a half, three hours and two minutes, three days and two hours. */
  it.each(Object.entries({ "1m": 90_000, "3h02m": 10_920_000, "3d02h": 266_400_000 }))("writes %s", (text, milliseconds) => {
    expect(elapsed(milliseconds)).toBe(text);
  });
});
