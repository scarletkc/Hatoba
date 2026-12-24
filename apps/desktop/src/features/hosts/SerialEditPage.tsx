import { useMemo } from "react";
import { ComboField, FormRow, Group, HintText, Section, Segmented } from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { useT } from "@/i18n";
import { api } from "@/ipc/api";
import type { SerialHostInput, SerialHostView } from "@/ipc/types";
import type { HostDraft, SerialDraft } from "@/lib/hostDraft";
import { BAUD_RATES } from "@/session/serial";
import {
  BasicSection,
  DeleteHostFooter,
  GroupAndTagRows,
  HostEditorFrame,
  HostNotFound,
  NameRow,
  NoteSections,
} from "./HostEditorParts";
import { SerialPortField } from "./SerialPortField";
import {
  aiNotesProblem,
  commonDraft,
  commonHostForm,
  nameProblem,
  saveHostForm,
  useDeleteHost,
  useHostEditor,
  useHostEditorShortcuts,
  type CommonHostForm,
} from "./useHostEditor";
import s from "./HostEditPage.module.css";

interface Form extends CommonHostForm, SerialDraft {}

type FieldKey = "name" | "serialPort" | "baudRate" | "aiNotes";
type Errors = Partial<Record<FieldKey, string>>;

const BACKEND_FIELDS: Record<string, FieldKey> = {
  name: "name",
  serial_port: "serialPort",
  baud_rate: "baudRate",
  ai_notes: "aiNotes",
};

/** What most console ports are set to. */
const NEW_HOST: SerialDraft = {
  serialPort: "",
  baudRate: "9600",
  dataBits: "8",
  parity: "none",
  stopBits: "1",
  flowControl: "none",
};

/** The largest the saved number can hold. */
const MAX_BAUD_RATE = 0xffff_ffff;

function initialForm(host: SerialHostView | undefined, groupId: string | null, draft: HostDraft | undefined): Form {
  const serial = host
    ? {
        serialPort: host.serial_port ?? "",
        baudRate: String(host.baud_rate),
        dataBits: String(host.data_bits),
        parity: host.parity,
        stopBits: String(host.stop_bits),
        flowControl: host.flow_control,
      }
    : (draft?.serial ?? NEW_HOST);
  return { ...commonHostForm(host, groupId, draft), ...serial };
}

const numbers = (...values: number[]) => values.map((n) => ({ value: String(n), label: String(n) }));

