import test from 'node:test';
import assert from 'node:assert/strict';
import {
  GROUPS, GROUP_COLOR, groupFill, groupOf, slices, fmtUsd, fmtPct, fmtGap, shortPath, projectLabel, projectKeyOf, encodeProject,
  dayStart, localDays, hoursOfToday, rankRows, globalModel, sessionModel, niceTicks, linePath, nearestIndex, whoType, CONSUMPTION_PROVIDERS,
  sumIssues, costFormula, midPath, fmtTok, fmtUnit, fmtDelta, fmtNum, periodSince, PERIODS, roundShares, groupTop, commandKey,
} from './consumption.ts';
import { readFileSync } from 'node:fs';
import { demoScanReport, demoSessionReport } from './consumptiondemo.ts';
import type { ConsumptionCatAgg } from './backend.ts';

const agg = (cat: ConsumptionCatAgg['cat'], eq: number, usd = eq / 1e6): ConsumptionCatAgg => ({ cat, count: 1, t: eq / 10, eq, usd });

test('14 categories → 7 groups; context (by size, "other" last) then generated; % over the unit', () => {
  assert.equal(GROUPS.length, 7);
  assert.equal(groupOf('mcp'), 'other');
  assert.equal(groupOf('subagent'), 'other');
  assert.equal(groupOf('reminder'), 'reminder');
  const s = slices([agg('read', 100), agg('output', 300), agg('mcp', 500), agg('image', 50), agg('bash', 0)], 'eq');
  // Context by origin first ("other" at the end of the segment) and generated afterwards: two axes that don't mix.
  assert.deepEqual(s.map((x) => x.group), ['read', 'other', 'output']);
  assert.ok(Math.abs(s.reduce((a, x) => a + x.pct, 0) - 1) < 1e-9);
  // Each family pair shares a hue and is told apart by texture; no other pair repeats a color.
  assert.equal(GROUP_COLOR.base, GROUP_COLOR.reminder);
  assert.notEqual(groupFill('base'), groupFill('reminder'));
  assert.equal(new Set(GROUPS.map(groupFill)).size, 7);
});

test('splits to one decimal by largest remainder: they close at 100.0 % (screen)', () => {
  const tenth = (xs: number[]) => Math.round(xs.reduce((a, x) => a + x, 0) * 1000);
  assert.deepEqual(roundShares([1, 1, 1]), [0.334, 0.333, 0.333]);
  assert.equal(tenth(roundShares([1, 1, 1])), 1000);
  // Many small parts: rounding each one on its own would add up to 98.4 % (the bug from critique v2).
  const many = [40, 25, 10, 5, 4, 4, 3, 3, 2, 2, 1, 1].map((x) => x + 0.04);
  assert.equal(tenth(roundShares(many)), 1000);
  // With a rest (subtypes over the total): rows + rest = 100.0 %.
  const sub = roundShares([2, 1], 7);
  assert.deepEqual(sub, [0.2, 0.1]);
  assert.equal(tenth(roundShares([1, 1], 1)) + Math.round((1 - 0.667) * 1000), 1000);
  assert.deepEqual(roundShares([0, 0]), [0, 0]);
  // On screen: the demo's bar and rows, each split adds up to exactly 1000 tenths.
  for (const days of [1, 7, 30] as const) {
    const now = Math.floor(Date.now() / 1000);
    const g = globalModel(demoScanReport(days, now), days, now, 'eq');
    for (const [name, rows] of [['slices', g.slices], ['projects', g.projects], ['models', g.models], ['who', g.who]] as const) {
      assert.equal(tenth(rows.map((r) => r.pct)), 1000, `${days} d ${name}: ${rows.map((r) => r.pct).join(' + ')}`);
    }
  }
});

test('most expensive blocks grouped by origin, with % of the TOTAL', () => {
  assert.equal(commandKey('cd /e/x && cargo test --bin orchestra'), 'cargo test');
  assert.equal(commandKey('RUST_LOG=1 cargo test consumption'), 'cargo test');
  assert.equal(commandKey('/usr/bin/sed -n 1,20p a.rs'), 'sed');
  const b = (cat: ConsumptionCatAgg['cat'], tool: string, detail: string, eq: number) => ({ cat, tool, detail, req: 0, ts: 0, t: eq / 2, eq, usd: eq / 1e6, rereads: 0 });
  const rows = [
    b('bash', 'Bash', 'cd /e/a && cargo test --bin orchestra', 300),
    b('read', 'Read', 'C:\\p\\CLAUDE.md', 250),
    b('bash', 'Bash', 'cargo test consumption -- --nocapture', 200),
    b('read', 'Read', '/e/q/CLAUDE.md', 150),
    b('read', 'Read', '/e/q/main.rs', 100),
  ];
  const g = groupTop(rows, 'eq', 10_000);
  assert.deepEqual(g.map((x) => [x.origin, x.n, x.eq]), [['cargo test', 2, 500], ['CLAUDE.md', 2, 400], ['main.rs', 1, 100]]);
  assert.equal(g[0].pct, 0.05); // of the period total, not of the table
  assert.deepEqual(g[0].items.map((x) => x.eq), [300, 200]);
});

test('stacked cost per day: Σ groups = column, same order as the bar; today partial', () => {
  // Yesterday 23:00 (local time): with the real clock, just after midnight "today" had no data yet and the test failed.
  const ref = new Date();
  ref.setHours(0, 0, 0, 0);
  const now = Math.floor(ref.getTime() / 1000) - 3600;
  for (const days of [1, 7, 30] as const) {
    const g = globalModel(demoScanReport(days, now), days, now, 'eq');
    let any = 0;
    for (const d of g.days) {
      const sg = Object.values(d.g ?? {}).reduce((a, v) => a + (v?.[0] ?? 0), 0);
      assert.ok(Math.abs(sg - d.eq) <= 1e-6 * Math.max(1, d.eq), `${days} d ${d.start}: ${sg} ≠ ${d.eq}`);
      if (sg > 0) any++;
    }
    assert.ok(any > 0, `${days} d without breakdown`);
    // Only the day (or hour) containing "now" is partial.
    assert.equal(g.days.filter((d) => d.partial).length, 1, `${days} d`);
    if (days > 1) assert.ok(g.days[g.days.length - 1].partial);
  }
});

