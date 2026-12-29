// How the page talks to the app: every message is a request to an address of the app's own, some with bytes.

/** Requests wait for the one before, so the app hears them in order. */
let last: Promise<unknown> = Promise.resolve();

export function send(what: string, body: ArrayBuffer | string = ''): Promise<void> {
  const next = last.then(async () => {
    const answer = await fetch(`/app/${what}`, { method: 'POST', body });
    if (!answer.ok) throw new Error('AB+ did not take the picture');
  });
  last = next.catch(() => {});
  return next;
}

export function fail(why: unknown): void {
  void send('error', why instanceof Error ? why.message : String(why));
}

/** What the app tells the page before it loads. */
export interface Setup {
  w: number;
  h: number;
  /** The file has transparent pixels, or can have. */
  clear: boolean;
}

/** The app's own calls into the page. */
export interface Calls {
  look(colors: Record<string, string>, dark: boolean): void;
  zoom(how: 'in' | 'out' | 'fit' | 'actual'): void;
  undo(): void;
  redo(): void;
  save(id: number): void;
  key(key: string, code: string, shift: boolean, command: boolean): void;
}
