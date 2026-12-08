// Subagent receipts and guard rules: types shared with the backend (receipt.rs, guard.rs) and the pure helpers of
// their UI. No Tauri import here, so it can be tested with `node --test`.

export interface ReceiptRun {
  cmd: string; kind: 'test' | 'build'; outcome: 'pass' | 'fail' | 'unknown'; exit: number | null; masked: boolean;
  /** A test run that did not fail and proves nothing: 'zero' (it ran 0 tests) or 'none' (its output shows no test). */
  evidence?: string | null;
}
export interface ReceiptFailed { cmd: string; exit: number | null }
export interface ReceiptGitOp { op: string; count: number; flags: string[] }
export interface Receipt {
  agent: string;
  ended: 'self' | 'cut' | 'running';
  toolCalls: number;
  durationSecs: number | null;
  root: string;
  runsTotal: number; runsPassed: number; runsFailed: number; runsUnknown: number;
  runs: ReceiptRun[];
  lastRun: ReceiptRun | null;
  codeEdits: number;
  dirtyAfterTest: string[]; dirtyCount: number;
  outside: string[]; outsideCount: number;
  failedUnretried: ReceiptFailed[]; failedCount: number;
  git: ReceiptGitOp[];
  unrecognised: number;
  warnings: string[];
  // Receipts that a green cannot fool (optional: a receipt of an older backend has none of them).
  /** The test run that proved nothing and that no passing test run followed. */
  unproven?: ReceiptRun | null;
  /** Scripts that look like test gates and are not known runners (first ones) and how many there were. */
  notCounted?: string[]; notCountedCount?: number;
  /** What the subagent's own edits did to existing tests (English phrases of the receipt), and in which files. */
  erosion?: string[]; erosionFiles?: string[]; erosionCount?: number;
  /** Files of risky edits that no Second Opinion consult followed. */
  risky?: string[]; riskyCount?: number;
}

export interface GuardRule {
  key: string; id: string; scope: string; project: string; enabled: boolean; action: 'warn' | 'block';
  message: string; when: string; source: string; date: string; expires: string; expired: boolean; repeat: boolean;
  count: number; last: string;
}
export interface GuardError { file: string; rule: string; message: string }
export interface GuardFiring { ts: string; rule: string; action: string; scope: string; session: string; agent: string; tool: string; what: string }
export interface GuardState {
  receipts: boolean; rulesOn: boolean; rules: GuardRule[]; errors: GuardError[]; dir: string;
  hookReceipts: boolean; hookRules: boolean; log: GuardFiring[];
}

/** "1h02m", "4m07s", "12s". */
export function fmtDuration(secs: number | null | undefined): string {
  if (secs == null || !Number.isFinite(secs) || secs < 0) return '';
  const s = Math.floor(secs);
  if (s >= 3600) return `${Math.floor(s / 3600)}h${String(Math.floor((s % 3600) / 60)).padStart(2, '0')}m`;
  if (s >= 60) return `${Math.floor(s / 60)}m${String(s % 60).padStart(2, '0')}s`;
  return `${s}s`;
}

/** Warning codes that are shown highlighted, in the order they matter. Unknown codes are dropped (never painted raw). */
export const WARNING_CODES = [
  'cut', 'last-run-failed', 'zero-tests', 'no-test-evidence', 'output-truncated', 'risky-unvalidated', 'test-erosion', 'dirty-after-test', 'no-tests', 'exit-masked', 'failed-unretried',
  'outside-writes', 'force-push', 'reset-hard', 'partial',
] as const;
export type WarningCode = (typeof WARNING_CODES)[number];

/** Last part of the i18n key of a warning code: 'dirty-after-test' -> 'dirtyAfterTest' (guard.receipt.w.*). */
export function warningKey(c: WarningCode): string {
  return c.replace(/-([a-z])/g, (_, ch: string) => ch.toUpperCase());
}

export function receiptWarnings(r: Receipt | null | undefined): WarningCode[] {
  if (!r) return [];
  return WARNING_CODES.filter((c) => r.warnings.includes(c));
}

/** 'bad' (something to check before trusting the summary), 'ok' (a passing run and nothing flagged) or 'none' (no facts either way). */
export function receiptLevel(r: Receipt | null | undefined): 'bad' | 'ok' | 'none' {
  if (!r || r.ended === 'running') return 'none';
  if (receiptWarnings(r).length) return 'bad';
  return r.runsPassed > 0 ? 'ok' : 'none';
}

