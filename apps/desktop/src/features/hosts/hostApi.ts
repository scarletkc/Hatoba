import { hostEditPage, type Page } from "@/app/store";
import { api } from "@/ipc/api";
import { isSerialHost, isTelnetHost, type AnyHostView } from "@/ipc/types";
import { connectHost, connectSerialHost, connectTelnetHost } from "@/session/connect";

export interface HostActions {
  editRoute: (back: string | null) => Page;
  connect: () => Promise<void> | void;
  duplicate: () => Promise<AnyHostView>;
  /** Only a host on the network has an address and a password to copy. */
  addressText?: () => string;
  copyPassword?: () => Promise<void>;
}

export function hostApi(host: AnyHostView): HostActions {
  const editRoute = (back: string | null): Page => ({
    kind: hostEditPage(host),
    hostId: host.id,
    groupId: null,
    back,
  });
  if (isSerialHost(host)) {
    return {
      editRoute,
      connect: () => connectSerialHost(host.id),
      duplicate: () => api.serial_host_duplicate(host.id),
    };
  }
  if (isTelnetHost(host)) {
    return {
      editRoute,
      connect: () => connectTelnetHost(host.id),
      duplicate: () => api.telnet_host_duplicate(host.id),
      addressText: () => `${host.address}${host.port !== 23 ? ` ${host.port}` : ""}`,
      copyPassword: () => api.telnet_host_copy_password(host.id),
    };
  }
  return {
    editRoute,
    connect: () => connectHost(host.id),
    duplicate: () => api.host_duplicate(host.id),
    addressText: () =>
      `${host.username ? `${host.username}@` : ""}${host.address}${host.port !== 22 ? ` -p ${host.port}` : ""}`,
    copyPassword: () => api.host_copy_password(host.id),
  };
}
