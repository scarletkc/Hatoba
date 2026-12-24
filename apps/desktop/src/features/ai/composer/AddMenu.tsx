import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type FocusEvent as ReactFocusEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import {
  ErrorText,
  HintText,
  Icon,
  ListRow,
  Spinner,
  StatusLine,
  Switch,
  Tooltip,
  overlayStyles,
  windowSurface,
} from "@hatoba/ui";
import { useApp } from "@/app/store";
import { useTabs } from "@/app/tabs";
import { useT, type MessageKey } from "@/i18n";
import type { McpServerState } from "@/ipc/types";
import { cx } from "@/lib/cx";
import { usePopup } from "@/lib/popup";
import { setMcpServerOff, setSlotScreen } from "../actions/slots";
import { loadSkills, useSkills } from "./CommandMenu";
import { failedServers, loadMcp, toolsMenuRows, transportLabel, useMcp, type ToolsMenuRow } from "../mcp";
import { sendsScreen, useAi, type Slot } from "../store";
import s from "./AddMenu.module.css";

type List = "skills" | "tools";
type View = "main" | List;

const STATE_LABEL: Record<Exclude<McpServerState, "running">, MessageKey> = {
  stopped: "ai.tools.stopped",
  starting: "ai.tools.starting",
  failed: "ai.tools.failed",
};

export function AddButton({
  slotId,
  slot,
  onAddFiles,
  onCommand,
}: {
  slotId: string;
  slot: Pick<Slot, "mcpOff" | "screen">;
  onAddFiles: () => void;
  onCommand: (skill: string | null) => void;
}) {
  const t = useT();
  const ref = useRef<HTMLButtonElement>(null);
  const [anchor, setAnchor] = useState<DOMRect | null>(null);
  const terminal = useTabs((st) => st.tabs.some((x) => x.id === slotId && x.status === "connected"));
  const servers = useMcp((st) => st.servers);
  const status = useMcp((st) => st.status);
  const rows = useMemo(
    () => (servers ? toolsMenuRows(servers, status, slot.mcpOff) : []),
    [servers, status, slot.mcpOff],
  );
  const failed = failedServers(rows).length > 0;
  const label = failed ? `${t("ai.add")} · ${t("ai.tools.someFailed")}` : t("ai.add");

  useEffect(() => setAnchor(null), [slotId]);

  const toggle = () => {
    if (anchor) return setAnchor(null);
    // Skills and MCP Tools show the skills and the servers as they are now.
    loadSkills();
    void loadMcp();
    if (ref.current) setAnchor(ref.current.getBoundingClientRect());
  };

  return (
    <>
      <Tooltip label={label}>
        <button
          ref={ref}
          type="button"
          className={cx(s.button, anchor && s.buttonOpen)}
          aria-haspopup="dialog"
          aria-expanded={!!anchor}
          data-add-trigger
          onClick={toggle}
        >
          <Icon name="plus" size={14} />
          {failed && <span className={s.failedDot} />}
        </button>
      </Tooltip>
      {anchor && (
        <Popover
          anchor={anchor}
          label={t("ai.add")}
          trigger="[data-add-trigger]"
          layoutKey={String(terminal)}
          onClose={(restoreFocus) => {
            setAnchor(null);
            if (restoreFocus) ref.current?.focus();
          }}
        >
          {(close) => (
            <MainView
              slotId={slotId}
              slot={slot}
              rows={rows}
              terminal={terminal}
              onAddFiles={() => {
                close(true);
                onAddFiles();
              }}
              onCommand={(skill) => {
                close(false);
                onCommand(skill);
              }}
              onClose={close}
            />
          )}
        </Popover>
      )}
    </>
  );
}

export function McpPopover({
  slotId,
  slot,
  anchor,
  onClose,
}: {
  slotId: string;
  slot: Pick<Slot, "mcpOff">;
  anchor: DOMRect;
  onClose: (restoreFocus: boolean) => void;
}) {
  const t = useT();
  const servers = useMcp((st) => st.servers);
  const failed = useMcp((st) => st.failed);
  return (
    <Popover anchor={anchor} label={t("ai.tools.title")} layoutKey={`${servers?.length}:${failed}`} onClose={onClose}>
      {(close) => <McpList slotId={slotId} slot={slot} onManage={() => close(false)} />}
    </Popover>
  );
}

