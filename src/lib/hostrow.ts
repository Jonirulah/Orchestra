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
    // With a filter typed the section says nothing when nothing matches, as today; the note says it all when it shows.
    empty: !now.anySaved && !rows && !now.filtering && note === 0,
  };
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

/** Delete from the row's button only while the host has no pane open: deleting it then would drop those panes' sessions from the
 *  sidebar, and a kept-alive one could no longer be ended on the server. The context menu and the host dialog are unchanged. */
export function rowCanRemove(openSessions: number): boolean {
  return openSessions === 0;
}
