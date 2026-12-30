// The picture being edited: the library keeps its marks and its steps in one history, and this sends them to the app.
import { createDrawing, type Drawing } from 'drawz/dom';
import { PictureEditor, type PictureStep } from 'drawz/web';
import { send } from './app.ts';
import { Writing } from './writing.ts';

const TILE = 512;

/** 52 bits of a hash, from 1. */
function hash(text: string): number {
  let [a, b] = [0xdeadbeef, 0x41c6ce57];
  for (let i = 0; i < text.length; i++) {
    const c = text.charCodeAt(i);
    a = Math.imul(a ^ c, 2654435761);
    b = Math.imul(b ^ c, 1597334677);
  }
  a = Math.imul(a ^ (a >>> 16), 2246822507) ^ Math.imul(b ^ (b >>> 13), 3266489909);
  b = Math.imul(b ^ (b >>> 16), 2246822507) ^ Math.imul(a ^ (a >>> 13), 3266489909);
  return (b & 0xfffff) * 2 ** 32 + (a >>> 0) + 1;
}

export class Picture {
  readonly writing = new Writing(() => this.editor);
  readonly drawing: Drawing = createDrawing({
    author: 'me',
    emitOps: () => {},
    selectionBar: true,
    readTextRun: (at) => this.writing.at(at),
  });
  readonly editor: PictureEditor;
  /** A number for each picture that a step left. Its region is an object of its own, which Undo brings back. */
  private readonly pictures = new WeakMap<object, number>();
  private count = 0;
  private readonly first: number;
  private steps: Promise<unknown> = Promise.resolve();

  constructor(original: HTMLCanvasElement) {
    const { controller } = this.drawing;
    this.editor = new PictureEditor(controller, original);
    this.writing.opened(original);
    // What the editor of PDFs starts with, too.
    controller.setTool('select');
    controller.setStyle({ font: 'sans', ...(isDark(original) ? { highlight: '#FFD40080' } : { highlight: '#FFD400', blend: 'multiply' }) });
    this.first = this.state();
  }

  apply(step: PictureStep): Promise<boolean> {
    const made = this.editor.apply(step);
    this.steps = made.catch(() => {});
    return made;
  }

  /** A number for the state it is in, 0 for the file as it was. */
  mark(): number {
    const now = this.state();
    return now === this.first ? 0 : now;
  }

  private state(): number {
    const { region } = this.editor;
    const picture = this.pictures.get(region) ?? this.count++;
    this.pictures.set(region, picture);
    const shapes = this.drawing.controller.scene.resolvedShapes().map((s) => [s.id, s.type, s.transform, s.geometry, s.style, s.z]);
    // The pixels of a placed picture have a hash beside them.
    return hash(JSON.stringify([picture, shapes], (key, value: unknown) => (key === 'src' ? undefined : value)));
  }

  /** Sends the app all that it needs to do the same to the file: each step, and the pixels that were drawn. */
  async save(id: number): Promise<void> {
    await this.steps;
    const mark = this.mark();
    for (const { ink, step } of this.editor.stages()) {
      const drawn = await ink();
      if (drawn) await sendInk(drawn, `save/${id}/ink`);
      if (step) await send(`save/${id}/${named(step)}`);
    }
    await send(`save/${id}/done/${mark}`);
  }
}

/** A highlighter that darkens what is under it, as in a PDF, could not be seen on a picture that is dark already. */
function isDark(picture: HTMLCanvasElement): boolean {
  const SIDE = 32;
  const small = document.createElement('canvas');
  small.width = small.height = SIDE;
  const ctx = small.getContext('2d', { willReadFrequently: true });
  if (!ctx) return false;
  ctx.fillStyle = 'white';
  ctx.fillRect(0, 0, SIDE, SIDE);
  ctx.drawImage(picture, 0, 0, SIDE, SIDE);
  const { data } = ctx.getImageData(0, 0, SIDE, SIDE);
  let light = 0;
  for (let i = 0; i < data.length; i += 4) light += 0.3 * data[i]! + 0.59 * data[i + 1]! + 0.11 * data[i + 2]!;
  return light / (SIDE * SIDE) < 100;
}

/** What the app calls a step. */
function named(step: PictureStep): string {
  switch (step.kind) {
    case 'crop':
      return `crop/${step.x}/${step.y}/${step.width}/${step.height}`;
    case 'rotate':
      return `turn/${step.by}`;
    case 'flip':
      return `flip/${step.axis}`;
    case 'resize':
      return `size/${step.width}/${step.height}`;
  }
}

/** Sends the parts of `ink` that have anything in them. */
async function sendInk(ink: HTMLCanvasElement, to: string): Promise<void> {
  const ctx = ink.getContext('2d');
  if (!ctx) throw new Error('What was drawn can’t be read');
  for (let y = 0; y < ink.height; y += TILE)
    for (let x = 0; x < ink.width; x += TILE) {
      const [w, h] = [Math.min(TILE, ink.width - x), Math.min(TILE, ink.height - y)];
      const { data } = ctx.getImageData(x, y, w, h);
      if (!new Uint32Array(data.buffer).some((p) => p)) continue;
      await send(`${to}/${x}/${y}/${w}/${h}`, data.buffer);
    }
}
