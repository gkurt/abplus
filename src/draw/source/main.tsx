import { colorChange, COLORS, defaultAction, hexDigits, isToolId, type SelectionAction, setLook, sizeChange, type ToolId } from 'drawz';
import type { Surface } from 'drawz/dom';
import { DrawingCanvas } from 'drawz/react';
import { ToolbarProvider } from 'drawz/react/toolbar';
import { ACTION_LABELS, actionOf, type HistoryAction, selectionActionOf, shortcutOf } from 'drawz/toolbar';
import { configureInk, type PictureEditor, type PictureStep } from 'drawz/web';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { flushSync } from 'react-dom';
import { createRoot } from 'react-dom/client';
import { DrawzSelectionBar } from '@/components/drawz/drawz-selection-bar';
import { type Act, type Calls, fail, send, type Setup } from './app.ts';
import { type Area, CropFrame, shaped } from './crop.tsx';
import { Picture } from './picture.ts';
import { fit, limits, placeOf, scaleOf, showUnder } from './view.ts';
import './style.css';

/** Keys that the app's menus have, and tools that leave nothing in a picture. */
const NOT_HERE = ['tool.comment', 'tool.ruler', 'edit.bringForward', 'edit.sendBackward', 'edit.bringToFront', 'edit.sendToBack', 'edit.ungroup'];
const NO_KEYS = ['front', 'forward', 'backward', 'back', 'ungroup'];

/** The tools that change the whole picture. The app has their buttons. */
const ACTS: Record<Act, { step?: PictureStep; is: (e: KeyboardEvent) => boolean }> = {
  crop: { is: (e) => plain(e, 'KeyX') },
  'turn-left': { step: { kind: 'rotate', by: 270 }, is: (e) => command(e, 'KeyL') },
  'turn-right': { step: { kind: 'rotate', by: 90 }, is: (e) => command(e, 'KeyR') },
  'flip-x': { step: { kind: 'flip', axis: 'x' }, is: (e) => plain(e, 'KeyH', true) },
  'flip-y': { step: { kind: 'flip', axis: 'y' }, is: (e) => plain(e, 'KeyV', true) },
  resize: { is: (e) => plain(e, 'KeyI') },
};

const plain = (e: KeyboardEvent, code: string, shift = false) => e.code === code && !e.metaKey && !e.ctrlKey && !e.altKey && e.shiftKey === shift;
const command = (e: KeyboardEvent, code: string) => e.code === code && e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey;

/** The shapes of a crop, in the order of the app's buttons. 0 is the picture's own. */
const SHAPES: readonly (number | null)[] = [null, 0, 1, 4 / 3, 3 / 2, 16 / 9];

interface Cropping {
  area: Area;
  /** Its place in `SHAPES`. */
  shape: number;
}

