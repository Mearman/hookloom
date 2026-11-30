/** What one handler did. */
export interface Result {
  /** Its exit status; an HTTP handler reports 0 on success and 1 on failure. */
  readonly code: number;
  readonly stdout: string;
  readonly stderr: string;
  /** Whether it did not complete as a hook should: it could not start, timed out or failed its HTTP request. */
  readonly failed: boolean;
  readonly timedOut: boolean;
}

export const silent: Result = { code: 0, stdout: "", stderr: "", failed: false, timedOut: false };

/** The exit status with which a hook blocks the action. */
export const BLOCKING_CODE = 2;
