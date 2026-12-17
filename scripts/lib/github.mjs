import { appendFileSync } from "node:fs";

export function githubClient(token, { userAgent, baseUrl } = {}) {
  const base = (baseUrl || process.env.GITHUB_API_URL || "https://api.github.com").replace(/\/+$/, "");

  async function request(method, path, body, { missingOk = false } = {}) {
    const headers = {
      Authorization: `Bearer ${token}`,
      Accept: "application/vnd.github+json",
      "X-GitHub-Api-Version": "2022-11-28",
      ...(userAgent ? { "User-Agent": userAgent } : {}),
      ...(body != null ? { "Content-Type": "application/json" } : {}),
    };
    const res = await fetch(`${base}${path}`, {
      method,
      headers,
      body: body != null ? JSON.stringify(body) : undefined,
    });
    if (missingOk && res.status === 404) return null;
    if (!res.ok) throw new Error(`${method} ${path}: HTTP ${res.status} ${await res.text()}`);
    return res.status === 204 ? null : res.json();
  }

  async function all(path) {
    const items = [];
    for (let page = 1; ; page++) {
      const batch = await request("GET", `${path}${path.includes("?") ? "&" : "?"}per_page=100&page=${page}`);
      items.push(...batch);
      if (batch.length < 100) return items;
    }
  }

  return { request, all };
}

/** Prints a step's output, and sets it when the step runs in GitHub Actions. */
export function setOutput(name, value) {
  const output = `${name}=${value}`;
  console.log(output);
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `${output}\n`);
}
