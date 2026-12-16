import "./runtime";
import { createServer, type IncomingMessage, type Server } from "node:http";
import { getRequestListener } from "@hono/node-server";
import app from "../src/index";
import type { Bindings } from "../src/env";
import type { SqliteD1 } from "./database";
import { MemoryRateLimit } from "./ratelimit";

/** `AUTH_LIMITER` in wrangler.toml: 10 requests per 60 seconds for each IP and endpoint. */
const AUTH_LIMIT = 10;
const AUTH_PERIOD_MS = 60_000;

export interface ServerOptions {
  db: SqliteD1;
  setupToken?: string;
  /**
   * A header in which a reverse proxy passes the client's address, such as `X-Real-IP`. Without
   * it, every request counts as coming from the proxy.
   */
  ipHeader?: string;
}

export function createBindings(db: SqliteD1, setupToken?: string): Bindings {
  return {
    DB: db as unknown as D1Database,
    SETUP_TOKEN: setupToken,
    AUTH_LIMITER: new MemoryRateLimit(AUTH_LIMIT, AUTH_PERIOD_MS) as unknown as RateLimit,
    SELF_HOSTED: true,
  };
}

/** The last address in the header is the one the nearest proxy added. */
function clientIp(incoming: IncomingMessage, ipHeader: string | undefined): string {
  if (ipHeader) {
    const value = incoming.headers[ipHeader.toLowerCase()];
    const last = (Array.isArray(value) ? value.join(",") : value)?.split(",").at(-1)?.trim();
    if (last) return last;
  }
  return incoming.socket.remoteAddress ?? "unknown";
}

/**
 * The Worker keys its rate limits by `CF-Connecting-IP`, which Cloudflare sets. Here the server
 * sets it, replacing any that the client sent, so a client cannot pick its own key.
 */
function setConnectingIp(incoming: IncomingMessage, ip: string): void {
  const raw = incoming.rawHeaders;
  for (let i = raw.length - 2; i >= 0; i -= 2) {
    if (raw[i]!.toLowerCase() === "cf-connecting-ip") raw.splice(i, 2);
  }
  raw.push("CF-Connecting-IP", ip);
  incoming.headers["cf-connecting-ip"] = ip;
}

export function createSyncServer(options: ServerOptions): Server {
  const bindings = createBindings(options.db, options.setupToken);
  const listener = getRequestListener((request) => app.fetch(request, bindings));
  return createServer((incoming, outgoing) => {
    setConnectingIp(incoming, clientIp(incoming, options.ipHeader));
    void listener(incoming, outgoing);
  });
}
