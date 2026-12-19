import { useState } from "react";
import { ComboField, type ComboFieldProps } from "@hatoba/ui";
import { useApp } from "@/app/store";
import { useT } from "@/i18n";
import { api } from "@/ipc/api";
import type { SerialPortView } from "@/ipc/types";

const EXAMPLE: Record<string, string> = { windows: "COM3", macos: "/dev/cu.usbserial-0001" };

/** The port of a serial adapter, picked from the ones this device has now or typed. */
export function SerialPortField(
  props: Omit<ComboFieldProps, "options" | "emptyLabel" | "listLabel" | "onOpen" | "mono" | "placeholder">,
) {
  const t = useT();
  const platform = useApp((st) => st.info.platform);
  const [ports, setPorts] = useState<SerialPortView[]>([]);
  return (
    <ComboField
      {...props}
      mono
      placeholder={t("hosts.f.serialPortPlaceholder", { port: EXAMPLE[platform] ?? "/dev/ttyUSB0" })}
      listLabel={t("hosts.serial.choosePort")}
      emptyLabel={t("hosts.f.serialNoPorts")}
      options={ports.map((p) => ({
        value: p.path,
        label: p.name ?? p.path,
        ...(p.name ? { hint: p.path, monoHint: true } : {}),
      }))}
      // Read at each opening, as an adapter may have been plugged in since.
      onOpen={async () => setPorts(await api.serial_ports().catch(() => []))}
    />
  );
}
