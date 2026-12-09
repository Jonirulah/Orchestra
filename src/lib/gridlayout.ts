// Grid layouts beyond the plain cols × rows grid: "Automatic" (follows the pane count: 1, 1|1, 1+2, 2×2, 3×2, 4×2, then 4×3
// and 4×4; it grows instead of sending a pane to the background) and "1+2" (one big pane on the left, two stacked on the
// right). Also the layout a new tab starts with, and where the splitters are drawn when a pane spans tracks.
// Pure module (no Svelte or Tauri): tested with node --test.
import { GRID_MODES, ONE_TWO_SLOTS, PRESETS, equalTracks, freeCell, isOneTwo, keepFocusVisible, reflow } from './model.ts';
import type { GridMode, Pane, Slot, Workspace } from './model.ts';

/** Every layout a tab can be given from the picker, the background menu or the "new tab" setting. */
export const LAYOUT_IDS: readonly string[] = ['auto', '1+2', ...PRESETS.map((p) => p.id)];
export type LayoutId = string;

/** Shape of an automatic grid: '1+2' or a uniform 'CxR'. */
export type Shape = string;

/** Above this many panes Automatic stops growing (4 × 4) and the rest go to the background, as in any full grid. */
export const AUTO_MAX = 16;

/** The Automatic shape for `n` panes. */
export function autoShape(n: number): Shape {
  if (n <= 1) return '1x1';
  if (n === 2) return '2x1';
  if (n === 3) return '1+2';
  if (n === 4) return '2x2';
  if (n <= 6) return '3x2';
  if (n <= 8) return '4x2';
  if (n <= 12) return '4x3';
  return '4x4';
}

/** Columns and rows of a shape or layout id ('1+2' is 2 × 2). null for anything else ('auto' included). */
export function shapeDims(shape: string): { cols: number; rows: number } | null {
  if (shape === '1+2') return { cols: 2, rows: 2 };
  const m = /^([1-8])x([1-8])$/.exec(shape);
  return m ? { cols: Number(m[1]), rows: Number(m[2]) } : null;
}

/** A layout id that exists, or `fallback`. */
export function cleanLayoutId(v: unknown, fallback: LayoutId): LayoutId {
  return typeof v === 'string' && LAYOUT_IDS.includes(v) ? v : fallback;
}

/** A saved `Workspace.layout` that exists, or undefined (the plain grid). Imported data is untrusted. */
export function cleanMode(v: unknown): GridMode | undefined {
  return GRID_MODES.includes(v as GridMode) ? (v as GridMode) : undefined;
}

/** The shape the grid has now: '1+2' when a pane (or the empty big slot of a "1+2" tab) spans the left column, else 'CxR'. */
export function currentShape(ws: Workspace): Shape {
  const c = ws.cols.length;
  const r = ws.rows.length;
  if (c === 2 && r === 2 && (isOneTwo(ws) || ws.panes.some((p) => !p.parked && p.col === 0 && p.row === 0 && p.rowSpan === 2))) return '1+2';
  return `${c}x${r}`;
}

/** Panes in the order they are laid out again: the visible ones by row then column, then the background ones. */
function layoutOrder(ws: Workspace): Pane[] {
  const visible = ws.panes.filter((p) => !p.parked).sort((a, b) => a.row - b.row || a.col - b.col);
  return [...visible, ...ws.panes.filter((p) => p.parked)];
}

/** Lays every pane out again in `shape` with equal tracks; those that don't fit go to the background (never closed). */
export function arrange(ws: Workspace, shape: Shape): void {
  if (shape !== '1+2') {
    const d = shapeDims(shape) ?? { cols: 2, rows: 2 };
    reflow(ws, d.cols, d.rows);
    return;
  }
  const ordered = layoutOrder(ws);
  ws.cols = equalTracks(2);
  ws.rows = equalTracks(2);
  ordered.forEach((p, i) => {
    const s: Slot | undefined = ONE_TWO_SLOTS[i];
    if (s) Object.assign(p, { col: s.col, row: s.row, colSpan: s.colSpan, rowSpan: s.rowSpan, parked: false });
    else Object.assign(p, { col: -1, row: -1, colSpan: 1, rowSpan: 1, parked: true });
  });
  if (ws.maximizedId && ws.panes.find((p) => p.id === ws.maximizedId)?.parked) ws.maximizedId = undefined;
  keepFocusVisible(ws);
}

/**
 * Automatic tab: fits the grid to `n` panes (the ones it has, or one more just before adding a pane). A different shape lays
 * the panes out again with equal tracks; the same shape keeps the user's track sizes and only brings background panes back
 * into free slots. Returns whether anything changed. Does nothing in other tabs.
 */
export function fitAuto(ws: Workspace, n: number = ws.panes.length): boolean {
  if (ws.layout !== 'auto') return false;
  const shape = autoShape(n);
  if (currentShape(ws) !== shape) {
    arrange(ws, shape);
    return true;
  }
  let changed = false;
  for (const p of ws.panes) {
    if (!p.parked) continue;
    const s = freeCell(ws);
    if (!s) break;
    Object.assign(p, { col: s.col, row: s.row, colSpan: s.colSpan, rowSpan: s.rowSpan, parked: false });
    changed = true;
  }
  return changed;
}

