/** Applies an asynchronous step to each item in turn, each starting after the one before has finished, and resolves with their results. */
export async function inOrder<T, R>(items: readonly T[], step: (item: T) => Promise<R>): Promise<readonly R[]> {
  return items.reduce<Promise<readonly R[]>>(async (previous, item) => [...(await previous), await step(item)], Promise.resolve([]));
}
