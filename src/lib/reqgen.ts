// Latest-request-wins for a view that asks the backend for something and can ask again before the answer comes (open
// another item, close it). Each request takes a ticket; only the newest ticket may write its result. Pure: tested with
// node --test (reqgen.test.ts).

export interface RequestGen {
  /** A new request: every earlier ticket stops being current. */
  next(): number;
  /** Is this ticket still the newest one (not replaced and not cancelled)? */
  isCurrent(ticket: number): boolean;
  /** Nothing in flight may write any more (the item was closed, or the list was replaced). */
  cancel(): void;
}

export function requestGen(): RequestGen {
  let n = 0;
  return {
    next: () => ++n,
    isCurrent: (ticket) => ticket === n,
    cancel: () => { n++; },
  };
}
