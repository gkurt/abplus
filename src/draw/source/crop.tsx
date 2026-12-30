import { onWheel } from './wheel.ts';
import type { Surface } from 'drawz/dom';
import type { PictureEditor } from 'drawz/web';
import { type PointerEvent, useEffect, useRef, useState } from 'react';
import { type Place, placeOf } from './view.ts';

/** In pixels of the picture. */
export interface Area {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** The sides that a handle moves: -1 is left or top, 1 right or bottom. */
type Handle = readonly [-1 | 0 | 1, -1 | 0 | 1];

const HANDLES: readonly Handle[] = [
  [-1, -1],
  [0, -1],
  [1, -1],
  [1, 0],
  [1, 1],
  [0, 1],
  [-1, 1],
  [-1, 0],
];

const clamp = (v: number, least: number, most: number) => Math.min(most, Math.max(least, v));

/** The largest area of a shape in the middle of `within`. */
export function shaped(within: Area, ratio: number): Area {
  const w = Math.max(1, Math.min(within.w, Math.round(within.h * ratio)));
  const h = Math.max(1, Math.min(within.h, Math.round(w / ratio)));
  return { x: within.x + Math.floor((within.w - w) / 2), y: within.y + Math.floor((within.h - h) / 2), w, h };
}

/** `from` after a handle was dragged to a pixel of a picture of `size`. */
export function dragged(from: Area, [hx, hy]: Handle, x: number, y: number, size: { w: number; h: number }, ratio: number | null): Area {
  let [left, top, right, bottom] = [from.x, from.y, from.x + from.w, from.y + from.h];
  if (hx < 0) left = clamp(Math.round(x), 0, right - 1);
  if (hx > 0) right = clamp(Math.round(x), left + 1, size.w);
  if (hy < 0) top = clamp(Math.round(y), 0, bottom - 1);
  if (hy > 0) bottom = clamp(Math.round(y), top + 1, size.h);
  if (!ratio) return { x: left, y: top, w: right - left, h: bottom - top };
  // The side across from the handle stays, and so does the middle when a side is dragged.
  const room = {
    w: hx < 0 ? right : hx > 0 ? size.w - left : 2 * Math.min(from.x + from.w / 2, size.w - from.x - from.w / 2),
    h: hy < 0 ? bottom : hy > 0 ? size.h - top : 2 * Math.min(from.y + from.h / 2, size.h - from.y - from.h / 2),
  };
  const wanted = hx === 0 ? (bottom - top) * ratio : hy === 0 ? right - left : Math.max(right - left, (bottom - top) * ratio);
  const w = clamp(Math.round(Math.min(wanted, room.h * ratio)), 1, Math.floor(room.w));
  const h = clamp(Math.round(w / ratio), 1, Math.floor(room.h));
  const place = (side: number, low: number, high: number, middle: number, length: number, most: number) =>
    clamp(side < 0 ? high - length : side > 0 ? low : Math.round(middle - length / 2), 0, most - length);
  return { x: place(hx, left, right, from.x + from.w / 2, w, size.w), y: place(hy, top, bottom, from.y + from.h / 2, h, size.h), w, h };
}

const cursors: Record<string, string> = { '-1,-1': 'nwse', '1,1': 'nwse', '1,-1': 'nesw', '-1,1': 'nesw', '0,-1': 'ns', '0,1': 'ns', '1,0': 'ew', '-1,0': 'ew' };

/** The frame of a crop over the picture. */
export function CropFrame({
  surface,
  editor,
  area,
  ratio,
  onChange,
}: {
  surface: Surface;
  editor: PictureEditor;
  area: Area;
  ratio: number | null;
  onChange: (area: Area) => void;
}) {
  const [place, setPlace] = useState<Place>(() => placeOf(surface, editor));
  const { size } = editor;
  const box = useRef<HTMLDivElement | null>(null);
  const held = useRef<{ handle: Handle | null; from: Area; x: number; y: number } | null>(null);
  // The camera is outside React.
  useEffect(() => surface.camera?.subscribe(() => setPlace(placeOf(surface, editor))), [surface, editor]);
  // React listens to the wheel without being able to stop it.
  useEffect(() => {
    const el = box.current;
    const wheel = (e: WheelEvent) => onWheel(surface, e);
    el?.addEventListener('wheel', wheel, { passive: false });
    return () => el?.removeEventListener('wheel', wheel);
  }, [surface]);
  const scale = place.width / size.width;
  const down = (handle: Handle | null) => (e: PointerEvent) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    e.currentTarget.setPointerCapture(e.pointerId);
    held.current = { handle, from: area, x: e.clientX, y: e.clientY };
  };
  const move = (e: PointerEvent) => {
    const h = held.current;
    if (!h) return;
    const [dx, dy] = [(e.clientX - h.x) / scale, (e.clientY - h.y) / scale];
    const { from, handle } = h;
    if (!handle) {
      onChange({ ...from, x: clamp(Math.round(from.x + dx), 0, size.width - from.w), y: clamp(Math.round(from.y + dy), 0, size.height - from.h) });
      return;
    }
    const x = (handle[0] < 0 ? from.x : from.x + from.w) + dx;
    const y = (handle[1] < 0 ? from.y : from.y + from.h) + dy;
    onChange(dragged(from, handle, x, y, { w: size.width, h: size.height }, ratio));
  };
  const up = () => (held.current = null);
  return (
    <div ref={box} className="absolute inset-0 z-10 overflow-hidden">
      <div
        data-crop
        className="absolute cursor-move touch-none shadow-[0_0_0_9999px_rgb(0_0_0/0.5)] outline outline-white"
        style={{ left: place.x + area.x * scale, top: place.y + area.y * scale, width: area.w * scale, height: area.h * scale }}
        onPointerDown={down(null)}
        onPointerMove={move}
        onPointerUp={up}
        onPointerCancel={up}
      >
        <div className="pointer-events-none absolute inset-0 grid grid-cols-3 grid-rows-3">
          {Array.from({ length: 9 }, (_, i) => (
            <div key={i} className="border-[0.5px] border-white/30" />
          ))}
        </div>
        {HANDLES.map((h) => (
          <div
            key={h.join()}
            className="absolute flex size-6 -translate-1/2 touch-none items-center justify-center"
            style={{ left: `${(h[0] + 1) * 50}%`, top: `${(h[1] + 1) * 50}%`, cursor: `${cursors[h.join()]}-resize` }}
            onPointerDown={down(h)}
            onPointerMove={move}
            onPointerUp={up}
            onPointerCancel={up}
          >
            <div className="size-2.5 rounded-full border border-black/40 bg-white shadow" />
          </div>
        ))}
      </div>
    </div>
  );
}
