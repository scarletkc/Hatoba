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

const MAX_BODY_BYTES = 4096;

/** For someone who finds the address in a firewall's log and opens it. */
const ABOUT = "https://github.com/scarletkc/Hatoba/blob/main/PRIVACY.md#usage-statistics";

const answer = (status: number) => new Response(null, { status });

async function readReport(request: Request): Promise<string[] | null> {
  let bytes = 0;
  const limit = new TransformStream<Uint8Array, Uint8Array>({
    transform(chunk, controller) {
      bytes += chunk.byteLength;
      if (bytes > MAX_BODY_BYTES) controller.error(new Error("too long"));
      else controller.enqueue(chunk);
    },
  });
  try {
    return counters(await new Response(request.body?.pipeThrough(limit)).json());
  } catch {
    return null;
  }
}

export default {
  async fetch(request, env): Promise<Response> {
    const { pathname } = new URL(request.url);
    if (pathname === "/" && ["GET", "HEAD"].includes(request.method)) return Response.redirect(ABOUT, 302);
    if (pathname !== "/v1/report") return answer(404);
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
