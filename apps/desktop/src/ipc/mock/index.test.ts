import { afterEach, describe, expect, it } from "vitest";
import { commands } from "../bindings";
import type { AuthKind, EventMap, SerialHostInput, SignInLink, SignInPageInput } from "../types";
import { createMockApi } from "./index";

const SIGN_IN_PAGE: SignInPageInput = {
  lang: "en",
  dark: false,
  finishing: { title: "Continue in Hatoba", text: "" },
  cancelled: { title: "Sign-in cancelled", text: "" },
  out_of_date: { title: "This sign-in page is out of date", text: "" },
  failed: { title: "Sign-in failed", text: "" },
};

const snakeCase = (name: string) => name.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);

afterEach(() => {
  localStorage.clear();
  history.replaceState(null, "", "/");
});

describe("createMockApi", () => {
  it("implements every command from bindings.ts plus listen", () => {
    const mock = createMockApi();
    for (const name of Object.keys(commands)) {
      const key = snakeCase(name);
      expect(typeof (mock as unknown as Record<string, unknown>)[key], key).toBe("function");
    }
    expect(typeof mock.listen).toBe("function");
  });

  it("handles vault, PIN, and biometric unlock flows", async () => {
    const mock = createMockApi();
    expect((await mock.vault_status()).state).toBe("unlocked");

    await mock.vault_lock();
    expect((await mock.vault_status()).state).toBe("locked");
    await expect(mock.hosts_list()).rejects.toMatchObject({ code: "locked" });

    await expect(mock.vault_unlock("no")).rejects.toMatchObject({ code: "wrong_password" });
    await mock.vault_unlock("hatoba");
    expect((await mock.vault_status()).state).toBe("unlocked");

    await expect(mock.pin_enable("hatoba", "12")).rejects.toMatchObject({ code: "invalid_input", field: "pin" });
    await mock.pin_enable("hatoba", "2468");
    await mock.pin_set_persist(true);
    const status = await mock.vault_status();
    expect(status.pin_enabled).toBe(true);
    expect(status.pin_persist).toBe(true);
    expect(status.pin_unlock).toBe(true);

    await mock.vault_lock();
    await expect(mock.vault_unlock_pin("0000")).rejects.toMatchObject({ code: "wrong_pin", attempts_left: 4 });
    await mock.vault_unlock_pin("2468");
    expect((await mock.vault_status()).state).toBe("unlocked");

    await mock.pin_disable();
    expect((await mock.vault_status()).pin_enabled).toBe(false);

    await mock.biometric_enable("hatoba");
    expect((await mock.vault_status()).biometric_enabled).toBe(true);
    await mock.vault_lock();
    await mock.vault_unlock_biometric();
    expect((await mock.vault_status()).state).toBe("unlocked");
    await mock.biometric_disable();
    expect((await mock.vault_status()).biometric_enabled).toBe(false);

    const recovery = await mock.vault_create("correct-horse-battery");
    expect(recovery).toBeTruthy();
    expect(await mock.hosts_list()).toEqual([]);
  }, 10_000);

  it("shows the password a host was saved with, and its copy's", async () => {
    const mock = createMockApi();
    await mock.vault_unlock("hatoba");
    const [ssh] = await mock.hosts_list();
    const saved = await mock.host_save({ ...ssh, auth_kind: "password", password: "mine", key_id: null });
    const [telnet] = await mock.telnet_hosts_list();
    await mock.telnet_host_save({ ...telnet, password: "mine too" });
    expect(await mock.host_show_password(saved.id)).toBe("mine");
    expect(await mock.host_show_password((await mock.host_duplicate(saved.id)).id)).toBe("mine");
    expect(await mock.host_show_password(telnet.id)).toBe("mine too");
  });

  it("shows the password a proxy was saved with", async () => {
    const mock = createMockApi();
    await mock.vault_unlock("hatoba");
    const input = { id: null, name: "Office", kind: "http" as const, address: "proxy", port: 3128, username: "bob" };
    const saved = await mock.proxy_save({ ...input, password: "mine" });
    await mock.proxy_save({ ...input, id: saved.id, password: null });
    expect(await mock.proxy_show_password(saved.id)).toBe("mine");
  });

  it("says that the vault locked, only when it was unlocked", async () => {
    const mock = createMockApi();
    const reasons: string[] = [];
    await mock.listen("vault://locked", (e) => reasons.push(e.reason));
    await mock.vault_lock();
    await mock.vault_lock();
    expect(reasons).toEqual(["manual"]);
  });

  it("handles telnet host CRUD and session open/write/close", async () => {
    const mock = createMockApi();
    const events: EventMap["ssh://state"][] = [];
    const unlisten = await mock.listen("ssh://state", (e) => events.push(e));

    const initial = await mock.telnet_hosts_list();
    expect(initial.length).toBeGreaterThan(0);

    await expect(
      mock.telnet_host_save({
        id: null,
        name: "Bad",
        address: "   ",
        port: 23,
        username: "",
        password: null,
        group_id: null,
        tags: [],
        favorite: false,
        proxy_mode: "device_default",
        proxy_id: null,
        note: "",
        ai_notes: "",
      }),
    ).rejects.toMatchObject({ code: "invalid_input", field: "address" });

    const created = await mock.telnet_host_save({
      id: null,
      name: "Core Switch",
      address: "10.1.2.3",
      port: 23,
      username: "admin",
      password: "secret",
      group_id: null,
      tags: ["net"],
      favorite: false,
      proxy_mode: "device_default",
      proxy_id: null,
      note: "",
      ai_notes: "",
    });
    expect(created.has_password).toBe(true);

    await mock.hosts_set_favorite([created.id], true);
    const copy = await mock.telnet_host_duplicate(created.id);
    expect(copy.name).toBe("Core Switch-copy");
    expect(copy.favorite).toBe(false);

    const frames: Uint8Array[] = [];
    const sid = await mock.telnet_open(created.id, { cols: 80, rows: 24 }, (f) => frames.push(f));
    await new Promise((r) => setTimeout(r, 20));
    expect(events.some((e) => e.session_id === sid && e.state === "connected")).toBe(true);
    expect(frames.length).toBeGreaterThan(0);
    await mock.telnet_write(sid, "help\r");
    await mock.telnet_close(sid);

    const closedEarly = await mock.telnet_open(created.id, { cols: 80, rows: 24 }, () => {});
    await mock.telnet_close(closedEarly);
    await new Promise((r) => setTimeout(r, 20));
    expect(events.some((e) => e.session_id === closedEarly && e.state === "connected")).toBe(false);

    await mock.telnet_host_delete(copy.id);
    await mock.telnet_host_delete(created.id);
    expect((await mock.telnet_hosts_list()).some((h) => h.id === created.id)).toBe(false);
    unlisten();
  });

  it("handles serial host CRUD, and refuses a port that is in use or not there", async () => {
    const mock = createMockApi();
    const events: EventMap["ssh://state"][] = [];
    const unlisten = await mock.listen("ssh://state", (e) => events.push(e));
    const input: SerialHostInput = {
      id: null,
      name: "",
      baud_rate: 9600,
      data_bits: 8,
      parity: "none",
      stop_bits: 1,
      flow_control: "none",
      serial_port: null,
      group_id: null,
      tags: [],
      favorite: false,
      note: "",
      ai_notes: "",
    };
    await expect(mock.serial_host_save(input)).rejects.toMatchObject({ code: "invalid_input", field: "name" });
    const created = await mock.serial_host_save({ ...input, serial_port: "COM5" });
    expect(created.name).toBe("COM5");

    const frames: Uint8Array[] = [];
    const sid = await mock.serial_open(created.id, (f) => frames.push(f));
    await new Promise((r) => setTimeout(r, 20));
    expect(events.some((e) => e.session_id === sid && e.state === "connected")).toBe(true);
    expect(frames.length).toBeGreaterThan(0);
    await mock.serial_send_break(sid);

    const copy = await mock.serial_host_duplicate(created.id);
    await expect(mock.serial_open(copy.id, () => {})).rejects.toMatchObject({ code: "serial_busy" });
    await mock.serial_close(sid);
    await mock.serial_close(await mock.serial_open(copy.id, () => {}));
    await mock.serial_host_set_port(copy.id, "COM9");
    await expect(mock.serial_open(copy.id, () => {})).rejects.toMatchObject({ code: "serial_not_found" });

    await mock.hosts_delete([created.id, copy.id]);
    expect((await mock.serial_hosts_list()).some((h) => h.id === created.id || h.id === copy.id)).toBe(false);
    unlisten();
  });

  it("handles keys and proxies CRUD and host cleanup on delete", async () => {
    const mock = createMockApi();
    await expect(
      mock.key_import({
        name: "bad",
        path: null,
        private_key: "not a key",
        passphrase: null,
      }),
    ).rejects.toMatchObject({ code: "key_parse", key_kind: "unsupported_format" });

    const generated = await mock.key_generate({
      name: "ed-test",
      algorithm: "ed25519",
      comment: "dev@hatoba",
      passphrase: null,
    });
    expect(await mock.key_public(generated.id)).toContain("ssh-ed25519");
    const hybrid = await mock.key_generate({
      name: "pq-test",
      algorithm: "mldsa44_ed25519",
      comment: "dev@hatoba",
      passphrase: null,
    });
    expect(hybrid).toMatchObject({ algorithm: "mldsa44_ed25519", bits: 512 });
    expect(await mock.key_public(hybrid.id)).toMatch(/^ssh-mldsa44-ed25519 AAAA\S+ dev@hatoba$/);
    const renamed = await mock.key_rename(generated.id, "ed-renamed");
    expect(renamed.name).toBe("ed-renamed");

    const proxy = await mock.proxy_save({
      id: null,
      name: "Corp SOCKS",
      kind: "socks5",
      address: "127.0.0.1",
      port: 1080,
      username: "",
      password: null,
    });
    const keptProxy = await mock.proxy_save({
      id: null,
      name: "Backup SOCKS",
      kind: "socks5",
      address: "127.0.0.1",
      port: 1081,
      username: "",
      password: null,
    });
    const host = await mock.host_save({
      id: null,
      name: "Proxy Host",
      address: "10.2.3.4",
      port: 22,
      username: "deploy",
      auth_kind: "key",
      password: null,
      key_id: generated.id,
      group_id: null,
      tags: [],
      favorite: false,
      jump_host_id: null,
      proxy_mode: "proxy",
      proxy_id: proxy.id,
      note: "",
      ai_notes: "",
      env: [],
    });
    const telnetUsingDeleted = await mock.telnet_host_save({
      id: null,
      name: "Switch A",
      address: "10.2.3.5",
      port: 23,
      username: "",
      password: null,
      group_id: null,
      tags: [],
      favorite: false,
      proxy_mode: "proxy",
      proxy_id: proxy.id,
      note: "",
      ai_notes: "",
    });
    const telnetUsingKept = await mock.telnet_host_save({
      id: null,
      name: "Switch B",
      address: "10.2.3.6",
      port: 23,
      username: "",
      password: null,
      group_id: null,
      tags: [],
      favorite: false,
      proxy_mode: "proxy",
      proxy_id: keptProxy.id,
      note: "",
      ai_notes: "",
    });

    const proxies = await mock.proxies_list();
    expect(proxies.find((p) => p.id === proxy.id)?.host_ids).toEqual(
      expect.arrayContaining([host.id, telnetUsingDeleted.id]),
    );

    await mock.key_delete(generated.id);
    await mock.proxy_delete(proxy.id);
    const updatedHost = await mock.host_get(host.id);
    expect(updatedHost.key_id).toBeNull();
    expect(updatedHost.auth_kind).toBe("ask");
    expect(updatedHost.proxy_mode).toBe("device_default");
    expect(updatedHost.proxy_id).toBeNull();
    const telnetHosts = await mock.telnet_hosts_list();
    expect(telnetHosts.find((h) => h.id === telnetUsingDeleted.id)).toMatchObject({
      proxy_mode: "device_default",
      proxy_id: null,
    });
    expect(telnetHosts.find((h) => h.id === telnetUsingKept.id)).toMatchObject({
      proxy_mode: "proxy",
      proxy_id: keptProxy.id,
    });
  });

  it("handles sync configuration and disconnect flows", async () => {
    const mock = createMockApi();
    const statuses: EventMap["sync://status"][] = [];
    const unlisten = await mock.listen("sync://status", (s) => statuses.push(s));

    const testOk = await mock.sync_test({ kind: "worker", url: "https://sync.example.workers.dev", setup_token: null });
    expect(testOk.ok).toBe(true);

    await mock.sync_configure({ kind: "worker", url: "https://sync.example.workers.dev", setup_token: null }, "hatoba");
    expect(await mock.sync_status()).toMatchObject({ kind: "worker", endpoint: "sync.example.workers.dev" });
    expect(statuses.length).toBeGreaterThan(0);

    await mock.sync_configure(
      { kind: "d1", account_id: "acc", database_id: "db", api_token: "a-valid-cloudflare-token-20" },
      "hatoba",
    );
    expect(await mock.sync_status()).toMatchObject({ kind: "d1", endpoint: null, database: "hatoba" });

    await mock.vault_restore_from_cloud(
      { kind: "worker", url: "https://restore.example.workers.dev", setup_token: null },
      "hatoba",
    );
    expect(await mock.sync_status()).toMatchObject({ kind: "worker", endpoint: "restore.example.workers.dev" });

    const conflicts = await mock.sync_conflicts();
    if (conflicts.length > 0) {
      await mock.sync_conflict_resolve(conflicts[0].id, "keep");
    }

    const inFlight = mock.sync_now();
    await mock.sync_disconnect();
    await inFlight;
    expect(await mock.sync_status()).toMatchObject({ kind: "none", state: "off", last_synced_at: null });
    unlisten();
  }, 10_000);

  it("handles deploy start, inspect, run, and setup flows", async () => {
    const mock = createMockApi();
    const started = await mock.deploy_start("a-valid-cloudflare-token-20", null);
    const inspected = await mock.deploy_inspect(started.handle, {
      account_id: started.accounts[0].id,
      worker_name: "hatoba-sync",
      database_name: "hatoba",
      subdomain: "kc",
    });
    expect(inspected.subdomain).toBe("kc");

    const steps: string[] = [];
    const deployed = await mock.deploy_run(
      started.handle,
      {
        account_id: started.accounts[0].id,
        worker_name: "hatoba-sync",
        database_name: "hatoba",
        subdomain: "kc",
      },
      (p) => steps.push(`${p.step}:${p.status}`),
    );
    expect(deployed.ready).toBe(true);
    expect(steps.length).toBeGreaterThan(0);

    await mock.deploy_setup(started.handle, "hatoba");
    expect((await mock.sync_status()).endpoint).toBe("hatoba-sync.kc.workers.dev");
  }, 15_000);

  it("starts a deployment from a Cloudflare sign-in, unless the sign-in is cancelled", async () => {
    const mock = createMockApi();
    const links: SignInLink[] = [];
    const cancelled = mock.deploy_sign_in(SIGN_IN_PAGE, (link) => links.push(link));
    await mock.deploy_sign_in_cancel();
    await expect(cancelled).rejects.toMatchObject({ code: "cancelled" });
    expect(links[0]?.url).toMatch(/^https:\/\//);

    const started = await mock.deploy_sign_in(SIGN_IN_PAGE, () => {});
    const inspected = await mock.deploy_inspect(started.handle, {
      account_id: started.accounts[0].id,
      worker_name: started.worker_name,
      database_name: started.database_name,
      subdomain: null,
    });
    expect(inspected.worker).toBeDefined();
  }, 10_000);

  it("asks for a password that isn't saved wherever a connection starts, but never for a jump host's", async () => {
    const mock = createMockApi();
    const [sample] = await mock.hosts_list();
    const save = (name: string, auth_kind: AuthKind, jump_host_id: string | null) =>
      mock.host_save({ ...sample, id: null, name, auth_kind, password: null, jump_host_id });
    const blank = await save("blank", "password", null);
    expect(blank).toMatchObject({ auth_kind: "ask", has_password: false });
    const behind = await save("behind", "agent", blank.id);
    const none = { password: null, passphrase: null };

    for (const [host, ssh_kind] of [
      [blank, "password_missing"],
      [behind, "jump_password_missing"],
    ] as const) {
      const refusal = { code: "ssh", ssh_kind, host: "blank" };
      const forward = await mock.forward_save({
        id: null,
        host_id: host.id,
        name: "",
        kind: "local",
        bind_address: "127.0.0.1",
        bind_port: 8080,
        dest_host: "127.0.0.1",
        dest_port: 80,
        auto_start: false,
      });
      await expect(mock.ssh_connect(host.id, { cols: 80, rows: 24, ...none }, () => {})).rejects.toMatchObject(refusal);
      await expect(mock.forward_start(host.id, forward.id, none)).rejects.toMatchObject(refusal);
      await expect(mock.ssh_test({ ...host, password: null }, none)).rejects.toMatchObject(refusal);
    }
    const entered = { password: "pw", passphrase: null };
    await expect(mock.ssh_test({ ...blank, password: null }, entered)).resolves.toMatchObject({ ok: true });
  });

  it("asks to trust a server whose key isn't in the known hosts, and saves the key there", async () => {
    const mock = createMockApi();
    const prompts: EventMap["ssh://hostkey-prompt"][] = [];
    await mock.listen("ssh://hostkey-prompt", (p) => {
      prompts.push(p);
      void mock.hostkey_respond(p.request_id, true);
    });
    await mock.listen("ssh://auth-prompt", (p) => void mock.auth_prompt_respond(p.request_id, ["hatoba"]));
    const target = { address: "10.0.8.21", port: 22, username: "root" };
    const options = { cols: 80, rows: 24, password: null, passphrase: null };
    const trusted = await mock.known_hosts_list();
    const saved = trusted.find((k) => k.host === target.address)!;

    await mock.ssh_connect_target(target, options, () => {});
    expect(prompts).toEqual([]);

    await mock.known_host_delete(saved.host, saved.port);
    await mock.ssh_connect_target(target, options, () => {});
    expect(prompts.map((p) => `${p.host}:${p.port}`)).toEqual(["10.0.8.21:22"]);
    expect(prompts[0].fingerprint).toBe(saved.keys[0].fingerprint);
    const added = (await mock.known_hosts_list()).find((k) => k.host === target.address);
    expect(added?.keys.map((k) => k.fingerprint)).toEqual([prompts[0].fingerprint]);
  }, 10_000);
});
