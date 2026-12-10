// TOOL (ssh-flags branch): starts an ISOLATED Orchestra (own data folder and WebView2 folder) with test SSH hosts and a test
// ~/.ssh/config list (see SHORTCUT below), waits for the sidebar's country flags and checks each one, takes screenshots, then
// turns the setting off with real clicks (Settings → SSH keys) and checks the flags are gone. The window is moved off the screens
// (x = -4000). It connects to no host: the only traffic is the system resolver's DNS queries for github.com and dns.google.
// Needs an exe built WITH the DB-IP databases (node scripts/geoip-update.mjs, then npx tauri build).
// Usage: node scripts/e2e-ssh-flags-ui.mjs <orchestra.exe> <work folder> [<screenshot folder>]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const [exe, work, shots = work] = process.argv.slice(2);
if (!exe || !work) { console.error('usage: e2e-ssh-flags-ui.mjs <exe> <workdir> [<shots dir>]'); process.exit(2); }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const P = (...x) => path.join(work, ...x);
fs.rmSync(work, { recursive: true, force: true });
for (const d of ['data', 'wv']) fs.mkdirSync(P(d), { recursive: true });
fs.mkdirSync(shots, { recursive: true });
// What ssh_config_hosts (sshcfg.rs) would return for:  Host google-dns / HostName dns.google / User admin  and
// Host behind-bastion / HostName 8.8.4.4 / ProxyJump bastion.example.com.
const SSH_CONFIG = [
  { alias: 'google-dns', hostname: 'dns.google', user: 'admin' },
  { alias: 'behind-bastion', hostname: '8.8.4.4', proxyJump: 'bastion.example.com' },
];
const host = (id, name, h, extra = {}) => ({ id, name, host: h, tags: [], authMethod: 'agent', agentAccess: 'none', ...extra });
const HOSTS = [
  host('h-cf', 'cloudflare-dns', '1.1.1.1', { user: 'root' }),
  host('h-gh', 'github', 'github.com', { user: 'git' }),
  host('h-v6', 'cloudflare-v6', '2606:4700:4700::1111'),
  host('h-lan', 'nas', '192.168.1.10', { user: 'admin' }),
  host('h-ts', 'tailnet-box', '100.101.102.103'),
  host('h-bad', 'gone-server', 'no-such-host.invalid'),
  host('h-jump', 'via-jump', '8.8.8.8', { proxyJump: 'bastion.example.com' }),
];
fs.writeFileSync(P('data/state.json'), JSON.stringify({
  version: 1, activeId: 'ws-ui', hosts: HOSTS, ignoredDirs: [], customThemes: [], savedWorkspaces: [], accounts: [],
  settings: { restoreClaudeSessions: false, closeToTray: false, captureUsage: false, usageQuery: false, language: 'en', mcpEnabled: false, agentEnv: [], autoUpdate: false },
  workspaces: [{ id: 'ws-ui', name: 'UI', cols: [1], rows: [1], panes: [] }],
}, null, 2));
const env = {};
for (const [k, v] of Object.entries(process.env)) if (!/^(CLAUDE|NO_COLOR|ORCHESTRA_|TERM$|WEBVIEW2_)/i.test(k)) env[k] = v;
Object.assign(env, {
  ORCHESTRA_DATA_DIR: P('data'), ORCHESTRA_HISTORY_INDEX: 'off', WEBVIEW2_USER_DATA_FOLDER: P('wv'),
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=9351',
});