export function SerialEditPage({
  hostId,
  groupId,
  back,
  draft,
}: {
  hostId: string | null;
  groupId: string | null;
  back: string | null;
  draft?: HostDraft;
}) {
  const t = useT();
  const serialHosts = useVaultData((st) => st.serialHosts);
  const host = useMemo(() => serialHosts.find((h) => h.id === hostId), [serialHosts, hostId]);
  const editor = useHostEditor<Form, FieldKey>(back, () => initialForm(host, groupId, draft));
  const { form, errors, patch, goBack } = editor;

  const validate = (): Errors => {
    const e: Errors = { name: nameProblem(t, form.name), aiNotes: aiNotesProblem(t, form.aiNotes) };
    if (!form.name.trim() && !form.serialPort.trim()) e.name = t("hosts.err.serialName");
    const rate = Number(form.baudRate);
    if (!/^\d+$/.test(form.baudRate.trim()) || rate < 1 || rate > MAX_BAUD_RATE)
      e.baudRate = t("hosts.err.baudRateInvalid");
    return e;
  };

  const toInput = (): SerialHostInput => ({
    id: hostId,
    name: form.name.trim(),
    baud_rate: Number(form.baudRate),
    data_bits: Number(form.dataBits),
    parity: form.parity,
    stop_bits: Number(form.stopBits),
    flow_control: form.flowControl,
    serial_port: form.serialPort.trim() || null,
    group_id: form.groupId,
    tags: form.tags,
    favorite: form.favorite,
    note: form.note,
    ai_notes: form.aiNotes,
  });

  const save = () =>
    saveHostForm(t, editor, {
      idPrefix: "serial",
      fields: ["name", "serialPort", "baudRate", "aiNotes"],
      backendFields: BACKEND_FIELDS,
      validate,
      save: () => api.serial_host_save(toInput()),
    });

  const remove = useDeleteHost(host, (id) => api.serial_host_delete(id), goBack);
  const onKeyDown = useHostEditorShortcuts(form, save, goBack);

  if (hostId && !host) return <HostNotFound onBack={goBack} />;

  const toDraft = (): HostDraft => {
    const { serialPort, baudRate, dataBits, parity, stopBits, flowControl } = form;
    return {
      ...commonDraft(form, draft),
      serial: { serialPort, baudRate, dataBits, parity, stopBits, flowControl },
    };
  };

  return (
    <HostEditorFrame editor={editor} onKeyDown={onKeyDown} onSave={() => void save()}>
      <BasicSection value="serial" hostId={hostId} groupId={form.groupId} back={back} draft={toDraft}>
        <NameRow id="serial-name" form={form} error={errors.name} placeholder={form.serialPort.trim()} patch={patch} />
        <FormRow label={t("hosts.f.serialPort")} htmlFor="serial-serialPort" top error={errors.serialPort}>
          <div className={s.stack}>
            <SerialPortField
              id="serial-serialPort"
              value={form.serialPort}
              invalid={!!errors.serialPort}
              onChange={(serialPort) => patch({ serialPort }, "serialPort")}
            />
            <HintText>{t("hosts.f.serialPortHint")}</HintText>
          </div>
        </FormRow>
      </BasicSection>

      <Section title={t("hosts.edit.sec.serial")}>
        <Group>
          <FormRow label={t("hosts.f.baudRate")} htmlFor="serial-baudRate" error={errors.baudRate}>
            <ComboField
              id="serial-baudRate"
              inputMode="numeric"
              value={form.baudRate}
              invalid={!!errors.baudRate}
              listLabel={t("hosts.f.baudRates")}
              options={numbers(...BAUD_RATES)}
              onChange={(baudRate) => patch({ baudRate }, "baudRate")}
            />
          </FormRow>
          <FormRow label={t("hosts.f.dataBits")}>
            <Segmented
              ariaLabel={t("hosts.f.dataBits")}
              value={form.dataBits}
              options={numbers(5, 6, 7, 8)}
              onChange={(dataBits) => patch({ dataBits })}
            />
          </FormRow>
          <FormRow label={t("hosts.f.parity")}>
            <Segmented
              ariaLabel={t("hosts.f.parity")}
              value={form.parity}
              options={(["none", "odd", "even"] as const).map((value) => ({
                value,
                label: t(`hosts.f.parity.${value}`),
              }))}
              onChange={(parity) => patch({ parity })}
            />
          </FormRow>
          <FormRow label={t("hosts.f.stopBits")}>
            <Segmented
              ariaLabel={t("hosts.f.stopBits")}
              value={form.stopBits}
              options={numbers(1, 2)}
              onChange={(stopBits) => patch({ stopBits })}
            />
          </FormRow>
          <FormRow label={t("hosts.f.flowControl")}>
            <Segmented
              ariaLabel={t("hosts.f.flowControl")}
              value={form.flowControl}
              options={(["none", "hardware", "software"] as const).map((value) => ({
                value,
                label: t(`hosts.f.flowControl.${value}`),
              }))}
              onChange={(flowControl) => patch({ flowControl })}
            />
          </FormRow>
        </Group>
      </Section>

      <Section title={t("hosts.edit.sec.orgOnly")}>
        <Group>
          <GroupAndTagRows form={form} patch={patch} />
        </Group>
      </Section>

      <NoteSections idPrefix="serial" form={form} error={errors.aiNotes} patch={patch} />

      {host && <DeleteHostFooter onDelete={() => void remove()} />}
    </HostEditorFrame>
  );
}
