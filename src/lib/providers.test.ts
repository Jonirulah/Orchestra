import { test, afterEach } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { setLocale } from './i18n.ts';
import { agyAccountsToAdd, checkable, shouldRefresh, statusLabel, statusTone, toProviderEntry, STATUS_MIN_GAP_MS } from './providers.ts';
import type { ProviderEntry } from './providers.ts';
import type { Account } from './model.ts';

afterEach(() => setLocale('en'));

test('toProviderEntry keeps only the verdict, the method and a small count', () => {
  const secret = 'sk-proj-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA';
  const e = toProviderEntry({ status: 'signedIn', method: 'apikey', count: 2, key: secret, token: secret, text: `Logged in using ${secret}` }, 123);
  assert.deepEqual(e, { status: 'signedIn', method: 'apikey', count: 2, at: 123 });
  assert.ok(!JSON.stringify(e).includes('sk-'));
  assert.deepEqual(toProviderEntry({ status: 'notSignedIn' }, 5), { status: 'notSignedIn', at: 5 });
  // Odd or unknown values -> unknown / dropped.
  assert.deepEqual(toProviderEntry({ status: 'maybe', method: secret, count: -1 }, 5), { status: 'unknown', at: 5 });
  assert.deepEqual(toProviderEntry({ status: 'signedIn', count: 1.5 }, 5), { status: 'signedIn', at: 5 });
  assert.deepEqual(toProviderEntry({ status: 'signedIn', count: 5000 }, 5), { status: 'signedIn', at: 5 });
  for (const junk of [null, undefined, 'x', 7, []]) assert.deepEqual(toProviderEntry(junk, 9), { status: 'unknown', at: 9 });
});

test('shouldRefresh debounces per account unless forced', () => {
  const e: ProviderEntry = { status: 'signedIn', at: 1_000_000 };
  assert.equal(shouldRefresh(undefined, 1_000_000), true);
  assert.equal(shouldRefresh(e, 1_000_000 + STATUS_MIN_GAP_MS - 1), false);
  assert.equal(shouldRefresh(e, 1_000_000 + STATUS_MIN_GAP_MS), true);
  assert.equal(shouldRefresh(e, 1_000_001, true), true);
});

test('checkable: only non-Claude accounts are asked about their sign-in', () => {
  const mk = (id: string, provider: Account['provider']): Account => ({ id, name: id, dir: id, isDefault: false, color: '#fff', provider });
  assert.deepEqual(checkable([mk('a', 'claude'), mk('b', 'codex'), mk('c', 'opencode')]).map((a) => a.id), ['b', 'c']);
  const old = { id: 'old', name: 'o', dir: 'x', isDefault: false, color: '#fff' } as unknown as Account;
  assert.deepEqual(checkable([old]), []);
});

test('status labels and tones, in both languages', () => {
  const sign = (extra: object = {}): ProviderEntry => ({ status: 'signedIn', at: 1, ...extra });
  assert.equal(statusLabel(undefined), 'Sign-in status unknown');
  assert.equal(statusLabel(sign({ method: 'chatgpt' })), 'Signed in (ChatGPT)');
  assert.equal(statusLabel(sign({ method: 'apikey' })), 'Signed in (API key)');
  assert.equal(statusLabel(sign({ count: 3 })), 'Signed in · integrations: 3');
  assert.equal(statusLabel(sign()), 'Signed in');
  assert.equal(statusLabel({ status: 'notSignedIn', at: 1 }), 'Not signed in');
  assert.equal(statusLabel(sign(), true), 'Checking…');
  assert.deepEqual([statusTone(sign()), statusTone({ status: 'notSignedIn', at: 1 }), statusTone({ status: 'unknown', at: 1 }), statusTone(undefined)], ['ok', 'warn', 'muted', 'muted']);
  setLocale('es');
  assert.equal(statusLabel(sign({ method: 'chatgpt' })), 'Sesión iniciada (ChatGPT)');
  assert.equal(statusLabel({ status: 'notSignedIn', at: 1 }), 'Sin sesión iniciada');
});

