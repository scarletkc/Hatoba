# Statistics Worker

Counts the [usage statistics](../../PRIVACY.md#usage-statistics) that Hatoba's apps send, in the project's own Cloudflare account. Users don't deploy it: the Worker each user deploys for sync is in [`workers/sync`](../sync/README.md).

It keeps one row per day with the day's totals, and never a report by itself. Whatever a report names that isn't in [`src/values.json`](src/values.json) is not counted, so nobody can store text of their own here.

## Test

Run every command on this page in this directory (`workers/telemetry`). They need Node.js 24 or later, or 22.19 and later in version 22.

```sh
npm install
npm run typecheck
npm test
```

## Deploy

The first time, sign in, create the database, and put the `database_id` it prints in `wrangler.toml`:

```sh
npx wrangler login
npx wrangler d1 create hatoba-telemetry
```

Then, and after every change:

```sh
npm run deploy
```

It applies the migrations and deploys the Worker to `telemetry.hatoba.fog.moe`. Cloudflare creates the DNS record and a certificate for that name by itself, and no other DNS record may use the name. The certificate takes a few minutes the first time, and once it works, https://telemetry.hatoba.fog.moe opens the privacy policy.

Deploy before releasing a version of the app that sends something new, or the new values aren't counted. The address is built into every released app, so it has to stay.

## Read the statistics

```sh
npm run stats                 # The last 7 days
npm run stats -- --days 30
```

- **Devices per day, week, and month** are the reports of a day, and the reports of a week or month that say they are the first.
- **Everything a report says of its device**, such as its system or how long Hatoba has been in use there, counts reports. Over several days, a device used every day weighs more than one used once.
- **Features, AI providers, and server systems** count days of use, not how often something was used that day.

## Limits

- A report writes one row, and a day stops counting at `MAX_REPORTS_PER_DAY` in `src/count.ts`, which limits how much is written to the database each day.
- One IP address can send 20 reports a minute, counted by each Cloudflare location for itself. The address is not stored, and Workers Logs stay off in `wrangler.toml` for the same reason.
