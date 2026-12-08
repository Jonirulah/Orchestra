import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import {
  AGENT_KINDS, KIND_IDS, agentKind, defaultDirOf, envValue, expandEnv, isLoginCommand, joinWin, kindOf, kindShown, parseAgentKinds,
  plainCommand, resumePattern, resumeSuffix, shownKinds,
} from './agentkinds.ts';

const FILE = fileURLToPath(new URL('./agentkinds.json', import.meta.url));
const AGREE = fileURLToPath(new URL('./fixtures/agentkinds_agree.json', import.meta.url));
const EDITS = fileURLToPath(new URL('./fixtures/agentkinds_edits.json', import.meta.url));
const raw = () => JSON.parse(fs.readFileSync(FILE, 'utf8'));
const LEGACY = ['claude', 'codex', 'opencode', 'antigravity'];

test('the descriptor file parses and the typed model carries exactly what the file says', () => {
  const data = raw();
  const kinds = parseAgentKinds(data);
  // Nothing dropped, defaulted or renamed on the way: the parsed model IS the file.
  assert.deepEqual(kinds, data.kinds);
  assert.deepEqual(kinds, AGENT_KINDS);
  assert.deepEqual(KIND_IDS.slice(0, 4), LEGACY);
  assert.equal(new Set(KIND_IDS).size, KIND_IDS.length);
});

/** Every object inside `v`, with the path of keys that leads to it. */
function objects(v: unknown, path: (string | number)[] = []): (string | number)[][] {
  if (Array.isArray(v)) return v.flatMap((x, i) => objects(x, [...path, i]));
  if (v && typeof v === 'object') return [path, ...Object.entries(v).flatMap(([k, x]) => objects(x, [...path, k]))];
  return [];
}
const at = (root: any, path: (string | number)[]) => path.reduce((o, k) => o[k], root);

test('strict: an unknown field anywhere in the file is an error', () => {
  const paths = objects(raw());
  assert.ok(paths.length > 60, `objects found: ${paths.length}`);
  for (const p of paths) {
    const data = raw();
    at(data, p).surprise = 1;
    assert.throws(() => parseAgentKinds(data), /unknown field/, `extra field at ${p.join('.') || '$'}`);
  }
});

test('strict: every field of the file is required (nothing has a default)', () => {
  let n = 0;
  for (const p of objects(raw())) {
    for (const key of Object.keys(at(raw(), p))) {
      const data = raw();
      delete at(data, p)[key];
      assert.throws(() => parseAgentKinds(data), /is missing/, `without ${[...p, key].join('.')}`);
      n++;
    }
  }
  assert.ok(n > 250, `fields checked: ${n}`);
});

test('strict: a value of the wrong type or outside its list is an error', () => {
  const bad = (edit: (k: any, all: any) => void, re: RegExp) => {
    const data = raw();
    edit(data.kinds[1], data);
    assert.throws(() => parseAgentKinds(data), re);
  };
  bad((k) => { k.name = 7; }, /name must be a string/);
  bad((k) => { k.statusline = 'yes'; }, /statusline must be true or false/);
  bad((k) => { k.hooks = 'gemini'; }, /hooks must be one of claude \| codex \| agy-plugin \| none/);
  bad((k) => { k.verified = 'tested'; }, /verified must be one of live \| docs-only/);
  bad((k) => { k.launch.adapter = 'shell'; }, /launch\.adapter must be one of/);
  bad((k) => { k.docs = 'https://example.com'; }, /docs must be a list/);
  bad((k) => { k.sessionStatus.timeoutSecs = '10'; }, /timeoutSecs must be a whole number/);
  bad((k) => { k.transcripts.parser = 'gemini'; }, /transcripts\.parser must be one of/);
  bad((_, all) => { all.version = 2; }, /version must be 1/);
  bad((_, all) => { all.kinds = {}; }, /kinds must be a list/);
});

