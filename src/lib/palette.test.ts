import { test } from 'node:test';
import assert from 'node:assert/strict';
import { PAL_GROUPS, fold, groupMatches, matches, paneEntries } from './palette.ts';
import type { PalGroup } from './palette.ts';

test('fold: case and accents out (NFD), the rest kept', () => {
  assert.equal(fold('Señal Ópera ÇA'), 'senal opera ca');
  assert.equal(fold('srv-01 · ~/apps'), 'srv-01 · ~/apps');
});

test('matches: every word, in label or hint, ignoring case and accents', () => {
  const it = { label: 'Diseño del mapa', hint: 'Pestaña Principal · esperando' };
  assert.equal(matches(it, ''), true);
  assert.equal(matches(it, '   '), true);
  assert.equal(matches(it, 'DISENO'), true);
  assert.equal(matches(it, 'diseño principal'), true); // one word in the label, one in the hint
  assert.equal(matches(it, 'pestana'), true);
  assert.equal(matches(it, 'mapa otro'), false); // every word must match
  assert.equal(matches({ label: 'Settings' }, 'sett'), true);
  assert.equal(matches({ label: 'Settings' }, 'undefined'), false); // a missing hint is not the text "undefined"
});

const it = (group: PalGroup, label: string, hint?: string) => ({ group, label, hint });

test('groupMatches: groups in fixed order, empty ones left out, entries in their own order', () => {
  const items = [it('commands', 'Settings'), it('panes', 'Map editor', 'Main'), it('open', 'Claude · Work'), it('panes', 'Shell', 'Second'), it('open', 'SSH · prod')];
  const g = groupMatches(items, '');
  assert.deepEqual(g.map((x) => x.group), ['open', 'panes', 'commands']);
  assert.deepEqual(g[1].items.map((x) => x.label), ['Map editor', 'Shell']);
  assert.deepEqual(groupMatches(items, 'second').map((x) => [x.group, x.items.map((y) => y.label)]), [['panes', ['Shell']]]);
  assert.deepEqual(groupMatches(items, 'nothing'), []);
  assert.deepEqual([...PAL_GROUPS], ['open', 'panes', 'saved', 'commands']);
});

test('groupMatches: the cap is per group, so many entries in one never push another out', () => {
  const items = [
    ...Array.from({ length: 3 }, (_, i) => it('commands', `cmd ${i}`)),
    ...Array.from({ length: 4 }, (_, i) => it('open', `open ${i}`)),
    ...Array.from({ length: 2 }, (_, i) => it('panes', `pane ${i}`)),
  ];
  const g = groupMatches(items, '', 2);
  assert.deepEqual(g.map((x) => [x.group, x.items.map((y) => y.label)]), [['open', ['open 0', 'open 1']], ['panes', ['pane 0', 'pane 1']], ['commands', ['cmd 0', 'cmd 1']]]);
  assert.equal(groupMatches(items, '', 0).length, 0);
});

test('paneEntries: every pane of every tab, with its tab name, parked ones included', () => {
  const ws = [
    { id: 'A', name: 'Main', panes: [{ id: 'a1', title: 'Map editor', icon: 'bot', parked: true }] },
    { id: 'B', name: 'Servers', panes: [{ id: 'b1', title: 'prod', icon: 'server' }, { id: 'b2', title: 'Shell', icon: 'terminal' }] },
  ];
  assert.deepEqual(paneEntries(ws).map((p) => `${p.tab}:${p.paneId}:${p.title}`), ['Main:a1:Map editor', 'Servers:b1:prod', 'Servers:b2:Shell']);
});
