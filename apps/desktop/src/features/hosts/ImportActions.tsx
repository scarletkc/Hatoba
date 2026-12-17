import { useState, type ReactNode } from "react";
import { Button, SheetActions } from "@hatoba/ui";
import { useT } from "@/i18n";

/** The ids of the rows an import sheet takes, which their checkboxes add and remove. */
export function usePicked() {
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const toggle = (id: string, on: boolean) =>
    setPicked((prev) => {
      const next = new Set(prev);
      if (on) next.add(id);
      else next.delete(id);
      return next;
    });
  return { picked, setPicked, toggle };
}

/**
 * An import sheet's footer: picking all of `pickable` or none, the sheet's own buttons, then Cancel and the import of
 * the picked rows, which waits for the list to be `ready`.
 */
export function ImportActions({
  pickable,
  picked,
  setPicked,
  label,
  busy,
  ready,
  onImport,
  onCancel,
  children,
}: {
  pickable: string[];
  picked: Set<string>;
  setPicked: (picked: Set<string>) => void;
  label: string;
  busy: boolean;
  ready: boolean;
  onImport: () => void;
  onCancel: () => void;
  children: ReactNode;
}) {
  const t = useT();
  const allPicked = pickable.length > 0 && pickable.every((id) => picked.has(id));
  return (
    <>
      {pickable.length > 0 && (
        <Button size="sm" onClick={() => setPicked(allPicked ? new Set() : new Set(pickable))}>
          {allPicked ? t("hosts.import.selectNone") : t("hosts.import.selectAll")}
        </Button>
      )}
      {children}
      <SheetActions
        label={label}
        busy={busy}
        disabled={!ready || picked.size === 0}
        onAction={onImport}
        onCancel={onCancel}
      />
    </>
  );
}
