// Resource use of each pane's process tree (machine.rs `machine_panes`): pure helpers for the compact pane-header line.
// No Svelte or Tauri: tested with node --test.

/** What `machine_panes` returns per pane. `cpu` = % of the WHOLE machine; bytes for memory. */
export interface PaneUse { paneId: string; cpu: number; ram: number; vram: number; procs: number }

/** Below these the line is not shown: a pane idling at a prompt is noise. */
export const SHOW_CPU_PCT = 5;
export const SHOW_RAM = 1.5 * 1024 ** 3;
export const SHOW_VRAM = 256 * 1024 ** 2;

const GB = 1024 ** 3;

function size(b: number): string {
  if (!Number.isFinite(b) || b < 0) b = 0;
  return b >= GB ? `${(b / GB).toFixed(1)} GB` : `${Math.round(b / 1024 ** 2)} MB`;
}

/** Is it worth showing? Any of CPU, RAM or VRAM above its threshold. */
export function significant(u: PaneUse | null | undefined): boolean {
  if (!u) return false;
  return u.cpu >= SHOW_CPU_PCT || u.ram >= SHOW_RAM || u.vram >= SHOW_VRAM;
}

/**
 * Automatic hibernation of a local pane: may a process started in it (a build, a dev server) still be working? Only a reading of
 * that pane taken for this decision says no: no reading, no row for the pane, or a CPU figure that isn't a number counts as busy,
 * so the pane is left for a later look rather than closed with its work.
 */
export function childrenMayBeBusy(u: PaneUse | null | undefined): boolean {
  return !u || !Number.isFinite(u.cpu) || u.cpu >= SHOW_CPU_PCT;
}

/** Compact text: "CPU 12% · 3.1 GB · VRAM 2.0 GB" (VRAM only if it uses some). `null` = nothing worth showing. */
export function paneResText(u: PaneUse | null | undefined): string | null {
  if (!u || !significant(u)) return null;
  const parts = [`CPU ${Math.round(Math.min(100, Math.max(0, u.cpu)))}%`, size(u.ram)];
  if (u.vram >= SHOW_VRAM) parts.push(`VRAM ${size(u.vram)}`);
  return parts.join(' · ');
}

/** Valid list from Rust (anything malformed is dropped) indexed by pane. */
export function byPane(list: unknown): Record<string, PaneUse> {
  const out: Record<string, PaneUse> = {};
  if (!Array.isArray(list)) return out;
  for (const x of list) {
    if (!x || typeof x !== 'object') continue;
    const u = x as Record<string, unknown>;
    const n = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) && v >= 0 ? v : null);
    const cpu = n(u.cpu), ram = n(u.ram), vram = n(u.vram), procs = n(u.procs);
    if (typeof u.paneId !== 'string' || cpu === null || ram === null || vram === null || procs === null) continue;
    out[u.paneId] = { paneId: u.paneId, cpu, ram, vram, procs };
  }
  return out;
}
