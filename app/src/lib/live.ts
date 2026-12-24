// When a Live Update looks for changes, and when it gives up. The work itself is in
// src-tauri/src/live.rs.

/** What the backend found; see `Looked` there. */
export type Looked = { state: "same" | "ready" | "later" } | { state: "failed"; reason: string };

/** The wait before the first look, and after one that had to be put off. */
export const SOON_MS = 10_000;
const LONGEST_MS = 5 * 60_000;
/** This many failures in a row, and only a Rescan helps. */
const GIVE_UP = 3;

export interface Pace {
  /** Until the next look. */
  wait: number;
  failures: number;
  /** Set once it has given up. */
  stopped: string | null;
}

export const START: Pace = { wait: SOON_MS, failures: 0, stopped: null };

/** What to do after a look that took `ms`. At most a twentieth of the time goes into
 * looking, so a big, busy drive is looked at less often. */
export function pace(before: Pace, found: Looked, ms: number): Pace {
  const wait = Math.min(LONGEST_MS, Math.max(SOON_MS, ms * 20));
  if (found.state !== "failed") return { wait, failures: 0, stopped: null };
  const failures = before.failures + 1;
  return { wait, failures, stopped: failures >= GIVE_UP ? found.reason : null };
}
