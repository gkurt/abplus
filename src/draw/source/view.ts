// Shows the pixels under the drawing, moved and zoomed as the drawing is.
import type { Backdrop, Viewport } from 'drawz';
import type { Surface } from 'drawz/dom';
import type { PictureEditor } from 'drawz/web';

const EDGE = 16;
/** Points on the screen for a pixel of the picture. */
const MOST = 32;
const LEAST = 0.02;

export interface Place {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Where the picture is, in points of the surface's box. */
export function placeOf(surface: Surface, { region }: PictureEditor): Place {
  const [zoom, , , , x, y] = surface.viewport;
  return { x: x + region.x * zoom, y: y + region.y * zoom, width: region.w * zoom, height: region.h * zoom };
}

export function scaleOf(surface: Surface, { unit }: PictureEditor): number {
  return surface.viewport[0] / unit;
}

export function limits({ unit }: PictureEditor) {
  return { min: LEAST * unit, max: MOST * unit };
}

/** The view that has all of the picture in it. Unlike the library's, it doesn't enlarge small ones. */
export function fit(surface: Surface, { region, unit }: PictureEditor, edge = EDGE): void {
  const { width, height } = surface.element.getBoundingClientRect();
  const zoom = Math.min(unit, Math.max(1, width - 2 * edge) / region.w, Math.max(1, height - 2 * edge) / region.h);
  surface.camera?.set({ zoom, x: width / 2 - (region.x + region.w / 2) * zoom, y: height / 2 - (region.y + region.h / 2) * zoom });
}

function canvasOf(w: number, h: number): [HTMLCanvasElement, CanvasRenderingContext2D] {
  const canvas = document.createElement('canvas');
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext('2d');
  if (!ctx) throw new Error('There is not enough memory for this picture');
  ctx.imageSmoothingQuality = 'high';
  return [canvas, ctx];
}

/** Draws the picture small without its details flickering: from a copy that is less than twice as large. */
class Copies {
  /** The picture at a half, a quarter and so on of its size. */
  private all: HTMLCanvasElement[] = [];
  private readonly editor: PictureEditor;

  constructor(editor: PictureEditor) {
    this.editor = editor;
  }

  forget(): void {
    this.all = [];
  }

  /** `false` while the picture isn't there yet. */
  draw(ctx: CanvasRenderingContext2D, view: Viewport, dense: number): boolean {
    const { region, size } = this.editor;
    const pixels = region.w * view[0] * dense;
    let at = 0;
    while (size.width / 2 ** (at + 1) >= pixels && size.width >> (at + 1) > 16 && size.height >> (at + 1) > 16) at++;
    if (at === 0) return this.editor.paint(ctx, view);
    while (this.all.length < at) {
      const from = this.all[this.all.length - 1];
      const [half, on] = canvasOf(Math.ceil((from?.width ?? size.width) / 2), Math.ceil((from?.height ?? size.height) / 2));
      const [a, d] = [half.width / region.w, half.height / region.h];
      if (from) on.drawImage(from, 0, 0, half.width, half.height);
      else if (!this.editor.paint(on, [a, 0, 0, d, -region.x * a, -region.y * d])) return false;
      this.all.push(half);
    }
    const [zoom, , , , x, y] = view;
    ctx.drawImage(this.all[at - 1]!, x + region.x * zoom, y + region.y * zoom, region.w * zoom, region.h * zoom);
    return true;
  }
}

/** Paints the picture on `canvas` under a surface, and hands it to blurs, magnifiers and highlighters. The answer stops. */
export function showUnder(canvas: HTMLCanvasElement, surface: Surface, editor: PictureEditor, clear: boolean): () => void {
  const copies = new Copies(editor);
  const { region } = editor;
  const ctx = canvas.getContext('2d')!;
  let last = '';
  const draw = (to: CanvasRenderingContext2D, dense: number) => {
    to.imageSmoothingEnabled = scaleOf(surface, editor) * dense < 3;
    return copies.draw(to, surface.viewport, dense);
  };
  const paint = () => {
    // Another picture has a view of its own, and is shown by another call.
    if (editor.region !== region) return;
    const { width, height } = surface.element;
    const box = surface.element.getBoundingClientRect();
    const now = [width, height, ...surface.viewport, document.documentElement.className].join();
    if (now === last) return;
    last = now;
    canvas.width = width;
    canvas.height = height;
    const dense = width / box.width;
    ctx.setTransform(dense, 0, 0, dense, 0, 0);
    if (clear) checks(ctx, placeOf(surface, editor), box);
    if (!draw(ctx, dense)) last = '';
  };
  const backdrop: Backdrop = {
    paint: (to) => draw(to, to.getTransform().a),
    subscribe: (onChange) => editor.subscribe(onChange),
  };
  const heard = editor.subscribe(() => {
    copies.forget();
    last = '';
    paint();
  });
  surface.setBackdrop(backdrop);
  paint();
  const painted = surface.onPaint(paint);
  return () => {
    heard();
    painted();
  };
}

/** What shows through the clear parts of a picture. */
function checks(ctx: CanvasRenderingContext2D, place: Place, box: DOMRect): void {
  const size = 8;
  const style = getComputedStyle(document.documentElement);
  const [left, top] = [Math.max(0, place.x), Math.max(0, place.y)];
  const [right, bottom] = [Math.min(box.width, place.x + place.width), Math.min(box.height, place.y + place.height)];
  if (right <= left || bottom <= top) return;
  ctx.save();
  ctx.beginPath();
  ctx.rect(left, top, right - left, bottom - top);
  ctx.clip();
  ctx.fillStyle = style.getPropertyValue('--check-a');
  ctx.fillRect(left, top, right - left, bottom - top);
  ctx.fillStyle = style.getPropertyValue('--check-b');
  for (let y = Math.floor(top / size); y * size < bottom; y++)
    for (let x = Math.floor(left / size) + ((Math.floor(left / size) + y) & 1); x * size < right; x += 2) ctx.fillRect(x * size, y * size, size, size);
  ctx.restore();
}
