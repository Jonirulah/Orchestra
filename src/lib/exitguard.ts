// Quitting Orchestra (audit P-07: UI-06, ENG-10): what must be settled before the process ends. Open file editors register a guard
// here; the store's `requestExit` asks this module what to do next, every time something changes (a save ends, the user answers).
// The window's close, the tray's Quit and an update all come through it (src-tauri/src/lifecycle.rs is the Rust side).
// Pure module (no Svelte or Tauri): tested with node --test.

/** Something with unsaved work: a file editor. */
export interface ExitGuard {
  /** What the dialog lists (host and path). */
  label: string;
  /** Has unsaved changes. */
  dirty(): boolean;
  /** A save is on its way: wait for it before deciding anything. */
  busy(): boolean;
  /** Saves; true only when the work is saved afterwards (a conflict, a refused save or an error leave it unsaved: false). */
  save(): Promise<boolean>;
}

/** The guards of the open editors. `add` returns the function that removes it (the editor's destroy). */
export class ExitGuards {
  private list = new Set<ExitGuard>();
  add(g: ExitGuard): () => void {
    this.list.add(g);
    return () => { this.list.delete(g); };
  }
  /** Read at the moment of asking: an editor may have been saved or closed meanwhile. */
  dirty(): ExitGuard[] { return [...this.list].filter((g) => g.dirty()); }
  busy(): boolean { return [...this.list].some((g) => g.busy()); }
}

/** Why the exit was asked for. `window`: the window's close; `tray`: the tray's Quit; `update`: an update about to install. */
export type ExitReason = 'window' | 'tray' | 'update';

export interface ExitFacts {
  reason: ExitReason;
  /** A save is on its way in an editor. */
  busy: boolean;
  /** Editors with unsaved changes. */
  dirty: number;
  /** The user chose «Quit without saving» in this exit. */
  discarded: boolean;
  /** Agents working or waiting for an answer (they stop with Orchestra) and «Ask before closing». */
  working: number;
  confirmClose: boolean;
  /** The user already confirmed the agents in this exit. */
  agentsOk: boolean;
}

/**
 * The next step of an exit. `wait`: a save is on its way (the dialog says so; Cancel stays). `ask`: unsaved editors or busy agents
 * (Save all / Quit without saving / Cancel). `flush`: write the state and wait for it, then quit.
 * An update already listed what it closes in its own dialog, so busy agents are not asked again for it.
 */
export function exitStep(f: ExitFacts): 'wait' | 'ask' | 'flush' {
  if (f.busy) return 'wait';
  if (f.dirty > 0 && !f.discarded) return 'ask';
  if (f.reason !== 'update' && f.confirmClose && f.working > 0 && !f.agentsOk) return 'ask';
  return 'flush';
}
