export type OperationKind = "read" | "write";

/**
 * Per-database operation queue.
 * Currently serializes all reads and writes in FIFO order to keep writes,
 * index updates, and read-check-write concurrency checks consistent.
 * Accepts `kind` so read-parallelization can be enabled later where supported.
 */
export class OperationQueue {
  private tail: Promise<void> = Promise.resolve();
  private pendingCount = 0;

  get pending(): number {
    return this.pendingCount;
  }

  enqueue<T>(_kind: OperationKind, fn: () => Promise<T>): Promise<T> {
    this.pendingCount += 1;
    const run = async (): Promise<T> => {
      try {
        return await fn();
      } finally {
        this.pendingCount -= 1;
      }
    };

    const next = this.tail.then(run, run);
    // Keep the chain alive regardless of whether `next` resolves or rejects.
    this.tail = next.then(
      () => undefined,
      () => undefined
    );
    return next;
  }

  async drain(): Promise<void> {
    await this.tail;
  }
}
