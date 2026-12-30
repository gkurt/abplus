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

export type Rect = [x: number, y: number, w: number, h: number];

export type Act = 'crop' | 'resize' | 'turn-left' | 'turn-right' | 'flip-x' | 'flip-y';

/** The app's own calls into the page. The bar of tools is the app's, and hears back with `bar/…` and `crop/…`. */
export interface Calls {
  /** By the name that drawz has for it. */
  tool(id: string): void;
  /** For what is selected, or else for the next mark. */
  color(hex: string): void;
  size(value: number): void;
  act(what: Act): void;
  resize(w: number, h: number): void;
  /** The shape of a crop, by its place in the list. */
  shape(at: number): void;
  endCrop(keep: boolean): void;
  look(colors: Record<string, string>, dark: boolean): void;
  zoom(how: 'in' | 'out' | 'fit' | 'actual'): void;
  undo(): void;
  redo(): void;
  /** The lines of text in the picture as it was opened, paragraph by paragraph: left, top, width and height in pixels. */
  lines(all: Rect[][]): void;
  save(id: number): void;
  key(key: string, code: string, shift: boolean, command: boolean): void;
}
