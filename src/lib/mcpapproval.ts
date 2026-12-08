// Which title and button the MCP approval dialog shows for each kind of request (McpApproval.svelte).
import type { McpApprovalOp } from './backend.ts';
import type { Key } from './i18n.ts';

/** Dictionary key of the dialog title: run_command keeps the original one. */
export function approvalTitleKey(op: McpApprovalOp | undefined): Key {
  switch (op?.kind) {
    case 'upload': return 'mcp.approval.titleUpload';
    case 'download': return 'mcp.approval.titleDownload';
    case 'job_start': return 'mcp.approval.titleJobStart';
    case 'job_stop': return 'mcp.approval.titleJobStop';
    default: return 'mcp.approval.title';
  }
}

/** Dictionary key of the approve button. */
export function approvalAllowKey(op: McpApprovalOp | undefined): Key {
  switch (op?.kind) {
    case 'upload':
    case 'download': return 'mcp.approval.allowTransfer';
    case 'job_start': return 'mcp.approval.allowJobStart';
    case 'job_stop': return 'mcp.approval.allowJobStop';
    default: return 'mcp.approval.allow';
  }
}