function Editor({ picture, setup }: { picture: Picture; setup: Setup }) {
  const { drawing, editor } = picture;
  const { controller } = drawing;
  // Each step gives the picture another place on the page.
  const [region, setRegion] = useState(editor.region);
  const [surface, setSurface] = useState<Surface | null>(null);
  const [crop, setCrop] = useState<Cropping | null>(null);
  const under = useRef<HTMLCanvasElement | null>(null);
  const live = useRef<{ surface: Surface | null; crop: Cropping | null }>({ surface, crop });
  live.current = { surface, crop };

  const tell = useMemo(() => {
    const last: Record<string, string> = {};
    let waiting = false;
    const say = (what: string, ...rest: (string | number)[]) => {
      const now = rest.join('/');
      if (now !== last[what]) void send(`${what}/${now}`);
      last[what] = now;
    };
    return () => {
      if (waiting) return;
      waiting = true;
      queueMicrotask(() => {
        waiting = false;
        const { surface: on, crop: c } = live.current;
        const { width, height } = editor.size;
        const zoom = on ? Math.round(scaleOf(on, editor) * 1000) : 0;
        say('state', picture.mark(), Number(controller.canUndo()), Number(controller.canRedo()), zoom, width, height);
        // It takes a second, so it begins before the first stroke.
        if (controller.getTool() === 'highlighter') void picture.writing.look();
        const brush = controller.brush();
        const { min, max } = brush.sizeRange;
        const color = hexDigits(brush.color) ?? '000000';
        const marker = Number(brush.colorRole === 'highlight');
        say('bar', controller.getTool(), color.padEnd(8, 'f').toLowerCase(), Math.round(brush.size * 10), brush.sizeShown, min, max, marker);
        if (c) say('crop', c.shape, c.area.w, c.area.h);
        else say('crop', 'off');
      });
    };
  }, [picture, controller, editor]);

  const run = useCallback(
    (step: PictureStep) => {
      live.current.surface?.closeText();
      picture.apply(step).catch(fail);
    },
    [picture],
  );

  const act = useCallback(
    (what: Act) => {
      const { surface: on } = live.current;
      const { step } = ACTS[what];
      if (step) return run(step);
      if (what === 'resize') return void send('resize');
      on?.closeText();
      controller.deselect();
      if (on) fit(on, editor, 32);
      setCrop((c) => (c ? null : { area: whole(editor), shape: 0 }));
    },
    [run, controller, editor],
  );

  const endCrop = useCallback(
    (keep: boolean) => {
      const { crop: c, surface: on } = live.current;
      const { width, height } = editor.size;
      setCrop(null);
      if (keep && c && (c.area.w !== width || c.area.h !== height)) run({ kind: 'crop', x: c.area.x, y: c.area.y, width: c.area.w, height: c.area.h });
      else if (on) fit(on, editor);
    },
    [run, editor],
  );

  // The picture lives outside React.
  useEffect(() => {
    let shown = editor.region;
    return editor.subscribe(() => {
      if (editor.region === shown) return;
      shown = editor.region;
      // Not in the middle of an Undo, but before anything is painted.
      queueMicrotask(() =>
        flushSync(() => {
          setCrop(null);
          setRegion(editor.region);
        }),
      );
      tell();
    });
  }, [editor, tell]);

  useEffect(() => {
    tell();
    return drawing.subscribe(tell);
  }, [drawing, tell]);

  useEffect(tell, [crop, tell]);

  // The picture under a surface.
  useEffect(() => {
    const canvas = under.current;
    if (!surface || !canvas) return;
    fit(surface, editor);
    let fits = true;
    const stop = surface.camera?.subscribe(() => {
      fits = false;
      tell();
    });
    const resized = new ResizeObserver(() => {
      if (!fits || !surface.element.clientWidth) return;
      fit(surface, editor);
      fits = true;
    });
    resized.observe(surface.element);
    tell();
    const end = showUnder(canvas, surface, editor, setup.clear);
    return () => {
      end();
      stop?.();
      resized.disconnect();
    };
  }, [editor, region, surface, setup, tell]);

  useEffect(() => {
    const keys = (e: KeyboardEvent) => {
      if (!live.current.crop || (e.target as HTMLElement).tagName === 'INPUT') return;
      if (e.key !== 'Escape' && e.key !== 'Enter') return;
      e.preventDefault();
      e.stopPropagation();
      endCrop(e.key === 'Enter');
    };
    addEventListener('keydown', keys, true);
    return () => removeEventListener('keydown', keys, true);
  }, [endCrop]);

  // With nothing to let go of, the library leaves Escape to the page, and the system would beep.
  useEffect(() => {
    const quiet = (e: KeyboardEvent) => {
      if (e.key === 'Escape') e.preventDefault();
    };
    addEventListener('keydown', quiet);
    return () => removeEventListener('keydown', quiet);
  }, []);

  useEffect(() => {
    const zoom: Calls['zoom'] = (how) => {
      const { surface: on } = live.current;
      if (!on?.camera) return;
      if (how === 'fit') fit(on, editor);
      else on.camera.zoomBy(how === 'in' ? 1.25 : how === 'out' ? 0.8 : 1 / scaleOf(on, editor));
    };
    const calls: Calls = {
      zoom,
      look(colors, dark) {
        const root = document.documentElement;
        root.classList.toggle('dark', dark);
        for (const [name, color] of Object.entries(colors)) root.style.setProperty(`--${name}`, color);
        setLook({ accent: colors.primary, hover: dark ? '#d6e4ff' : '#dbe7ff' });
      },
      tool(id) {
        if (!isToolId(id)) return;
        controller.setTool(id);
        tell();
      },
      color(hex) {
        controller.applyBrushChange(colorChange(controller.brush(), controller.getStyle(), hex));
        tell();
      },
      size(value) {
        controller.applyBrushChange(sizeChange(controller.brush(), controller.getStyle(), value));
        tell();
      },
      act,
      resize: (width, height) => run({ kind: 'resize', width, height }),
      shape(at) {
        const { crop: c } = live.current;
        const all = whole(editor);
        const shape = SHAPES[at];
        if (!c || shape === undefined) return;
        const ratio = shape === 0 ? all.w / all.h : shape;
        setCrop({ shape: at, area: ratio ? shaped(all, ratio) : c.area });
      },
      endCrop,
      undo: () => (live.current.crop ? endCrop(false) : controller.undo()),
      redo: () => controller.redo(),
      lines: (all) => picture.writing.found(all),
      save(id) {
        live.current.surface?.closeText();
        picture.save(id).catch((e: unknown) => send(`save/${id}/failed`, e instanceof Error ? e.message : String(e)));
      },
      key(key, code, shift, meta) {
        dispatchEvent(new KeyboardEvent('keydown', { key, code, shiftKey: shift, metaKey: meta, bubbles: true, cancelable: true }));
        dispatchEvent(new KeyboardEvent('keyup', { key, code }));
      },
    };
    Object.assign(window, { ab: calls });
    void send('ready');
  }, [picture, controller, editor, endCrop, act, run, tell]);

  const options = useMemo(() => {
    const resolve = (e: KeyboardEvent): string | null => {
      const own = Object.entries(ACTS).find(([, a]) => a.is(e));
      if (own) return own[0];
      const zoom = e.metaKey && !e.shiftKey ? { Equal: 'in', Minus: 'out', Digit0: 'actual', Digit9: 'fit' }[e.code] : e.code === 'Digit0' ? 'fit' : '';
      if (zoom) return `zoom.${zoom}`;
      const action = defaultAction(e);
      return action && NOT_HERE.includes(action) ? null : action;
    };
    const onAction = (action: string) => {
      const { ab } = window as unknown as { ab: Calls };
      if (action.startsWith('zoom.')) ab.zoom(action.slice(5) as 'in');
      else act(action as Act);
      return true;
    };
    const keys = { resolve, onAction, colorSlots: COLORS, colors: 'selection', escape: 'select' } as const;
    return { keys, clip: () => clipOf(live.current.surface, editor) };
  }, [editor, act]);

  return (
    <ToolbarProvider drawing={drawing} sampleColor={null} labels={{ shortcut: shortcutFor }}>
      <div className="flex h-dvh flex-col">
        <div className="bg-stage relative min-h-0 flex-1 overflow-hidden">
          <canvas ref={under} className="absolute inset-0 size-full" />
          {/* The camera of a surface keeps its limits, which are for a size. */}
          <DrawingCanvas key={editor.unit} drawing={drawing} onSurface={setSurface} interactive={!crop} camera={limits(editor)} {...options} />
          {surface && crop && (
            <CropFrame
              surface={surface}
              editor={editor}
              area={crop.area}
              ratio={SHAPES[crop.shape] === 0 ? editor.size.width / editor.size.height : (SHAPES[crop.shape] ?? null)}
              onChange={(area) => setCrop({ ...crop, area })}
            />
          )}
          {!crop && <DrawzSelectionBar surface={surface} inset={{ top: 48, bottom: 8 }} />}
        </div>
      </div>
    </ToolbarProvider>
  );
}

