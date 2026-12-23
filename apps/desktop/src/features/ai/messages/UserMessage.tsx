import { memo, useMemo, useState } from "react";
import { Icon, IconButton } from "@hatoba/ui";
import { useApp } from "@/app/store";
import { useT } from "@/i18n";
import { cx } from "@/lib/cx";
import { parseMessage, type Note } from "@/lib/ai/attachments";
import { AttachmentCardFor, ScreenCard } from "../composer/AttachmentChips";
import { MODE_ICON } from "../tools";
import { EditMessage } from "./EditMessage";
import { CopyButton, ForkButton, MessageTime } from "./MessageActions";
import { noteLabel, noteTitle } from "./notes";
import s from "./Messages.module.css";

/**
 * Copy takes what was typed, without the attachments. The notes Hatoba stored before a message are dividers
 * above it, not part of the bubble; an edit shows them while it is sent, and Rust works them out again for
 * the new message. The conversation's `first` message shows no permission mode divider: its note only tells
 * the model the mode the conversation started in, which is no switch. Nor does a message show a list that its
 * context starts with (`startsMcpTools`, `startsSkills`).
 */
export const UserMessage = memo(function UserMessage({
  entryId,
  text,
  at,
  pending,
  first,
  startsMcpTools,
  startsSkills,
  onResend,
  onFork,
  untracked,
}: {
  entryId: string;
  text: string;
  at: number;
  pending: boolean;
  first: boolean;
  startsMcpTools: boolean;
  startsSkills: boolean;
  onResend?: (entryId: string, text: string) => Promise<boolean>;
  onFork?: (entryId: string) => void;
  untracked: (entryId: string) => number;
}) {
  const t = useT();
  const [editing, setEditing] = useState(false);
  const parts = useMemo(() => parseMessage(text), [text]);
  // The memories a conversation starts with are the assistant's context, not a change to show.
  const notes = parts.notes
    .filter(
      (note) =>
        note.kind !== "terminal_state" &&
        note.kind !== "memory" &&
        !(first && note.kind === "permission_mode") &&
        !(startsMcpTools && note.kind === "mcp_tools") &&
        !(startsSkills && note.kind === "skills"),
    )
    .map((note, i) => <NoteDivider key={i} note={note} />);
  const screen = parts.notes.find((note) => note.kind === "terminal_state");
  if (editing && onResend)
    return (
      <>
        {notes}
        <EditMessage
          parts={parts}
          untracked={untracked(entryId) > 0}
          onCancel={() => setEditing(false)}
          onSend={(next) => onResend(entryId, next)}
          onSent={() => setEditing(false)}
        />
      </>
    );
  return (
    <>
      {notes}
      <div className={s.userStack}>
        {screen?.kind === "terminal_state" && <ScreenCard note={screen} />}
        {parts.attachments.map((a, i) => (
          <AttachmentCardFor key={i} attachment={a} />
        ))}
        <div className={s.userRow}>
          <div className={s.userActions}>
            {parts.typed && <CopyButton text={parts.typed} />}
            {onResend && (
              <IconButton
                icon="pencil-simple"
                label={t("ai.edit")}
                size={14}
                className={s.messageAction}
                onClick={() => setEditing(true)}
              />
            )}
            {onFork && <ForkButton onFork={() => onFork(entryId)} />}
          </div>
          <div className={cx(s.user, pending && s.userPending, "selectable")}>{parts.typed}</div>
        </div>
        <MessageTime at={at} />
      </div>
    </>
  );
});

const NOTE_ICONS = {
  interrupted: "stop-circle",
  host_change: "arrows-left-right",
  shell_change: "arrows-left-right",
  model_change: "swap",
  file_revert: "arrow-counter-clockwise",
  terminal_state: "terminal-window",
  mcp_tools: "plug",
  skills: "book-open-text",
  memory: "brain",
} as const;

function NoteDivider({ note }: { note: Note }) {
  const t = useT();
  const device = useApp.getState().info.device_name;
  const icon =
    note.kind === "terminal_change"
      ? note.to === "attached"
        ? "plugs-connected"
        : "plugs"
      : note.kind === "permission_mode"
        ? MODE_ICON[note.mode]
        : NOTE_ICONS[note.kind];
  return (
    <div className={s.noteDivider} role="note" title={noteTitle(t, note, device)}>
      <span className={s.noteText}>
        <Icon name={icon} size={12} />
        {noteLabel(t, note, device)}
      </span>
    </div>
  );
}
