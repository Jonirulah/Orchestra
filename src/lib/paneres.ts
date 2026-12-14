// Resource use of each pane's process tree (machine.rs `machine_panes`): pure helpers for the compact pane-header line.
// No Svelte or Tauri: tested with node --test.

/** What `machine_panes` returns per pane. `cpu` = % of the WHOLE machine; bytes for memory; `cpuMs` = CPU time the tree has
 *  used so far (ms, summed over its processes); `late` = processes of the tree started well after its root; `newest` = start
 *  (epoch s) of its newest process (machine.rs). */
export interface PaneUse { paneId: string; cpu: number; ram: number; vram: number; procs: number; cpuMs: number; late: number; newest: number }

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

/** One earlier reading of a pane's tree, kept for the next look (automatic hibernation). */
export interface TreeReading { at: number; cpuMs: number; startedAt: number | undefined; procs: number; newest: number }

/** Two readings this far apart (ms) at least, and at most, make evidence; otherwise the pane waits for the next look. */
export const QUIET_MIN_GAP_MS = 20_000;
export const QUIET_MAX_GAP_MS = 5 * 60_000;
/** Between the two readings the tree used at most this share of ONE core on average (3 % = 0.9 s of CPU in 30 s). */
export const QUIET_CORE_SHARE = 0.03;

/**
 * Automatic hibernation of a local pane (owner decision D11): is there fresh evidence that nothing in its tree is working? Only
 * when this reading (`cur`, taken now) shows little CPU AND, since an earlier reading of the same process (`prev`, 20 s to
 * 5 min ago), the tree used almost no CPU time (a 300 ms sample can miss a bursty or I/O-bound build; its CPU time can't) and
 * kept the same processes (a process alive now that started in between, such as a compiler a build forked, or one fewer, is
 * work; a child that started and ended entirely between the two readings is not seen).
 * With `spareChildren` (the opt-in setting), a process the pane started later on (a dev server waiting for requests, a test
 * watcher) keeps it awake whatever CPU it uses. Anything missing, stale or odd (CPU time going down: a process ended) is not
 * evidence: the pane waits for a later look.
 */
export function treeQuiet(prev: TreeReading | undefined, cur: PaneUse | null | undefined, now: number, startedAt: number | undefined, spareChildren: boolean): boolean {
  if (!cur || childrenMayBeBusy(cur)) return false;
  if (spareChildren && cur.late > 0) return false;
  if (!prev || startedAt === undefined || prev.startedAt !== startedAt) return false;
  const gap = now - prev.at;
  if (!(gap >= QUIET_MIN_GAP_MS && gap <= QUIET_MAX_GAP_MS)) return false;
  if (cur.procs !== prev.procs || cur.newest !== prev.newest) return false;
  const used = cur.cpuMs - prev.cpuMs;
  return used >= 0 && used <= gap * QUIET_CORE_SHARE;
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
    const cpu = n(u.cpu), ram = n(u.ram), vram = n(u.vram), procs = n(u.procs), cpuMs = n(u.cpuMs), late = n(u.late), newest = n(u.newest);
    if (typeof u.paneId !== 'string' || cpu === null || ram === null || vram === null || procs === null || cpuMs === null || late === null || newest === null) continue;
    out[u.paneId] = { paneId: u.paneId, cpu, ram, vram, procs, cpuMs, late, newest };
  }
  return out;
}
