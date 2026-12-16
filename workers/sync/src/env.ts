import type { SessionScope } from "./config";

export interface Bindings {
  DB: D1Database;
  /** Secret set with `wrangler secret put SETUP_TOKEN`; absent until configured. */
  SETUP_TOKEN?: string;
  /** Workers Rate Limiting binding; absent in some local setups, in which case limiting is skipped. */
  AUTH_LIMITER?: RateLimit;
  /** Set by the self-hosted server (`node/`), which `/v1/health` reports so the app offers no deploy. */
  SELF_HOSTED?: boolean;
}

export interface SessionInfo {
  tokenHash: string;
  deviceId: string;
  scope: SessionScope;
}

export interface AppEnv {
  Bindings: Bindings;
  Variables: { session: SessionInfo };
}
