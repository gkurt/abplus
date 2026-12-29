import type { Surface } from 'drawzee/dom';

/** Moves and zooms a surface as its own wheel does, for what lies over it. */
export function onWheel(surface: Surface, e: WheelEvent): void {
  e.preventDefault();
  const lines = e.deltaMode === 1 ? 16 : 1;
  if (!e.ctrlKey && !e.metaKey) return surface.camera?.panBy(-e.deltaX * lines, -e.deltaY * lines);
  const box = surface.element.getBoundingClientRect();
  const step = Math.max(-25, Math.min(25, e.deltaY * lines));
  surface.camera?.zoomBy(Math.exp(-step * 0.01), { x: e.clientX - box.left, y: e.clientY - box.top });
}
