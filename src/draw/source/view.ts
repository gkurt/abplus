// Shows the pixels under the drawing, moved and zoomed as the drawing is.
import type { Backdrop } from 'drawzee';
import type { Surface } from 'drawzee/dom';
import { canvasOf, pageBox, type Stage } from './picture.ts';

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

/** Where a stage's picture is, in points of its box. */
export function placeOf(surface: Surface, s: Stage): Place {
  const [zoom, , , , x, y] = surface.viewport;
  const box = pageBox(s);
  return { x: x + box.x * zoom, y: y + box.y * zoom, width: box.w * zoom, height: box.h * zoom };
}

export function scaleOf(surface: Surface, s: Stage): number {
  return surface.viewport[0] / s.unit;
}

export function limits(s: Stage) {
  return { min: LEAST * s.unit, max: MOST * s.unit };
}

/** The view that has all of the picture in it, and doesn't enlarge small ones. */
export function fit(surface: Surface, s: Stage, edge = EDGE): void {
  const { width, height } = surface.element.getBoundingClientRect();
  const box = pageBox(s);
  const zoom = Math.min(s.unit, Math.max(1, width - 2 * edge) / box.w, Math.max(1, height - 2 * edge) / box.h);
  surface.camera?.set({ zoom, x: width / 2 - (box.x + box.w / 2) * zoom, y: height / 2 - (box.y + box.h / 2) * zoom });
}

/** Draws a picture small without its details flickering: from a copy that is less than twice as large. */
class Copies {
  private readonly all: HTMLCanvasElement[];

  constructor(whole: HTMLCanvasElement) {
    this.all = [whole];
  }

  draw(ctx: CanvasRenderingContext2D, to: Place, pixels: number): void {
    let at = 0;
    while (this.all[0]!.width / 2 ** (at + 1) >= pixels && this.all[0]!.width >> (at + 1) > 16 && this.all[0]!.height >> (at + 1) > 16) at++;
    while (this.all.length <= at) {
      const from = this.all[this.all.length - 1]!;
      const [half, on] = canvasOf(Math.ceil(from.width / 2), Math.ceil(from.height / 2));
      on.drawImage(from, 0, 0, half.width, half.height);
      this.all.push(half);
    }
    ctx.drawImage(this.all[at]!, to.x, to.y, to.width, to.height);
  }
}

/** Paints `whole` on `canvas` under a surface, and hands it to blurs and magnifiers. The answer stops. */
export function showUnder(canvas: HTMLCanvasElement, surface: Surface, stage: Stage, whole: HTMLCanvasElement, clear: boolean): () => void {
  const copies = new Copies(whole);
  const ctx = canvas.getContext('2d')!;
  let last = '';
  const draw = (to: CanvasRenderingContext2D, dense: number) => {
    const place = placeOf(surface, stage);
    to.imageSmoothingEnabled = scaleOf(surface, stage) * dense < 3;
    copies.draw(to, place, place.width * dense);
  };
  const paint = () => {
    const { width, height } = surface.element;
    const box = surface.element.getBoundingClientRect();
    const now = [width, height, ...surface.viewport, document.documentElement.className].join();
    if (now === last) return;
    last = now;
    canvas.width = width;
    canvas.height = height;
    const dense = width / box.width;
    ctx.setTransform(dense, 0, 0, dense, 0, 0);
    if (clear) checks(ctx, placeOf(surface, stage), box);
    draw(ctx, dense);
  };
  const backdrop: Backdrop = {
    paint(to) {
      draw(to, to.getTransform().a);
      return true;
    },
    // The picture of a stage never changes.
    subscribe: () => () => {},
  };
  surface.setBackdrop(backdrop);
  paint();
  return surface.onPaint(paint);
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
