// SSH section of the sidebar: how the ~/.ssh/config hosts show (the `sshConfigView` setting) and which hover buttons a host
// row carries. Pure module (no Svelte or Tauri): tested with node --test; Sidebar.svelte only paints what it returns.

/** How the hosts read from ~/.ssh/config show at the end of the SSH section. */
export const CONFIG_HOSTS_MODES = ['show', 'collapsed', 'hidden'] as const;
export type ConfigHostsMode = typeof CONFIG_HOSTS_MODES[number];

export interface ConfigHostsNow {
  /** Hosts in ~/.ssh/config. */
  total: number;
  /** Of those, the ones that match the sidebar filter (all of them with an empty filter). */
  matching: number;
  /** Something is painted above them: a saved host or folder, or an unsaved quick connection. */
  anySaved: boolean;
  /** Something is typed in the sidebar filter. */
  filtering: boolean;
}

export interface ConfigHostsView {
  /** 'fold': a header that folds (chevron, menu); 'none': no header (the list is only these hosts, as before). */
  header: 'none' | 'fold';
  /** The rows are painted. */
  open: boolean;
  /** A click on the header folds or unfolds them (never while filtering: the saved state would change without showing it). */
  canToggle: boolean;
  /** Hidden hosts worth a line that says so (with a way to show them): 0 = no line. */
  note: number;
  /** The section's "No hosts yet" text. */
  empty: boolean;
}

/**
 * What the ~/.ssh/config part of the SSH section paints.
 * - Shown: under a header that folds, or with no header when there is no saved host (as before).
 * - Collapsed: the header always (otherwise nothing could unfold them); open while filtering, like the sidebar sections (a match
 *   must never hide in a fold closed weeks ago).
 * - Hidden: nothing, as a hidden sidebar section stays hidden under a filter. A line says how many are hidden when the filter
 *   matches some of them, or when the section would otherwise look empty.
 */
export function configHostsView(mode: ConfigHostsMode, now: ConfigHostsNow): ConfigHostsView {
  const hidden = mode === 'hidden';
  const rows = !hidden && now.matching > 0;
  const header = rows && (mode === 'collapsed' || now.anySaved) ? 'fold' : 'none';
  const note = !hidden ? 0 : now.filtering ? now.matching : now.anySaved ? 0 : now.total;
  return {
    header,
    open: rows && (mode === 'show' || now.filtering),
    canToggle: header === 'fold' && !now.filtering,
    note,
    // Only when the section really has nothing: not while filtering (no match just shows nothing, like the other sections), not
    // under a quick connection, and not next to the note (it says why the list is empty).
    empty: !now.anySaved && !rows && !now.filtering && note === 0,
  };
}

/** The config rows painted right now: none while folded or hidden. Only these get a country-flag lookup (geoflag.ts
 *  `sidebarGeoWants`), as hosts in a folded folder get none: a hidden or folded host is never resolved. */
export function configRowsPainted<T>(view: Pick<ConfigHostsView, 'open'>, rows: readonly T[]): readonly T[] {
  return view.open ? rows : [];
}

/** The header click: shown <-> collapsed. Hidden stays hidden (it has no header). */
export function toggleConfigHosts(mode: ConfigHostsMode): ConfigHostsMode {
  return mode === 'show' ? 'collapsed' : mode === 'collapsed' ? 'show' : mode;
}

/** The "Show hosts from ~/.ssh/config" check of the SSH menu: hidden <-> shown (a collapsed list counts as shown). */
export function toggleConfigHostsShown(mode: ConfigHostsMode): ConfigHostsMode {
  return mode === 'hidden' ? 'show' : 'hidden';
}

/** A hover button of a host row. */
export type HostRowAction = 'claude' | 'shell' | 'edit' | 'remove' | 'save';

export interface HostRowCtx {
  /** An unsaved quick connection (quickhost.ts). */
  quick: boolean;
  /** Remote Claude is on (Settings → Agents → *Run Claude on SSH hosts*). */
  remoteClaude: boolean;
}

/** The buttons of a host row, in order. A saved host: Claude here (with remote Claude on), Shell, Edit, Delete. A quick
 *  connection: Shell and Save (no Claude: it needs a saved host; no delete: it goes away with its last pane, and closing those
 *  from its row would reach panes in other tabs the row doesn't show). Save stays at the row's right end, as before. */
export function hostRowActions(c: HostRowCtx): HostRowAction[] {
  if (c.quick) return ['shell', 'save'];
  return [...(c.remoteClaude ? ['claude' as const] : []), 'shell', 'edit', 'remove'];
}

/**
 * What a click on "Claude here" does.
 * - Shift: the "Folder, name and arguments…" dialog (it asks for the account too).
 * - `direct` (`clickOpensClaudeOn`: the same rule as a click on the row, *Click opens Claude* included): the host's default.
 * - Otherwise the choices of "Open Claude here", so the button never sends a token in one click where a click on the row
 *   would not (SECURITY.md, remote Claude: a click sends a token only with *Click opens Claude* on).
 */
export function claudeButtonAction(shift: boolean, direct: boolean): 'dialog' | 'default' | 'choices' {
  return shift ? 'dialog' : direct ? 'default' : 'choices';
}

/** Run a click on "Claude here" with the store's actions: the dialog, a launch with the host's default (which may answer
 *  'manual': the policy has to pick, so the choices open instead), or the choices. */
export function claudeButtonClick(shift: boolean, direct: boolean, act: { dialog(): void; launch(): 'manual' | void; choices(): void }): void {
  const step = claudeButtonAction(shift, direct);
  if (step === 'dialog') act.dialog();
  else if (step === 'choices' || act.launch() === 'manual') act.choices();
}

/** A host can be deleted only while it has no pane open (hostsessions.ts `hostPaneCount`: hibernated, detached and held panes
 *  count too). Deleting it then would drop those panes' sessions from the sidebar, and a kept-alive one could no longer be ended
 *  on the server. The one rule for every way to delete it: the row's button, its context menu and the host dialog (the store's
 *  `deleteHost` refuses on its own, whatever the caller checked). */
export function canDeleteHost(openSessions: number): boolean {
  return openSessions === 0;
}
/** The row's Delete button (the same rule). */
export const rowCanRemove = canDeleteHost;

/** A click on a row's Delete: refused with panes open; the first click arms it (returns the armed host), the second on the same
 *  host deletes it (returns null). `armed` is the host armed now, if any. */
export function rowRemoveClick(armed: string | null, hostId: string, openSessions: number, remove: () => void): string | null {
  if (!rowCanRemove(openSessions)) return armed === hostId ? null : armed;
  if (armed !== hostId) return hostId;
  remove();
  return null;
}

/** Is something painted above the ~/.ssh/config hosts (a saved host or folder, or a quick connection)? */
export function anythingAbove(savedPainted: boolean, quickShown: number): boolean {
  return savedPainted || quickShown > 0;
}