/** All of the picture, as a crop. */
function whole({ size }: PictureEditor): Area {
  return { x: 0, y: 0, w: size.width, h: size.height };
}

/** Nothing is drawn beside the picture, where it would not be saved. */
function clipOf(surface: Surface | null, editor: PictureEditor) {
  if (!surface) return [];
  const { x, y, width, height } = placeOf(surface, editor);
  return [{ x, y, w: width, h: height }];
}

function shortcutFor(item: ToolId | HistoryAction | SelectionAction): string {
  if (NO_KEYS.includes(item)) return '';
  const action = item in ACTION_LABELS ? selectionActionOf(item as SelectionAction) : actionOf(item as ToolId | HistoryAction);
  return action ? shortcutOf(action) : '';
}

async function start(): Promise<void> {
  const [setup, ink] = await Promise.all([
    fetch('/app/setup').then((r) => r.json() as Promise<Setup>),
    fetch('/ink.wasm').then((r) => r.arrayBuffer()),
  ]);
  configureInk({ wasm: ink });
  const image = new Image();
  image.src = '/app/picture';
  await image.decode();
  const whole = document.createElement('canvas');
  [whole.width, whole.height] = [setup.w, setup.h];
  const ctx = whole.getContext('2d');
  if (!ctx) throw new Error('There is not enough memory for this picture');
  ctx.drawImage(image, 0, 0, setup.w, setup.h);
  createRoot(document.getElementById('root')!).render(<Editor picture={new Picture(whole)} setup={setup} />);
}

start().catch(fail);