// The same list of edits as `shared_edits_both_parsers_reject_and_accept_the_same_files` (agent_kinds/tests.rs): what ends
// up in a command line or a path is restricted to safe characters, and both languages draw the line in the same place.
test('shared edits: both parsers reject and accept the same files', () => {
  const edits = JSON.parse(fs.readFileSync(EDITS, 'utf8'));
  const apply = (e: { kind: number | null; path: (string | number)[]; value: unknown }) => {
    const data = raw();
    const path = [...(e.kind === null ? [] : ['kinds', e.kind]), ...e.path];
    const slot = at(data, path.slice(0, -1));
    const last = path[path.length - 1];
    assert.ok(last in slot, `the edit must replace an existing field: ${JSON.stringify(e)}`);
    slot[last] = e.value;
    return data;
  };
  assert.ok(edits.invalid.length >= 80, `invalid edits: ${edits.invalid.length}`);
  for (const e of edits.invalid) assert.throws(() => parseAgentKinds(apply(e)), /^Error: agentkinds\.json: /, `must be rejected: ${JSON.stringify(e)}`);
  for (const e of edits.valid) assert.doesNotThrow(() => parseAgentKinds(apply(e)), `must be accepted: ${JSON.stringify(e)}`);
  // A sample of the messages (the unsafe ones name the value).
  const msg = (kind: number, path: string[], value: unknown) => {
    try { parseAgentKinds(apply({ kind, path, value })); } catch (err) { return String((err as Error).message); }
    return '';
  };
  assert.equal(msg(1, ['launch', 'command'], 'codex; rm -rf x'), 'agentkinds.json: $.kinds[1].launch.command has an invalid value: "codex; rm -rf x"');
  assert.equal(msg(1, ['account', 'defaultDir'], '../.codex'), 'agentkinds.json: $.kinds[1].account.defaultDir has an invalid value: "../.codex"');
  assert.equal(msg(1, ['docs'], ['http://example.com']), 'agentkinds.json: $.kinds[1].docs[0] has an invalid value: "http://example.com"');
});