test('the frontend never reads credential files of Codex or opencode', () => {
  for (const f of ['providers.ts', 'store.svelte.ts', 'backend.ts', 'model.ts']) {
    const src = readFileSync(new URL(`./${f}`, import.meta.url), 'utf8');
    assert.ok(!/auth\.json|readTextFile|readFile|\bkeyring\b/.test(src.replace(/\/\/.*$/gm, '').replace(/\/\*[\s\S]*?\*\//g, '')), f);
  }
});

test('a "Sign in" pane comes back as plain PowerShell and doesn\'t repeat the login', async () => {
  const { restorableSpec, providerSpec } = await import('./model.ts');
  const codex = { id: 'c', name: 'Work', color: '#fff', dir: 'C:/Users/u/.codex-work', provider: 'codex' } as Account;
  const oc = { id: 'o', name: 'Oc', color: '#fff', dir: 'C:/Users/u/.opencode-oc', provider: 'opencode' } as Account;
  for (const a of [codex, oc]) {
    const login = providerSpec(a, { login: true });
    const back = restorableSpec(login);
    assert.deepEqual(back.args, ['-NoLogo'], 'the login isn\'t repeated');
    assert.deepEqual(back.env, login.env, 'keeps the account environment');
    assert.equal(back.cwd, login.cwd);
    // The normal agent is restored as is (with its command).
    const normal = providerSpec(a);
    assert.deepEqual(restorableSpec(normal), normal);
  }
  const ssh = { program: 'ssh', args: ['-p', '22', 'host'] };
  assert.deepEqual(restorableSpec(ssh), ssh);
});

// ---------- Antigravity ----------

import { agyBarRows, cleanBuckets, shortGroup, AGY_MIN_GAP_MS } from './providers.ts';

test('Antigravity: toProviderEntry keeps whitelisted buckets only when signed in', () => {
  const raw = {
    status: 'signedIn', token: 'ya29.SECRET',
    buckets: [
      { group: 'Gemini Models', window: 'weekly', remaining: 0.75, resetsAt: 1_797_127_542, id: 'gemini-weekly', extra: 'x' },
      { group: 'Gemini Models', window: '5h', remaining: 0, resetsAt: 1_796_540_742 },
      { group: 'Claude and GPT models', window: 'weekly', remaining: 1, resetsAt: 0 },
      { group: 'Claude and GPT models', window: '5h', remaining: 1.7, resetsAt: -5 },
      { group: 'Bad', window: 'monthly', remaining: 0.5, resetsAt: 1 },
      { group: '<b>', window: '5h', remaining: 'half', resetsAt: 1 },
    ],
  };
  const e = toProviderEntry(raw, 5);
  assert.equal(e.buckets?.length, 4);
  assert.deepEqual(e.buckets?.[3], { group: 'Claude and GPT models', window: '5h', remaining: 1, resetsAt: 0 });
  assert.ok(!JSON.stringify(e).includes('SECRET') && !JSON.stringify(e).includes('gemini-weekly'));
  assert.equal(toProviderEntry({ status: 'notSignedIn', buckets: raw.buckets }, 5).buckets, undefined, 'no session, no bars');
  assert.equal(cleanBuckets('nope'), undefined);
  assert.equal(cleanBuckets(Array.from({ length: 20 }, () => ({ group: 'G', window: '5h', remaining: 0.5, resetsAt: 0 })))?.length, 8);
});

test('Antigravity: bars show USED (1 - remaining) per group, 5h before weekly, with the reset countdown', () => {
  setLocale('en');
  const now = 1_000_000;
  const e: ProviderEntry = {
    status: 'signedIn', at: 0, buckets: [
      { group: 'Gemini Models', window: 'weekly', remaining: 0.75, resetsAt: now + 3 * 86400 },
      { group: 'Gemini Models', window: '5h', remaining: 0, resetsAt: now + 3600 },
      { group: 'Claude and GPT models', window: 'weekly', remaining: 1, resetsAt: 0 },
      { group: 'Claude and GPT models', window: '5h', remaining: 0.4, resetsAt: now - 10 },
    ],
  };
  const rows = agyBarRows(e, now);
  assert.deepEqual(rows.map((r) => r.label), ['Gemini 5h', 'Gemini 7d', 'Claude/GPT 5h', 'Claude/GPT 7d']);
  assert.deepEqual(rows.map((r) => Math.round(r.v.pct)), [100, 25, 0, 0]);
  assert.deepEqual(rows.map((r) => r.v.level), ['bad', 'ok', 'ok', 'ok']);
  assert.ok(rows[0].v.left.length > 0, 'countdown');
  assert.equal(rows[2].v.expired, true, 'reset already past = renewed window');
  assert.equal(rows[3].v.left, '', 'no window (1970), no countdown');
  assert.ok(rows[3].v.tip.includes('Claude and GPT models'));
  assert.deepEqual(agyBarRows({ status: 'notSignedIn', at: 0 }, now), []);
  assert.deepEqual(agyBarRows(undefined, now), []);
  assert.equal(shortGroup('Gemini Models'), 'Gemini');
  assert.equal(shortGroup('Claude and GPT models'), 'Claude/GPT');
});

test('Antigravity: automatic checks at most once a minute per account', () => {
  assert.ok(AGY_MIN_GAP_MS >= 60_000);
  const e: ProviderEntry = { status: 'signedIn', at: 0 };
  assert.equal(shouldRefresh(e, 59_000, false, AGY_MIN_GAP_MS), false);
  assert.equal(shouldRefresh(e, 60_000, false, AGY_MIN_GAP_MS), true);
  assert.equal(shouldRefresh(e, 1_000, true, AGY_MIN_GAP_MS), true, 'a mano siempre');
  // The store uses that minimum for Antigravity.
  const src = readFileSync(new URL('./store.svelte.ts', import.meta.url), 'utf8');
  assert.match(src, /providerOf\(a\) === 'antigravity' \? AGY_MIN_GAP_MS : STATUS_MIN_GAP_MS/);
});

test('Antigravity: the sign-in pane is restored as a plain PowerShell (no second OAuth); the agent pane stays', async () => {
  const { restorableSpec, providerSpec } = await import('./model.ts');
  const a = { id: 'g', name: 'Lab', color: '#fff', dir: 'C:\\Users\\u\\.antigravity-lab', isDefault: false, provider: 'antigravity' } as Account;
  const login = providerSpec(a, { login: true, agyExe: 'C:\\Users\\u\\AppData\\Local\\agy\\bin\\agy.exe' });
  const back = restorableSpec(login);
  assert.deepEqual(back.args, ['-NoLogo']);
  assert.deepEqual(back.env, login.env);
  const normal = providerSpec(a);
  assert.deepEqual(restorableSpec(normal), normal);
});

test('Antigravity: accounts on disk are added by themselves, without duplicates or removed ones', () => {
  const acc = (dir: string, provider: Account['provider'], isDefault = false) => ({ id: dir, name: 'x', color: '#fff', dir, isDefault, provider }) as Account;
  const H = 'C:\\Users\\u\\';
  const found = { defaultDir: `${H}.gemini`, dirs: [`${H}.antigravity-cuenta2`, `${H}.antigravity-lab`] };
  // Empty list: default + both folders, named after the folder.
  assert.deepEqual(agyAccountsToAdd([], [], found, 'Default Antigravity'), [
    { dir: `${H}.gemini`, isDefault: true, name: 'Default Antigravity' },
    { dir: `${H}.antigravity-cuenta2`, isDefault: false, name: 'cuenta2' },
    { dir: `${H}.antigravity-lab`, isDefault: false, name: 'lab' },
  ]);
  // Already listed (other slashes/case), removed by the user, or a default already there: skipped.
  const listed = [acc('c:/users/u/.antigravity-cuenta2/', 'antigravity'), acc(`${H}.claude`, 'claude', true)];
  assert.deepEqual(agyAccountsToAdd(listed, ['C:/Users/u/.antigravity-lab'], found, 'D').map((f) => f.name), ['D']);
  const withDefault = [acc('C:\\elsewhere', 'antigravity', true)];
  assert.deepEqual(agyAccountsToAdd(withDefault, [], found, 'D').map((f) => f.name), ['cuenta2', 'lab']);
  // Nothing detected (agy not used): nothing added.
  assert.deepEqual(agyAccountsToAdd([], [], {}, 'D'), []);
});
