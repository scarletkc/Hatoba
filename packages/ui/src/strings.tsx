import { createContext, useContext, type ReactNode } from "react";

export interface UiStrings {
  show: string;
  hide: string;
  removeTag: (name: string) => string;
  cancel: string;
  close: string;
}

const ENGLISH: UiStrings = {
  show: "Show",
  hide: "Hide",
  removeTag: (name) => `Remove tag ${name}`,
  cancel: "Cancel",
  close: "Close",
};

const UiStringsContext = createContext<UiStrings>(ENGLISH);

export function UiStringsProvider({ strings, children }: { strings: UiStrings; children: ReactNode }) {
  return <UiStringsContext.Provider value={strings}>{children}</UiStringsContext.Provider>;
}

export const useUiStrings = () => useContext(UiStringsContext);