test('formatting of USD, % and gaps', () => {
  // USD always with 2 decimals and in the language's format.
  assert.equal(fmtUsd(0), '$0.00');
  assert.equal(fmtUsd(0.004), '$0.00');
  assert.equal(fmtUsd(0.88), '$0.88');
  assert.equal(fmtUsd(123.45), '$123.45');
  assert.equal(fmtUsd(7381.2), '$7,381.20');
  assert.equal(fmtUsd(7381.2, 'es'), '7.381,20 $');
  assert.equal(fmtUsd(17381.2, 'es'), '17.381,20 $');
  assert.equal(fmtTok(253_900_000), '253.9M');
  assert.equal(fmtTok(253_900_000, 'es'), '253,9 M');
  assert.equal(fmtTok(289_000, 'es'), '289 k');
  assert.equal(fmtUnit(0.5, 'usd', 'es'), '0,50 $');
  assert.equal(fmtNum(28208, 'es'), '28.208');
  assert.equal(fmtNum(9287, 'es'), '9.287'); // stock es-ES doesn't group 4 digits
  assert.equal(fmtNum(8000, 'en'), '8,000');
  assert.equal(fmtDelta(0.234), '+23 %');
  assert.equal(fmtDelta(-0.052, 'es'), '−5,2 %');
  assert.equal(fmtPct(0.256), '25.6 %');
  assert.equal(fmtPct(0.032), '3.2 %');
  assert.equal(fmtPct(0.032, true), '3,2 %');
  assert.equal(fmtPct(0.0004), '<0.1 %');
  assert.equal(fmtGap(7200), '2.0 h');
  assert.equal(fmtGap(7200, 'es'), '2,0 h');
  assert.equal(fmtGap(420), '7 min');
  assert.equal(fmtGap(35), '35 s');
});

test('paths: project and home folder masked, on Windows and msys', () => {
  const key = encodeProject('E:\\work\\webapp');
  assert.equal(key, 'E--work-webapp');
  assert.equal(shortPath('E:\\work\\webapp\\src\\lib\\x.ts', key, '<project>'), '<project>\\src\\lib\\x.ts');
  assert.equal(shortPath('cd /e/work/webapp && npm test', key, '<project>'), 'cd <project> && npm test');
  assert.equal(shortPath('E:/work/webapp', key), '<project>');
  // Another folder that merely starts the same is left alone.
  assert.equal(shortPath('E:\\work\\webapp2\\a', key), 'E:\\work\\webapp2\\a');
  // Home folder, even when it isn't known which one it is.
  assert.equal(shortPath('C:\\Users\\Ana Pérez\\.claude\\CLAUDE.md'), 'C:\\Users\\Ana Pérez\\.claude\\CLAUDE.md'.replace('C:\\Users\\Ana', '~'));
  assert.equal(shortPath('C:\\Users\\ana\\.claude\\CLAUDE.md'), '~\\.claude\\CLAUDE.md');
  assert.equal(shortPath('cat /c/Users/ana/notes.md'), 'cat ~/notes.md');
  assert.equal(shortPath('ls /home/ana/x'), 'ls ~/x');
  assert.equal(shortPath('C:\\Users\\Ana Pérez\\x', '', '', 'C:\\Users\\Ana Pérez'), '~\\x');
  // What isn't a path stays the same.
  assert.equal(shortPath('fn scan'), 'fn scan');
});

test('project name and key from the path', () => {
  assert.equal(projectKeyOf('C:\\Users\\a\\.claude\\projects\\C--Dev-app\\s\\subagents\\agent-1.jsonl'), 'C--Dev-app');
  assert.equal(projectKeyOf('C:/x/y.jsonl'), '');
  assert.equal(projectLabel('C--Dev-app'), 'C:/Dev-app');
  assert.equal(projectLabel('C--Users-ana-app', 'C:\\Users\\ana'), '~/app');
  assert.equal(projectLabel('C--Users-ana', 'C:\\Users\\ana'), '~');
  assert.equal(projectLabel('C--Users-ana-app'), '~/app');
  assert.equal(projectLabel('C--Users-ana'), '~');
  assert.equal(whoType('main'), null);
  assert.equal(whoType('sub:obrero'), 'obrero');
});

test('local days: today last, days without activity at zero, older ones out', () => {
  const now = Math.floor(new Date(2026, 10, 7, 15, 30).getTime() / 1000);
  const today = dayStart(now);
  const h = (ts: number) => Math.floor(ts / 3600);
  const byHour: [number, number, number, number][] = [
    [h(today + 3600 * 10), 100, 1, 2],
    [h(today + 3600 * 11), 50, 0.5, 1],
    [h(today - 86400 * 2 + 3600 * 12), 30, 0.3, 1],
    [h(today - 86400 * 9), 999, 9, 9], // outside 7 days
  ];
  const d = localDays(byHour, 7, now);
  assert.equal(d.length, 7);
  assert.equal(d[6].start, today);
  assert.equal(d[6].eq, 150);
  assert.equal(d[4].eq, 30);
  assert.equal(d[5].eq, 0);
  assert.equal(d.reduce((a, x) => a + x.eq, 0), 180);
  assert.equal(localDays(byHour, 1, now).length, 1);
  const hrs = hoursOfToday(byHour, now);
  assert.equal(hrs.length, 24);
  assert.equal(hrs[10].eq, 100);
  assert.equal(hrs[11].requests, 1);
});

test('lists: top N and the rest folded into "other"', () => {
  const rows: [string, number, number, number][] = [['a', 10, 1, 1], ['b', 40, 4, 1], ['c', 30, 3, 1], ['d', 20, 2, 1], ['e', 0, 0, 0]];
  const r = rankRows(rows, 'eq', 2);
  assert.deepEqual(r.map((x) => x.key), ['b', 'c', '']);
  assert.equal(r[2].eq, 30);
  assert.equal(r[2].other, 2);
  assert.ok(Math.abs(r.reduce((a, x) => a + x.pct, 0) - 1) < 1e-9);
  assert.equal(rankRows(rows, 'eq', 10).length, 4); // without the zero row or "other"
});

