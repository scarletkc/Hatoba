import { useId, type ReactNode } from "react";
import { Icon, Sheet, SheetActions, SheetHeader } from "@hatoba/ui";
import s from "./FormSheet.module.css";

/** A dialog with one form, which Enter in a field submits. `error` is what no field can show. */
export function FormSheet({
  title,
  subtitle,
  submitLabel,
  busy,
  error,
  onSubmit,
  onClose,
  children,
}: {
  title: string;
  subtitle?: string;
  submitLabel: string;
  busy: boolean;
  error?: string | null;
  onSubmit: () => void;
  onClose: () => void;
  children: ReactNode;
}) {
  const id = useId();
  return (
    <Sheet
      width={520}
      onClose={busy ? undefined : onClose}
      footer={<SheetActions label={submitLabel} busy={busy} form={id} onCancel={onClose} />}
    >
      <SheetHeader title={title} subtitle={subtitle} />
      {/* Keys stay inside the dialog: React events bubble through portals to the page behind it. Escape goes on to the
          dialog's own handler, which closes it. */}
      <form
        id={id}
        className={s.form}
        noValidate
        onKeyDown={(e) => {
          if (e.key !== "Escape") e.stopPropagation();
        }}
        onSubmit={(e) => {
          e.preventDefault();
          onSubmit();
        }}
      >
        {error && (
          <div className={s.error} role="alert">
            <Icon name="warning-circle" size={16} />
            {error}
          </div>
        )}
        {children}
      </form>
    </Sheet>
  );
}
