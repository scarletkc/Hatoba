import { FormRow, Segmented } from "@hatoba/ui";
import { useApp } from "@/app/store";
import { useT } from "@/i18n";
import type { HostDraft } from "@/lib/hostDraft";
import { SERIAL_ICON, TELNET_ICON } from "@/lib/OsIcon";

const EDIT_PAGE = { ssh: "host-edit", telnet: "telnet-edit", serial: "serial-edit" } as const;

/** A new host's protocol. Another one opens its own editor, which starts from `draft`. */
export function ProtocolRow({
  value,
  groupId,
  back,
  draft,
}: {
  value: keyof typeof EDIT_PAGE;
  groupId: string | null;
  back: string | null;
  draft: () => HostDraft;
}) {
  const t = useT();
  const navigate = useApp((st) => st.navigate);
  return (
    <FormRow label={t("hosts.f.protocol")}>
      <Segmented
        ariaLabel={t("hosts.f.protocol")}
        value={value}
        options={[
          { value: "ssh" as const, label: "SSH", icon: "terminal-window" },
          { value: "telnet" as const, label: "Telnet", icon: TELNET_ICON },
          { value: "serial" as const, label: t("hosts.serial"), icon: SERIAL_ICON },
        ]}
        onChange={(p) => p !== value && navigate({ kind: EDIT_PAGE[p], hostId: null, groupId, back, draft: draft() })}
      />
    </FormRow>
  );
}
