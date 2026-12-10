// Shared, reactive server readings for the pane footers (setting `paneMetrics`). Written by PaneMetricsHost (one instance, mounted
// while the setting is on), read by every PaneMetrics footer. This computer's readings live in localload.svelte.ts.
import type { RemoteSnap } from './statusbar.ts';

export const paneLoad = $state<{ remote: Record<string, RemoteSnap> }>({ remote: {} });

/** Drops everything (setting turned off): a footer shown again starts from "…", never from an old number. */
export function clearPaneLoad(): void {
  paneLoad.remote = {};
}