const out = { ok: true, checks: [] };
const check = (name, got, want) => { const ok = typeof want === 'function' ? want(got) : JSON.stringify(got) === JSON.stringify(want); out.checks.push({ name, ok, got }); if (!ok) out.ok = false; };
const app = spawn(exe, [], { env, stdio: 'ignore' });
try {
  let t;
  for (let i = 0; i < 60 && !t; i++) { try { t = (await (await fetch('http://127.0.0.1:9351/json')).json()).find((x) => x.type === 'page'); } catch { await sleep(500); } }
  if (!t) throw new Error('no CDP');
  const ws = new WebSocket(t.webSocketDebuggerUrl);
  await new Promise((r) => ws.addEventListener('open', r, { once: true }));
  let n = 0; const pend = new Map();
  ws.addEventListener('message', (e) => { const m = JSON.parse(e.data); if (m.id && pend.has(m.id)) { pend.get(m.id)(m); pend.delete(m.id); } });
  const send = (method, params = {}) => new Promise((r) => { const id = ++n; pend.set(id, r); ws.send(JSON.stringify({ id, method, params })); });
  const ev = async (x) => (await send('Runtime.evaluate', { expression: x, returnByValue: true, awaitPromise: true })).result?.result?.value;
  // SHORTCUT: the app's ~/.ssh/config list (command ssh_config_hosts) is answered with SSH_CONFIG instead of the user's real
  // file, by a script that runs before the app (then a reload). Pointing USERPROFILE at a test folder (what
  // ssh_config_hosts reads) stops WebView2 from opening the debugging port. The rest of the path is real: geoflag.ts resolves
  // the alias to its HostName and geoip.rs resolves and looks that up.
  // Tauri's invoke and __TAURI_INTERNALS__ are read-only, but its IPC goes through the page's fetch (ipc-protocol.js), so the
  // answer to that one command is given there, in the format the IPC expects.
  // First load finished before the reload (a reload in the middle of the start-up can leave the page half-built).
  for (let i = 0; i < 80 && !(await ev('document.readyState === "complete" && !!document.querySelector("aside.side")')); i++) await sleep(250);
  await sleep(500);
  await send('Page.enable');
  await send('Page.addScriptToEvaluateOnNewDocument', { source: `(() => {
    const CFG = ${JSON.stringify(SSH_CONFIG)};
    const realFetch = window.fetch;
    window.fetch = (url, init) => {
      if (String(url).includes('/ssh_config_hosts')) {
        window.__cfgServed = (window.__cfgServed || 0) + 1;
        return Promise.resolve(new Response(JSON.stringify(CFG), { headers: { 'Content-Type': 'application/json', 'Tauri-Response': 'ok' } }));
      }
      return realFetch(url, init);
    };
  })()` });
  await send('Page.reload', {});
  await sleep(1000);
  for (let i = 0; i < 80 && !(await ev('(window.__cfgServed ?? 0) > 0 && !!document.querySelector("aside.side")')); i++) await sleep(250);
  const w = await send('Browser.getWindowForTarget');
  await send('Browser.setWindowBounds', { windowId: w.result.windowId, bounds: { windowState: 'normal' } });
  await send('Browser.setWindowBounds', { windowId: w.result.windowId, bounds: { left: -4000, top: 0, width: 1280, height: 860 } });
  for (let i = 0; i < 40 && !(await ev('!!document.querySelector("aside.side")')); i++) await sleep(250);
  // What each sidebar row shows: { name: {kind, alt, title, loaded} | null }.
  const marks = () => ev(`Object.fromEntries([...document.querySelectorAll('aside.side .nrow')].map((r) => {
    const g = r.querySelector('.geo');
    return [r.querySelector('.name').textContent.trim(), g ? { kind: g.classList.contains('flag') ? 'flag' : 'net', alt: g.getAttribute('alt'),
      title: g.getAttribute('title'), loaded: g.tagName === 'IMG' ? g.complete && g.naturalWidth > 0 : null } : null];
  }))`);
  check('the test ssh config list was served', await ev('window.__cfgServed ?? 0'), (x) => x > 0);
  let m = {};
  // The lookups run in the background: wait until the four public hosts have a loaded flag (or 15 s).
  for (let i = 0; i < 60; i++) {
    m = await marks();
    if (['cloudflare-dns', 'github', 'cloudflare-v6', 'google-dns'].every((k) => m[k]?.loaded)) break;
    await sleep(250);
  }
  await sleep(400);
  const flagOf = (k) => m[k]?.kind === 'flag' && m[k].loaded ? m[k].alt : null;
  check('1.1.1.1: a flag, ASN 13335 Cloudflare and the IP in the tooltip', m['cloudflare-dns'], (g) => g?.kind === 'flag' && g.loaded && /AS13335 · Cloudflare/.test(g.title) && /\n1\.1\.1\.1$/.test(g.title));
  check('github.com: a flag with an AS line', m['github'], (g) => g?.kind === 'flag' && g.loaded && /\nAS\d+ · /.test(g.title));
  check('IPv6 literal: a flag, ASN 13335', m['cloudflare-v6'], (g) => g?.kind === 'flag' && g.loaded && /AS13335/.test(g.title) && /2606:4700:4700::1111$/.test(g.title));
  check('ssh config alias (HostName dns.google): US flag', flagOf('google-dns'), 'US');
  check('ssh config alias tooltip names the country', m['google-dns']?.title?.split('\n')[0], 'United States');
  check('192.168.1.10: network mark, LAN tooltip, no flag', m['nas'], (g) => g?.kind === 'net' && /^Private network \(LAN\)\n192\.168\.1\.10$/.test(g.title));
  check('100.101.102.103: network mark, Tailscale/CGNAT tooltip', m['tailnet-box'], (g) => g?.kind === 'net' && /Tailscale/.test(g.title));
  check('unresolvable name: nothing', m['gone-server'], null);
  check('ProxyJump host: nothing (not even resolved)', m['via-jump'], null);
  check('ssh config alias with ProxyJump: nothing', m['behind-bastion'], null);
  check('the flag is an SVG image, not an emoji', await ev(`[...document.querySelectorAll('aside.side img.geo.flag')].every((i) => /\\.svg(\\?|$)/.test(i.src) || i.src.startsWith('data:image/svg'))`), true);
  check('names stay visible (no row overflows)', await ev(`[...document.querySelectorAll('aside.side .nrow')].every((r) => r.scrollWidth <= r.clientWidth + 1)`), true);

  const key = async (k, code, vk, modifiers = 0) => { for (const type of ['rawKeyDown', 'keyUp']) await send('Input.dispatchKeyEvent', { type, key: k, code, windowsVirtualKeyCode: vk, modifiers }); };
  const center = (sel) => ev('(() => { const e = ' + sel + '; if (!e) return null; e.scrollIntoView({ block: "center" }); const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()');
  const click = async (sel) => { const c = await center(sel); if (!c) throw new Error('not found: ' + sel); for (const type of ['mousePressed', 'mouseReleased']) await send('Input.dispatchMouseEvent', { type, x: c[0], y: c[1], button: 'left', clickCount: 1 }); await sleep(300); };
  // The accounts and active-agents lists come from this PC's real account folders: fold them (real clicks) so the
  // screenshots show only the test hosts.
  for (const sec of ['Active agents', 'Accounts']) {
    const h = `[...document.querySelectorAll('aside.side .sec-h')].find((b) => b.textContent.trim().toLowerCase().startsWith('${sec.toLowerCase()}') && !b.querySelector('.chev.closed'))`;
    if (await ev('!!' + h)) await click(h);
  }
  const shot = async (file, clip) => {
    const r = await send('Page.captureScreenshot', { format: 'png', ...(clip ? { clip: { ...clip, scale: 1 } } : {}) });
    fs.writeFileSync(path.join(shots, file), Buffer.from(r.result.data, 'base64'));
  };
  const side = await ev(`(() => { const secs = [...document.querySelectorAll('aside.side .sec')]; const k = secs.findIndex((x) => x.querySelector('.sec-h')?.textContent.trim() === 'SSH');
    secs[k].scrollIntoView({ block: 'start' }); const a = secs[k].getBoundingClientRect(); const end = secs[k + 1] ? secs[k + 1].getBoundingClientRect().top : a.top + 640;
    return { x: a.x, y: a.y, width: a.width, height: Math.min(end - a.y, 640) }; })()`);
  await shot('sidebar-flags.png', side);
  // Native tooltips are OS windows that a page capture cannot see: draw each flag's real title text in a bubble under it,
  // the way the tooltip appears, for the record (marked as a reconstruction in the corner).
  await ev(`(() => {
    const box = document.createElement('div'); box.id = 'tipdemo';
    for (const k of ['cloudflare-dns', 'nas', 'google-dns']) {
      const row = [...document.querySelectorAll('aside.side .nrow')].find((r) => r.querySelector('.name').textContent.trim() === k);
      const g = row?.querySelector('.geo'); if (!g) continue;
      const r = g.getBoundingClientRect(); const d = document.createElement('div');
      d.textContent = g.getAttribute('title');
      Object.assign(d.style, { position: 'fixed', left: (r.left + 6) + 'px', top: (r.bottom + 4) + 'px', zIndex: 99999, whiteSpace: 'pre', font: '12px Segoe UI, sans-serif',
        color: '#111', background: '#f7f7f7', border: '1px solid #767676', padding: '3px 7px', boxShadow: '2px 2px 4px rgba(0,0,0,.35)' });
      box.appendChild(d);
    }
    const note = document.createElement('div'); note.textContent = 'tooltip text = the flag\\'s title attribute (native tooltip redrawn for the capture)';
    Object.assign(note.style, { position: 'fixed', left: '8px', bottom: '8px', zIndex: 99999, font: '11px sans-serif', color: '#fff', background: '#a00', padding: '2px 6px' });
    box.appendChild(note); document.body.appendChild(box);
  })()`);
  await sleep(200);
  const aside = await ev(`(() => { const r = document.querySelector('aside.side').getBoundingClientRect(); return { x: 0, y: r.y, width: Math.min(innerWidth, r.width + 200), height: r.height }; })()`);
  await shot('tooltips-flags.png', aside);
  await ev(`document.getElementById('tipdemo')?.remove()`);

  // Settings → SSH keys: the toggle, the database month and the attribution; then turn it off with a real click.
  await key(',', 'Comma', 188, 2); // Ctrl+,
  await sleep(600);
  await click('[...document.querySelectorAll("button")].find((b) => b.textContent.trim().startsWith("SSH keys"))');
  const sw = 'document.querySelector(\'button[role=switch][aria-label="Show country flags for SSH hosts"]\')';
  await sleep(500);
  check('settings: the toggle is on by default', await ev(sw + '?.getAttribute("aria-checked")'), 'true');
  const hint = await ev(`[...document.querySelectorAll('small')].find((s) => s.textContent.includes('IP Geolocation by DB-IP'))?.textContent ?? null`);
  check('settings: the hint names the database month and credits DB-IP', hint, (h) => /Database from \d{4}-\d{2}-\d{2}\./.test(h ?? '') && /IP Geolocation by DB-IP/.test(h));
  // Only the flags group: the rest of this tab lists the real keys in this PC's ~/.ssh.
  const grp = await ev(`(() => { const row = ${sw}.closest('.s-row'); const h = row.previousElementSibling; h.scrollIntoView({ block: 'center' });
    const a = h.getBoundingClientRect(), b = row.getBoundingClientRect(); return { x: Math.min(a.x, b.x) - 8, y: a.y - 8, width: Math.max(a.right, b.right) - Math.min(a.x, b.x) + 16, height: b.bottom - a.y + 16 }; })()`);
  await shot('settings-flags.png', grp);
  await click(sw);
  await sleep(500);
  check('settings: saved off', JSON.parse(fs.readFileSync(P('data/state.json'), 'utf8')).settings?.sshFlags, false);
  await key('Escape', 'Escape', 27);
  await sleep(500);
  check('turned off: no flag or mark in the sidebar', await ev(`document.querySelectorAll('aside.side .geo').length`), 0);
  ws.close();
} catch (e) {
  out.ok = false; out.error = String(e?.stack ?? e);
} finally {
  app.kill();
}
console.log(JSON.stringify(out, null, 2));
process.exit(out.ok ? 0 : 1);
