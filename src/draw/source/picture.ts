// The picture being edited: what was drawn on it, and what was cut, turned and resized. Each step but drawing makes a new
// stage. Every stage has a drawing of its own, and their undo histories are linked, so that Undo walks through all of them.
import { type Backdrop, type ImageGeometry, ImageCache, loadTextFont, scaleTranslate, type Shape } from 'drawzee';
import { createDrawing, type Drawing } from 'drawzee/dom';
import { drawScene, loadInk } from 'drawzee/web';
import { send } from './app.ts';

/** The page of a drawing is this wide, in its own units. */
const PAGE = 1000;
/** Canvases kept for going back quickly, in pixels all together. */
const KEPT = 160e6;
const TILE = 512;

export type Turn = 90 | 180 | 270;
export type Op =
  | { kind: 'crop'; x: number; y: number; w: number; h: number }
  | { kind: 'turn'; by: Turn }
  | { kind: 'flip'; axis: 'x' | 'y' }
  | { kind: 'size'; w: number; h: number };

export interface Stage {
  readonly id: number;
  readonly prev: Stage | null;
  /** What made it from the stage before. */
  readonly op: Op | null;
  /** In pixels. */
  readonly w: number;
  readonly h: number;
  /** Pixels in a unit of the drawing's page, and where on that page the picture starts. */
  readonly unit: number;
  readonly x: number;
  readonly y: number;
  readonly drawing: Drawing;
  /** The pixels before anything was drawn in this stage. */
  base: HTMLCanvasElement | null;
}

export function canvasOf(w: number, h: number, read = false): [HTMLCanvasElement, CanvasRenderingContext2D] {
  const canvas = document.createElement('canvas');
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext('2d', { willReadFrequently: read });
  if (!ctx) throw new Error('There is not enough memory for this picture');
  ctx.imageSmoothingQuality = 'high';
  return [canvas, ctx];
}

/** What a stage's drawing covers of its page. */
export function pageBox(s: Stage) {
  return { x: s.x, y: s.y, w: s.w / s.unit, h: s.h / s.unit };
}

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

function sizeAfter(s: Stage, op: Op): [number, number] {
  if (op.kind === 'crop' || op.kind === 'size') return [op.w, op.h];
  return op.kind === 'turn' && op.by !== 180 ? [s.h, s.w] : [s.w, s.h];
}

export class Picture {
  stage: Stage;
  /** Heard after another stage is shown. */
  onStage = () => {};
  private readonly original: HTMLCanvasElement;
  private readonly first: number;
  private stages = 0;

  constructor(original: HTMLCanvasElement) {
    this.original = original;
    this.stage = this.make(null, null, original.width, original.height, original.width / PAGE, 0, 0);
    this.stage.base = original;
    // What the editor of PDFs starts with, too.
    this.stage.drawing.controller.setTool('select');
    this.stage.drawing.controller.setStyle({ highlight: '#FFD40080', font: 'sans' });
    this.first = this.state();
  }

  private make(prev: Stage | null, op: Op | null, w: number, h: number, unit: number, x: number, y: number): Stage {
    const drawing = createDrawing({ author: 'me', emitOps: () => {}, selectionBar: true });
    return { id: this.stages++, prev, op, w, h, unit, x, y, drawing, base: null };
  }

  private show(stage: Stage): void {
    stage.drawing.controller.setTool(this.stage.drawing.controller.getTool());
    stage.drawing.controller.setStyle(this.stage.drawing.controller.getStyle());
    this.stage = stage;
    this.onStage();
  }

  apply(op: Op): void {
    const from = this.stage;
    const past = from.drawing.controller;
    const crop = op.kind === 'crop';
    // A crop keeps the page, so what was drawn stays as it is. All else makes it part of the picture.
    const [w, h] = sizeAfter(from, op);
    const next = crop
      ? this.make(from, op, w, h, from.unit, from.x + op.x / from.unit, from.y + op.y / from.unit)
      : this.make(from, op, w, h, w / PAGE, 0, 0);
    const controller = next.drawing.controller;
    past.deselect();
    if (crop) controller.loadDocument(past.toDocument());
    controller.recordEdit({ undo: () => past.undo(), redo: () => {} });
    past.recordEdit({
      undo: () => this.show(from),
      redo: () => {
        this.show(next);
        controller.redo();
      },
    });
    this.show(next);
  }

  /** A number for the state it is in, 0 for the file as it was. */
  mark(): number {
    const now = this.state();
    return now === this.first ? 0 : now;
  }

