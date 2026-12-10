// TOOL (ssh-flags branch): starts an ISOLATED Orchestra (own data folder, WebView2 folder, and ssh config through
// ORCHESTRA_SSH_CONFIG / ORCHESTRA_SSH_SYSTEM_CONFIG, which the flags also pass to `ssh -G -F`) with test SSH hosts, waits for
// the sidebar's country flags and checks each one, takes screenshots, then folds the SSH section, hides the sidebar and turns the
// setting off with real clicks (Settings → SSH keys), counting the geo_lookup calls the page makes meanwhile (none must be made).
// The window is moved off the screens (x = -4000). It connects to no host: the only traffic is the system resolver's DNS queries
// for github.com, dns.google and no-such-host.invalid (`ssh -G` reads the test config and exits).
// Needs an exe built WITH the DB-IP databases and the test-only switch: node scripts/geoip-update.mjs, then
// npx tauri build -- --features e2e-ssh-config (a release exe ignores ORCHESTRA_SSH_CONFIG and would read your real ~/.ssh).
// Usage: node scripts/e2e-ssh-flags-ui.mjs <orchestra.exe> <work folder> [<screenshot folder> | --no-shots]
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { testOnlyIn } from './geoip-update.mjs';

const [exe, work, shotsArg = work] = process.argv.slice(2);
const shots = shotsArg === '--no-shots' ? null : shotsArg;
if (!exe || !work) { console.error('usage: e2e-ssh-flags-ui.mjs <exe> <workdir> [<shots dir>]'); process.exit(2); }
// Without the switch the app would list (and screenshot) this PC's real ~/.ssh/config.
if (testOnlyIn(fs.readFileSync(exe)).length < 2) { console.error(`${exe} was not built with --features e2e-ssh-config`); process.exit(2); }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const P = (...x) => path.join(work, ...x);
fs.rmSync(work, { recursive: true, force: true });
for (const d of ['data', 'wv']) fs.mkdirSync(P(d), { recursive: true });
if (shots) fs.mkdirSync(shots, { recursive: true });
// The test ~/.ssh/config: two aliases for the sidebar list, and a wildcard block that sends every *.google name through a
// jump host (so a saved host "dns.google" must NOT be resolved, while the alias google-dns, matched by its own name, is).
const SSH_CONFIG = `Host google-dns
    HostName dns.google
    User admin
Host behind-bastion
    HostName 8.8.4.4
    ProxyJump bastion.example.com
Host *.google
    ProxyJump bastion.example.com
`;
fs.writeFileSync(P('ssh_config'), SSH_CONFIG);
// The system-wide config the app scans next to it: empty, so this PC's %PROGRAMDATA%\ssh\ssh_config plays no part.
fs.writeFileSync(P('ssh_system_config'), '');
// Windows ssh refuses a config file others can write to (`ssh -G -F` would fail and nothing would be looked up).
const icacls = spawnSync('icacls', [P('ssh_config'), '/inheritance:r', '/grant:r', `${process.env.USERNAME}:F`], { stdio: 'ignore' });
if (icacls.status !== 0) { console.error('icacls failed on the test ssh_config'); process.exit(2); }
const host = (id, name, h, extra = {}) => ({ id, name, host: h, tags: [], authMethod: 'agent', agentAccess: 'none', ...extra });
const HOSTS = [
  host('h-cf', 'cloudflare-dns', '1.1.1.1', { user: 'root' }),
  host('h-gh', 'github', 'github.com', { user: 'git' }),
  host('h-v6', 'cloudflare-v6', '2606:4700:4700::1111'),
  host('h-lan', 'nas', '192.168.1.10', { user: 'admin' }),
  host('h-ts', 'tailnet-box', '100.101.102.103'),
  host('h-bad', 'gone-server', 'no-such-host.invalid'),
  host('h-jump', 'via-jump', '8.8.8.8', { proxyJump: 'bastion.example.com' }),
  host('h-wild', 'wildcard-jump', 'dns.google'),
];
fs.writeFileSync(P('data/state.json'), JSON.stringify({
  version: 1, activeId: 'ws-ui', hosts: HOSTS, ignoredDirs: [], customThemes: [], savedWorkspaces: [], accounts: [],
  settings: { restoreClaudeSessions: false, closeToTray: false, captureUsage: false, usageQuery: false, language: 'en', mcpEnabled: false, agentEnv: [], autoUpdate: false },
  workspaces: [{ id: 'ws-ui', name: 'UI', cols: [1], rows: [1], panes: [] }],
}, null, 2));
const env = {};
for (const [k, v] of Object.entries(process.env)) if (!/^(CLAUDE|NO_COLOR|ORCHESTRA_|TERM$|WEBVIEW2_)/i.test(k)) env[k] = v;
Object.assign(env, {
  ORCHESTRA_DATA_DIR: P('data'), ORCHESTRA_HISTORY_INDEX: 'off', WEBVIEW2_USER_DATA_FOLDER: P('wv'), ORCHESTRA_SSH_CONFIG: P('ssh_config'),
  ORCHESTRA_SSH_SYSTEM_CONFIG: P('ssh_system_config'),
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
  // A script that runs before the app (then a reload) watches the page's fetch, which carries Tauri's IPC
  // (ipc-protocol.js): every geo_lookup call is counted, nothing is changed.
  // SHORTCUT: it also gives the page a clock that can run faster (window.__setTimeK): Date.now and the timers of a minute or
  // more (the 5-minute re-check) follow it, so "an hour later" takes seconds. Only switched on around the counting steps.
  // First load finished before the reload (a reload in the middle of the start-up can leave the page half-built).
  for (let i = 0; i < 80 && !(await ev('document.readyState === "complete" && !!document.querySelector("aside.side")')); i++) await sleep(250);
  await sleep(500);
  await send('Page.enable');
  await send('Page.addScriptToEvaluateOnNewDocument', { source: `(() => {
    window.__watched = true;
    window.__geoCalls = 0;
    const realFetch = window.fetch;
    window.fetch = (url, init) => {
      if (String(url).includes('/geo_lookup')) window.__geoCalls++;
      return realFetch(url, init);
    };
    const realNow = Date.now.bind(Date);
    let K = 1, baseReal = realNow(), baseVirt = baseReal;
    const vnow = () => baseVirt + (realNow() - baseReal) * K;
    Date.now = vnow;
    window.__setTimeK = (k) => { baseVirt = vnow(); baseReal = realNow(); K = k; };
    const realSetInterval = window.setInterval.bind(window);
    window.setInterval = (fn, ms, ...a) => {
      if (!(ms >= 60000)) return realSetInterval(fn, ms, ...a);
      let last = vnow();
      return realSetInterval(() => { if (vnow() - last >= ms) { last = vnow(); fn(...a); } }, 100);
    };
  })()` });
  await send('Page.reload', {});
  await sleep(1000);
  for (let i = 0; i < 80 && !(await ev('window.__watched === true && !!document.querySelector("aside.side")')); i++) await sleep(250);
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
  check('the page is watched (geo_lookup calls counted)', await ev('window.__watched === true'), true);
  let m = {};
  // The lookups run in the background: wait until the four public hosts have a loaded flag (or 15 s).
  for (let i = 0; i < 60; i++) {
    m = await marks();
    if (['cloudflare-dns', 'github', 'cloudflare-v6', 'google-dns'].every((k) => m[k]?.loaded)) break;
    await sleep(250);
  }
  await sleep(400);
  check('1.1.1.1: a flag, ASN 13335 Cloudflare and the IP in the tooltip', m['cloudflare-dns'], (g) => g?.kind === 'flag' && g.loaded && /AS13335 · Cloudflare/.test(g.title) && /\n1\.1\.1\.1$/.test(g.title));
  check('github.com: a flag with an AS line', m['github'], (g) => g?.kind === 'flag' && g.loaded && /\nAS\d+ · /.test(g.title));
  check('IPv6 literal: a flag, ASN 13335', m['cloudflare-v6'], (g) => g?.kind === 'flag' && g.loaded && /AS13335/.test(g.title) && /2606:4700:4700::1111$/.test(g.title));
  // dns.google has A and AAAA records; the address shown is the first the resolver gives (the one ssh tries first), and its
  // country in DB-IP Lite depends on which one and on the month: only the network (Google's AS15169) is fixed.
  check('ssh config alias (HostName dns.google): a flag, AS15169 Google', m['google-dns'], (g) => g?.kind === 'flag' && g.loaded && /\nAS15169 · Google/.test(g.title));
  check('ssh config alias tooltip names a country', m['google-dns']?.title?.split('\n')[0], (x) => typeof x === 'string' && x.length > 2 && !/^AS/.test(x));
  check('192.168.1.10: network mark, LAN tooltip, no flag', m['nas'], (g) => g?.kind === 'net' && /^Private network \(LAN\)\n192\.168\.1\.10$/.test(g.title));
  check('100.101.102.103: network mark, Tailscale/CGNAT tooltip', m['tailnet-box'], (g) => g?.kind === 'net' && /Tailscale/.test(g.title));
  check('unresolvable name: nothing', m['gone-server'], null);
  check('ProxyJump host: nothing (not even resolved)', m['via-jump'], null);
  check('ssh config alias with ProxyJump: nothing', m['behind-bastion'], null);
  check('dns.google saved host, jump from the wildcard block Host *.google: nothing', m['wildcard-jump'], null);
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
    if (!shots) return;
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

  // geo_lookup calls made in `realSec` seconds with the page clock running `k` times faster.
  const callsIn = async (realSec, k = 600) => {
    await ev('window.__geoCalls = 0, window.__setTimeK(' + k + '), 0');
    await sleep(realSec * 1000);
    return ev('(() => { const n = window.__geoCalls; window.__setTimeK(1); return n; })()');
  };
  // Positive control: with the sidebar shown, the failed name (no-such-host.invalid) is retried within the hour (15 min backoff).
  check('sidebar shown: failed names are retried (geo_lookup calls in 1 h of page time)', await callsIn(6), (x) => x > 0);
  // Editing the ssh config takes effect at the next re-check (geo_config_stamp changes, every entry is asked again):
  // a block that sends github.com through a jump host removes its flag; taking it out brings the flag back.
  // (Rewriting the file in place keeps the ACL set above.)
  fs.writeFileSync(P('ssh_config'), SSH_CONFIG + 'Host github.com\n    ProxyJump bastion.example.com\n');
  await callsIn(6);
  check('ssh config edited (github.com behind a jump): its flag goes within 1 h of page time', (await marks())['github'], null);
  fs.writeFileSync(P('ssh_config'), SSH_CONFIG);
  await callsIn(6);
  check('ssh config restored: the github.com flag comes back', (await marks())['github']?.kind, 'flag');
  // Fold the SSH section (real click on its header): its rows are not on screen, so nothing of them is looked up.
  const sshHead = `[...document.querySelectorAll('aside.side .sec-h')].find((b) => b.textContent.trim() === 'SSH')`;
  await click(sshHead);
  await sleep(400);
  check('SSH section folded (real click): no host row shown', await ev(`[...document.querySelectorAll('aside.side .nrow .name')].some((n) => n.textContent.trim() === 'cloudflare-dns')`), false);
  check('SSH section folded: no geo_lookup in 1 h of page time', await callsIn(6), 0);
  await click(sshHead);
  await sleep(400);
  check('SSH section unfolded again: rows and flags back', (await marks())['cloudflare-dns']?.kind, 'flag');
  const sideToggle = '[...document.querySelectorAll("button")].find((b) => b.title === "Sidebar (Ctrl+Shift+B)")';
  await click(sideToggle);
  await sleep(400);
  check('sidebar hidden (real click on the top bar button)', await ev('!document.querySelector("aside.side")'), true);
  check('sidebar hidden: no geo_lookup in 1 h of page time', await callsIn(6), 0);

  // Settings → SSH keys: the toggle, the database month and the attribution; then turn it off with a real click.
  await key(',', 'Comma', 188, 2); // Ctrl+,
  await sleep(600);
  await click('[...document.querySelectorAll("button")].find((b) => b.textContent.trim().startsWith("SSH keys"))');
  const sw = 'document.querySelector(\'button[role=switch][aria-label="Show country flags for SSH hosts"]\')';
  await sleep(500);
  check('settings: the toggle is on by default', await ev(sw + '?.getAttribute("aria-checked")'), 'true');
  const hint = await ev(`[...document.querySelectorAll('small')].find((s) => s.textContent.includes('IP Geolocation by DB-IP'))?.textContent ?? null`);
  check('settings: the hint names the database month and credits DB-IP', hint, (h) => /Database from \d{4}-\d{2}-\d{2}\./.test(h ?? '') && /IP Geolocation by DB-IP/.test(h));
  check('settings: CC BY 4.0 licence link next to the attribution', await ev(`[...document.querySelectorAll('small a')].find((a) => a.getAttribute('href') === 'https://creativecommons.org/licenses/by/4.0/')?.textContent ?? null`), 'CC BY 4.0 licence');
  check('settings: the hint says the name goes to the DNS server', hint, (h) => /system resolver/.test(h ?? '') && /DNS server/.test(h));
  // Only the flags group: the rest of this tab lists the real keys in this PC's ~/.ssh.
  const grp = await ev(`(() => { const row = ${sw}.closest('.s-row'); const h = row.previousElementSibling; h.scrollIntoView({ block: 'center' });
    const a = h.getBoundingClientRect(), b = row.getBoundingClientRect(); return { x: Math.min(a.x, b.x) - 8, y: a.y - 8, width: Math.max(a.right, b.right) - Math.min(a.x, b.x) + 16, height: b.bottom - a.y + 16 }; })()`);
  await shot('settings-flags.png', grp);
  await click(sw);
  await sleep(500);
  check('settings: saved off', JSON.parse(fs.readFileSync(P('data/state.json'), 'utf8')).settings?.sshFlags, false);
  await key('Escape', 'Escape', 27);
  await sleep(500);
  check('sidebar hidden + setting off: no geo_lookup in 2 h of page time', await callsIn(12), 0);
  await click(sideToggle);
  await sleep(600);
  check('sidebar shown again', await ev('!!document.querySelector("aside.side")'), true);
  check('turned off: no flag or mark in the sidebar', await ev(`document.querySelectorAll('aside.side .geo').length`), 0);
  check('sidebar shown + setting off: no geo_lookup in 1 h of page time', await callsIn(6), 0);
  ws.close();
} catch (e) {
  out.ok = false; out.error = String(e?.stack ?? e);
} finally {
  app.kill();
}
console.log(JSON.stringify(out, null, 2));
process.exit(out.ok ? 0 : 1);