test('global view: period bill = sum by hours; main vs subagents; provider', () => {
  const now = Math.floor(new Date(2026, 10, 7, 18, 0).getTime() / 1000);
  const rep = demoScanReport(7, now);
  const g = globalModel(rep, 7, now, 'eq');
  assert.equal(g.provider, 'claude');
  assert.ok(CONSUMPTION_PROVIDERS.includes(g.provider));
  assert.equal(g.days.length, 7);
  const sum = rep.byHour.reduce((a, x) => a + x[1], 0);
  assert.ok(Math.abs(g.totalEq - sum) / sum < 1e-9);
  assert.deepEqual(g.who.map((w) => w.key).sort(), ['main', 'sub']);
  assert.ok(g.subTypes.every((s) => !s.key.startsWith('sub:')));
  assert.equal(g.subTypes[0].key, 'obrero');
  for (let i = 1; i < g.top.length; i++) assert.ok(g.top[i - 1].eq >= g.top[i].eq);
  assert.equal(g.events.expired + g.events.modelChanged + g.events.prefixChanged, rep.cacheBreaks);
  // Today: 24 hourly columns, but the total is still the day's.
  const t = globalModel(demoScanReport(1, now), 1, now, 'usd');
  assert.equal(t.days.length, 24);
  assert.ok(Math.abs(t.days.reduce((a, d) => a + d.usd, 0) - t.totalUsd) < 1e-9);
});

test('session view: top (up to 40, for grouping) of main + subagents, types, marks and base', () => {
  const now = 1_800_000_000;
  const rep = demoSessionReport(now);
  const s = sessionModel(rep, 'usd');
  const all = [rep.main, ...rep.subagents].reduce((a, f) => a + f.summary.top.length, 0);
  assert.equal(s.top.length, Math.min(40, all));
  for (let i = 1; i < s.top.length; i++) assert.ok(s.top[i - 1].usd >= s.top[i].usd);
  assert.ok(s.top.some((b) => b.whoType !== null) && s.top.some((b) => b.whoType === null));
  assert.equal(s.subCount, rep.subagents.length);
  assert.ok(rep.subagents.length >= 2);
  assert.equal(s.compactions, rep.main.summary.events.filter((e) => e.kind === 'compaction').length);
  assert.equal(s.line.length, rep.main.summary.requests);
  assert.ok(Math.abs(s.baseParts.reduce((a, b) => a + b.pct, 0) - 1) < 1e-9);
  assert.ok(Math.abs(s.total - (s.mainCost + s.subTypes.reduce((a, x) => a + x.usd, 0))) / s.total < 1e-9);
  // Hours are shifted to "now": the session ends before `now`.
  assert.ok(s.lastTs <= now && s.lastTs > now - 86400, `${s.lastTs} vs ${now}`);
});

test('axes and line', () => {
  assert.deepEqual(niceTicks(0), [0]);
  assert.deepEqual(niceTicks(180_000), [0, 50_000, 100_000, 150_000, 200_000]);
  assert.deepEqual(niceTicks(9), [0, 2.5, 5, 7.5, 10]);
  const pts = [{ ts: 0, ctx: 0 }, { ts: 50, ctx: 50 }, { ts: 100, ctx: 100 }];
  assert.equal(linePath(pts, 200, 100, 100), 'M0.0,100.0L100.0,50.0L200.0,0.0');
  assert.equal(linePath([], 200, 100, 100), '');
  assert.equal(nearestIndex(pts, 140, 200), 1);
  assert.equal(nearestIndex(pts, 160, 200), 2);
});

// ── Tips and report (C4/C5) ──
import { cleanDismissed, dismissedFromState, visibleAdvice, reportTokens, REPORT_WARN_TOKENS, MAX_DISMISSED } from './consumption.ts';
import { demoAdvice, demoReport } from './consumptiondemo.ts';

test('dismissals: a state.json saved before the English rename (consumoDismissed) keeps its list', () => {
  const old = JSON.parse('{"version":1,"workspaces":[],"consumoDismissed":["reread:1","images:2"]}');
  assert.deepEqual(dismissedFromState(old), ['reread:1', 'images:2']);
  // The new key wins; missing or broken state: empty list.
  assert.deepEqual(dismissedFromState({ consumptionDismissed: ['fork:3'], consumoDismissed: ['reread:1'] } as never), ['fork:3']);
  assert.deepEqual(dismissedFromState(null), []);
  assert.deepEqual(dismissedFromState({ consumoDismissed: 'x' } as never), []);
  // The next save writes only the new key (stateData, what every save writes) and the store reads through the migration.
  const store = readFileSync(new URL('./store.svelte.ts', import.meta.url), 'utf8');
  const persist = store.slice(store.indexOf('private stateData(): Record<string, unknown> {'), store.indexOf('private stateData(): Record<string, unknown> {') + 900);
  assert.match(persist, /consumptionDismissed: this\.consumptionDismissed/);
  assert.doesNotMatch(store, /consumoDismissed/);
  assert.match(store, /this\.consumptionDismissed = dismissedFromState\(st\)/);
});

test('dismissals: sanitized, no repeats and capped', () => {
  assert.deepEqual(cleanDismissed(null), []);
  assert.deepEqual(cleanDismissed(['a', 'a', 3, '', 'x'.repeat(65), 'b']), ['a', 'b']);
  const many = Array.from({ length: MAX_DISMISSED + 20 }, (_, i) => `r:${i}`);
  const c = cleanDismissed(many);
  assert.equal(c.length, MAX_DISMISSED);
  assert.equal(c[c.length - 1], `r:${MAX_DISMISSED + 19}`, 'the most recent ones are kept');
});

test('visible tips: "I know" removes only that case', () => {
  const list = [{ id: 'a:1' }, { id: 'b:2' }, { id: 'c:3' }];
  assert.deepEqual(visibleAdvice(list, ['b:2']).map((a) => a.id), ['a:1', 'c:3']);
  assert.deepEqual(visibleAdvice(undefined, []), []);
});

