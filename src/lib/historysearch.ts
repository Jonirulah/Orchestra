// Helpers of the history search (HistorySearch.svelte). The backend marks matched words with « » in snippets.

export interface SnippetPart { text: string; hit: boolean }

/** «matched» marks → parts to render without HTML (the text is untrusted transcript data). */
export function snippetParts(s: string): SnippetPart[] {
  const out: SnippetPart[] = [];
  let rest = s;
  while (rest.length) {
    const a = rest.indexOf('«');
    if (a < 0) { out.push({ text: rest, hit: false }); break; }
    const b = rest.indexOf('»', a + 1);
    if (b < 0) { out.push({ text: rest, hit: false }); break; }
    if (a > 0) out.push({ text: rest.slice(0, a), hit: false });
    if (b > a + 1) out.push({ text: rest.slice(a + 1, b), hit: true });
    rest = rest.slice(b + 1);
  }
  // Adjacent plain parts are merged (a lone « or » stays as text).
  return out.reduce<SnippetPart[]>((acc, p) => {
    const last = acc[acc.length - 1];
    if (last && !last.hit && !p.hit) last.text += p.text; else acc.push({ ...p });
    return acc;
  }, []);
}
