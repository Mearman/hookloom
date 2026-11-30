/**
 * One migration at a time: a directory is created in a single step on every platform, so whoever creates it holds the lock.
 */
import { mkdirSync, rmSync } from "node:fs";
import { dirname } from "node:path";

export class LockedError extends Error {}

export function withLock<T>(path: string, work: () => T): T {
  mkdirSync(dirname(path), { recursive: true });
  try {
    mkdirSync(path);
  } catch (error) {
    if (!(error instanceof Error && "code" in error && error.code === "EEXIST")) throw error;
    throw new LockedError(`another hookloom is changing these files; if none is running, remove ${path}`);
  }
  try {
    return work();
  } finally {
    rmSync(path, { recursive: true });
  }
}
