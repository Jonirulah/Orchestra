import { test } from 'node:test';
import assert from 'node:assert/strict';
import { safetyCopyJson } from './safetycopy.ts';

const SECRET = 'sk-ant-api03-planted-secret';

function state() {
  return {
    version: 1,
    settings: { fontSize: 14, agentEnv: [{ key: 'ANTHROPIC_API_KEY', value: SECRET }, { key: 'HTTP_PROXY', value: 'http://proxy:3128' }] },
    hosts: [{ id: 'h1', host: 'srv', authMethod: 'password', hasPassword: true, agentAccess: 'read', tags: [] }],
    accounts: [
      { id: 'a1', dir: 'C:\\Users\\me\\.claude', env: [{ key: 'my_token', value: SECRET }, { key: 'CLAUDE_CODE_MAX_OUTPUT_TOKENS', value: '' }, { key: 'LANG', value: 'es_ES' }] },
      { id: 'a2', dir: 'C:\\Users\\me\\.claude-2' },
    ],
    workspaces: [{ id: 'w1', panes: [{ id: 'p1', spec: { program: 'ssh', env: { ORCHESTRA_ASKPASS_KEY: 'host:h1:password', GITHUB_TOKEN: SECRET, TERM: 'xterm' } } }] }],
    savedWorkspaces: [{ id: 's1', panes: [{ id: 'q1', spec: { program: 'pwsh', env: { DB_PASSWORD: SECRET, EDITOR: 'code' } } }] }],
  };
}

test('safety copy: no secret-named environment value survives, anywhere', () => {
  const out = safetyCopyJson(state());
  assert.ok(!out.includes(SECRET), out);
  const s = JSON.parse(out);
  assert.deepEqual(s.settings.agentEnv, [{ key: 'HTTP_PROXY', value: 'http://proxy:3128' }]);
  assert.deepEqual(s.accounts[0].env, [{ key: 'LANG', value: 'es_ES' }]);
  assert.deepEqual(s.workspaces[0].panes[0].spec.env, { TERM: 'xterm' });
  assert.deepEqual(s.savedWorkspaces[0].panes[0].spec.env, { EDITOR: 'code' });
});

test('safety copy: everything else is the state as it is (flags, access, other accounts)', () => {
  const s = JSON.parse(safetyCopyJson(state()));
  assert.deepEqual(s.hosts, state().hosts);
  assert.equal(s.settings.fontSize, 14);
  assert.equal(s.accounts[1].env, undefined);
  assert.equal(s.version, 1);
});

test('safety copy: the state in memory is not touched', () => {
  const st = state();
  safetyCopyJson(st);
  assert.deepEqual(st, state());
});

test('safety copy: odd shapes are copied, not thrown on', () => {
  assert.equal(safetyCopyJson({}), '{}');
  const s = JSON.parse(safetyCopyJson({ settings: { agentEnv: 'x' }, accounts: [null, 3], workspaces: [{ panes: [null, { spec: null }] }] }));
  assert.equal(s.settings.agentEnv, 'x');
});

test('safety copy: hosts the import moves lose their secret flag in the copy, the others keep it', () => {
  const st = { ...state(), hosts: [
    { id: 'h1', host: 'a', authMethod: 'password', hasPassword: true },
    { id: 'h2', host: 'b', authMethod: 'key', hasPassphrase: true },
    { id: 'h3', host: 'c', authMethod: 'password', hasPassword: true },
  ] };
  const s = JSON.parse(safetyCopyJson(st, ['host:h1:password', 'host:h1:passphrase', 'host:h2:passphrase']));
  assert.equal(s.hosts[0].hasPassword, undefined);
  assert.equal(s.hosts[1].hasPassphrase, undefined);
  assert.equal(s.hosts[2].hasPassword, true);
});
