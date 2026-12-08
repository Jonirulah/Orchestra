import { test } from 'node:test';
import assert from 'node:assert/strict';
import { approvalTitleKey, approvalAllowKey } from './mcpapproval.ts';
import en from './locales/en/mcpApproval.ts';
import es from './locales/es/mcpApproval.ts';

test('every approval kind has its own title and button, run_command keeps the original', () => {
  assert.equal(approvalTitleKey(undefined), 'mcp.approval.title');
  assert.equal(approvalAllowKey(undefined), 'mcp.approval.allow');
  const kinds = ['upload', 'download', 'job_start', 'job_stop'] as const;
  const titles = new Set(kinds.map((kind) => approvalTitleKey({ kind })));
  assert.equal(titles.size, 4);
  for (const kind of kinds) {
    for (const k of [approvalTitleKey({ kind }), approvalAllowKey({ kind })]) {
      assert.ok(k in en && k in es, `${kind}: ${k} missing in a dictionary`);
    }
  }
  assert.equal(approvalAllowKey({ kind: 'upload' }), approvalAllowKey({ kind: 'download' }));
});
