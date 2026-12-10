import { create } from "zustand";
import type { HostsSort } from "@/ipc/types";

export type ListSort = Extract<HostsSort, "recent" | "name" | "address" | "custom">;
export type HostSort = HostsSort;
export const LIST_SORTS: ListSort[] = ["recent", "name", "address", "custom"];
export const STATS_SORTS: Exclude<HostSort, ListSort>[] = ["status", "cpu", "memory", "disk", "network", "uptime"];

export const isListSort = (sort: HostSort): sort is ListSort => (LIST_SORTS as HostSort[]).includes(sort);

/** Hosts page state that survives navigating to the editor and back. */
interface HostsUi {
  selection: string[];
  favorites: boolean;
  tags: string[];
  select(selection: string[]): void;
  setFavorites(favorites: boolean): void;
  setTags(tags: string[]): void;
  clearFilters(): void;
}

export const useHostsUi = create<HostsUi>((set) => ({
  selection: [],
  favorites: false,
  tags: [],
  select: (selection) => set({ selection }),
  setFavorites: (favorites) => set({ favorites }),
  setTags: (tags) => set({ tags }),
  clearFilters: () => set({ favorites: false, tags: [] }),
}));
