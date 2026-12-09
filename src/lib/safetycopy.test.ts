import { test } from 'node:test';
import assert from 'node:assert/strict';
import { safetyCopyJson } from './safetycopy.ts';

const VALUE = 'sk-ant-api03-dummy-value';

function state() {
  return {
    version: 1,
    settings: { fontSize: 14, agentEnv: [{ key: 'ANTHROPIC_API_KEY', value: VALUE }, { key: 'HTTP_PROXY', value: 'http://proxy:3128' }] },
    hosts: [
      { id: 'h1', host: 'a', authMethod: 'password', hasPassword: true, agentAccess: 'read', tags: [] },
      { id: 'h2', host: 'b', authMethod: 'key', hasPassphrase: true, agentAccess: 'none', tags: [] },
      { id: 'h3', host: 'c', authMethod: 'password', hasPassword: true, agentAccess: 'full', tags: [] },
    ],
    accounts: [{ id: 'a1', dir: 'C:\\Users\\me\\.claude', env: [{ key: 'my_token', value: VALUE }, { key: 'LANG', value: 'es_ES' }] }],
    workspaces: [{ id: 'w1', panes: [{ id: 'p1', spec: { program: 'ssh', env: { ORCHESTRA_ASKPASS_KEY: 'host:h1:password', TERM: 'xterm' } } }] }],
    savedWorkspaces: [{ id: 's1', panes: [{ id: 'q1', spec: { program: 'pwsh', env: { DB_PASSWORD: VALUE, EDITOR: 'code' } } }] }],
  };
}

test('safety copy: faithful to state.json, environment rows included exactly as they are', () => {
  assert.deepEqual(JSON.parse(safetyCopyJson(state())), state());
  assert.equal(safetyCopyJson(state()), JSON.stringify(state()));
});

test('safety copy: hosts the import moves lose their secret flag in the copy, the others keep it', () => {
  const s = JSON.parse(safetyCopyJson(state(), ['host:h1:password', 'host:h1:passphrase', 'host:h2:passphrase']));
  assert.equal(s.hosts[0].hasPassword, undefined);
  assert.equal(s.hosts[1].hasPassphrase, undefined);
  assert.equal(s.hosts[2].hasPassword, true);
  // Nothing else changes: access, the environment rows, the panes.
  assert.deepEqual(s.hosts.map((h: { agentAccess: string }) => h.agentAccess), ['read', 'none', 'full']);
  assert.deepEqual(s.settings, state().settings);
  assert.deepEqual(s.accounts, state().accounts);
  assert.deepEqual(s.savedWorkspaces, state().savedWorkspaces);
});

test('safety copy: the state in memory is not touched', () => {
  const st = state();
  safetyCopyJson(st, ['host:h1:password']);
  assert.deepEqual(st, state());
});

test('safety copy: odd shapes are copied, not thrown on', () => {
  assert.equal(safetyCopyJson({}), '{}');
  assert.equal(JSON.parse(safetyCopyJson({ hosts: [null, 3, { id: 7 }] }, ['host:7:password'])).hosts.length, 3);
});
