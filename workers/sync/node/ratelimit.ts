/**
 * Counts like the Workers Rate Limiting binding: fixed windows aligned to the clock, forgotten
 * when the window ends.
 */
export class MemoryRateLimit {
  private window = 0;
  private readonly counts = new Map<string, number>();

  constructor(
    private readonly limitPerWindow: number,
    private readonly periodMs: number,
  ) {}

  async limit({ key }: { key: string }): Promise<{ success: boolean }> {
    const window = Math.floor(Date.now() / this.periodMs);
    if (window !== this.window) {
      this.window = window;
      this.counts.clear();
    }
    const count = (this.counts.get(key) ?? 0) + 1;
    this.counts.set(key, count);
    return { success: count <= this.limitPerWindow };
  }
}
