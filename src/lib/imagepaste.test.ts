import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  CLAUDE_IMAGE_PASTE, decidePaste, isImagePath, msysPath, pasteTarget, planDrop, quoteAgent, quoteCmd, quoteFor,
  quotePosix, quotePwsh, shellFlavor, tooLargeMb, uploadDest, wslPath,
} from './imagepaste.ts';
import type { PasteTarget } from './imagepaste.ts';
import type { Account, Host, Pane } from './model.ts';

const host = (id: string, h: string, extra: Partial<Host> = {}): Host => ({ id, name: h, tags: [], host: h, authMethod: 'agent', agentAccess: 'none', ...extra });
const acc = (id: string, provider: Account['provider']): Account => ({ id, name: id, dir: `C:\\u\\.${provider}-${id}`, isDefault: false, color: '#fff', provider });
const pane = (kind: Pane['kind'], ref: string | undefined, program = 'powershell.exe'): Pick<Pane, 'kind' | 'ref' | 'spec'> => ({ kind, ref, spec: { program, args: [] } });

const CLAUDE: PasteTarget = { kind: 'claude' };
const CODEX: PasteTarget = { kind: 'agent' };
const PWSH: PasteTarget = { kind: 'shell', flavor: 'pwsh' };
const SSH_H: PasteTarget = { kind: 'ssh', host: host('h1', 'srv.example.com') };
const SSH_ALIAS: PasteTarget = { kind: 'ssh', alias: true };

// ---------- what to do on paste ----------

test('decidePaste: with text in the clipboard everything stays the same, in any pane', () => {
  for (const t of [CLAUDE, CODEX, PWSH, SSH_H, SSH_ALIAS]) {
    assert.equal(decidePaste(t, { hasText: true, hasImage: true }, true), 'text');
    assert.equal(decidePaste(t, { hasText: true }, true), 'text');
  }
});

test('decidePaste: image only -> shortcut in Claude, path in Codex/opencode/shell, upload in a saved SSH host', () => {
  const img = { hasText: false, hasImage: true };
  assert.equal(decidePaste(CLAUDE, img, true), 'claude-key');
  assert.equal(decidePaste(CODEX, img, true), 'save-path');
  assert.equal(decidePaste(PWSH, img, true), 'save-path');
  assert.equal(decidePaste({ kind: 'shell', flavor: 'wsl' }, img, true), 'save-path');
  assert.equal(decidePaste(SSH_H, img, true), 'ssh-upload');
  assert.equal(decidePaste(SSH_ALIAS, img, true), 'ssh-unavailable');
});

test('decidePaste: setting off or clipboard without an image -> the usual (nothing to do with images)', () => {
  assert.equal(decidePaste(CLAUDE, { hasText: false, hasImage: true }, false), 'text');
  assert.equal(decidePaste(SSH_H, { hasText: false, hasImage: true }, false), 'text');
  assert.equal(decidePaste(PWSH, { hasText: false, hasImage: false }, true), 'text');
  // Right click: it isn't known whether there's an image -> it's tried (Rust returns null if there isn't).
  assert.equal(decidePaste(PWSH, { hasText: false }, true), 'save-path');
});

test('Claude shortcut: ESC v in a single chunk', () => {
  assert.equal(CLAUDE_IMAGE_PASTE, '\u001bv');
  assert.equal(CLAUDE_IMAGE_PASTE.length, 2);
});

// ---------- quoting paths ----------

test('PowerShell: as is if safe; single quotes with spaces, doubling the single and typographic ones', () => {
  assert.equal(quotePwsh('C:\\Users\\me\\img-1.png'), 'C:\\Users\\me\\img-1.png');
  assert.equal(quotePwsh('C:\\Users\\Ana María\\x.png'), "'C:\\Users\\Ana María\\x.png'");
  assert.equal(quotePwsh("C:\\O'Brien\\x.png"), "'C:\\O''Brien\\x.png'");
  assert.equal(quotePwsh('C:\\O’Brien\\x.png'), "'C:\\O’’Brien\\x.png'");
  assert.equal(quotePwsh('C:\\a$b\\x.png'), "'C:\\a$b\\x.png'", '$ would expand without quotes');
  assert.equal(quotePwsh('C:\\a`b\\x.png'), "'C:\\a`b\\x.png'");
});

test('cmd: double quotes with spaces or special characters', () => {
  assert.equal(quoteCmd('C:\\Users\\me\\x.png'), 'C:\\Users\\me\\x.png');
  assert.equal(quoteCmd('C:\\Program Files\\x.png'), '"C:\\Program Files\\x.png"');
  assert.equal(quoteCmd('C:\\a&b\\x.png'), '"C:\\a&b\\x.png"');
  assert.equal(quoteCmd('C:\\100%\\x.png'), '"C:\\100%\\x.png"');
});

test('posix (bash, remote): single quotes with \'\\\'\' for the quote', () => {
  assert.equal(quotePosix('/home/me/.cache/orchestra-paste/img-1.png'), '/home/me/.cache/orchestra-paste/img-1.png');
  assert.equal(quotePosix('/home/a b/x.png'), "'/home/a b/x.png'");
  assert.equal(quotePosix("/home/o'b/x.png"), "'/home/o'\\''b/x.png'");
  assert.equal(quotePosix('/x/$HOME/y.png'), "'/x/$HOME/y.png'");
});

