import { create } from "zustand";
import type { Theme } from "../lib/types";
import { applyThemeToDocument, readStoredTheme } from "../lib/theme";

interface UiState {
  theme: Theme;
  setTheme: (t: Theme) => void;
  applyTheme: () => void;
}

export const useUiStore = create<UiState>((set, get) => ({
  theme: readStoredTheme(),
  setTheme: (theme) => {
    applyThemeToDocument(theme);
    set({ theme });
  },
  applyTheme: () => applyThemeToDocument(get().theme),
}));