test('report size in tokens ≈ bytes/4 (UTF-8)', () => {
  assert.equal(reportTokens(''), 0);
  assert.equal(reportTokens('abcd'), 1);
  assert.equal(reportTokens('ñ'.repeat(4)), 2, 'ñ takes 2 bytes');
  assert.ok(reportTokens('x'.repeat(4 * REPORT_WARN_TOKENS + 4)) > REPORT_WARN_TOKENS);
});

test('demo: tips in the language, sorted by savings, dismissals out; full report longer', () => {
  const es = demoAdvice({ lang: 'es', dismissed: [] }, false);
  const en0 = demoAdvice({ lang: 'en', dismissed: [] }, false);
  const en = demoAdvice({ lang: 'en', dismissed: [en0[0].id] }, false);
  assert.ok(es.some((a) => /cachés caducadas/.test(a.title)) && en0.some((a) => /expired caches/.test(a.title)));
  assert.ok(!en.some((a) => a.id === en0[0].id) && en.length === en0.length - 1);
  for (let i = 1; i < es.length; i++) assert.ok(es[i - 1].saveUsd >= es[i].saveUsd);
  assert.ok(demoReport(7, 'full').length > demoReport(7, 'summary').length);
  assert.ok(demoReport(7, 'summary', { lang: 'es', dismissed: [] }).includes('## Periodo y totales'));
});

// ── C6: a single total; Σ parts = total in every view, with the fixture coming from Rust and with the demo ──

const FIX = JSON.parse(readFileSync(new URL('./fixtures/consumption_fixture.json', import.meta.url), 'utf8'));

test('Σ parts = total (±0.5 %) in the global and session views: Rust fixture', () => {
  const rep = FIX.scan;
  const now = (rep.byHour[rep.byHour.length - 1][0] + 1) * 3600;
  for (const unit of ['eq', 'usd'] as const) {
    const g = globalModel(rep, 7, now, unit);
    assert.deepEqual(sumIssues(g, unit), [], unit);
    assert.ok(g.total > 0 && g.slices.length > 3 && g.projects.length === 2 && g.subTypes.length === 1);
    const s = sessionModel(FIX.session, unit);
    assert.deepEqual(sumIssues(s, unit), [], `session ${unit}`);
    assert.ok(s.subCount === 1 && s.subPct > 0 && s.mainPct > 0);
  }
});

test('Σ parts = total (±0.5 %) in the demo: today, 7 and 30 days, and session', () => {
  const now = Math.floor(new Date(2026, 10, 7, 18, 0).getTime() / 1000);
  for (const p of PERIODS) {
    const rep = demoScanReport(p, now);
    for (const unit of ['eq', 'usd'] as const) {
      const g = globalModel(rep, p, now, unit);
      assert.deepEqual(sumIssues(g, unit), [], `demo ${p} d ${unit}`);
      // C10: Δ only with a complete previous period (the demo has 8 days: 30 d doesn't).
      assert.ok((g.delta !== null) === (rep.prevComplete !== false) && g.eventCost.length >= 2, `${p} d Δ`);
      for (let i = 1; i < g.eventCost.length; i++) assert.ok(g.eventCost[i - 1][unit] >= g.eventCost[i][unit]);
    }
  }
  for (const unit of ['eq', 'usd'] as const) assert.deepEqual(sumIssues(sessionModel(demoSessionReport(now), unit), unit), []);
});

// ── C7: a single source of truth. Each tip cites its card's figure (same period and scope) and doesn't save
// more than its item; with the demo (which comes from Rust) and with the fixture. Today ≠ 7 d ≠ session. ──

/** Figure of the card the global screen draws for the tip's key: [usd, n]. */
function globalCard(rep: ReturnType<typeof demoScanReport>, card: string, now: number, days: number): [number, number] {
  const g = globalModel(rep, days, now, 'usd');
  if (card.startsWith('event:')) {
    const e = g.eventCost.find((x) => x.kind === card.slice(6));
    return [e?.usd ?? 0, e?.count ?? 0];
  }
  const cat = card.slice(4);
  const sl = g.slices.find((x) => x.group === cat);
  if (sl) return [sl.usd, sl.count];
  const want = cat.split(',');
  const c = rep.cats.filter((x) => want.includes(x.cat));
  return [c.reduce((a, x) => a + x.usd, 0), c.reduce((a, x) => a + x.count, 0)];
}

function adviceVsCards(rep: ReturnType<typeof demoScanReport>, advice: import('./backend.ts').ConsumptionAdvice[], now: number, days: number): string[] {
  const bad: string[] = [];
  const g = globalModel(rep, days, now, 'usd');
  for (const a of advice) {
    if (a.saveUsd > (a.cardUsd ?? g.totalUsd) * (1 + 1e-9) + 1e-12) bad.push(`${a.id}: savings ${a.saveUsd} > item ${a.cardUsd}`);
    if (!a.card) continue;
    const [usd, n] = globalCard(rep, a.card, now, days);
    if (Math.abs((a.cardUsd ?? 0) - usd) > 1e-6 * Math.max(1, usd)) bad.push(`${a.id}: consejo ${a.cardUsd} ≠ tarjeta ${usd} (${a.card})`);
    if (a.nums?.n !== undefined && a.nums.n !== n) bad.push(`${a.id}: text cites ${a.nums.n}, card ${n}`);
    if (a.rule === 'baseFixed' && (a.nums?.baseMain !== g.baseMain || a.nums?.baseSub !== g.baseSub)) bad.push(`${a.id}: base ${a.nums?.baseMain}/${a.nums?.baseSub} ≠ ${g.baseMain}/${g.baseSub}`);
  }
  return bad;
}