/** "+2" when the backend lists fewer items than it counted. */
export function moreCount(shown: number, total: number): number {
  return Math.max(0, total - shown);
}

/** Local date and time of an RFC 3339 instant ("" if it is not one). */
export function fmtWhen(ts: string): string {
  const d = new Date(ts);
  if (!ts || Number.isNaN(d.getTime())) return '';
  const p = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

// ---------- demo data (outside Tauri: dev browser and screenshots) ----------

export const DEMO_RECEIPT: Receipt = { // i18n-ignore: demo data
  agent: 'a3f9c2', ended: 'self', toolCalls: 23, durationSecs: 252, root: '~/code/shop',
  runsTotal: 3, runsPassed: 2, runsFailed: 1, runsUnknown: 0,
  runs: [
    { cmd: 'npm test', kind: 'test', outcome: 'fail', exit: 1, masked: false }, // i18n-ignore: demo data
    { cmd: 'npm run build', kind: 'build', outcome: 'pass', exit: 0, masked: false }, // i18n-ignore: demo data
    { cmd: 'npm test', kind: 'test', outcome: 'pass', exit: 0, masked: false }, // i18n-ignore: demo data
  ],
  lastRun: { cmd: 'npm test', kind: 'test', outcome: 'pass', exit: 0, masked: false }, // i18n-ignore: demo data
  codeEdits: 4, dirtyAfterTest: ['src/forms/LoginForm.tsx', 'src/forms/validate.ts'], dirtyCount: 2,
  outside: [], outsideCount: 0,
  failedUnretried: [{ cmd: 'npx eslint src/forms', exit: 1 }], failedCount: 1, // i18n-ignore: demo data
  git: [{ op: 'commit', count: 1, flags: [] }],
  unrecognised: 5, warnings: ['dirty-after-test', 'failed-unretried'],
};

export function demoGuardState(): GuardState {
  return { // i18n-ignore: demo data
    receipts: true, rulesOn: true, dir: 'C:\\Users\\demo\\AppData\\Roaming\\dev.orchestra.app\\guard', hookReceipts: true, hookRules: true,
    rules: [
      { key: 'global/no-writes-on-d', id: 'no-writes-on-d', scope: 'global', project: '', enabled: true, action: 'block', message: 'Nothing is written under D:\\. Use another drive.', when: 'tool Write|Edit + path D:/**  OR  tool Bash|PowerShell + path D:/**', source: 'me', date: '2026-11-26', expires: '', expired: false, repeat: true, count: 7, last: '2026-12-08T03:12:44.000Z' }, // i18n-ignore: demo data
      { key: 'shop/pinned-node', id: 'pinned-node', scope: 'shop', project: 'C:/Users/demo/code/shop', enabled: true, action: 'warn', message: 'This repo runs on Node 22: use the pinned version, not the system one.', when: 'tool Bash|PowerShell + command /\\bnode\\b/ + not /fnm exec/', source: 'me', date: '2026-12-01', expires: '2027-01-31', expired: false, repeat: false, count: 2, last: '2026-12-07T18:40:02.000Z' }, // i18n-ignore: demo data
      { key: 'global/sample-forbidden-words-in-commit', id: 'sample-forbidden-words-in-commit', scope: 'global', project: '', enabled: false, action: 'warn', message: 'The commit message or the staged diff contains a word from the forbidden list. Check it before committing.', when: 'tool Bash|PowerShell + command /git.*commit.*(WIP|DO NOT MERGE)/', source: 'sample', date: '2026-12-08', expires: '', expired: false, repeat: true, count: 0, last: '' }, // i18n-ignore: demo data
    ],
    errors: [],
    log: [
      { ts: '2026-12-08T03:12:44.000Z', rule: 'no-writes-on-d', action: 'block', scope: 'global', session: '49e11760-8aa3-4639-8473-af7129a4b08c', agent: '', tool: 'Write', what: 'D: …/builds/notes.txt' }, // i18n-ignore: demo data
      { ts: '2026-12-07T18:40:02.000Z', rule: 'pinned-node', action: 'warn', scope: 'shop', session: '11111111-2222-3333-4444-555555555555', agent: 'a3f9c2', tool: 'Bash', what: 'node scripts/build.mjs' }, // i18n-ignore: demo data
    ],
  };
}
