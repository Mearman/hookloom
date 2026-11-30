/**
 * Throttles a notice by how much it matters: pressure runs from 0 to 1, derived from a hook's own measurements, and the higher it is the sooner a session is told again.
 */
const MILLISECONDS_PER_MINUTE = 60_000;
const MINUTES_PER_HOUR = 60;
const HOURS_PER_DAY = 24;
/* Hours are easier to read than days up to two days. */
const HOURS_SHOWN_AS_HOURS = 48;

/** The wait between notices: `longest` at no pressure, shrinking evenly to `shortest` at full pressure. */
export function noticeInterval(pressure: number, shortest: number, longest: number): number {
  return shortest + (longest - shortest) * (1 - pressure);
}

/** How long something has waited, judged against how often it usually changes: a half when it has waited one typical gap, rising towards 1. */
export function agePressure(age: number, typicalGap: number): number {
  return age + typicalGap > 0 ? age / (age + typicalGap) : 0;
}

/** A compact elapsed time: minutes, then hours and minutes, then days and hours. */
export function elapsed(milliseconds: number): string {
  const minutes = Math.floor(milliseconds / MILLISECONDS_PER_MINUTE);
  if (minutes < MINUTES_PER_HOUR) return `${String(minutes)}m`;
  const hours = Math.floor(minutes / MINUTES_PER_HOUR);
  const twoDigits = (value: number): string => String(value).padStart("00".length, "0");
  if (hours < HOURS_SHOWN_AS_HOURS) return `${String(hours)}h${twoDigits(minutes % MINUTES_PER_HOUR)}m`;

  return `${String(Math.floor(hours / HOURS_PER_DAY))}d${twoDigits(hours % HOURS_PER_DAY)}h`;
}

export interface Told {
  readonly at: number;
  readonly fingerprint: string;
}

/**
 * Whether a session is due a notice. One about the same findings waits at least `sameFindingsFloor`; a changed one is told as soon as the pressure allows.
 */
export function due(told: Told | undefined, notice: { readonly fingerprint: string; readonly pressure: number; readonly now: number }, limits: { readonly shortest: number; readonly longest: number; readonly sameFindingsFloor: number }): boolean {
  if (told === undefined) return true;
  const since = notice.now - told.at;
  if (told.fingerprint === notice.fingerprint && since < limits.sameFindingsFloor) return false;

  return since >= noticeInterval(notice.pressure, limits.shortest, limits.longest);
}
