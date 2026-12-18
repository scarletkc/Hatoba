import { useMemo, useState, type KeyboardEvent, type SyntheticEvent } from "react";
import {
  Button,
  Chip,
  EmptyState,
  IconButton,
  Menu,
  PageHeader,
  SearchField,
  confirm,
  isImeEvent,
  layoutStyles,
  toast,
  type MenuEntry,
} from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { useListControls } from "@/features/keys/useListControls";
import { useT } from "@/i18n";
import { api } from "@/ipc/api";
import type { SnippetView } from "@/ipc/types";
import { writeClipboard } from "@/lib/clipboard";
import { cx } from "@/lib/cx";
import { focusListOnPress } from "@/lib/listPointer";
import { oneLine, snippetMatches } from "@/session/suggest";
import { SnippetDialog } from "./SnippetDialog";
import s from "./SnippetsPage.module.css";

const TAGS_SHOWN = 2;

/** Keeps a double-click on a row's button from opening the snippet. */
const keepClick = (e: SyntheticEvent) => e.stopPropagation();

export function SnippetsPage() {
  const t = useT();
  const snippets = useVaultData((st) => st.snippets);
  const loaded = useVaultData((st) => st.loaded);
  const [query, setQuery] = useState("");
  const [dialog, setDialog] = useState<{ snippet: SnippetView | null } | null>(null);
  const visible = useMemo(() => (query.trim() ? snippetMatches(query.trim(), snippets) : snippets), [snippets, query]);
  const list = useListControls(visible, (x) => x.id, { selectsFirst: false });
  const { selected } = list;

  const edit = (snippet: SnippetView) => setDialog({ snippet });

  const copy = async (snippet: SnippetView) => {
    try {
      await writeClipboard(snippet.command);
      toast(t("btn.copied"), "success");
    } catch {
      toast(t("clipboard.unavailable"), "error");
    }
  };

  const remove = async (snippet: SnippetView) => {
    const ok = await confirm({
      title: t("snippets.delete.title", { name: snippet.name }),
      body: t("snippets.delete.body"),
      confirmLabel: t("btn.delete"),
      danger: true,
    });
    if (!ok) return;
    try {
      await api.snippet_delete(snippet.id);
      list.selectAfter(snippet);
      await useVaultData.getState().reload();
    } catch (e) {
      toast(errorMessage(t, e), "error");
    }
  };

  const menuEntries = (snippet: SnippetView): MenuEntry[] => [
    { label: t("btn.edit"), icon: "pencil-simple", onSelect: () => edit(snippet) },
    { label: t("snippets.copy"), icon: "copy", onSelect: () => void copy(snippet) },
    { kind: "separator" },
    { label: t("btn.delete"), icon: "trash", danger: true, onSelect: () => void remove(snippet) },
  ];

  const listKeys = list.handleKeys((x) => void remove(x));
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === "Enter" && e.target === list.listRef.current && selected && !isImeEvent(e)) {
      e.preventDefault();
      edit(selected);
    } else listKeys(e);
  };

  const addButton = (
    <Button variant="primary" icon="plus" disabled={!loaded} onClick={() => setDialog({ snippet: null })}>
      {t("snippets.add")}
    </Button>
  );
  const dialogs = dialog && (
    <SnippetDialog
      // Keeps what was typed when the first snippet, such as a synced one, replaces the empty page.
      key="dialog"
      snippet={dialog.snippet}
      onClose={() => setDialog(null)}
      onSaved={(saved) => {
        setDialog(null);
        if (!dialog.snippet) setQuery("");
        list.select(saved);
      }}
    />
  );

  if (loaded && snippets.length === 0) {
    return (
      <div className={s.page}>
        <PageHeader title={t("snippets.title")} count={t("snippets.count", { n: 0 })} />
        <div className={s.emptyWrap}>
          <EmptyState
            icon="brackets-curly"
            title={t("snippets.empty.title")}
            body={t("snippets.empty.body")}
            actions={addButton}
          />
        </div>
        {dialogs}
      </div>
    );
  }

  const rowMenu = list.rowMenu(menuEntries);
  return (
    <div className={s.page} onKeyDown={onKeyDown}>
      <PageHeader
        title={t("snippets.title")}
        count={loaded ? t("snippets.count", { n: snippets.length }) : undefined}
        search={
          <SearchField
            ref={list.searchRef}
            value={query}
            onChange={setQuery}
            placeholder={t("snippets.search")}
            width={200}
          />
        }
      >
        {addButton}
      </PageHeader>
      <div className={s.body}>
        <div className={cx(layoutStyles.tableHead, s.cols)}>
          <span>{t("snippets.col.name")}</span>
          <span className={s.tags}>{t("snippets.col.tags")}</span>
          <span />
        </div>
        {/* The focus stays on the list; the active option tells a screen reader which snippet is selected. */}
        <div
          {...list.listProps}
          className={s.list}
          aria-label={t("snippets.title")}
          onMouseDown={(e) => focusListOnPress(e, list.listRef.current)}
        >
          {loaded && visible.length === 0 && <div className={s.noMatch}>{t("snippets.noMatch")}</div>}
          {visible.map((x) => (
            <div
              key={x.id}
              {...list.rowProps(x)}
              className={cx(s.row, s.cols, x === selected && s.rowOn)}
              onDoubleClick={() => edit(x)}
            >
              <span className={s.titles}>
                <span className={s.name} title={x.name}>
                  {x.name}
                </span>
                <span className={s.command} title={x.command}>
                  {oneLine(x.command)}
                </span>
              </span>
              <span className={s.tags} title={x.tags.join(", ")}>
                {x.tags.slice(0, TAGS_SHOWN).map((tag) => (
                  <Chip key={tag} className={s.tag}>
                    <span className={s.tagText}>{tag}</span>
                  </Chip>
                ))}
                {x.tags.length > TAGS_SHOWN && <span className={s.more}>+{x.tags.length - TAGS_SHOWN}</span>}
              </span>
              <span className={s.actions} onDoubleClick={keepClick}>
                <IconButton icon="copy" label={t("snippets.copy")} onClick={() => void copy(x)} />
                <IconButton icon="pencil-simple" label={t("btn.edit")} onClick={() => edit(x)} />
                <IconButton icon="trash" label={t("btn.delete")} danger onClick={() => void remove(x)} />
              </span>
            </div>
          ))}
        </div>
      </div>
      {rowMenu && <Menu {...rowMenu} />}
      {dialogs}
    </div>
  );
}
