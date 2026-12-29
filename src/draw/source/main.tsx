import { Popover } from '@base-ui/react/popover';
import { defaultAction, type SelectionAction, setLook, type ToolId } from 'drawzee';
import type { Surface } from 'drawzee/dom';
import { DrawingCanvas } from 'drawzee/react';
import { ToolbarProvider } from 'drawzee/react/toolbar';
import { ACTION_LABELS, actionOf, type HistoryAction, selectionActionOf, shortcutOf } from 'drawzee/toolbar';
import { configureInk } from 'drawzee/web';
import { Crop, FlipHorizontal2, FlipVertical2, Lock, LockOpen, type LucideIcon, RotateCcw, RotateCw, Scaling } from 'lucide-react';
import { type ReactElement, type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { ColorKey } from '@/components/drawzee/drawzee-color-picker';
import { DrawzeeSelectionBar } from '@/components/drawzee/drawzee-selection-bar';
import { SizeKey } from '@/components/drawzee/drawzee-slider-button';
import { buttonClass, Hint, popupClass, ToolBar, type ToolLayout } from '@/components/drawzee/drawzee-toolbar';
import { cn } from '@/lib/utils';
import { type Calls, fail, send, type Setup } from './app.ts';
import { type Area, CropFrame, shaped } from './crop.tsx';
import { type Op, Picture, type Stage } from './picture.ts';
import { fit, limits, scaleOf, showUnder } from './view.ts';
import './style.css';

const MOST_SIDE = 16384;
const MOST_PIXELS = 64e6;

const TOOLS: ToolLayout = [
  [
    'select',
    'pen',
    'brush',
    'highlighter',
    'arrow',
    'line',
    'rect',
    'ellipse',
    'text',
    'callout',
    'counter',
    'stamp',
    'mosaic',
    'spotlight',
    'magnifier',
    'image',
    'eraser',
    'deleter',
  ],
];
/** The same for a narrow panel, with a stack behind a button. */
const STACKED: ToolLayout = [
  [
    'select',
    ['pen', 'brush', 'highlighter'],
    ['arrow', 'line'],
    ['rect', 'ellipse'],
    ['text', 'callout'],
    ['counter', 'stamp'],
    ['mosaic', 'spotlight', 'magnifier'],
    'image',
    ['eraser', 'deleter'],
  ],
];
const WIDE = 960;

/** Keys that the app's menus have, and tools that leave nothing in a picture. */
const NOT_HERE = ['tool.comment', 'tool.ruler', 'edit.bringForward', 'edit.sendBackward', 'edit.bringToFront', 'edit.sendToBack', 'edit.ungroup'];
const NO_KEYS = ['front', 'forward', 'backward', 'back', 'ungroup'];

type Act = 'crop' | 'resize' | 'turn-left' | 'turn-right' | 'flip-x' | 'flip-y';

/** Lucide names its flips after the line that is mirrored on. */
const ACTS: Record<Act, { label: string; shortcut: string; icon: LucideIcon; op?: Op; is: (e: KeyboardEvent) => boolean }> = {
  crop: { label: 'Crop', shortcut: 'X', icon: Crop, is: (e) => plain(e, 'KeyX') },
  'turn-left': { label: 'Rotate left', shortcut: '⌘L', icon: RotateCcw, op: { kind: 'turn', by: 270 }, is: (e) => command(e, 'KeyL') },
  'turn-right': { label: 'Rotate right', shortcut: '⌘R', icon: RotateCw, op: { kind: 'turn', by: 90 }, is: (e) => command(e, 'KeyR') },
  'flip-x': { label: 'Flip horizontally', shortcut: '⇧H', icon: FlipVertical2, op: { kind: 'flip', axis: 'x' }, is: (e) => plain(e, 'KeyH', true) },
  'flip-y': { label: 'Flip vertically', shortcut: '⇧V', icon: FlipHorizontal2, op: { kind: 'flip', axis: 'y' }, is: (e) => plain(e, 'KeyV', true) },
  resize: { label: 'Resize', shortcut: 'I', icon: Scaling, is: (e) => plain(e, 'KeyI') },
};

const plain = (e: KeyboardEvent, code: string, shift = false) => e.code === code && !e.metaKey && !e.ctrlKey && !e.altKey && e.shiftKey === shift;
const command = (e: KeyboardEvent, code: string) => e.code === code && e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey;

const SHAPES: readonly (readonly [string, number | null])[] = [
  ['Any', null],
  ['Same', 0],
  ['1:1', 1],
  ['4:3', 4 / 3],
  ['3:2', 3 / 2],
  ['16:9', 16 / 9],
];

interface Cropping {
  area: Area;
  /** 0 is the picture's own. */
  shape: number | null;
}

function Editor({ picture, setup }: { picture: Picture; setup: Setup }) {
  const [stage, setStage] = useState(picture.stage);
  const [surface, setSurface] = useState<Surface | null>(null);
  const [crop, setCrop] = useState<Cropping | null>(null);
  const [sizing, setSizing] = useState(false);
  const [wide, setWide] = useState(innerWidth >= WIDE);
  const under = useRef<HTMLCanvasElement | null>(null);
  const live = useRef<{ surface: Surface | null; crop: Cropping | null; stage: Stage }>({ surface, crop, stage });
  live.current = { surface, crop, stage };

  const tell = useMemo(() => {
    let last = '';
    let waiting = false;
    return () => {
      if (waiting) return;
      waiting = true;
      queueMicrotask(() => {
        waiting = false;
        const now = picture.stage;
        const { controller } = now.drawing;
        const on = live.current.surface;
        const zoom = on && live.current.stage === now ? Math.round(scaleOf(on, now) * 1000) : 0;
        const state = [picture.mark(), Number(controller.canUndo()), Number(controller.canRedo()), zoom, now.w, now.h].join('/');
        if (state !== last) void send(`state/${state}`);
        last = state;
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
      if (what === 'resize') return setSizing(true);
      on?.closeText();
      now.drawing.controller.deselect();
      if (on) fit(on, now, 32);
      setCrop((c) => (c ? null : { area: { x: 0, y: 0, w: now.w, h: now.h }, shape: null }));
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
      setSizing(false);
      setStage(picture.stage);
      tell();
    };
  }, [picture, tell]);

  useEffect(() => {
    tell();
    return stage.drawing.subscribe(tell);
  }, [stage, tell]);

  // The pixels under a surface, which comes and goes with its stage.
  useEffect(() => {
    const canvas = under.current;
    if (!surface || !canvas) return;
    fit(surface, stage);
    let fits = true;
    const stop = surface.camera?.subscribe(() => {
      fits = false;
      tell();
    });
    const resized = new ResizeObserver(() => {
      setWide(innerWidth >= WIDE);
      if (!fits) return;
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
  }, [picture, endCrop]);

  const options = useMemo(() => {
    const resolve = (e: KeyboardEvent): string | null => {
      const own = Object.entries(ACTS).find(([, a]) => a.is(e));
      if (own) return own[0];
      const zoom = e.metaKey && !e.shiftKey ? { Equal: 'in', Minus: 'out', Digit0: 'actual', Digit9: 'fit' }[e.code] : e.code === 'Digit0' ? 'fit' : '';
      if (zoom) return `zoom.${zoom}`;
      const action = defaultAction(e);
      if (action === 'tool.none') return 'tool.select';
      return action && NOT_HERE.includes(action) ? null : action;
    };
    const onAction = (action: string) => {
      if (action.startsWith('zoom.')) (window as unknown as { ab: Calls }).ab.zoom(action.slice(5) as 'in');
      else act(action as Act);
      return true;
    };
    const { min, max } = limits(stage);
    return { camera: { min, max }, keys: { resolve, onAction }, clip: () => clipOf(live.current) };
  }, [stage, act]);

  const geometry = (Object.keys(ACTS) as Act[]).map((what) =>
    what === 'resize' ? (
      <Resize key={what} stage={stage} open={sizing} onOpen={setSizing} onSize={(w, h) => run({ kind: 'size', w, h })} />
    ) : (
      <ActKey key={what} act={what} onPress={() => act(what)} />
    ),
  );
  const tools: ToolLayout = [...(wide ? TOOLS : STACKED), [<SizeKey key="size" />, <ColorKey key="color" />], geometry];

  return (
    <ToolbarProvider key={stage.id} drawing={stage.drawing} sampleColor={null} labels={{ shortcut: shortcutFor }}>
      <div className="flex h-dvh flex-col">
        <div className="border-border bg-background flex min-h-10 shrink-0 items-center justify-center border-b px-2 py-1">
          {crop ? (
            <CropBar stage={stage} crop={crop} onChange={setCrop} onEnd={endCrop} />
          ) : (
            <ToolBar tools={tools} className="flex-wrap justify-center rounded-none border-0 p-0 shadow-none" />
          )}
        </div>
        <div className="bg-stage relative min-h-0 flex-1 overflow-hidden">
          <canvas ref={under} className="absolute inset-0 size-full" />
          <DrawingCanvas key={stage.id} drawing={stage.drawing} onSurface={setSurface} interactive={!crop} {...options} />
          {surface && crop && (
            <CropFrame
              surface={surface}
              stage={stage}
              area={crop.area}
              ratio={crop.shape === 0 ? stage.w / stage.h : crop.shape}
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

function ActKey({ act, onPress }: { act: Act; onPress: () => void }) {
  const { label, shortcut, icon: Icon } = ACTS[act];
  return (
    <Hint label={label} shortcut={shortcut}>
      <button type="button" aria-label={label} className={buttonClass} onClick={onPress}>
        <Icon />
      </button>
    </Hint>
  );
}

const textButton = 'h-7 rounded-md px-2.5 text-xs font-medium outline-none focus-visible:ring-ring/50 focus-visible:ring-[3px] disabled:opacity-40';

function CropBar({ stage, crop, onChange, onEnd }: { stage: Stage; crop: Cropping; onChange: (c: Cropping) => void; onEnd: (keep: boolean) => void }) {
  return (
    <div role="toolbar" aria-label="Crop" className="flex min-h-8 flex-wrap items-center justify-center gap-1">
      {SHAPES.map(([label, shape]) => (
        <button
          key={label}
          type="button"
          aria-pressed={crop.shape === shape}
          className={cn(textButton, 'text-muted-foreground hover:bg-accent aria-pressed:bg-primary aria-pressed:text-primary-foreground')}
          onClick={() => {
            const ratio = shape === 0 ? stage.w / stage.h : shape;
            onChange({ shape, area: ratio ? shaped({ x: 0, y: 0, w: stage.w, h: stage.h }, ratio) : crop.area });
          }}
        >
          {label}
        </button>
      ))}
      <span className="text-muted-foreground w-28 text-center text-xs tabular-nums">
        {crop.area.w} × {crop.area.h}
      </span>
      <button type="button" className={cn(textButton, 'hover:bg-accent')} onClick={() => onEnd(false)}>
        Cancel
      </button>
      <button type="button" className={cn(textButton, 'bg-primary text-primary-foreground')} onClick={() => onEnd(true)}>
        Crop
      </button>
    </div>
  );
}

function Resize({ stage, open, onOpen, onSize }: { stage: Stage; open: boolean; onOpen: (open: boolean) => void; onSize: (w: number, h: number) => void }) {
  const { label, shortcut, icon: Icon } = ACTS.resize;
  return (
    <Popover.Root open={open} onOpenChange={onOpen}>
      <Hint label={label} shortcut={shortcut} suppressed={open}>
        <Popover.Trigger render={<button type="button" aria-label={label} className={cn(buttonClass, open && 'bg-accent')} /> as ReactElement}>
          <Icon />
        </Popover.Trigger>
      </Hint>
      <Popover.Portal>
        <Popover.Positioner side="bottom" sideOffset={8} className="z-50">
          <Popover.Popup aria-label="Resize" className={cn(popupClass, 'p-3')}>
            <SizeForm stage={stage} onSize={onSize} />
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  );
}

function SizeForm({ stage, onSize }: { stage: Stage; onSize: (w: number, h: number) => void }) {
  const [w, setW] = useState(String(stage.w));
  const [h, setH] = useState(String(stage.h));
  const [locked, setLocked] = useState(true);
  const [toW, toH] = [Number(w), Number(h)];
  const good = Number.isInteger(toW) && Number.isInteger(toH) && toW > 0 && toH > 0;
  const small = toW <= MOST_SIDE && toH <= MOST_SIDE && toW * toH <= MOST_PIXELS;
  const other = (v: string, by: number) => (Number(v) > 0 ? String(Math.max(1, Math.round(Number(v) * by))) : v);
  const LockIcon = locked ? Lock : LockOpen;
  return (
    <form
      className="flex w-56 flex-col gap-2 text-xs"
      onSubmit={(e) => {
        e.preventDefault();
        if (good && small && (toW !== stage.w || toH !== stage.h)) onSize(toW, toH);
      }}
    >
      <div className="flex items-end gap-1.5">
        <Field label="Width">
          <input
            autoFocus
            inputMode="numeric"
            className={fieldClass}
            value={w}
            onFocus={(e) => e.target.select()}
            onChange={(e) => {
              setW(e.target.value);
              if (locked) setH(other(e.target.value, stage.h / stage.w));
            }}
          />
        </Field>
        <button type="button" aria-label="Keep the shape" aria-pressed={locked} title="Keep the shape" className={cn(buttonClass, 'size-7')} onClick={() => setLocked(!locked)}>
          <LockIcon className="size-3.5" />
        </button>
        <Field label="Height">
          <input
            inputMode="numeric"
            className={fieldClass}
            value={h}
            onFocus={(e) => e.target.select()}
            onChange={(e) => {
              setH(e.target.value);
              if (locked) setW(other(e.target.value, stage.w / stage.h));
            }}
          />
        </Field>
      </div>
      <div className="flex gap-1">
        {[25, 50, 75, 200].map((p) => (
          <button
            key={p}
            type="button"
            className={cn(textButton, 'bg-muted hover:bg-accent flex-1 px-0')}
            onClick={() => {
              setW(String(Math.max(1, Math.round((stage.w * p) / 100))));
              setH(String(Math.max(1, Math.round((stage.h * p) / 100))));
            }}
          >
            {p}%
          </button>
        ))}
      </div>
      {good && !small && <p className="text-muted-foreground">The largest size is 64 megapixels, with sides of up to {MOST_SIDE} pixels.</p>}
      <button type="submit" disabled={!good || !small} className={cn(textButton, 'bg-primary text-primary-foreground')}>
        Resize
      </button>
    </form>
  );
}

const fieldClass = 'border-input bg-background focus-visible:ring-ring/50 h-7 w-full rounded-md border px-2 text-xs tabular-nums outline-none focus-visible:ring-[3px]';

function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <label className="flex min-w-0 flex-1 flex-col gap-1">
      <span className="text-muted-foreground">{label}</span>
      {children}
    </label>
  );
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
