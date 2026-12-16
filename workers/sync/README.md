# Deploy the Hatoba sync Worker

Hatoba's sync backend is a Worker (Hono) and a D1 database running in **your own Cloudflare account**, or the same server [on your own machine with Docker](#self-host-with-docker), with no dependency on any official Hatoba server. One deployment serves one user (a single vault). The server stores only ciphertext and never sees the master password, `vault_key`, or any plaintext.

This page covers deployment, upgrades, and maintenance. The API and server behavior are in [§6.2 of the architecture and requirements](../../docs/hatoba-spec.md#62-worker-api), the security properties in [§4.4 Threat model](../../docs/hatoba-spec.md#44-threat-model) and [§4.5 Data visible to the server](../../docs/hatoba-spec.md#45-data-visible-to-the-server), and local development and testing in the [development guide](../../docs/development.md#sync-worker).

## Before you start

Deploying to Cloudflare needs a Cloudflare account. The free plan works, and personal use usually stays within its limits. To keep sync off Cloudflare, [self-host with Docker](#self-host-with-docker) instead.

There are three ways to deploy to Cloudflare:

- From Hatoba: in the Cloud Sync wizard, choose **Deploy a Worker from Hatoba**. It needs only a sign-in to Cloudflare in your browser, or a Cloudflare API token, which Hatoba uses while deploying and never stores. Hatoba creates the database, deploys the Worker, generates and later deletes the setup token, and connects to the Worker, so you need this page only for [maintenance](#maintenance). [§6.7 of the architecture and requirements](../../docs/hatoba-spec.md#67-in-app-deployment) describes each step.
- [One-click deploy](#one-click-deploy) from the browser. It also needs a GitHub or GitLab account, where Cloudflare creates your own copy of this directory.
- [Deploy with wrangler](#deploy-with-wrangler) from a clone of this repository. It needs Node.js **22 or later** (required by wrangler 4) and npm.

## Setup token

One-click deploy, wrangler, and the self-hosted server ask for a setup token. It stops someone else from initializing a freshly deployed, unconfigured Worker before you do. It is a random string that only you know, so **use a strong random value**:

```sh
# macOS / Linux / Git Bash
openssl rand -base64 32

# Any system with Node installed
node -e "console.log(require('crypto').randomBytes(32).toString('base64url'))"

# Windows PowerShell (no openssl needed)
$b = New-Object byte[] 32; [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($b); [Convert]::ToBase64String($b)
```

Save the value in your password manager. You paste it into Hatoba once, when the first device sets up sync.

## One-click deploy

The **Deploy to Cloudflare** button in Hatoba's sync wizard opens the same page as this one:

[![Deploy to Cloudflare](https://deploy.workers.cloudflare.com/button)](https://deploy.workers.cloudflare.com/?url=https://github.com/scarletkc/Hatoba/tree/main/workers/sync)

After you sign in to Cloudflare, it copies this directory into a new repository in your GitHub or GitLab account, creates the D1 database, applies the migrations, and deploys the Worker. Every later push to that repository deploys it again.

On the setup page, replace the example value of **SETUP_TOKEN** with the [setup token](#setup-token) you generated. When the deployment finishes, find the Worker's URL on its page in the Cloudflare dashboard, [check the deployment](#check-the-deployment), and [connect Hatoba](#connect-hatoba).

## Deploy with wrangler

Run every command below in this directory (`workers/sync`). They work the same in Windows PowerShell and on macOS and Linux.

### 1. Install dependencies and sign in

```sh
npm install
npx wrangler login
```

### 2. Create the D1 database

```sh
npx wrangler d1 create hatoba
```

Add `--location apac|weur|eeur|oc|wnam|enam` to pick a region near you, for example `npx wrangler d1 create hatoba --location apac`.

The command prints a `database_id`. Put it in `[[d1_databases]]` in [`wrangler.toml`](./wrangler.toml), replacing the placeholder `00000000-0000-0000-0000-000000000000`:

```toml
[[d1_databases]]
binding = "DB"                  # Do not change it, the code depends on this name
database_name = "hatoba"
database_id = "<the id that wrangler printed>"
migrations_dir = "migrations"
```

If wrangler offers to add the binding to the configuration for you, answer no and fill it in by hand. If you answered yes, make sure the configuration has no duplicate `[[d1_databases]]` section.

### 3. Create the tables (migrations)

```sh
npx wrangler d1 migrations apply hatoba --remote
```

Without `--remote`, the migrations apply only to the local development database.

### 4. Set the setup token

Store the [setup token](#setup-token) you generated as a Worker secret:

```sh
npx wrangler secret put SETUP_TOKEN
```

Paste the value when prompted. If wrangler says there is no Worker named hatoba-sync yet and asks whether to create one, answer yes. The secret never appears in `wrangler.toml` or in git.

### 5. Deploy

```sh
npx wrangler deploy
```

The output includes the Worker's URL, such as `https://hatoba-sync.<your-subdomain>.workers.dev`.

## Check the deployment

```sh
curl https://hatoba-sync.<your-subdomain>.workers.dev/v1/health
```

A JSON response with `service` set to `"hatoba-sync"` and `initialized` set to `false` means the Worker is deployed and not initialized yet. A `503 database_unavailable` means the Worker cannot reach a migrated database: with wrangler, the `database_id` from step 2 is wrong or step 3 did not run.

## Connect Hatoba

1. In Hatoba, open **Cloud Sync** in the sidebar and choose **Connect a deployed Worker**.
2. Enter the **Worker URL** and the **Setup Token**, and select **Test Connection**.
3. Follow the wizard to set or enter the master password. The first device calls `/v1/setup` to initialize the vault, then signs in and pushes every item.

To add another device, choose **Restore from Cloud** on its first launch. It needs only the Worker URL and the master password, **not** the setup token. A device that already has its own vault connects from **Cloud Sync** in the same way, without the setup token, and its data is merged into the cloud vault.

## Maintenance

With a one-click deployment, run the wrangler commands below from a clone of your own repository, after `npm install` and `npx wrangler login`. If you gave the database a different name on the setup page, use that name instead of `hatoba`. After a deployment from Hatoba, run them the same way from a clone of this repository, with the database name the wizard showed.

### After initialization (optional hardening)

Once the vault is initialized, the setup token is no longer needed. You can delete it, and `/v1/setup` then always returns `503 setup_token_not_configured`. A deployment from Hatoba deletes it for you.

```sh
npx wrangler secret delete SETUP_TOKEN
```

### Upgrade

With wrangler, from your clone of this repository:

```sh
git pull
npm install
npx wrangler d1 migrations apply hatoba --remote   # Applies only the new migrations
npx wrangler deploy
```

With a one-click deployment, copy the updated files from `workers/sync` in this repository into your own repository and push. The deployment that follows applies any new migrations before it deploys the Worker.

### Reset (discard the cloud vault)

Use this only when you are sure you want to wipe the cloud data, for example after entering something wrong during setup. Data on your devices is not affected:

```sh
npx wrangler d1 execute hatoba --remote --command "DELETE FROM sessions; DELETE FROM items; DELETE FROM meta;"
```

### Back up and inspect

```sh
npx wrangler d1 export hatoba --remote --output hatoba-backup.sql
```

The export holds only ciphertext, KDF parameters, and hashes, and a search finds no host name, password, or private key in it. This is also how you can check that the server holds only ciphertext.

## Self-host with Docker

The self-hosted server is the Worker's code running on Node.js, with SQLite in place of D1, so Hatoba syncs with it exactly as with a Worker. It needs a machine your devices can reach, Docker, and an HTTPS address: Hatoba uses plain HTTP only for `localhost`.

### Run the server

Generate a [setup token](#setup-token), then:

```sh
docker run -d --name hatoba-sync --restart unless-stopped -p 8080:8080 -v hatoba-sync:/data -e SETUP_TOKEN=<token> ghcr.io/scarletkc/hatoba-sync
```

The server listens on port 8080, keeps its database in the `hatoba-sync` volume, and applies new migrations when it starts. It reads these environment variables:

| Variable | Default | Meaning |
|---|---|---|
| `SETUP_TOKEN` | none | The setup token. Without it, `/v1/setup` returns `503 setup_token_not_configured`. |
| `PORT` | `8080` | The port to listen on. |
| `DATABASE_PATH` | `/data/hatoba-sync.db` | The SQLite database. |
| `IP_HEADER` | none | The header in which your reverse proxy passes the client's address, such as `X-Forwarded-For`. `/v1/setup`, `/v1/login`, and `/v1/recover` allow 10 requests a minute per address; without this, every request counts as coming from the proxy. |

### Put it behind HTTPS

Any reverse proxy that serves HTTPS works. For example, Caddy gets a certificate for the domain by itself:

```
sync.example.com {
	reverse_proxy 127.0.0.1:8080
}
```

Caddy passes the client's address in `X-Forwarded-For`, so add `-e IP_HEADER=X-Forwarded-For` to the `docker run` command, and let clients reach the server only through the proxy: one that reaches it directly can put any address in that header. When the proxy runs on the same machine, publish the port with `-p 127.0.0.1:8080:8080`.

```sh
curl https://sync.example.com/v1/health
```

A JSON response with `self_hosted` set to `true` and `initialized` set to `false` means the server is ready for the first device.

### Connect Hatoba to the server

In Hatoba, open **Cloud Sync** in the sidebar, choose **Self-host the sync server**, and enter the server's HTTPS URL and the setup token. The rest is as in [Connect Hatoba](#connect-hatoba).

### Update the server

Hatoba shows a notice when it comes with a newer server version than the one running, and pauses sync when the server is too old for it. Recreate the container from the new image with the same command:

```sh
docker pull ghcr.io/scarletkc/hatoba-sync
docker rm -f hatoba-sync
docker run -d --name hatoba-sync ...   # The command from "Run the server"
```

The database stays in the volume. Once the vault is initialized, you can leave out `-e SETUP_TOKEN=<token>` when you recreate the container.

### Lose or reset the data

Every device keeps the whole vault, so the server's data needs no backup. Don't bring back an older copy of it either: devices that synced after the copy was taken would skip changes made after it comes back. If the data is lost, run the server again with an empty volume and a setup token, use **Disconnect** on every device, set up sync again from the device that synced last, so that it brings the current master password and every deletion, and join from the others. An item deleted while one of them was offline comes back when that device joins, so delete it again.

To discard the cloud vault on purpose, remove the container and its volume with `docker rm -f hatoba-sync` and `docker volume rm hatoba-sync`, then run the server again with a setup token. Data on your devices is not affected.