test('tip = card in the demo (today, 7 d, 30 d and session) and savings ≤ item', () => {
  const now = Math.floor(new Date(2026, 10, 7, 18, 0).getTime() / 1000);
  const shares: number[] = [];
  for (const p of PERIODS) {
    const rep = demoScanReport(p, now);
    for (const lang of ['en', 'es']) {
      const adv = demoAdvice({ lang, dismissed: [] }, false, p);
      assert.ok(adv.filter((a) => a.card).length >= 3, `${p} d ${lang}: few tips with a card`);
      assert.deepEqual(adviceVsCards(rep, adv, now, p), [], `${p} d ${lang}`);
    }
    const g = globalModel(rep, p, now, 'usd');
    shares.push((g.slices.find((x) => x.group === 'base')?.usd ?? 0) / g.totalUsd);
  }
  // Session: the session's cards (slices in eq) against cardEq.
  const srep = demoSessionReport(now);
  const s = sessionModel(srep, 'eq');
  const sadv = demoAdvice({ lang: 'en', dismissed: [] }, true);
  assert.ok(sadv.some((a) => a.card));
  for (const a of sadv) {
    assert.ok(a.saveUsd <= (a.cardUsd ?? Infinity) * (1 + 1e-9) + 1e-12, a.id);
    if (!a.card?.startsWith('cat:')) continue;
    const cat = a.card.slice(4);
    const sl = s.slices.find((x) => x.group === cat);
    const v = sl ? sl.eq : [srep.main, ...srep.subagents].flatMap((f) => f.summary.cats).filter((c) => cat.split(",").includes(c.cat)).reduce((x, c) => x + c.eq, 0);
    assert.ok(Math.abs((a.cardEq ?? 0) - v) <= 1e-6 * Math.max(1, v), `session ${a.id}: ${a.cardEq} ≠ ${v}`);
  }
  shares.push((s.slices.find((x) => x.group === 'base')?.eq ?? 0) / s.total);
  // Today ≠ 7 d ≠ 30 d ≠ session in the weight of the fixed base (the demo used to give the same % in all of them).
  for (let i = 1; i < shares.length; i++) assert.ok(Math.abs(shares[i] - shares[i - 1]) > 0.001, `${shares}`);
});

test('adviceVsCards detects a tip with another period\'s figure (bug from critique v2)', () => {
  const now = Math.floor(new Date(2026, 10, 7, 18, 0).getTime() / 1000);
  const rep = demoScanReport(1, now);
  const wrong = demoAdvice({ lang: 'es', dismissed: [] }, false, 30); // 30-day tips over today's cards
  assert.ok(adviceVsCards(rep, wrong, now, 1).length > 0);
});

test('sumIssues detects a split that doesn\'t add up (mixed denominators)', () => {
  const now = Math.floor(new Date(2026, 10, 7, 18, 0).getTime() / 1000);
  const g = globalModel(demoScanReport(7, now, periodSince(7, now)), 7, now, 'eq');
  // % of subagents over their subtotal (the critique's bug): main + types no longer add up to 100 %.
  const subTotal = g.subTypes.reduce((a, r) => a + r.eq, 0);
  const mixed = { ...g, subTypes: g.subTypes.map((r) => ({ ...r, pct: r.eq / subTotal })) };
  assert.ok(sumIssues(mixed, 'eq').some((x) => x.startsWith('main+subTypes %')));
  // Projects of whole sessions (another total): it no longer adds up.
  const whole = { ...g, projects: g.projects.map((r) => ({ ...r, eq: r.eq * 1.04 })) };
  assert.ok(sumIssues(whole, 'eq').some((x) => x.startsWith('projects')));
});

test('cost formula: t × w + t × n × r reproduces the cost of 2 fixture rows', () => {
  const rows = FIX.scan.top.filter((b: { n?: number }) => (b.n ?? 0) > 0).slice(0, 2);
  assert.equal(rows.length, 2);
  for (const b of rows) {
    const f = costFormula(b);
    assert.ok(Math.abs(f.total - b.eq) <= 1e-6 * b.eq, `${f.total} vs ${b.eq}`);
    assert.ok(f.write > 0 && f.read > 0 && f.r > 0 && f.r < 1 && f.w >= 1);
  }
});

test('long paths cut in the middle keeping the file', () => {
  assert.equal(midPath('C:\\Dev\\orchestra\\src\\lib\\backend.ts', 22), '…\\src\\lib\\backend.ts');
  assert.equal(midPath('~/proj/a/very/long/folder/name/here/file.rs', 20), '…/name/here/file.rs');
  assert.ok(midPath('cargo test --bin orchestra consumption -- --nocapture 2>&1 | tail -40', 30).endsWith('…'));
  assert.equal(midPath('corto.rs', 30), 'corto.rs');
  for (const s of ['C:\\a\\' + 'x'.repeat(80) + '.ts', 'cmd ' + 'y'.repeat(90)]) assert.ok(midPath(s, 40).length <= 40);
});

// ── C9: no tip figure contradicts the screen (Rust demo and fixture with a real transcript) ──
import { adviceIssues, adviceShare, originGroups, originKeyOf, splitPath, sectionOf } from './consumption.ts';