function McpList({
  slotId,
  slot,
  head,
  onManage,
}: {
  slotId: string;
  slot: Pick<Slot, "mcpOff">;
  head?: ReactNode;
  onManage: () => void;
}) {
  const t = useT();
  const servers = useMcp((st) => st.servers);
  const status = useMcp((st) => st.status);
  const loaded = servers !== null;
  const failed = useMcp((st) => st.failed);
  const rows = useMemo(
    () => (servers ? toolsMenuRows(servers, status, slot.mcpOff) : []),
    [servers, status, slot.mcpOff],
  );

  useEffect(() => {
    void loadMcp();
  }, []);

  return (
    <>
      {head ?? (
        <div className={cx(s.item, s.itemStatic)} title={t("ai.tools.title")}>
          <Icon name="plug" className={s.itemIcon} />
          <span className={cx(s.itemLabel, s.itemTitle)}>{t("ai.tools")}</span>
        </div>
      )}
      <div className={s.separator} />
      {!loaded && !failed && (
        <div className={s.note}>
          <Spinner size={14} />
        </div>
      )}
      {failed && <ErrorText className={s.note}>{t("ai.tools.loadFailed")}</ErrorText>}
      {loaded && !failed && rows.length === 0 && <HintText className={s.note}>{t("ai.tools.empty")}</HintText>}
      {rows.map((row) => (
        <ServerRow key={row.server.id} row={row} onChange={(on) => setMcpServerOff(slotId, row.server.id, !on)} />
      ))}
      {rows.length > 0 && <HintText className={s.footnote}>{t("ai.tools.note")}</HintText>}
      <div className={s.separator} />
      <ManageItem onManage={onManage} />
    </>
  );
}

function ManageItem({ onManage }: { onManage: () => void }) {
  const t = useT();
  return (
    <button
      type="button"
      className={s.item}
      data-item
      onClick={() => {
        onManage();
        useApp.getState().openSettings(true, "ai");
      }}
    >
      <Icon name="gear-six" className={s.itemIcon} />
      <span className={s.itemLabel}>{t("ai.tools.manage")}</span>
    </button>
  );
}

function Popover({
  anchor,
  label,
  trigger,
  layoutKey,
  onClose,
  children,
}: {
  anchor: DOMRect;
  label: string;
  trigger?: string;
  layoutKey?: string;
  onClose: (restoreFocus: boolean) => void;
  children: (close: (restoreFocus: boolean) => void) => ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ left: anchor.left, top: anchor.top, transformOrigin: "left bottom" });
  // Escape closes only the menu: the panel under it has Escape keys of its own.
  const locked = usePopup(ref, onClose, { trigger, swallowEscape: true });

  // Above the anchor (the input area is at the bottom of the panel), kept inside the window, and placed again
  // whenever its height changes, as when a server's state or stderr arrives.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const place = () => {
      // Its layout size: the bounding box would take in the opening animation's scale.
      const r = { width: el.offsetWidth, height: el.offsetHeight };
      const b = windowSurface();
      const left = Math.max(b.left + 8, Math.min(anchor.left, b.right - r.width - 8));
      let top = anchor.top - r.height - 6;
      const below = top < b.top + 8;
      if (below) top = Math.min(anchor.bottom + 6, b.bottom - r.height - 8);
      setPos({ left, top: Math.max(b.top + 8, top), transformOrigin: below ? "left top" : "left bottom" });
    };
    place();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(place);
    observer.observe(el);
    return () => observer.disconnect();
  }, [anchor, layoutKey]);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    (items(el)[0] ?? el).focus({ preventScroll: true });
  }, []);

  // One highlight, from the pointer or the arrow keys alike, as in Menu: the focus follows the pointer, so the keys go
  // on from its row and Enter runs that row.
  const [byKeys, setByKeys] = useState(false);
  const onMouseMove = (e: ReactMouseEvent<HTMLDivElement>) => {
    const el = ref.current;
    // A pressed button is selecting text, such as a server's error.
    if (!el || e.buttons) return;
    const at = items(el).find((x) => x.closest(`.${s.item}, .${s.row}`)?.contains(e.target as Node));
    if (at !== document.activeElement) at?.focus({ preventScroll: true });
    // Last, because moving the focus runs onFocus.
    setByKeys(false);
  };
  // Not only ↑ and ↓ move it: → and Enter open a list, whose first row takes the focus.
  const onFocus = (e: ReactFocusEvent<HTMLDivElement>) => setByKeys(e.target.matches(":focus-visible"));

  const onKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    const el = ref.current;
    if (!el || (e.key !== "ArrowDown" && e.key !== "ArrowUp")) return;
    e.preventDefault();
    const list = items(el);
    const at = list.indexOf(document.activeElement as HTMLElement);
    const next = e.key === "ArrowDown" ? at + 1 : at <= 0 ? list.length - 1 : at - 1;
    list[next % list.length]?.focus();
  };

  if (locked) return null;
  return createPortal(
    <div
      ref={ref}
      role="dialog"
      aria-label={label}
      tabIndex={-1}
      className={cx(s.popover, byKeys && s.byKeys, overlayStyles.popIn)}
      style={pos}
      onKeyDown={onKeyDown}
      onFocus={onFocus}
      onMouseMove={onMouseMove}
    >
      {children(onClose)}
    </div>,
    document.body,
  );
}

