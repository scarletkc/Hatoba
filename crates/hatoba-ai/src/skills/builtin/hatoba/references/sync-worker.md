# Sync Worker and self-hosted server: deploy, connect and upgrade

The sync Worker is a small Cloudflare Worker with a D1 database. The app talks only to the Worker, and both hold ciphertext only. The Cloudflare free plan usually covers personal use. The same server also runs in Docker on the user's own machine, and the app talks to it as to a Worker (Method 3). The wizard is on the Cloud Sync page (`references/sync.md`). Step 2 (**Connect**) depends on the method chosen in step 1.

## Method 1: Deploy a Worker from Hatoba

Hatoba creates the Worker and the D1 database in the user's Cloudflare account through the Cloudflare API. The user signs in to Cloudflare in the browser, or pastes an API token instead. Hatoba uses either only during the deployment: it stays in memory, is never saved, and is dropped when the wizard is left or the vault locks, when Hatoba also asks Cloudflare to end a sign-in.

Other labels: **The token needs two permissions**, **Database name**.

1. **Deploy with Your Cloudflare Account**: **Sign In to Cloudflare** opens Cloudflare in the browser, where the user allows Hatoba to manage Workers and D1 in the account. The page shows "Waiting for the sign-in in your browser…" with **Copy Link**, which copies the sign-in link to open in another browser or profile, and **Cancel**; if the browser did not open, it says "Couldn’t open your browser. Copy the link and open it in a browser." It goes on to the review by itself when the browser is done, where a Hatoba page says to continue in Hatoba. **Use an API token instead** switches to **Deploy with an API Token**, and **Sign in to Cloudflare instead** switches back. The token needs two permissions, "Account · Workers Scripts · Edit" and "Account · D1 · Edit". **Create a token in Cloudflare** opens the Cloudflare token form with both filled in. Limit Account Resources to one account and set a short expiry, or delete the token after deploying. Paste the token into **API Token**. **Account ID (optional)** is needed only for an account-owned token; for a normal token Hatoba finds the account itself (find the ID under Workers & Pages → Account Details). Then **Continue**.
2. **Review the Deployment**: choose the **Cloudflare account** if the sign-in or the token reaches several. If the account has no workers.dev subdomain yet, choose one under **workers.dev subdomain** (it becomes part of every Worker URL in the account). **Worker and database names** (expandable) default to `hatoba-sync` and `hatoba`: lowercase letters, digits and hyphens for the Worker (up to 63 characters), plus underscores for the database (up to 60). The page lists what will be created or reused. Nothing changes in the account until **Deploy**.
3. **Deploy** runs the steps with one progress row each:
   - **Check the Cloudflare account**
   - **Look for an existing Worker and database**
   - **Create the database**
   - **Create the tables**
   - **Upload the Worker**
   - **Set the setup token**
   - **Turn on the workers.dev URL**
   - **Wait for the Worker to answer**

   A step with nothing to do shows **not needed**. The run ends with **Sync Worker Deployed** or **Deployment Stopped**.

4. When the Worker is live (**Sync Worker Deployed**), **Continue** goes to the master password step (`references/sync.md`). Hatoba sets up the cloud vault itself and then deletes the Worker's setup token secret.

Safety rules: Hatoba never overwrites a Worker that is not a Hatoba sync Worker, nor a Worker that already holds a vault, nor a database that holds other data (it picks a free name such as `hatoba-2`). Existing empty Hatoba pieces from an earlier attempt are reused.

If the Worker name already holds a vault (for example one deployed from another device), the review says so and the main button is **Connect** instead of **Deploy**: nothing is deployed, and the master password step joins this device to that vault (`references/sync.md`, "Join a cloud vault"). To deploy a separate Worker instead, choose another name under **Worker and database names**. If that Worker has no workers.dev URL (the account has no subdomain, or the Worker is reachable only on a custom domain), **Connect** stays off: join it with **Connect a deployed Worker** and its URL instead.

If a step fails, the page shows the error:

- **Retry** continues from the step that failed. **Remove what Hatoba created** deletes only the Worker and database this deployment created; nothing that existed before is touched.
- A new workers.dev subdomain can take a few minutes before the Worker answers. The page then waits with **Check again**.
- A sign-in ends after about an hour. "The Cloudflare sign-in has expired." then comes with **Sign in again**, which continues the same deployment and keeps what it created.
- Error texts for sign-ins, tokens, permissions and names are in `references/troubleshooting-sync.md`.

Other labels: **Back**.

## Method 2: Connect a deployed Worker