/**
 * Makes a tab's layout sound after it was read from disk, a backup, a saved workspace or a duplicate: an unknown mode drops to
 * the plain grid, an Automatic tab is fitted to its panes, and a "1+2" tab whose panes don't sit on its three slots (an older
 * Orchestra moved them, or the grid was edited by hand) is laid out again. A plain grid is left as it is.
 */
export function normalizeLayout(ws: Workspace): void {
  const mode = cleanMode(ws.layout);
  if (!mode) { delete ws.layout; return; }
  ws.layout = mode;
  if (mode === 'auto') {
    if (!fitsSlots(ws, currentShape(ws) === '1+2' ? ONE_TWO_SLOTS : null)) arrange(ws, autoShape(ws.panes.length));
    else fitAuto(ws);
    return;
  }
  if (!fitsSlots(ws, isOneTwo(ws) ? ONE_TWO_SLOTS : undefined)) arrange(ws, '1+2');
}

/** Every visible pane sits exactly on one of `slots` (or, with null, on 1×1 cells of the grid), none on top of another.
 *  undefined `slots` = the grid doesn't even have the shape. */
function fitsSlots(ws: Workspace, slots: readonly Slot[] | null | undefined): boolean {
  if (slots === undefined) return false;
  const taken = new Set<string>();
  for (const p of ws.panes) {
    if (p.parked) continue;
    const ok = slots
      ? slots.some((s) => s.col === p.col && s.row === p.row && s.colSpan === p.colSpan && s.rowSpan === p.rowSpan)
      : p.colSpan === 1 && p.rowSpan === 1 && p.col >= 0 && p.row >= 0 && p.col < ws.cols.length && p.row < ws.rows.length;
    if (!ok) return false;
    for (let r = p.row; r < p.row + p.rowSpan; r++) for (let c = p.col; c < p.col + p.colSpan; c++) {
      if (taken.has(`${c},${r}`)) return false;
      taken.add(`${c},${r}`);
    }
  }
  return true;
}

/** Gives the tab layout `id`: Automatic, "1+2" or a uniform preset (which drops any mode). Unknown ids do nothing. */
export function applyLayout(ws: Workspace, id: LayoutId): void {
  if (id === 'auto') {
    ws.layout = 'auto';
    arrange(ws, autoShape(ws.panes.length));
    return;
  }
  const d = shapeDims(id);
  if (!d || !LAYOUT_IDS.includes(id)) return;
  if (id === '1+2') ws.layout = '1+2';
  else delete ws.layout;
  arrange(ws, id);
}

/** Tracks of a new tab with layout `id`, and its mode. Automatic starts as one pane. */
export function newTabLayout(id: LayoutId): { cols: number; rows: number; layout?: GridMode } {
  if (id === 'auto') return { cols: 1, rows: 1, layout: 'auto' };
  if (id === '1+2') return { cols: 2, rows: 2, layout: '1+2' };
  const d = shapeDims(id) ?? { cols: 2, rows: 2 };
  return { cols: d.cols, rows: d.rows };
}

/** The picker and the background menu mark the current layout with this id ('auto', '1+2' or 'CxR'). */
export function layoutIdOf(ws: Workspace): LayoutId {
  if (ws.layout === 'auto') return 'auto';
  if (isOneTwo(ws)) return '1+2';
  return `${ws.cols.length}x${ws.rows.length}`;
}

/** One piece of a splitter: between track `i` and `i + 1`, drawn from `start` to `end` (fractions of the other axis). */
export interface SplitSeg { i: number; at: number; start: number; end: number; /** First track of the run (a stable key). */ k: number }

/**
 * Splitters to draw. A splitter is cut where a block (pane or empty slot) spans across it, so in "1+2" the horizontal one only
 * runs along the right column instead of crossing the big pane.
 */
export function splitSegments(cols: readonly number[], rows: readonly number[], blocks: readonly Slot[]): { v: SplitSeg[]; h: SplitSeg[] } {
  const cum = (a: readonly number[], k: number) => a.slice(0, k).reduce((x, y) => x + y, 0);
  const segs = (along: readonly number[], across: readonly number[], crosses: (b: Slot, i: number, k: number) => boolean): SplitSeg[] => {
    const out: SplitSeg[] = [];
    for (let i = 0; i < along.length - 1; i++) {
      let runStart = -1;
      for (let k = 0; k <= across.length; k++) {
        const cut = k === across.length || blocks.some((b) => crosses(b, i, k));
        if (!cut && runStart < 0) runStart = k;
        if (cut && runStart >= 0) {
          out.push({ i, at: cum(along, i + 1), start: cum(across, runStart), end: cum(across, k), k: runStart });
          runStart = -1;
        }
      }
    }
    return out;
  };
  return {
    // Vertical splitter after column i, at row k: cut when a block covers columns i and i + 1 in that row.
    v: segs(cols, rows, (b, i, k) => b.col <= i && b.col + b.colSpan - 1 >= i + 1 && b.row <= k && b.row + b.rowSpan - 1 >= k),
    h: segs(rows, cols, (b, i, k) => b.row <= i && b.row + b.rowSpan - 1 >= i + 1 && b.col <= k && b.col + b.colSpan - 1 >= k),
  };
}