test('C9 (a)(b)(c): savings ≤ origin ≤ total, no overlaps, and the tip cites its row (demo today/7/30 d, session and fixture)', () => {
  const now = Math.floor(new Date(2026, 10, 7, 18, 0).getTime() / 1000);
  let n = 0;
  for (const p of PERIODS) {
    const rep = demoScanReport(p, now);
    for (const lang of ['en', 'es']) {
      const adv = demoAdvice({ lang, dismissed: [] }, false, p);
      assert.deepEqual(adviceIssues(adv, rep.origins, rep.total![1]), [], `${p} d ${lang}`);
      // The row the table draws (originGroups) is the same figure the tip cites.
      const rows = originGroups(rep.origins, rep.top, 'eq', rep.total![0]);
      for (const a of adv.filter((x) => /^(read|bash|image|reminder)\|/.test(x.origin ?? ''))) {
        const r = rows.find((x) => x.key === a.origin);
        assert.ok(r && r.n === a.originN && r.t === a.originT && Math.abs(r.eq - (a.originEq ?? 0)) < 1e-6, `${p} d ${a.id}: row ${JSON.stringify(r && [r.n, r.t])}`);
      }
      // % of the tip in the view's unit, over the view's total.
      for (const a of adv) assert.ok(Math.abs(adviceShare(a, 'eq') - a.saveEq / rep.total![0]) < 1e-9 && adviceShare(a, 'usd') <= 1);
      n += adv.length;
    }
  }
  const s = demoSessionReport(now);
  const sAdv = demoAdvice({ lang: 'es', dismissed: [] }, true);
  const sTot = [s.main, ...s.subagents].reduce((a, f) => a + f.summary.cats.reduce((b, c) => b + c.usd, 0), 0);
  assert.deepEqual(adviceIssues(sAdv, s.origins, sTot), [], 'session');
  // (e) the session cites "of the session".
  for (const a of sAdv) assert.ok(a.session && !/del periodo|en el periodo/.test(a.title + a.why), `session ${a.id}`);
  // Fixture: scan and session with the real transcript "agent-reading" as a subagent.
  assert.deepEqual(adviceIssues(FIX.scan.advice, FIX.scan.origins, FIX.scan.total[1]), [], 'fixture');
  const fTot = [FIX.session.main, ...FIX.session.subagents].reduce((a: number, f: any) => a + f.summary.cats.reduce((b: number, c: any) => b + c.usd, 0), 0);
  assert.deepEqual(adviceIssues(FIX.session.advice, FIX.session.origins, fTot), [], 'fixture session');
  assert.ok(n >= 40 && FIX.scan.advice.length > 0, `consejos: ${n}`);
});

test('C9 adviceIssues detects savings > origin, overlap and a figure different from the row', () => {
  const o = [{ key: 'read|p|C:/a/store.ts', cat: 'read' as const, label: 'C:/a/store.ts', n: 4, t: 100, eq: 10, usd: 1 }];
  const base = { id: 'x', rule: 'bigRead', severity: 'high' as const, title: '', why: '', action: '', evidence: [], saveEq: 5, saveUsd: 0.6, savePct: 0.1, origin: o[0].key, originUsd: 1, originEq: 10, originN: 4, originT: 100, totalUsd: 10, totalEq: 100 };
  assert.deepEqual(adviceIssues([base], o, 10), []);
  assert.match(adviceIssues([{ ...base, saveUsd: 1.5 }], o, 10).join(), /savings 1.5 > origin/);
  assert.match(adviceIssues([base, { ...base, id: 'y' }], o, 10).join(), /Σ savings of read/);
  assert.match(adviceIssues([{ ...base, originN: 29, nums: { rowN: 29 } }], o, 10).join(), /cites 29×/);
  assert.match(adviceIssues([{ ...base, origin: 'read|q|C:/b/store.ts' }], o, 10).join(), /has no row/);
});

test('C9 (d) the report repeats Context / Generated / screen total and 7 dates in 7 days', () => {
  const now = Math.floor(new Date(2026, 10, 7, 18, 0).getTime() / 1000);
  const m1 = (x: number, lang: 'en' | 'es') => new Intl.NumberFormat(lang === 'es' ? 'es-ES' : 'en-US', { minimumFractionDigits: 1, maximumFractionDigits: 1, useGrouping: 'always' } as Intl.NumberFormatOptions).format(x / 1e6) + ' M';
  for (const p of PERIODS) {
    const rep = demoScanReport(p, now);
    const g = globalModel(rep, p, now, 'eq');
    const ctx = g.slices.filter((x) => sectionOf(x.group) === 'context').reduce((a, x) => a + x.eq, 0);
    const gen = g.slices.filter((x) => sectionOf(x.group) === 'generated').reduce((a, x) => a + x.eq, 0);
    for (const lang of ['en', 'es'] as const) {
      const md = demoReport(p, 'full', { lang, dismissed: [] }, now);
      const line = md.split('\n').find((l) => l.includes(lang === 'es' ? 'Contexto que entra' : 'Context that enters')) ?? '';
      assert.ok(line.includes(`${m1(ctx, lang)} eq`) && line.includes(`${m1(gen, lang)} eq`) && line.includes(`${m1(g.totalEq, lang)} eq`), `${p} d ${lang}: «${line}» vs ${m1(ctx, lang)} / ${m1(gen, lang)} / ${m1(g.totalEq, lang)}`);
      if (p > 1) {
        const per = md.split('\n').find((l) => l.startsWith(lang === 'es' ? '- Periodo:' : '- Period:')) ?? '';
        const d = [...per.matchAll(/(\d{4})-(\d{2})-(\d{2})/g)].map((x) => Date.UTC(+x[1], +x[2] - 1, +x[3]));
        assert.equal(d.length, 2, per);
        assert.equal((d[1] - d[0]) / 86400000 + 1, p, `${p} d: ${per}`);
      }
      const unitLine = md.split('\n').find((l) => l.includes('1 eq =')) ?? '';
      for (const fam of ['Opus', 'Sonnet', 'Haiku', 'Fable']) {
        const present = rep.byModel.some(([m]) => m.toLowerCase().includes(fam.toLowerCase()));
        assert.equal(unitLine.includes(fam), present, `${p} d ${lang}: ${fam} in the unit`);
      }
    }
  }
});

test('C9 origins: key by full path (= Rust) and a file name that is never split', () => {
  const b = { cat: 'read' as const, detail: 'C:\\x\\store.svelte.ts', req: 1, ts: 0, t: 1, eq: 1, usd: 1, rereads: 0 };
  assert.notEqual(originKeyOf({ ...b, session: 'C:/u/.claude/projects/C--a/s.jsonl' }), originKeyOf({ ...b, session: 'C:/u/.claude/projects/C--b/s.jsonl' }));
  assert.equal(originKeyOf({ ...b, cat: 'bash', detail: 'cd /e/x && cargo test --bin a' }), 'bash|cargo test');
  const sp = splitPath('~/code/app/src/lib/store.svelte.ts');
  assert.equal(sp.name, 'store.svelte.ts');
  assert.ok(sp.dir.includes('\u200b') && !sp.name.includes('\u200b'));
});