  private state(): number {
    const shapes = this.stage.drawing.controller.scene.resolvedShapes().map((s) => [s.id, s.type, s.transform, s.geometry, s.style, s.z]);
    // The pixels of a placed picture have a hash beside them.
    return hash(JSON.stringify([this.stage.id, shapes], (key, value: unknown) => (key === 'src' ? undefined : value)));
  }

  /** The pixels of `stage` before its own drawing. */
  async base(stage: Stage): Promise<HTMLCanvasElement> {
    if (stage.base) return stage.base;
    const { prev, op } = stage;
    if (!prev || !op) return (stage.base = this.original);
    const under = await this.base(prev);
    const [out, ctx] = canvasOf(stage.w, stage.h);
    if (op.kind === 'crop') ctx.translate(-op.x, -op.y);
    if (op.kind === 'size') ctx.scale(op.w / prev.w, op.h / prev.h);
    if (op.kind === 'flip') ctx.transform(op.axis === 'x' ? -1 : 1, 0, 0, op.axis === 'y' ? -1 : 1, op.axis === 'x' ? stage.w : 0, op.axis === 'y' ? stage.h : 0);
    if (op.kind === 'turn') {
      ctx.translate(stage.w / 2, stage.h / 2);
      ctx.rotate((op.by * Math.PI) / 180);
      ctx.translate(-prev.w / 2, -prev.h / 2);
    }
    ctx.drawImage(under, 0, 0);
    const ink = op.kind === 'crop' ? null : await this.ink(prev);
    if (ink) ctx.drawImage(ink, 0, 0);
    stage.base = out;
    this.forget();
    return out;
  }

  /** Lets go of the pixels of old stages when there are too many. They can be made again. */
  private forget(): void {
    let kept = 0;
    for (let s: Stage | null = this.stage; s; s = s.prev) {
      if (!s.base || s.base === this.original) continue;
      kept += s.w * s.h;
      if (kept > KEPT && s !== this.stage) s.base = null;
    }
  }

  /** What was drawn in a stage, at the picture's own size, or nothing. */
  async ink(stage: Stage): Promise<HTMLCanvasElement | null> {
    const { controller } = stage.drawing;
    const shapes = controller.scene.resolvedShapes();
    if (!shapes.length) return null;
    const under = await this.base(stage);
    await loadInk();
    await loadTextFont().catch(() => {});
    const images = await decoded(shapes);
    const [out, ctx] = canvasOf(stage.w, stage.h, true);
    const backdrop: Backdrop = {
      paint(to) {
        to.drawImage(under, 0, 0);
        return true;
      },
    };
    const view = scaleTranslate(stage.unit, -stage.x * stage.unit, -stage.y * stage.unit);
    drawScene(ctx, view, shapes, images, backdrop, (shape) => controller.clipOf(shape), null, false);
    return out;
  }

  /** Sends the app all that it needs to do the same to the file: each step, and the pixels that were drawn. */
  async save(id: number): Promise<void> {
    const { stage } = this;
    const mark = this.mark();
    const chain: Stage[] = [];
    for (let s: Stage | null = stage; s; s = s.prev) chain.unshift(s);
    for (const [i, s] of chain.entries()) {
      const { op } = s;
      if (op?.kind === 'crop') await send(`save/${id}/crop/${op.x}/${op.y}/${op.w}/${op.h}`);
      if (op?.kind === 'turn') await send(`save/${id}/turn/${op.by}`);
      if (op?.kind === 'flip') await send(`save/${id}/flip/${op.axis}`);
      if (op?.kind === 'size') await send(`save/${id}/size/${op.w}/${op.h}`);
      // After a crop the next stage draws the same again.
      if (chain[i + 1]?.op?.kind === 'crop') continue;
      const ink = await this.ink(s);
      if (ink) await sendInk(ink, `save/${id}/ink`);
    }
    await send(`save/${id}/done/${mark}`);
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

/** The pictures placed on the picture, all decoded. */
async function decoded(shapes: Shape[]): Promise<ImageCache> {
  let wake = () => {};
  const images = new ImageCache(() => wake());
  for (const shape of shapes) {
    const src = shape.type === 'image' ? (shape.geometry as ImageGeometry).src : '';
    if (!src) continue;
    images.get(src);
    while (images.busy) await new Promise<void>((done) => (wake = done));
    const picture = images.get(src);
    if (!picture) throw new Error('A picture that was placed here can’t be read');
    images.hold(src, picture);
  }
  return images;
}
