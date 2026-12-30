import {
  alphaOf,
  colorChange,
  COLORS,
  defaultAction,
  fontSizeFor,
  isToolId,
  opaqueOf,
  type SelectionAction,
  setLook,
  sizeChange,
  type ToolId,
  withOpacity,
} from 'drawzee';
import type { Surface } from 'drawzee/dom';
import { DrawingCanvas } from 'drawzee/react';
import { ToolbarProvider } from 'drawzee/react/toolbar';
import { ACTION_LABELS, actionOf, type HistoryAction, selectionActionOf, shortcutOf } from 'drawzee/toolbar';
import { configureInk } from 'drawzee/web';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { DrawzeeSelectionBar } from '@/components/drawzee/drawzee-selection-bar';
import { type Act, type Calls, fail, send, type Setup } from './app.ts';
import { type Area, CropFrame, shaped } from './crop.tsx';
import { type Op, Picture, type Stage } from './picture.ts';
import { fit, limits, scaleOf, showUnder } from './view.ts';
import './style.css';

/** Keys that the app's menus have, and tools that leave nothing in a picture. */
const NOT_HERE = ['tool.comment', 'tool.ruler', 'edit.bringForward', 'edit.sendBackward', 'edit.bringToFront', 'edit.sendToBack', 'edit.ungroup'];
const NO_KEYS = ['front', 'forward', 'backward', 'back', 'ungroup'];