import { adviceText, evidenceLabel } from './consumption.ts';
import { setLocale, getLocale } from './i18n.ts';
import type { ConsumptionAdvice as Adv } from './backend.ts';
const ES_WORDS = new Set(['de', 'del', 'la', 'el', 'las', 'los', 'y', 'en', 'una', 'por', 'sin', 'que', 'más', 'sesión', 'lectura', 'lecturas',
  'salida', 'salidas', 'petición', 'peticiones', 'fichero', 'ficheros', 'caché', 'cachés', 'razonamiento', 'entero', 'enteras', 'veces',
  'herramientas', 'prefijo', 'cambiado', 'volcados', 'contexto', 'hilo', 'imágenes', 'subagente', 'subagentes']);
/** Spanish words in the text, removing what is user data (agent names, files, commands). */
function spanish(s: string, a: { params?: Record<string, string | number>; lp?: Record<string, string | number> }): string[] {
  let x = s.replace(/«[^»]*»/g, ' ');
  for (const v of Object.values({ ...(a.params ?? {}), ...(a.lp ?? {}) })) if (typeof v === 'string' && !v.startsWith('@')) x = x.split(v).join(' ');
  return x.toLowerCase().split(/[^\p{L}]+/u).filter((w) => ES_WORDS.has(w));
}

test('C10 tips via i18n: with the UI in English, not a single Spanish word even if the scan was in Spanish', () => {
  const now = Math.floor(new Date(2026, 10, 7, 18, 0).getTime() / 1000);
  const all: Adv[] = [...FIX.scan.advice, ...FIX.session.advice, ...demoAdvice({ lang: 'es', dismissed: [] }, true)];
  for (const p of PERIODS) { void demoScanReport(p, now); all.push(...demoAdvice({ lang: 'es', dismissed: [] }, false, p)); }
  const was = getLocale();
  try {
    setLocale('en');
    const ids = new Set<string>();
    for (const a of all) {
      assert.ok(a.textId, `${a.id}: no textId`);
      ids.add(a.textId!);
      for (const f of ['title', 'why', 'action'] as const) {
        const s = adviceText(a, f);
        assert.notEqual(s, a[f], `${a.id} ${f}: untranslated (scan text)`);
        assert.ok(!/[{}]/.test(s), `${a.id} ${f}: unfilled parameter: ${s}`);
        assert.deepEqual(spanish(s, a), [], `${a.id} ${f}: «${s}»`);
      }
      for (const e of a.evidence.filter((e) => e.labelId)) assert.deepEqual(spanish(evidenceLabel(e), e), [], `${a.id} prueba «${evidenceLabel(e)}»`);
    }
    assert.ok(ids.size >= 6, `too few rules in the data: ${[...ids]}`);
    // And the other way round: in Spanish, the translated text of an English scan leaves no keys or unfilled parameters.
    setLocale('es');
    for (const p of PERIODS) for (const a of demoAdvice({ lang: 'en', dismissed: [] }, false, p)) {
      for (const f of ['title', 'why', 'action'] as const) assert.ok(!/[{}]|consumption\.adv/.test(adviceText(a, f)), `${a.id} ${f} es`);
    }
  } finally { setLocale(was); }
});

import { errorKind } from './consumption.ts';
test('C10 Δ % hidden if the previous period is partial; session fixed base with what doesn\'t show in the transcript; errors by class', () => {
  const now = Math.floor(new Date(2026, 10, 7, 18, 0).getTime() / 1000);
  const rep = demoScanReport(7, now);
  const full = globalModel({ ...rep, prevTotal: [100, 1], prevComplete: true }, 7, now, 'eq');
  assert.ok(full.delta !== null && !full.prevPartial);
  const half = globalModel({ ...rep, prevTotal: [100, 1], prevComplete: false }, 7, now, 'eq');
  assert.equal(half.delta, null, 'Δ with a partial previous period');
  assert.ok(half.prevPartial);
  // Session: the base parts add up to the whole base (system + tools + root CLAUDE.md included) and 100 %.
  const s = sessionModel(demoSessionReport(now), 'eq');
  assert.ok(s.baseParts.some((p) => p.label === 'system+tools'), JSON.stringify(s.baseParts.map((p) => p.label)));
  assert.ok(Math.abs(s.baseParts.reduce((a, p) => a + p.pct, 0) - 1) < 1e-9);
  assert.equal(s.baseParts.reduce((a, p) => a + p.chars, 0), s.base);
  assert.equal(errorKind('failed to read C:/x: Access is denied. (os error 5)'), 'read');
  assert.equal(errorKind('expected value at line 1 column 1'), 'parse');
  assert.equal(errorKind('boom'), 'other');
});

// ───────────── C11 ─────────────
import { sortAdvice, adviceAssume } from './consumption.ts';
import { tn } from './i18n.ts';

const c11All = (lang: 'es' | 'en'): Adv[] => {
  const now = Math.floor(new Date(2026, 10, 7, 18, 0).getTime() / 1000);
  const all: Adv[] = [...FIX.scan.advice, ...FIX.session.advice, ...demoAdvice({ lang, dismissed: [] }, true)];
  for (const p of PERIODS) { void demoScanReport(p, now); all.push(...demoAdvice({ lang, dismissed: [] }, false, p)); }
  return all;
};

test('C11 tip order by the screen unit (eq and USD) in the demo and the fixture', () => {
  const now = Math.floor(new Date(2026, 10, 7, 18, 0).getTime() / 1000);
  const lists: Adv[][] = [FIX.scan.advice, FIX.session.advice, demoAdvice({ lang: 'es', dismissed: [] }, true)];
  for (const p of PERIODS) { void demoScanReport(p, now); lists.push(demoAdvice({ lang: 'es', dismissed: [] }, false, p)); }
  let flips = 0;
  for (const l of lists) for (const unit of ['eq', 'usd'] as const) {
    const v = (a: Adv) => (unit === 'usd' ? a.saveUsd : a.saveEq);
    const s = sortAdvice(l, unit);
    for (let i = 1; i < s.length; i++) assert.ok(v(s[i - 1]) >= v(s[i]), `${unit}: ${s[i - 1].id} ${v(s[i - 1])} < ${s[i].id} ${v(s[i])}`);
    if (unit === 'eq' && sortAdvice(l, 'usd').map((a) => a.id).join() !== s.map((a) => a.id).join()) flips++;
  }
  // The order in eq and in USD isn't the same in the data (otherwise this test would prove nothing).
  assert.ok(flips >= 1, 'eq and USD give the same order in all the data');
});

