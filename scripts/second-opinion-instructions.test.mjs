// The addon tells the agent when to consult on its own (MCP server instructions), so no CLAUDE.md / AGENTS.md rule is needed.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { server } from './second-opinion-client.mjs';

for (const background of [false, true]) {
  test(`initialize carries the usage instructions (background ${background ? 'on' : 'off'})`, async () => {
    const data = fs.mkdtempSync(path.join(os.tmpdir(), 'so-instr-'));
    if (background) fs.writeFileSync(path.join(data, 'models.json'), JSON.stringify({ background: true }));
    const s = server({ SECOND_OPINION_DATA_DIR: data });
    try {
      const r = await s.start();
      const text = r.result?.instructions;
      assert.equal(typeof text, 'string', `no instructions in ${JSON.stringify(r).slice(0, 300)}`);
      for (const k of ['own initiative', 'before calling something important done', 'follow_up', 'context: "blind"', 'folder'])
        assert.ok(text.includes(k), `instructions miss "${k}"`);
      assert.equal(!!r.result?.capabilities?.tasks, background, 'the background setting did not reach the server');
      assert.ok(text.length < 2000, `instructions too long: ${text.length} chars (read in every session)`);
    } finally {
      s.close();
      fs.rmSync(data, { recursive: true, force: true });
    }
  });
}
