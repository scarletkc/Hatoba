/**
 * Counts Hatoba's usage statistics (README.md). The app sends at most one report per UTC day,
 * and this adds what it says to that day's row, value by value.
 */
import { count } from "./count";
import { counters } from "./report";

export interface Env {
  DB: D1Database;
  LIMITER: RateLimit;
}

const MAX_BODY_LENGTH = 4096;

const answer = (status: number) => new Response(null, { status });

async function readReport(request: Request): Promise<string[] | null> {
  const body = await request.text();
  if (body.length > MAX_BODY_LENGTH) return null;
  try {
    return counters(JSON.parse(body));
  } catch {
    return null;
  }
}

export default {
  async fetch(request, env): Promise<Response> {
    if (new URL(request.url).pathname !== "/v1/report") return answer(404);
    if (request.method !== "POST") return answer(405);
    const { success } = await env.LIMITER.limit({ key: request.headers.get("CF-Connecting-IP") ?? "unknown" });
    if (!success) return answer(429);
    const keys = await readReport(request);
    if (!keys) return answer(400);
    // A full day answers like any other, so that the app doesn't send the report again.
    await count(env.DB, keys, new Date().toISOString().slice(0, 10));
    return answer(204);
  },
} satisfies ExportedHandler<Env>;
