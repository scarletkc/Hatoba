import { useEffect } from "react";
import { create } from "zustand";
import { Button, FooterSpacer, IconButton, Sheet, SheetHeader, useOverlaysLocked } from "@hatoba/ui";
import { useT } from "@/i18n";
import { cx } from "@/lib/cx";
import messages from "./Messages.module.css";
import s from "./AddedContext.module.css";

const useShown = create<{ notes: string | null }>(() => ({ notes: null }));

const close = () => useShown.setState({ notes: null });

/** Opens the notes that Hatoba stored before a message or a summary, as the assistant gets them. */
export function AddedContextButton({ notes }: { notes: string }) {
  const t = useT();
  return (
    <IconButton
      icon="info"
      label={t("ai.added.view")}
      size={14}
      className={messages.messageAction}
      onClick={() => useShown.setState({ notes })}
    />
  );
}

/**
 * Outside the panel: React passes a sheet's keys on to the components around it, and Esc in the panel stops the turn.
 * The lock closes it.
 */
export function AddedContextHost() {
  const t = useT();
  const notes = useShown((st) => st.notes);
  const locked = useOverlaysLocked();
  useEffect(() => {
    if (locked) close();
  }, [locked]);
  if (notes === null || locked) return null;
  return (
    <Sheet
      width={640}
      onClose={close}
      footer={
        <>
          <FooterSpacer />
          <Button variant="primary" onClick={close}>
            {t("btn.close")}
          </Button>
        </>
      }
    >
      <SheetHeader title={t("ai.added.title")} subtitle={t("ai.added.subtitle")} />
      <pre className={cx(s.notes, "selectable")} tabIndex={0}>
        {notes}
      </pre>
    </Sheet>
  );
}
