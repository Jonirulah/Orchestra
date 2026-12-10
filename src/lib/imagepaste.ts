// Pasting and dropping images in the terminals. Pure module (no Svelte or Tauri): tested with node --test.
//
// Ctrl+V (or right-click paste) with an IMAGE and no text in the clipboard:
//  - Claude Code pane: it's sent its own "paste image" shortcut (Alt+V on Windows = ESC v). Claude reads the
//    clipboard itself and "[Image #1]" shows up, same as in its native terminal.
//  - Codex, opencode and local shells: Rust saves the image as PNG in the cache and its PATH is pasted, quoted for that shell.
//  - SSH (saved host): Rust saves the PNG, uploads it to the remote's ~/.cache/orchestra-paste/ and the remote path is pasted.
//    ~/.ssh/config aliases have no connection data of their own: notice that it isn't available.
// Files dropped on a pane: local panes get the quoted local paths; an SSH pane of a stored host (saved or an unsaved quick
// connection) uploads any file into a private folder per drop and gets the remote paths (dropupload.ts, sftp_drop.rs).
// With text in the clipboard everything stays the same (xterm pastes it, with bracketed paste).
import { activeSecretKey, providerOf, identitiesOnly, loginHostId } from './model.ts';
import { kindOf } from './agentkinds.ts';
import type { Account, Host, Pane } from './model.ts';

/** Claude Code shortcut to paste an image: on Windows/WSL it's Alt+V (its binary: `m ? "alt+v" : "ctrl+v"`), which a
 *  terminal sends as ESC followed by "v". It's sent in ONE write so Ink reads it as meta+v and not as Escape. */
export const CLAUDE_IMAGE_PASTE = '\x1bv';

export type ShellFlavor = 'pwsh' | 'cmd' | 'posix' | 'wsl';

export type PasteTarget =
  | { kind: 'claude' }
  /** Codex or opencode: their TUI recognizes the pasted path of an image and attaches it. */
  | { kind: 'agent' }
  | { kind: 'shell'; flavor: ShellFlavor }
  /** `host` = a stored host (can upload); without it there's no upload: a ~/.ssh/config alias (`alias`), or a pane whose
   *  quick connection is gone (restored after a restart). */
  | { kind: 'ssh'; host?: Host; alias?: boolean };

export type PasteAction =
  /** The usual: let xterm paste the text. */
  | 'text'
  /** Check there's an image and send Claude's shortcut. */
  | 'claude-key'
  /** Save PNG and paste its local path. */
  | 'save-path'
  /** Save PNG, upload it and paste the remote path. */
  | 'ssh-upload'
  | 'ssh-unavailable';

/** `hasImage` undefined = unknown (right click: only the text is read); Rust confirms it and, if there's none, nothing happens. */
export interface ClipState { hasText: boolean; hasImage?: boolean }

export function decidePaste(target: PasteTarget, clip: ClipState, enabled: boolean): PasteAction {
  if (clip.hasText || !enabled || clip.hasImage === false) return 'text';
  switch (target.kind) {
    case 'claude': return 'claude-key';
    case 'agent':
    case 'shell': return 'save-path';
    case 'ssh': return target.host ? 'ssh-upload' : 'ssh-unavailable';
  }
}

/** What to do with files dropped from Explorer (doesn't depend on the setting: dropping is already explicit). */
export type DropPlan =
  | { do: 'paste'; text: string }
  /** Every dropped path: Rust decides what can go (files only, size caps) and says what it skipped. */
  | { do: 'upload'; paths: string[] }
  | { do: 'unavailable'; why: 'alias' | 'unsaved' }
  | { do: 'nothing' };

const IMAGE_EXT = /\.(png|jpe?g|gif|webp|bmp)$/i;
export const isImagePath = (p: string): boolean => IMAGE_EXT.test(p);

export function planDrop(target: PasteTarget, paths: readonly string[]): DropPlan {
  const ps = paths.filter((p) => p.length > 0);
  if (!ps.length) return { do: 'nothing' };
  if (target.kind === 'ssh') {
    if (!target.host) return { do: 'unavailable', why: target.alias ? 'alias' : 'unsaved' };
    return { do: 'upload', paths: ps };
  }
  return { do: 'paste', text: ps.map((p) => quoteFor(target, p)).join(' ') };
}

// ---------- quoting paths ----------

/** PowerShell: as is if "safe"; otherwise single quotes (also doubling the typographic ones ‘ ’ ‚ ‛). */
export function quotePwsh(p: string): string {
  if (/^[A-Za-z0-9_\\/.:~+-]+$/.test(p)) return p;
  return `'${p.replace(/['‘’‚‛]/g, (c) => c + c)}'`;
}

