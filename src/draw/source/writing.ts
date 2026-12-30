// Where the text of the picture is, for the highlighter to follow. The app finds it in the file, once it is needed.
import type { Point, TextRun } from 'drawz';
import type { PictureEditor, PictureStep } from 'drawz/web';
import { type Rect, send } from './app.ts';

/** How far beside a line a press is still on it, in shares of its height. */
const NEAR = 0.25;

interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}

interface Size {
  width: number;
  height: number;
}

/** Where a step takes a point of a picture of `size`. */
function moved(step: PictureStep, { width, height }: Size, [x, y]: [number, number]): [number, number] {
  switch (step.kind) {
    case 'crop':
      return [x - step.x, y - step.y];
    case 'resize':
      return [(x * step.width) / width, (y * step.height) / height];
    case 'flip':
      return step.axis === 'x' ? [width - x, y] : [x, height - y];
    case 'rotate':
      if (step.by === 90) return [height - y, x];
      return step.by === 180 ? [width - x, height - y] : [y, width - x];
  }
}

/** Paragraphs after the steps. Each keeps its lines in the order that they are read, seen from the start of the page's axis. */
export function after(steps: readonly PictureStep[], first: Size, all: Rect[][]): { blocks: Rect[][]; upright: boolean } {
  let size = first;
  let blocks = all;
  // Where the start and the end of a line go.
  let way: [number, number] = [1, 0];
  for (const step of steps) {
    const from = size;
    const [o, w] = [moved(step, from, [0, 0]), moved(step, from, way)];
    way = [Math.sign(w[0] - o[0]), Math.sign(w[1] - o[1])];
    blocks = blocks.map((lines) =>
      lines.map(([x, y, wide, high]) => {
        const [a, b] = [moved(step, from, [x, y]), moved(step, from, [x + wide, y + high])];
        return [Math.min(a[0], b[0]), Math.min(a[1], b[1]), Math.abs(a[0] - b[0]), Math.abs(a[1] - b[1])];
      }),
    );
    const turned = step.kind === 'rotate' && step.by !== 180;
    if (step.kind === 'crop' || step.kind === 'resize') size = { width: step.width, height: step.height };
    else if (turned) size = { width: from.height, height: from.width };
    if (step.kind === 'crop') blocks = blocks.map((lines) => lines.flatMap((l) => inside(l, size))).filter((lines) => lines.length > 0);
  }
  // The library takes a line to run right or down. One that runs back is the same with its paragraph from the end.
  return { blocks: way[0] + way[1] < 0 ? blocks.map((lines) => lines.toReversed()) : blocks, upright: way[0] !== 0 };
}

/** The part of a line that a crop kept. */
function inside([x, y, w, h]: Rect, size: Size): Rect[] {
  const [left, top] = [Math.max(0, x), Math.max(0, y)];
  const [wide, high] = [Math.min(size.width, x + w) - left, Math.min(size.height, y + h) - top];
  return wide > 0 && high > 0 ? [[left, top, wide, high]] : [];
}

/** How far the library lets a band stand out beside a line, for a pen of this size. */
const standsOut = (size: number, high: number) => Math.min(Math.max(size * 4, 18) * 0.12, high * 0.2);

/** Lines with room for their bands between them. Two bands that overlap would be darker there. */
export function apart(lines: Box[], upright: boolean, size: number): Box[] {
  const [at, long] = upright ? (['y', 'h'] as const) : (['x', 'w'] as const);
  const out = lines.map((l) => ({ ...l })).sort((a, b) => a[at] - b[at]);
  for (let i = 1; i < out.length; i++) {
    const [a, b] = [out[i - 1]!, out[i]!];
    const [end, start] = [a[at] + a[long], b[at]];
    const room = [standsOut(size, a[long]), standsOut(size, b[long])] as const;
    if (start - end >= room[0] + room[1]) continue;
    const middle = (start + end) / 2;
    a[long] = Math.max(a[long] / 2, middle - room[0] - a[at]);
    const from = Math.min(start + b[long] / 2, middle + room[1]);
    b[long] -= from - start;
    b[at] = from;
  }
  // In the order that they came.
  return lines[0] && lines.at(-1)![at] < lines[0][at] ? out.toReversed() : out;
}

export class Writing {
  private readonly editor: () => PictureEditor;
  private first: Size | null = null;
  private all: Promise<Rect[][]> | null = null;
  private tell: (all: Rect[][]) => void = () => {};
  /** Option draws by hand on text, too. */
  private byHand = false;

  constructor(editor: () => PictureEditor) {
    this.editor = editor;
    for (const type of ['pointermove', 'pointerdown'] as const) {
      addEventListener(type, (e) => (this.byHand = e.altKey), true);
    }
  }

  found(all: Rect[][]): void {
    this.tell(all);
  }

  /** What the picture was when it was opened. */
  opened(size: Size): void {
    this.first = size;
  }

  /** Asks the app for the lines, once. */
  look(): Promise<Rect[][]> {
    this.all ??= new Promise((tell) => {
      this.tell = tell;
      void send('words');
    });
    return this.all;
  }

  /** The line at a point of the page, with its paragraph. */
  async at({ x, y }: Point): Promise<TextRun | null> {
    if (this.byHand || !this.first) return null;
    const all = await this.look();
    const { steps, region, unit } = this.editor();
    const { blocks, upright } = after(steps, this.first, all);
    const [px, py] = [(x - region.x) * unit, (y - region.y) * unit];
    const on = ([left, top, w, h]: Rect) => {
      const near = Math.min(w, h) * NEAR;
      return px >= left - near && px <= left + w + near && py >= top - near && py <= top + h + near;
    };
    const block = blocks.find((lines) => lines.some(on));
    if (!block) return null;
    const boxes = block.map(([left, top, w, h]) => ({ x: region.x + left / unit, y: region.y + top / unit, w: w / unit, h: h / unit }));
    const lines = apart(boxes, upright, this.editor().controller.getStyle().size);
    const lineIndex = block.findIndex(on);
    return { rect: lines[lineIndex]!, axis: upright ? 'x' : 'y', line: true, lines, lineIndex };
  }
}