test('rules between fields', () => {
  const bad = (i: number, edit: (k: any, all: any) => void, re: RegExp) => {
    const data = raw();
    edit(data.kinds[i], data);
    assert.throws(() => parseAgentKinds(data), re);
  };
  bad(1, (k) => { k.launch.resumeArgs = ['resume']; }, /resumeArgs must contain \{id\} exactly once/);
  bad(1, (k) => { k.launch.resumeArgs = ['{id}', '{id}']; }, /exactly once/);
  bad(2, (k) => { k.launch.sessions = 'agy-log'; }, /sessions needs resumeArgs/);
  bad(1, (k) => { k.mcp.reader = null; }, /writable needs a reader/);
  bad(2, (k) => { k.capabilities.siMode = true; }, /hooks is none/); // opencode: Codex has hooks since codex-x
  bad(2, (k) => { k.verified = 'live'; }, /hooks is none/);
  bad(1, (k) => { k.id = 'claude'; }, /repeats the id or alias "claude"/);
  bad(1, (k) => { k.aliases = ['agy']; }, /repeats the id or alias "agy"/);
  bad(1, (k) => { k.account.dirPrefix = '.claude-'; }, /repeats another agent's prefix/);
  bad(0, (_, all) => { all.kinds.reverse(); }, /kinds\[0\]\.id must be claude/);
  const exp = AGENT_KINDS.findIndex((k) => k.status === 'experimental');
  assert.ok(exp >= 0, 'the file has an experimental agent');
  bad(exp, (k) => { k.docs = []; }, /docs must list the official pages/);
  bad(exp, (k) => { k.hooks = 'codex'; }, /hooks must be none for an experimental agent/);
  bad(exp, (k) => { k.detect.localAppData = ['x', 'x.exe']; }, /PATH only/);
  bad(exp, (k) => { k.launch.adapter = 'agy'; }, /must be plain/);
});

test('lookups: by id, and anything unknown is Claude', () => {
  assert.equal(agentKind('codex')?.name, 'Codex');
  assert.equal(agentKind('agy'), undefined); // aliases are for what people type in searches, not ids
  assert.equal(agentKind(undefined), undefined);
  assert.equal(agentKind('constructor'), undefined);
  for (const v of [undefined, null, 7, '', 'gemini', 'Claude', 'toString']) assert.equal(kindOf(v).id, 'claude');
  assert.equal(kindOf('opencode').id, 'opencode');
});

test('environment rules: {dir}, {dir}/sub, {parent} and plain text', () => {
  assert.equal(envValue('{dir}', 'C:\\Users\\u\\.codex-w'), 'C:\\Users\\u\\.codex-w');
  assert.equal(envValue('{dir}/data', 'C:\\Users\\u\\.opencode-w\\'), 'C:\\Users\\u\\.opencode-w\\data');
  assert.equal(envValue('{dir}/a/b', 'C:/Users/u/.x-w'), 'C:/Users/u/.x-w\\a\\b');
  assert.equal(envValue('{parent}', 'C:\\Users\\u\\.antigravity-w\\'), 'C:\\Users\\u');
  assert.equal(envValue('1', 'C:\\x'), '1');
  assert.deepEqual(expandEnv(kindOf('opencode').account.env, 'C:\\h\\.opencode-w'), { XDG_DATA_HOME: 'C:\\h\\.opencode-w\\data', XDG_STATE_HOME: 'C:\\h\\.opencode-w\\state' });
  assert.equal(defaultDirOf(kindOf('opencode'), 'C:\\Users\\u'), 'C:\\Users\\u\\.local\\share\\opencode');
  assert.equal(joinWin('C:\\a\\\\', 'b'), 'C:\\a\\b');
});

test('commands: plain launch, sign-in detection and resume arguments', () => {
  assert.equal(plainCommand(kindOf('codex')), '& codex');
  assert.equal(plainCommand(kindOf('codex'), { login: true, isolated: true }), '& codex login');
  assert.equal(plainCommand(kindOf('opencode'), { login: true, isolated: true }), '& opencode auth login --standalone');
  assert.equal(plainCommand(kindOf('opencode'), { extra: ['mcp', 'auth', "'s'"], isolated: true }), "& opencode mcp auth 's' --standalone");
  // No sign-in subcommand: "Sign in" is the agent itself.
  assert.equal(plainCommand(kindOf('qwen'), { login: true }), '& qwen');
  for (const c of ['& codex login', '&codex  login', '& opencode auth login --standalone', '& copilot login']) assert.ok(isLoginCommand(c), c);
  for (const c of ['& codex', '& codex loginx', '& opencode auth list', '& claude', 'codex login', '& agy', '& qwen']) assert.ok(!isLoginCommand(c), c);
  const id = '0a1b2c3d-1111-2222-3333-444455556666';
  assert.equal(resumeSuffix(kindOf('claude'), id), ` --resume ${id}`);
  assert.equal(resumeSuffix(kindOf('antigravity'), id), ` --conversation ${id}`);
  assert.equal(resumeSuffix(kindOf('codex'), id), ` resume ${id}`);
  assert.equal(resumeSuffix(kindOf('copilot'), id), ` --resume=${id}`);
  assert.equal(resumeSuffix(kindOf('opencode'), id), '');
  assert.equal(resumePattern(kindOf('opencode')), null);
  for (const k of AGENT_KINDS.filter((x) => x.launch.resumeArgs)) {
    const cmd = `& ${k.launch.command}${resumeSuffix(k, id)} --x`;
    assert.equal(cmd.replace(resumePattern(k)!, ''), `& ${k.launch.command} --x`, k.id);
    // Only whole arguments with a real id.
    assert.equal(`& x${resumeSuffix(k, id)}9`.replace(resumePattern(k)!, ''), `& x${resumeSuffix(k, id)}9`, k.id);
  }
});

test('an experimental agent is only offered when its program is on PATH or the user already has an account of it', () => {
  const none = {};
  const det = (ids: string[]) => Object.fromEntries(ids.map((id) => [id, { installed: true, exe: null, dir: null, dirs: [] }]));
  assert.deepEqual(shownKinds(null).map((k) => k.id), LEGACY);
  assert.deepEqual(shownKinds(undefined).map((k) => k.id), LEGACY);
  assert.deepEqual(shownKinds(none).map((k) => k.id), LEGACY);
  assert.deepEqual(shownKinds({ qwen: { installed: false, exe: null, dir: 'C:\\Users\\u\\.qwen', dirs: [] } }).map((k) => k.id), LEGACY, 'a folder alone is not enough');
  assert.deepEqual(shownKinds(det(['qwen'])).map((k) => k.id), [...LEGACY, 'qwen']);
  assert.deepEqual(shownKinds(det(['copilot', 'qwen'])).map((k) => k.id), [...LEGACY, 'copilot', 'qwen']);
  assert.deepEqual(shownKinds(none, [{ provider: 'copilot' }]).map((k) => k.id), [...LEGACY, 'copilot']);
  // The agents Orchestra always had stay, installed or not (as before).
  assert.ok(kindShown(kindOf('codex'), none));
  for (const k of AGENT_KINDS) if (!LEGACY.includes(k.id)) assert.equal(k.status, 'experimental', k.id);
});

test('experimental agents carry nothing that was not in their documentation', () => {
  for (const k of AGENT_KINDS.filter((x) => x.status === 'experimental')) {
    assert.ok(k.docs.length >= 2, k.id);
    assert.equal(k.verified, 'docs-only', k.id);
    assert.equal(k.hooks, 'none', k.id);
    assert.deepEqual(k.capabilities, { siMode: false, guardRules: false, receipts: false }, k.id);
    // The process name is not documented for either: no pane or machine detection by name.
    assert.deepEqual(k.process, { exact: [], prefix: [], machine: null }, k.id);
    assert.equal(k.launch.sessions, 'none', k.id);
    assert.equal(k.sessionStatus, null, k.id);
    assert.equal(k.mcp.reader, null, k.id);
    assert.equal(k.transcripts?.parser ?? null, null, k.id);
    // Found by the documented command name, with the extensions Windows runs from PATH.
    assert.deepEqual(k.detect, { exes: ['exe', 'cmd', 'bat'].map((e) => `${k.launch.command}.${e}`), localAppData: null }, k.id);
  }
});

// Both languages compute this from the same file and compare it with the same fixture (agent_kinds.rs has the twin test):
// if one side read a field differently, its test fails. Rewrite with AGENTKINDS_SNAPSHOT=write.
test('TypeScript and Rust derive the same from the descriptors', () => {
  const home = 'C:\\Users\\u';
  const now = {
    ids: KIND_IDS,
    stable: AGENT_KINDS.filter((k) => k.status === 'stable').map((k) => k.id),
    kinds: Object.fromEntries(AGENT_KINDS.map((k) => {
      const own = joinWin(home, `${k.account.dirPrefix}work`);
      const pairs = (rules: typeof k.account.env) => Object.entries(expandEnv(rules, own)).map(([n, v]) => `${n}=${v}`);
      return [k.id, {
        ownDir: own,
        defaultDir: defaultDirOf(k, home),
        env: pairs(k.account.env),
        processEnv: pairs(k.account.processEnv),
        launch: plainCommand(k, { isolated: true }).slice(2),
        login: k.launch.loginArgs ? plainCommand(k, { login: true, isolated: true }).slice(2) : null,
        resume: resumeSuffix(k, 'ID').trim() || null,
      }];
    })),
  };
  if (process.env.AGENTKINDS_SNAPSHOT === 'write') { fs.writeFileSync(AGREE, `${JSON.stringify(now, null, 2)}\n`); return; }
  assert.deepEqual(JSON.parse(JSON.stringify(now)), JSON.parse(fs.readFileSync(AGREE, 'utf8')));
});
