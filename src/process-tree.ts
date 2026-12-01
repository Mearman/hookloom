/**
 * A program started as the leader of its own process group, stopped together with everything it starts.
 */
import { type ChildProcess, spawn } from "node:child_process";

const INTERRUPTS: readonly NodeJS.Signals[] = ["SIGINT", "SIGTERM", "SIGHUP"];

function signalGroup(pid: number, signal: NodeJS.Signals): void {
  try {
    process.kill(-pid, signal);
  } catch (error) {
    /* The group ended before the signal reached it. */
    if (!(error instanceof Error && "code" in error && error.code === "ESRCH")) throw error;
  }
}

function stopListening(listener: NodeJS.SignalsListener): void {
  for (const signal of INTERRUPTS) process.removeListener(signal, listener);
}

/** Stops the process with this id and everything it started. On POSIX the process must lead its own group (spawned `detached`). A tree that has already ended is left alone. */
export function stopTree(pid: number): void {
  if (process.platform === "win32") {
    spawn("taskkill", ["/pid", String(pid), "/T", "/F"], { stdio: "ignore" });

    return;
  }
  signalGroup(pid, "SIGKILL");
}

/**
 * Passes an interrupt of this process on to the group `child` leads, which never hears the terminal's own, and then lets the interrupt take its effect here. On Windows the console already delivers it to the child.
 * @returns the function that stops passing interrupts on, to call once the child has ended.
 */
export function followInterrupts(child: ChildProcess): () => void {
  const { pid } = child;
  if (pid === undefined || process.platform === "win32") return () => undefined;
  const passOn = (signal: NodeJS.Signals): void => {
    stopListening(passOn);
    signalGroup(pid, signal);
    process.kill(process.pid, signal);
  };
  for (const signal of INTERRUPTS) process.on(signal, passOn);

  return () => {
    stopListening(passOn);
  };
}