test('Windows paths in WSL and Git Bash', () => {
  assert.equal(wslPath('C:\\Users\\me\\x.png'), '/mnt/c/Users/me/x.png');
  assert.equal(wslPath('D:/a/b.png'), '/mnt/d/a/b.png');
  assert.equal(msysPath('C:\\Users\\me\\x.png'), '/c/Users/me/x.png');
  assert.equal(quoteFor({ kind: 'shell', flavor: 'wsl' }, 'C:\\Users\\Ana María\\x.png'), "'/mnt/c/Users/Ana María/x.png'");
  assert.equal(quoteFor({ kind: 'shell', flavor: 'posix' }, 'C:\\Users\\me\\x.png'), '/c/Users/me/x.png');
});

test('agents: double quotes only with spaces', () => {
  assert.equal(quoteAgent('C:\\Users\\me\\x.png'), 'C:\\Users\\me\\x.png');
  assert.equal(quoteAgent('C:\\Users\\Ana María\\x.png'), '"C:\\Users\\Ana María\\x.png"');
  assert.equal(quoteFor(CLAUDE, 'C:\\a b\\x.png'), '"C:\\a b\\x.png"');
  assert.equal(quoteFor({ kind: 'shell', flavor: 'cmd' }, 'C:\\a b\\x.png'), '"C:\\a b\\x.png"');
});

// ---------- dropping files ----------

test('planDrop: local pastes all the quoted paths; SSH uploads every file; alias or lost quick connection unavailable', () => {
  assert.deepEqual(planDrop(PWSH, ['C:\\a b\\x.png', 'C:\\y.txt']), { do: 'paste', text: "'C:\\a b\\x.png' C:\\y.txt" });
  assert.deepEqual(planDrop(CLAUDE, ['C:\\shot.PNG']), { do: 'paste', text: 'C:\\shot.PNG' });
  assert.deepEqual(planDrop(SSH_H, ['C:\\x.png', 'C:\\y.txt', 'C:\\z.JPG']), { do: 'upload', paths: ['C:\\x.png', 'C:\\y.txt', 'C:\\z.JPG'] });
  assert.deepEqual(planDrop(SSH_H, ['C:\\y.txt', '']), { do: 'upload', paths: ['C:\\y.txt'] });
  assert.deepEqual(planDrop(SSH_ALIAS, ['C:\\x.png']), { do: 'unavailable', why: 'alias' });
  assert.deepEqual(planDrop({ kind: 'ssh' }, ['C:\\x.png']), { do: 'unavailable', why: 'unsaved' });
  assert.deepEqual(planDrop(PWSH, []), { do: 'nothing' });
  assert.ok(isImagePath('a.webp') && isImagePath('a.jpeg') && !isImagePath('a.png.txt'));
});

// ---------- from pane to target ----------

test('pasteTarget: Claude by the pane\'s account; Codex/opencode as an agent; shell by profile or program', () => {
  const accounts = [acc('a1', 'claude'), acc('a2', 'codex'), acc('a3', 'opencode')];
  const hosts = [host('h1', 'srv.example.com')];
  assert.deepEqual(pasteTarget(pane('agent', 'a1'), accounts, hosts), { kind: 'claude' });
  assert.deepEqual(pasteTarget(pane('agent', 'a2'), accounts, hosts), { kind: 'agent' });
  assert.deepEqual(pasteTarget(pane('agent', 'a3'), accounts, hosts), { kind: 'agent' });
  assert.deepEqual(pasteTarget(pane('agent', undefined), accounts, hosts), { kind: 'claude' }, 'no account = default Claude');
  assert.deepEqual(pasteTarget(pane('ssh', 'h1', 'ssh'), accounts, hosts), { kind: 'ssh', host: hosts[0] });
  assert.deepEqual(pasteTarget(pane('ssh', 'cfg:box', 'ssh'), accounts, hosts), { kind: 'ssh', alias: true });
  assert.deepEqual(pasteTarget(pane('ssh', 'q-gone', 'ssh'), accounts, hosts), { kind: 'ssh' }, 'a quick connection that is gone');
  assert.deepEqual(pasteTarget(pane('shell', 'cmd', 'C:\\Windows\\System32\\cmd.exe'), accounts, hosts), { kind: 'shell', flavor: 'cmd' });
  assert.equal(shellFlavor(pane('shell', 'gitbash', 'C:\\Program Files\\Git\\bin\\bash.exe')), 'posix');
  assert.equal(shellFlavor(pane('shell', 'wsl:Ubuntu', 'wsl.exe')), 'wsl');
  assert.equal(shellFlavor(pane('shell', 'pwsh', 'C:\\Program Files\\PowerShell\\7\\pwsh.exe')), 'pwsh');
  assert.equal(shellFlavor(pane('shell', undefined, '/usr/bin/zsh')), 'posix');
});

test('uploadDest: same data as the metrics; only the secret\'s name', () => {
  const h = host('h1', 'srv.example.com', { user: 'root', port: 2222, authMethod: 'password', hasPassword: true, proxyJump: ' j@b ' });
  assert.deepEqual(uploadDest(h), { host: 'srv.example.com', port: 2222, user: 'root', identitiesOnly: false, jump: 'j@b', secretKey: 'host:h1:password', hostId: 'h1' });
  const k = host('h2', 'b.example.com', { authMethod: 'key', identityFile: 'C:\\k\\id_ed25519' });
  assert.deepEqual(uploadDest(k), { host: 'b.example.com', port: 22, identity: 'C:\\k\\id_ed25519', identitiesOnly: true, hostId: 'h2' });
});

test('tooLargeMb: translates Rust\'s size error', () => {
  assert.equal(tooLargeMb('too-large:31457280'), 30);
  assert.equal(tooLargeMb('too-large:27000000'), 25.7);
  assert.equal(tooLargeMb('ssh exit 255'), null);
});