/** The tools that change the whole picture. The app has their buttons. */
const ACTS: Record<Act, { op?: Op; is: (e: KeyboardEvent) => boolean }> = {
  crop: { is: (e) => plain(e, 'KeyX') },
  'turn-left': { op: { kind: 'turn', by: 270 }, is: (e) => command(e, 'KeyL') },
  'turn-right': { op: { kind: 'turn', by: 90 }, is: (e) => command(e, 'KeyR') },
  'flip-x': { op: { kind: 'flip', axis: 'x' }, is: (e) => plain(e, 'KeyH', true) },
  'flip-y': { op: { kind: 'flip', axis: 'y' }, is: (e) => plain(e, 'KeyV', true) },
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
  const [stage, setStage] = useState(picture.stage);
  const [surface, setSurface] = useState<Surface | null>(null);
  const [crop, setCrop] = useState<Cropping | null>(null);
  const under = useRef<HTMLCanvasElement | null>(null);
  const live = useRef<{ surface: Surface | null; crop: Cropping | null; stage: Stage }>({ surface, crop, stage });
  live.current = { surface, crop, stage };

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
        const now = picture.stage;
        const { controller } = now.drawing;
        const { surface: on, crop: c } = live.current;
        const zoom = on && live.current.stage === now ? Math.round(scaleOf(on, now) * 1000) : 0;
        say('state', picture.mark(), Number(controller.canUndo()), Number(controller.canRedo()), zoom, now.w, now.h);
        const brush = controller.brush();
        const held = controller.getSelectedIds().map((id) => controller.scene.get(id)?.type);
        // The library gives the size of letters only for the tool, not for text that is selected.
        const letters = held.length > 0 && held.every((type) => type === 'text') ? fontSizeFor('text', brush.size) : null;
        const color = /^#([0-9a-f]{6})$/i.exec(opaqueOf(brush.color))?.[1] ?? '000000';
        const { min, max } = brush.sizeRange;
        say('bar', controller.getTool(), color.toLowerCase(), Math.round(brush.size * 10), letters ?? brush.sizeShown, min, max);
        if (c) say('crop', c.shape, c.area.w, c.area.h);
        else say('crop', 'off');
      });
    };
  }, [picture]);

  const run = useCallback(
    (op: Op) => {
      live.current.surface?.closeText();
      picture.apply(op);
    },
    [picture],
  );

  const act = useCallback(
    (what: Act) => {
      const { surface: on, stage: now } = live.current;
      const { op } = ACTS[what];
      if (op) return run(op);
      if (what === 'resize') return void send('resize');
      on?.closeText();
      now.drawing.controller.deselect();
      if (on) fit(on, now, 32);
      setCrop((c) => (c ? null : { area: { x: 0, y: 0, w: now.w, h: now.h }, shape: 0 }));
    },
    [run],
  );

  const endCrop = useCallback(
    (keep: boolean) => {
      const { crop: c, stage: now, surface: on } = live.current;
      setCrop(null);
      if (keep && c && (c.area.w !== now.w || c.area.h !== now.h)) run({ kind: 'crop', ...c.area });
      else if (on) fit(on, now);
    },
    [run],
  );

  // The picture lives outside React.
  useEffect(() => {
    picture.onStage = () => {
      setCrop(null);
      setStage(picture.stage);
      tell();
    };
  }, [picture, tell]);

  useEffect(() => {
    tell();
    return stage.drawing.subscribe(tell);
  }, [stage, tell]);

  useEffect(tell, [crop, tell]);

  // The pixels under a surface, which comes and goes with its stage.
  useEffect(() => {
    const canvas = under.current;
    if (!surface || !canvas) return;
    fit(surface, stage);
    let fits = true;
    // In a view that has no size yet, the camera moves by itself when it gets one.
    let sized = false;
    const stop = surface.camera?.subscribe(() => {
      fits = false;
      tell();
    });
    const resized = new ResizeObserver(() => {
      const { width, height } = surface.element.getBoundingClientRect();
      if (!width || !height || (!fits && sized)) return;
      sized = true;
      fit(surface, stage);
      fits = true;
    });
    resized.observe(surface.element);
    tell();
    let end = () => {};
    let gone = false;
    picture.base(stage).then((whole) => {
      if (!gone) end = showUnder(canvas, surface, stage, whole, setup.clear);
    }, fail);
    return () => {
      gone = true;
      end();
      stop?.();
      resized.disconnect();
    };
  }, [picture, surface, stage, setup, tell]);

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

  useEffect(() => {
    const zoom: Calls['zoom'] = (how) => {
      const { surface: on, stage: now } = live.current;
      if (!on?.camera) return;
      if (how === 'fit') fit(on, now);
      else on.camera.zoomBy(how === 'in' ? 1.25 : how === 'out' ? 0.8 : 1 / scaleOf(on, now));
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
        picture.stage.drawing.controller.setTool(id);
        tell();
      },
      color(hex) {
        const { controller } = picture.stage.drawing;
        const brush = controller.brush();
        controller.applyBrushChange(colorChange(brush, controller.getStyle(), withOpacity(hex, alphaOf(brush.color))));
        tell();
      },
      size(value) {
        const { controller } = picture.stage.drawing;
        controller.applyBrushChange(sizeChange(controller.brush(), controller.getStyle(), value));
        tell();
      },
      act,
      resize: (w, h) => run({ kind: 'size', w, h }),
      shape(at) {
        const { crop: c, stage: now } = live.current;
        const shape = SHAPES[at];
        if (!c || shape === undefined) return;
        const ratio = shape === 0 ? now.w / now.h : shape;
        setCrop({ shape: at, area: ratio ? shaped({ x: 0, y: 0, w: now.w, h: now.h }, ratio) : c.area });
      },
      endCrop,
      undo: () => (live.current.crop ? endCrop(false) : picture.stage.drawing.controller.undo()),
      redo: () => picture.stage.drawing.controller.redo(),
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
  }, [picture, endCrop, act, run, tell]);

  const options = useMemo(() => {
    const resolve = (e: KeyboardEvent): string | null => {
      const own = Object.entries(ACTS).find(([, a]) => a.is(e));
      if (own) return own[0];
      const zoom = e.metaKey && !e.shiftKey ? { Equal: 'in', Minus: 'out', Digit0: 'actual', Digit9: 'fit' }[e.code] : e.code === 'Digit0' ? 'fit' : '';
      if (zoom) return `zoom.${zoom}`;
      const action = defaultAction(e);
      if (action === 'tool.none') return 'leave';
      if (action?.startsWith('color.')) return `colour.${action.slice(6)}`;
      return action && NOT_HERE.includes(action) ? null : action;
    };
    const onAction = (action: string) => {
      const { ab } = window as unknown as { ab: Calls };
      const { controller } = stage.drawing;
      if (action.startsWith('zoom.')) ab.zoom(action.slice(5) as 'in');
      // The keys of the library give a colour only to the next mark, and never to the highlighter.
      else if (action.startsWith('colour.')) ab.color(COLORS[Number(action.slice(7)) - 1] ?? COLORS[0]);
      else if (action === 'leave') {
        controller.deselect();
        ab.tool('select');
      } else act(action as Act);
      return true;
    };
    const { min, max } = limits(stage);
    return { camera: { min, max }, keys: { resolve, onAction }, clip: () => clipOf(live.current) };
  }, [stage, act]);

  return (
    <ToolbarProvider key={stage.id} drawing={stage.drawing} sampleColor={null} labels={{ shortcut: shortcutFor }}>
      <div className="flex h-dvh flex-col">
        <div className="bg-stage relative min-h-0 flex-1 overflow-hidden">
          <canvas ref={under} className="absolute inset-0 size-full" />
          <DrawingCanvas key={stage.id} drawing={stage.drawing} onSurface={setSurface} interactive={!crop} {...options} />
          {surface && crop && (
            <CropFrame
              surface={surface}
              stage={stage}
              area={crop.area}
              ratio={SHAPES[crop.shape] === 0 ? stage.w / stage.h : (SHAPES[crop.shape] ?? null)}
              onChange={(area) => setCrop({ ...crop, area })}
            />
          )}
          {!crop && <DrawzeeSelectionBar surface={surface} inset={{ top: 48, bottom: 8 }} />}
        </div>
      </div>
    </ToolbarProvider>
  );
}

/** Nothing is drawn beside the picture, where it would not be saved. */
function clipOf({ surface, stage }: { surface: Surface | null; stage: Stage }) {
  if (!surface) return [];
  const [zoom, , , , x, y] = surface.viewport;
  return [{ x: x + stage.x * zoom, y: y + stage.y * zoom, w: (stage.w / stage.unit) * zoom, h: (stage.h / stage.unit) * zoom }];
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
