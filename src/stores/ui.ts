import { create } from "zustand";
import type { Theme } from "../lib/types";
import { applyThemeToDocument, readStoredTheme } from "../lib/theme";

interface UiState {
  theme: Theme;
  setTheme: (t: Theme) => void;
  applyTheme: () => void;
  /** Goes up by one on every "Refresh"; screens that fetch for themselves depend on it. */
  refreshTick: number;
  bumpRefresh: () => void;
}

export const useUiStore = create<UiState>((set, get) => ({
  theme: readStoredTheme(),
  setTheme: (theme) => {
    applyThemeToDocument(theme);
    set({ theme });
  },
  applyTheme: () => applyThemeToDocument(get().theme),
  refreshTick: 0,
  bumpRefresh: () => set((s) => ({ refreshTick: s.refreshTick + 1 })),
}));
