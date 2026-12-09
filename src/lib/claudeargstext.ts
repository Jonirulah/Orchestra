// The text of a `claude` arguments problem (claudeargs.ts), for the dialogs. Kept apart so claudeargs.ts stays free of i18n.
import { t } from './i18n.ts';
import type { ArgsIssue } from './claudeargs.ts';

export function argsIssueText(i: ArgsIssue): string {
  switch (i.kind) {
    case 'tooMany': return t('remote.session.issue.tooMany');
    case 'tooLong': return t('remote.session.issue.tooLong', { arg: i.arg.slice(0, 40) });
    case 'chars': return t('remote.session.issue.chars', { arg: i.arg });
    case 'reserved': return t('remote.session.issue.reserved', { arg: i.arg });
    case 'short': return t('remote.session.issue.short', { arg: i.arg });
    case 'bare': return t('remote.session.issue.bare', { arg: i.arg });
  }
}