function items(el: HTMLElement): HTMLElement[] {
  return Array.from(el.querySelectorAll<HTMLElement>("[data-item]:not(:disabled), [role=switch]:not(:disabled)"));
}

function MainView({
  slotId,
  slot,
  rows,
  terminal,
  onAddFiles,
  onCommand,
  onClose,
}: {
  slotId: string;
  slot: Pick<Slot, "mcpOff" | "screen">;
  rows: ToolsMenuRow[];
  terminal: boolean;
  onAddFiles: () => void;
  onCommand: (skill: string | null) => void;
  onClose: (restoreFocus: boolean) => void;
}) {
  const t = useT();
  const settings = useAi((st) => st.catalog.settings);
  const on = sendsScreen(slot, settings);
  const [view, setView] = useState<View>("main");
  const used = rows.filter((r) => r.on).length;
  const failed = failedServers(rows).length > 0;

  // A list's back row has the focus, and back in the menu, the item that opened the list.
  const opener = useRef<Record<List, HTMLButtonElement | null>>({ skills: null, tools: null });
  const backRow = useRef<HTMLButtonElement>(null);
  const left = useRef<List | null>(null);
  useEffect(() => {
    if (view !== "main") backRow.current?.focus({ preventScroll: true });
    else if (left.current) opener.current[left.current]?.focus({ preventScroll: true });
  }, [view]);
  const goBack = () => {
    if (view !== "main") left.current = view;
    setView("main");
  };

  if (view !== "main") {
    const head = (
      <button
        ref={backRow}
        type="button"
        className={s.item}
        title={t("btn.back")}
        aria-label={t("btn.back")}
        data-item
        onClick={goBack}
      >
        <Icon name="caret-left" className={s.itemIcon} />
        <span className={cx(s.itemLabel, s.itemTitle)}>{view === "skills" ? t("ai.add.skills") : t("ai.tools")}</span>
      </button>
    );
    return (
      <div
        className={s.view}
        onKeyDown={(e) => {
          if (e.key !== "ArrowLeft") return;
          e.preventDefault();
          goBack();
        }}
      >
        {view === "skills" ? (
          <SkillList head={head} onPick={(name) => onCommand(name)} onManage={() => onClose(false)} />
        ) : (
          <McpList slotId={slotId} slot={slot} head={head} onManage={() => onClose(false)} />
        )}
      </div>
    );
  }

  const listItem = (list: List, icon: string, label: string, extra: ReactNode, title?: string) => (
    <button
      ref={(el) => {
        opener.current[list] = el;
      }}
      type="button"
      className={s.item}
      data-item
      title={title}
      onClick={() => setView(list)}
      onKeyDown={(e) => {
        if (e.key !== "ArrowRight") return;
        e.preventDefault();
        setView(list);
      }}
    >
      <Icon name={icon} className={s.itemIcon} />
      <span className={s.itemLabel}>{label}</span>
      {extra}
      <Icon name="caret-right" size={12} className={s.itemCaret} />
    </button>
  );

  return (
    <>
      <button type="button" className={s.item} data-item onClick={onAddFiles}>
        <Icon name="paperclip" className={s.itemIcon} />
        <span className={s.itemLabel}>{t("ai.attach")}</span>
      </button>
      <button type="button" className={s.item} data-item onClick={() => onCommand(null)}>
        <Icon name="terminal" className={s.itemIcon} />
        <span className={s.itemLabel}>{t("ai.add.slash")}</span>
        <span className={s.itemHint}>/</span>
      </button>
      {/* The row toggles too, a larger target than the switch. */}
      <div
        className={cx(s.item, !terminal && s.itemDisabled)}
        onClick={(e) => terminal && !(e.target as Element).closest("button") && setSlotScreen(slotId, !on)}
      >
        <Icon name="terminal-window" className={s.itemIcon} />
        <span className={s.itemText}>
          <span className={s.itemLabel}>{t("ai.screen")}</span>
          {!terminal && <span className={s.itemNote}>{t("ai.screen.noTerminal")}</span>}
        </span>
        <span className={s.itemSwitch}>
          <Switch
            checked={terminal && on}
            disabled={!terminal}
            label={t("ai.screen")}
            onChange={(v) => setSlotScreen(slotId, v)}
          />
        </span>
      </div>
      <div className={s.separator} />
      {listItem("skills", "book-open-text", t("ai.add.skills"), null)}
      {listItem(
        "tools",
        "plug",
        t("ai.tools"),
        <>
          {failed && (
            <Tooltip label={t("ai.tools.someFailed")}>
              <span className={s.itemDot} role="img" />
            </Tooltip>
          )}
          {rows.length > 0 && (
            <span className={s.itemHint}>
              {used}/{rows.length}
            </span>
          )}
        </>,
        rows.length > 0 ? t("ai.tools.summary", { on: used, total: rows.length }) : undefined,
      )}
    </>
  );
}

