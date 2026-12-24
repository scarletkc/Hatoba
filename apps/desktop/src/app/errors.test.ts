import { describe, expect, it } from "vitest";
import { t } from "@/i18n";
import { appError } from "@/ipc/api";
import type { SshErrorKind } from "@/ipc/types";
import { errorMessage } from "./errors";

describe("an SSH error about an IPv6 address", () => {
  const message = (ssh_kind: SshErrorKind, host: string, port: number | null = 2222) =>
    errorMessage(t, appError("ssh", "", { ssh_kind, host, port }));

  it.each(["refused", "timeout", "proxy"] as const)("tells the port of %s apart from the address", (kind) => {
    expect(message(kind, "fe80::1")).toContain("[fe80::1]:2222");
    expect(message(kind, "[fe80::1]")).toBe(message(kind, "fe80::1"));
    expect(message(kind, "10.0.0.5")).toContain("10.0.0.5:2222");
  });

  it("leaves an address or a saved host's name alone that has no port after it", () => {
    expect(message("unreachable", "fe80::1")).not.toContain("[");
    expect(message("jump_password_missing", "db: osaka", null)).not.toContain("[");
  });
});
