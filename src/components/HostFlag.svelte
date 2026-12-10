<script lang="ts">
  // Country flag (or a neutral network mark) of an SSH host, with country, network (ASN) and address in its tooltip.
  // `name` = what geoflag.ts says to look up for the host (null = nothing: ProxyJump, invalid…). Lookups: geo.svelte.ts.
  import Icon from './Icon.svelte';
  import { geo } from '../lib/geo.svelte.ts';
  import { flagView } from '../lib/geoflag.ts';
  import { flagUrl } from '../lib/flagassets.ts';
  import { getLocale, t } from '../lib/i18n.ts';

  let { name }: { name: string | null } = $props();

  const view = $derived(name ? flagView(geo.entries[name], getLocale()) : null);
  const code = $derived(view?.kind === 'flag' ? view.code : null);
  let src = $state<{ code: string; url: string } | null>(null);
  $effect(() => {
    const c = code;
    if (!c) return;
    let alive = true;
    void flagUrl(c).then((url) => { if (alive && url) src = { code: c, url }; });
    return () => { alive = false; };
  });
</script>

{#if view?.kind === 'flag' && src?.code === view.code}
  <img class="geo flag" src={src.url} alt={view.code} title={view.tip} draggable="false" />
{:else if view?.kind === 'net'}
  <span class="geo net" role="img" aria-label={t('sidebar.ssh.geo.netAria')} title={view.tip}><Icon name="lan" size={9} /></span>
{/if}

<style>
  /* Same footprint for both: 15×10 (3:2), vertically centred on the host name. */
  .geo { flex: none; width: 15px; height: 10px; margin-left: 6px; border-radius: 2px; }
  /* Hairline over the flag so white-heavy flags (Japan, Finland…) keep their edge on the light theme. */
  .flag { display: block; object-fit: cover; outline: 1px solid color-mix(in srgb, var(--text) 20%, transparent); outline-offset: -1px; }
  .net { display: inline-grid; place-items: center; color: var(--muted); box-shadow: inset 0 0 0 1px var(--border-strong); }
</style>