For a Worker the user deployed with the Deploy to Cloudflare button or with wrangler. The step is titled **Deploy the Sync Worker**.

- **Deploy to Cloudflare** (**One-click deploy**) opens Cloudflare in the browser, which creates the Worker and the D1 database. Or open **Deploy manually with wrangler** and run its commands in order in the repository's `workers/sync` folder (`npm install`, `npx wrangler d1 create hatoba`, `npx wrangler d1 migrations apply hatoba --remote`, `npx wrangler secret put SETUP_TOKEN`, `npx wrangler deploy`). **Full deployment guide** opens the guide.
- Enter the **Worker URL** (for example `https://hatoba-sync.<name>.workers.dev`) and the **Setup Token** you set with `wrangler secret put SETUP_TOKEN`; it is used only for the first setup. **Test Connection** shows **Connected** with the Worker version and latency.
- A Worker without a vault needs the Setup Token to continue. If it already has a vault, **Test Connection** says "Connected · the cloud already holds a vault", no Setup Token is needed, and **Continue** leads to joining that vault (`references/sync.md`, "Join a cloud vault").

## Method 3: Self-host the sync server

For running the sync server on the user's own machine instead of Cloudflare. The step is titled **Run the Sync Server**.

- Run the command it shows on the server, with a long random string in place of `<token>`: `docker run -d --name hatoba-sync --restart unless-stopped -p 8080:8080 -v hatoba-sync:/data -e SETUP_TOKEN=<token> ghcr.io/scarletkc/hatoba-sync`. The server listens on port 8080 and keeps its data in the `hatoba-sync` volume. **Self-hosting guide** opens the guide.
- Hatoba connects only over HTTPS, except plain HTTP to the same machine (`localhost` or `127.0.0.1`), so for other devices put the server behind an HTTPS reverse proxy.
- Enter the **Server URL** (for example `https://sync.example.com`) and the **Setup Token**, the `SETUP_TOKEN` the server was started with. **Test Connection**, the Setup Token and joining a server that already holds a vault work as in Method 2.

## Method 4: Use an API Token (direct D1)

Titled **Enter an API Token**. Nothing is deployed; the app calls the D1 HTTP API directly.

Other labels: **Choose a database**.

- Enter the **Account ID** and an **API Token** that has only "Account · D1 · Edit", then **Verify Token**. Pick the **Database** (it must already exist; create one first with `wrangler d1 create hatoba`). **Edit token in Cloudflare** appears when the token lacks the D1 permission. A database that already holds a vault shows "This database already holds a vault. Continue to join it from this device."
- Such a token can usually edit every D1 database in the account. It is kept only in this device's credential store. Prefer a Worker unless that is acceptable.

## Upgrading the Worker

The app compares the Worker's version with the one it carries whenever the Cloud Sync page opens and at sync time. The status page then shows one of:

- "A sync Worker update is available": sync keeps working. **Update Worker** starts the upgrade; **Dismiss** hides the notice until the next Worker version, and **Update Worker** moves next to **Worker Version** under **Connection**.
- **Worker update required**: this version of Hatoba cannot sync with the old Worker. Sync pauses (local changes stay on the device and upload after the update) until the Worker is updated.
- **Hatoba update required**: the Worker is newer than this app supports. Update Hatoba (**Check for updates** opens Settings → About). Hatoba never replaces a newer Worker with an older one.

Other labels: **Updating the Sync Worker**, **Sync Worker Updated**, **Update Stopped**, **Check the Worker and its database**, **Update the tables**.

**Update Worker** opens **Update the Sync Worker**. **Sign In to Cloudflare** works as in Method 1; **Use an API token instead** takes a token with the same two permissions, and an Account ID if asked, before **Continue**. Enter the Worker name if the Worker uses a custom domain (otherwise it is the first part of its workers.dev URL). Check **Review the Update** (it shows the table changes and the version change), then **Update**. Progress rows follow; **Retry** continues after a failure, and the Worker keeps working meanwhile. The cloud vault and its data are not touched.

If the Worker was deployed with the Deploy to Cloudflare button, Cloudflare redeploys it from the user's repository on its next push, which undoes an in-app update. In that case update `workers/sync` in the repository by the **Upgrade steps** in the deployment guide.

A self-hosted server shows the same notices, naming the server ("A sync server update is available", **Server update required**), and **Server Version** under **Connection**. Hatoba can't update it: **Upgrade steps** opens the self-hosting guide, where the user pulls the new image and recreates the container. The data stays in its volume. **Dismiss** moves **Upgrade steps** next to **Server Version**.
