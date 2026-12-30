// How the page talks to the app: every message is a request to an address of the app's own, some with text.

/** Requests wait for the one before, so the app hears them in order. */
const queue: { what: string; body: string }[] = [];
let busy = false;

export function send(what: string, body = ''): void {
  // Someone who types fast can be ahead of the app, which needs only the newest of these.
  const kind = (w: string) => /^(state|top|doc)\b/.exec(w)?.[0];
  const old = kind(what) ? queue.findLastIndex((q) => kind(q.what) === kind(what)) : -1;
  const saves = queue.findLastIndex((q) => q.what.startsWith('save'));
  if (old > saves) queue.splice(old, 1);
  queue.push({ what, body });
  if (!busy) void empty();
}

async function arrives(what: string, body: string): Promise<boolean> {
  try {
    await fetch(`/app/${what}`, { method: 'POST', body, signal: AbortSignal.timeout(4000) });
    return true;
  } catch {
    return false;
  }
}

async function empty(): Promise<void> {
  busy = true;
  for (let next = queue.shift(); next; next = queue.shift()) {
    // An edit that doesn't arrive would be lost, and one that comes twice does no harm.
    for (let tries = 0; tries < 5; tries++) if (await arrives(next.what, next.body)) break;
  }
  busy = false;
}

export function fail(why: unknown): void {
  send('error', why instanceof Error ? why.message : String(why));
}

/** What the app tells the page before it loads. */
export interface Setup {
  /** The document as ProseMirror's JSON. */
  doc: unknown;
  /** The number of each block at the top, and its first line in the file. */
  lines: [number, number][];
  /** How many lines the file has. */
  count: number;
}

/** What the app shows of the page. */
export interface State {
  /** The state of the document, 0 for the file as it was. */
  mark: number;
  /** The page has the keyboard. */
  focused: boolean;
  undo: boolean;
  redo: boolean;
  /** `text`, `h1` to `h6`, `code`, `source`, or empty when the selection has several. */
  block: string;
  strong: boolean;
  em: boolean;
  strike: boolean;
  code: boolean;
  link: boolean;
  /** `bullet`, `number`, `task` or empty. */
  list: string;
  quote: boolean;
  table: boolean;
  /** Of the column that the caret is in. */
  side: string;
  words: number;
  /** How many matches there are, and which one is chosen, from 1. */
  found: number;
  at: number;
}