function SkillList({
  head,
  onPick,
  onManage,
}: {
  head: ReactNode;
  onPick: (name: string) => void;
  onManage: () => void;
}) {
  const t = useT();
  const skills = useSkills((st) => st.skills);
  return (
    <>
      {head}
      <div className={s.separator} />
      {skills === null && (
        <div className={s.note}>
          <Spinner size={14} />
        </div>
      )}
      {skills?.length === 0 && <HintText className={s.note}>{t("ai.add.skillsEmpty")}</HintText>}
      {skills?.map((skill) => (
        <button
          key={skill.name}
          type="button"
          className={s.item}
          data-item
          title={skill.description || undefined}
          onClick={() => onPick(skill.name)}
        >
          <Icon name="book-open-text" className={s.itemIcon} />
          <span className={s.itemText}>
            <span className={s.itemLabel}>/{skill.name}</span>
            {skill.description && <span className={cx(s.itemNote, s.itemClamp)}>{skill.description}</span>}
          </span>
        </button>
      ))}
      <div className={s.separator} />
      <ManageItem onManage={onManage} />
    </>
  );
}

function ServerRow({ row, onChange }: { row: ToolsMenuRow; onChange: (on: boolean) => void }) {
  const t = useT();
  const failed = row.state === "failed";
  const state = !row.on
    ? t("ai.tools.off")
    : row.state === "running"
      ? t("ai.tools.running", { n: row.tools })
      : t(STATE_LABEL[row.state]);
  return (
    <ListRow
      size="sm"
      interactive
      className={cx(s.row, !row.on && s.rowOff)}
      leading={<span className={cx(s.dot, s[row.state])} />}
      trailing={<Switch checked={row.on} label={t("ai.tools.use", { name: row.server.name })} onChange={onChange} />}
    >
      <span className={s.name}>{row.server.name}</span>
      <span className={cx(s.transport, "selectable")}>{transportLabel(row.server.transport)}</span>
      <StatusLine tone={failed && row.on ? "error" : "neutral"}>{state}</StatusLine>
      {failed && row.error && <ErrorText className={cx(s.error, "selectable")}>{row.error}</ErrorText>}
      {failed && row.stderr.length > 0 && (
        <>
          <span className={s.stderrLabel}>{t("ai.tools.stderr")}</span>
          <pre className={cx(s.stderr, "selectable")}>{row.stderr.join("\n")}</pre>
        </>
      )}
    </ListRow>
  );
}
