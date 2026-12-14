// Context menu of an account with the app's real actions. Used by the sidebar and Settings → Accounts.
import { app } from './store.svelte.ts';
import { copyText, openAccountDir } from './backend.ts';
import { accountMenu } from './ctxitems.ts';
import type { AccountMenuCtx } from './ctxitems.ts';
import { providerOf } from './model.ts';
import { kindOf } from './agentkinds.ts';
import type { Account } from './model.ts';
import type { MenuItem } from './ctxmenu.ts';
import { t } from './i18n.ts';

async function copyPath(dir: string): Promise<void> {
  try { await copyText(dir); app.toast(t('ctx.account.pathCopied')); }
  catch { app.toast(t('ctx.account.copyFailed')); }
}

/**
 * Items of `a`'s menu. `rename` is set by the caller (each place renames its own way: inline in the sidebar,
 * in its text field in Settings). `over` changes other actions (in Settings, opening a terminal closes the dialog).
 */
export function accountMenuFor(a: Account, rename: () => void, over: Partial<AccountMenuCtx> = {}): MenuItem[] {
  const claude = kindOf(providerOf(a)).account.manager === 'claude'; // kinds: who manages the account (its descriptor)
  return accountMenu({
    account: a,
    signedIn: claude ? !!app.profileOf(a)?.loggedIn : app.providerStatus[a.id]?.status === 'signedIn',
    checking: !!app.statusChecking[a.id],
    openTerminal: () => app.open(claude ? { kind: 'claude', accountId: a.id } : { kind: 'account', accountId: a.id }),
    signIn: () => (claude ? app.open({ kind: 'claude', accountId: a.id }) : app.signIn(a.id)),
    check: () => void app.refreshProviderStatus({ id: a.id, force: true }),
    rename,
    setColor: (c) => { const x = app.accountById(a.id); if (x) { x.color = c; app.persist(); } },
    openFolder: () => void openAccountDir(a.dir).catch((e) => app.toast(t('ctx.account.openFailed', { error: String(e).replace(/^Error: /, '') }))),
    copyPath: () => void copyPath(a.dir),
    // The menu already asked for confirmation (double click): removing only forgets the account, it never deletes its folder.
    remove: () => void app.removeAccount(a.id),
    ...(claude && app.hasLimitMark(a.id) ? { clearLimit: () => app.clearLimit(a.id) } : {}),
    ...over,
  });
}
