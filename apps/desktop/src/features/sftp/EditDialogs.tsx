import { useEffect } from "react";
import { Button, Callout, Dialog, DialogList, ErrorText, FooterSpacer } from "@hatoba/ui";
import { useTabs } from "@/app/tabs";
import { useT } from "@/i18n";
import type { RemoteEditView } from "@/ipc/types";
import {
  discardEdit,
  heldSaves,
  leftUnsent,
  loadEdits,
  reopenEdit,
  settleSaves,
  uploadEdit,
  useEdits,
  useUnsentAsk,
  type Closing,
  type UnsentChoice,
} from "@/session/edits";

/**
 * Behind the lock screen only quitting asks, naming no file or host, and its saves can only be
 * discarded.
 */
export function EditDialogs({ locked }: { locked: boolean }) {
  const items = useEdits((st) => st.items);
  const deferred = useEdits((st) => st.deferred);
  const ask = useUnsentAsk((st) => st.pending);
  // Quitting, which needs the list, tries again after a failure.
  useEffect(() => void loadEdits().catch(() => {}), []);
  if (locked)
    return ask?.closing === "quit" ? (
      <UnsentDialog edits={ask.edits} canUpload={false} closing="quit" locked onChoose={ask.resolve} />
    ) : null;
  const held = heldSaves({ items });
  const conflict = Object.values(items).find(
    (e) => e.state === "conflict" && e.session !== "lost" && !e.held && !deferred[e.edit_id],
  );
  const left = leftUnsent({ items, deferred });
  if (ask)
    return (
      <UnsentDialog
        // Without a key, React keeps the dialog that was open: an update's question would stay below the
        // update's dialog, and locking would move the focus to Discard.
        key={ask.closing ?? "stop"}
        edits={ask.edits}
        canUpload={ask.canUpload}
        closing={ask.closing}
        onChoose={ask.resolve}
      />
    );
  if (held.length > 0)
    return (
      <UnsentDialog
        key={held[0].session === "tab" ? "held" : held[0].tab_id}
        edits={held}
        canUpload
        held
        onChoose={(choice) => choice && void settleSaves(held, choice)}
      />
    );
  if (conflict) return <ConflictDialog key={conflict.edit_id} edit={conflict} />;
  if (left.length > 0)
    return (
      <UnsentDialog
        // The next tab's question starts on its own button, as does one whose session has closed since.
        key={`${left[0].tab_id} ${left[0].session}`}
        edits={left}
        canUpload={left[0].session === "kept"}
        onChoose={(choice) => {
          if (choice) void settleSaves(left, choice);
          else for (const edit of left) useEdits.getState().defer(edit.edit_id, true);
        }}
      />
    );
  return null;
}

/** A tab's host may have a newer name than when the file was opened; a reload leaves only that one. */
function useHostNames(edits: RemoteEditView[]): string {
  const t = useT();
  return useTabs((st) => {
    const names = edits.map((e) => st.tabs.find((x) => x.id === e.tab_id)?.title ?? e.host);
    return [...new Set(names)].join(t("list.sep"));
  });
}

function ConflictDialog({ edit }: { edit: RemoteEditView }) {
  const t = useT();
  const host = useHostNames([edit]);
  const later = () => useEdits.getState().defer(edit.edit_id, true);
  // After a reload, nobody goes on editing the server's version.
  const left = edit.session !== "tab";
  return (
    <Dialog
      icon="warning"
      iconColor="var(--orange)"
      title={t("sftp.edit.conflict.title", { name: edit.name })}
      body={t(left ? "sftp.edit.conflict.leftBody" : "sftp.edit.conflict.body", { host })}
      onClose={later}
      actions={
        <>
          <Button onClick={() => void (left ? settleSaves([edit], "discard") : discardEdit(edit))}>
            {t("sftp.edit.discardMine")}
          </Button>
          <Button variant="primary" autoFocus onClick={() => void uploadEdit(edit, true)}>
            {t("sftp.edit.overwrite")}
          </Button>
        </>
      }
    />
  );
}

/**
 * Stopping, closing a tab, quitting and updating can be cancelled, and what a reload left can be put off;
 * the copies found after the unlock wait for an answer. Quitting asks with no edits when it can't tell which
 * there are.
 */
function UnsentDialog({
  edits,
  canUpload,
  held,
  closing,
  locked,
  onChoose,
}: {
  edits: RemoteEditView[];
  canUpload: boolean;
  held?: boolean;
  closing?: Closing | null;
  /** Over the lock screen, which hides the files' names. */
  locked?: boolean;
  onChoose(choice: UnsentChoice | null): void;
}) {
  const t = useT();
  const host = useHostNames(edits);
  const n = edits.length;
  const one = n === 1;
  const partial = edits.filter((e) => e.partial).length;
  const lost = !locked && n > 0 && edits.every((e) => e.session === "lost");
  const title =
    locked || n === 0
      ? t("sftp.edit.unsent.quitLockedTitle")
      : one
        ? t(lost ? "sftp.edit.unsent.lostTitleOne" : "sftp.edit.unsent.titleOne", { name: edits[0].name })
        : t(lost ? "sftp.edit.unsent.lostTitle" : "sftp.edit.unsent.title", { n });
  const body =
    n === 0
      ? t("sftp.edit.unsent.unknown")
      : locked
        ? t("sftp.edit.unsent.quitLocked", { n })
        : held
          ? t("sftp.edit.unsent.locked", { n, host })
          : lost
            ? t("sftp.edit.unsent.lost", { n, host })
            : closing && canUpload
              ? t("sftp.edit.unsent.closing", { n })
              : canUpload
                ? t("sftp.edit.unsent.body", { n, host })
                : t("sftp.edit.unsent.offline", { n, host });
  // A tab lists its edits with the server's error; for one without a tab, only this says why.
  const errors = locked ? [] : edits.flatMap((e) => (e.session === "kept" && e.error ? [e.error] : []));
  return (
    <Dialog
      icon="cloud-arrow-up"
      title={title}
      body={body}
      whileLocked={locked}
      onClose={held ? undefined : () => onChoose(null)}
      actions={
        <>
          <Button onClick={() => onChoose("discard")}>{t("sftp.edit.discard")}</Button>
          {!held && (
            <>
              <FooterSpacer />
              {/* Without a focus of its own, the dialog would start on Discard. */}
              <Button
                variant={canUpload || lost ? "default" : "primary"}
                autoFocus={!canUpload && !lost}
                onClick={() => onChoose(null)}
              >
                {t("btn.cancel")}
              </Button>
            </>
          )}
          {lost && (
            <Button variant="primary" autoFocus onClick={() => edits.forEach((e) => void reopenEdit(e))}>
              {t("sftp.edit.openAgain")}
            </Button>
          )}
          {canUpload && (
            <Button variant="primary" autoFocus onClick={() => onChoose("upload")}>
              {t("sftp.edit.upload")}
            </Button>
          )}
        </>
      }
    >
      {n > 1 && !locked && (
        <DialogList items={edits.map((e) => ({ id: e.edit_id, name: e.name, tooltip: e.remote_path }))} />
      )}
      {partial > 0 && (
        <div style={{ marginTop: 14 }}>
          <Callout icon="warning" iconColor="var(--orange)">
            {t("sftp.edit.unsent.partial", { n: partial })}
          </Callout>
        </div>
      )}
      {errors.length > 0 && (
        <div className="selectable" style={{ marginTop: 14 }}>
          {errors.map((error, i) => (
            <ErrorText key={i}>{error}</ErrorText>
          ))}
        </div>
      )}
    </Dialog>
  );
}
