import { useId, useRef, useState, type KeyboardEvent, type MouseEvent } from "react";
import { useMenu, type MenuAnchor, type MenuEntry } from "@hatoba/ui";
import { useApp } from "@/app/store";
import { openItemMenuByKey } from "@/lib/itemMenuKey";
import { isMac } from "@/lib/platform";

/**
 * Selection, keys and the item menu of a page list, as the hosts list has them: the focus
 * stays on the list, Up and Down move the selection, also from the search box, Shift+F10 and the
 * Menu key open the selected item's menu, Delete removes, and typing in the list starts a search.
 * `selectsFirst` is for a page that shows the selected item beside the list.
 */
export function useListControls<T>(
  visible: readonly T[],
  idOf: (item: T) => string,
  { selectsFirst = true }: { selectsFirst?: boolean } = {},
) {
  const platform = useApp((st) => st.info.platform);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [menuId, setMenuId] = useState<string | null>(null);
  const menu = useMenu();
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const optionId = `${useId()}-row-`;
  const selected = visible.find((x) => idOf(x) === selectedId) ?? (selectsFirst ? visible[0] : undefined) ?? null;
  const menuItem = visible.find((x) => idOf(x) === menuId);

  const move = (delta: number) => {
    const index = selected ? visible.indexOf(selected) : -1;
    const next = visible[Math.max(0, Math.min(visible.length - 1, index + delta))];
    if (!next) return;
    setSelectedId(idOf(next));
    requestAnimationFrame(() =>
      listRef.current?.querySelector(`[data-id="${CSS.escape(idOf(next))}"]`)?.scrollIntoView({ block: "nearest" }),
    );
  };

  const openMenu = (id: string, at: MenuAnchor) => {
    setSelectedId(id);
    setMenuId(id);
    menu.openAt(at);
  };

  const handleKeys = (onDelete: (item: T) => void) => (e: KeyboardEvent) => {
    const inSearch = e.target === searchRef.current;
    const onList = e.target === listRef.current;
    if (!inSearch && !onList) return;
    if (openItemMenuByKey(e, listRef.current, selected && idOf(selected), openMenu)) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      move(e.key === "ArrowDown" ? 1 : -1);
    } else if (onList && selected && (e.key === "Delete" || (isMac(platform) && e.metaKey && e.key === "Backspace"))) {
      e.preventDefault();
      // A held key would remove row after row where removing asks nothing.
      if (!e.repeat) onDelete(selected);
    } else if (onList && e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey && e.key !== " ") {
      searchRef.current?.focus();
    }
  };

  return {
    selected,
    /** The props of the item menu while it is open, with `entries` for its row. */
    rowMenu: (entries: (item: T) => MenuEntry[]) =>
      menu.anchor && menuItem ? { anchor: menu.anchor, onClose: menu.close, entries: entries(menuItem) } : null,
    searchRef,
    listRef,
    /** The page's key handler, with Delete removing the selected row. */
    handleKeys,
    /** Selects the row that takes the place of `item` once it is removed. */
    selectAfter: (item: T) => {
      const index = visible.indexOf(item);
      const next = visible[index + 1] ?? visible[index - 1];
      setSelectedId(next ? idOf(next) : null);
    },
    select: (item: T) => setSelectedId(idOf(item)),
    listProps: {
      ref: listRef,
      tabIndex: 0,
      role: "listbox",
      "aria-activedescendant": selected ? optionId + idOf(selected) : undefined,
    },
    rowProps: (item: T) => ({
      id: optionId + idOf(item),
      role: "option",
      "aria-selected": item === selected,
      "data-id": idOf(item),
      onClick: () => setSelectedId(idOf(item)),
      onContextMenu: (e: MouseEvent) => {
        e.preventDefault();
        openMenu(idOf(item), { x: e.clientX, y: e.clientY });
      },
    }),
  };
}