test('C11 before → after: after = origin − savings, with an assumption, and savings < origin', () => {
  const all = c11All('es');
  const was = getLocale();
  try {
    for (const loc of ['es', 'en'] as const) {
      setLocale(loc);
      for (const a of all.filter((a) => a.severity !== 'info')) {
        assert.ok(a.saveEq < (a.originEq ?? 0) && a.saveUsd < (a.originUsd ?? 0), `${a.id}: savings ≥ origin`);
        assert.ok(Math.abs((a.afterUsd ?? -1) - ((a.originUsd ?? 0) - a.saveUsd)) < 1e-6, `${a.id}: after`);
        const as = adviceAssume(a);
        assert.ok(as && !/[{}]|consumption\./.test(as), `${a.id}: assumption "${as}"`);
      }
    }
  } finally { setLocale(was); }
});

/** English words that must not appear in the Spanish view. Allowlist (EN_OK): commands, options and proper
 *  names that the app's Spanish uses as is; user data (inside «» or a parameter) is removed first. */
const EN_WORDS = new Set(['main', 'thread', 'the', 'of', 'and', 'output', 'outputs', 'thinking', 'reads', 'file', 'files', 'session',
  'sessions', 'cache', 'caches', 'expired', 'whole', 'repeated', 'times', 'request', 'requests', 'subagent', 'subagents', 'with', 'assuming',
  'saving', 'less', 'over', 'on', 'to', 'for', 'image', 'images', 'fixed', 'per', 'tools', 'changed', 'broken', 'calculated', 'total']);
const EN_OK = new Set(['effort', 'model', 'sonnet', 'haiku', 'opus', 'low', 'medium', 'skill', 'skills', 'brief', 'fork', 'tokens', 'token', 'total']);
function english(s: string, a: { params?: Record<string, string | number>; lp?: Record<string, string | number> }): string[] {
  let x = s.replace(/«[^»]*»/g, ' ');
  for (const v of Object.values({ ...(a.params ?? {}), ...(a.lp ?? {}) })) if (typeof v === 'string' && !v.startsWith('@')) x = x.split(v).join(' ');
  return x.toLowerCase().split(/[^\p{L}]+/u).filter((w) => EN_WORDS.has(w) && !EN_OK.has(w));
}

test('C11 tips in Spanish: no "main" nor other English words (title, why, what to do, assumption, evidence); plurals', () => {
  const all = c11All('en');
  const was = getLocale();
  try {
    setLocale('es');
    let main = 0;
    for (const a of all) {
      for (const f of ['title', 'why', 'action'] as const) {
        const s = adviceText(a, f);
        assert.deepEqual(english(s, a), [], `${a.id} ${f}: «${s}»`);
        assert.ok(!/(^|[^\d.,])1 (ficheros|lecturas|salidas|subagentes|cachés|veces|sesiones|enteras|repetidas)\b/.test(s), `${a.id} ${f}: plural with 1: "${s}"`);
      }
      assert.deepEqual(english(adviceAssume(a), a), [], `${a.id} assumption "${adviceAssume(a)}"`);
      for (const e of a.evidence.filter((e) => e.labelId)) assert.deepEqual(english(evidenceLabel(e), e), [], `${a.id} prueba «${evidenceLabel(e)}»`);
      if (a.params?.who === 'main') {
        main++;
        // The main thread has no agent definition: its own template.
        assert.ok(!/definición/.test(adviceText(a, 'action')), `${a.id}: "definición" in the main thread`);
      }
    }
    assert.ok(main >= 1, 'no main-thread tip in the data');
    assert.equal(tn('consumption.adv.pl.gen.n', 1), '1 fichero');
    setLocale('en');
    assert.equal(tn('consumption.adv.pl.gen.n', 1), '1 file');
    assert.equal(tn('consumption.adv.pl.gen.n', 3), '3 files');
  } finally { setLocale(was); }
});

test('C11 paths: a single normalization (no "<project>" or double slashes), Windows and POSIX, project = home folder', () => {
  const home = 'C:\\Users\\ana';
  const key = encodeProject(home); // the project IS the home folder
  assert.equal(shortPath('C:\\Users\\ana\\code\\src\\lib\\store.svelte.ts', key, '', home), 'code\\src\\lib\\store.svelte.ts');
  assert.equal(shortPath('C:\\\\Users\\\\ana\\\\code\\\\x.ts', key, '', home), 'code\\x.ts');
  assert.equal(shortPath('C:\\\\Users\\\\bob\\\\x.ts'), '~\\x.ts');
  assert.equal(shortPath('/home/ana//code/x.ts', '-home-ana', '', '/home/ana'), 'code/x.ts');
  assert.equal(shortPath('cd /c/Users/ana && cargo test', key, '', home), 'cd . && cargo test');
  assert.equal(shortPath('curl https://example.com/a'), 'curl https://example.com/a');
  const k2 = encodeProject('E:\\work\\webapp');
  assert.equal(shortPath('E:\\work\\webapp\\src\\lib\\x.ts', k2, ''), 'src\\lib\\x.ts');
  assert.equal(shortPath('/e/work/webapp/src/x.ts', k2, ''), 'src/x.ts');
  for (const p of ['C:\\Users\\ana\\code\\a.ts', 'C:\\\\Users\\\\ana\\\\b.ts', '/c/Users/ana/c.ts']) {
    const o = shortPath(p, key, '', home);
    assert.ok(!o.includes('<') && !o.includes('\\\\') && !/Users/i.test(o), `${p} → ${o}`);
  }
  // A long path, cut in the middle on one line, keeps the name.
  const m = midPath('code\\a\\very\\long\\folder\\name\\that\\goes\\on\\src\\lib\\store.svelte.ts', 40);
  assert.ok(m.length <= 40 && m.endsWith('store.svelte.ts') && m.startsWith('…'), m);
});