/** cmd.exe: double quotes if there are spaces or special characters (a Windows path can't contain a double quote). */
export function quoteCmd(p: string): string {
  return /[\s&()[\]{}^=;!'+,`~%]/.test(p) ? `"${p}"` : p;
}

/** sh/bash/zsh: as is if safe; otherwise single quotes with ' -> '\''. */
export function quotePosix(p: string): string {
  if (/^[A-Za-z0-9_/.:@%+=,-]+$/.test(p)) return p;
  return `'${p.replace(/'/g, `'\\''`)}'`;
}

/** An agent's TUI (Claude, Codex, opencode): double quotes only if there are spaces (they all strip them when recognizing the path). */
export function quoteAgent(p: string): string {
  return /\s/.test(p) ? `"${p}"` : p;
}

/** C:\Users\x -> /mnt/c/Users/x (WSL). A path that isn't a drive path is left with forward slashes. */
export function wslPath(p: string): string {
  const m = /^([A-Za-z]):[\\/](.*)$/.exec(p);
  const rest = (m ? m[2] : p).replace(/\\/g, '/');
  return m ? `/mnt/${m[1].toLowerCase()}/${rest}` : rest;
}

/** C:\Users\x -> /c/Users/x (Git Bash / MSYS). */
export function msysPath(p: string): string {
  const m = /^([A-Za-z]):[\\/](.*)$/.exec(p);
  const rest = (m ? m[2] : p).replace(/\\/g, '/');
  return m ? `/${m[1].toLowerCase()}/${rest}` : rest;
}

/** LOCAL Windows path ready to paste in that pane. */
export function quoteFor(target: PasteTarget, p: string): string {
  switch (target.kind) {
    case 'claude':
    case 'agent': return quoteAgent(p);
    case 'ssh': return quotePosix(p);
    case 'shell':
      switch (target.flavor) {
        case 'pwsh': return quotePwsh(p);
        case 'cmd': return quoteCmd(p);
        case 'posix': return quotePosix(msysPath(p));
        case 'wsl': return quotePosix(wslPath(p));
      }
  }
}

// ---------- from a pane to its target ----------

const base = (prog: string): string => (prog.split(/[\\/]/).pop() ?? '').toLowerCase().replace(/\.exe$/, '');

/** Shell of a local pane by its profile (`ref`) or, otherwise, by the program. */
export function shellFlavor(p: Pick<Pane, 'ref' | 'spec'>): ShellFlavor {
  const ref = p.ref ?? '';
  if (ref === 'cmd') return 'cmd';
  if (ref === 'gitbash') return 'posix';
  if (ref.startsWith('wsl:')) return 'wsl';
  const b = base(p.spec.program);
  if (b === 'cmd') return 'cmd';
  if (b === 'wsl') return 'wsl';
  if (b === 'bash' || b === 'sh' || b === 'zsh' || b === 'fish') return 'posix';
  return 'pwsh';
}

export function pasteTarget(p: Pick<Pane, 'kind' | 'ref' | 'spec'>, accounts: readonly Account[], hosts: readonly Host[]): PasteTarget {
  if (p.kind === 'agent') {
    const acc = accounts.find((a) => a.id === p.ref);
    return kindOf(providerOf(acc)).launch.adapter === 'claude' ? { kind: 'claude' } : { kind: 'agent' }; // kinds: the Claude Code TUI
  }
  if (p.kind === 'ssh') {
    if (p.ref?.startsWith('cfg:')) return { kind: 'ssh', alias: true };
    const host = p.ref ? hosts.find((h) => h.id === p.ref) : undefined;
    return host ? { kind: 'ssh', host } : { kind: 'ssh' };
  }
  return { kind: 'shell', flavor: shellFlavor(p) };
}

/** Target `ssh_upload_image` expects (same Rust `Dest` as the server metrics): only the secret's NAME. */
export interface UploadDest {
  user?: string; host: string; port: number; identity?: string; identitiesOnly: boolean; jump?: string; secretKey?: string;
  /** Only to label an in-app login dialog and offer to save the password there (never part of the target). */
  hostId?: string;
}

export function uploadDest(h: Host): UploadDest {
  const jump = h.proxyJump?.trim();
  const sk = activeSecretKey(h);
  const hid = loginHostId(h);
  return {
    host: h.host, port: h.port ?? 22,
    ...(h.user ? { user: h.user } : {}),
    ...(h.identityFile ? { identity: h.identityFile } : {}),
    identitiesOnly: identitiesOnly(h),
    ...(jump ? { jump } : {}),
    ...(sk ? { secretKey: sk } : {}),
    ...(hid ? { hostId: hid } : {}),
  };
}

/** Rust error "too-large:<bytes>" -> MB (one decimal), or null if it's another error. */
export function tooLargeMb(err: string): number | null {
  const m = /too-large:(\d+)/.exec(err);
  return m ? Math.round(Number(m[1]) / 104857.6) / 10 : null;
}
