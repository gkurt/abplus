// Finding, the colours of code, and tables that stay as Markdown can have them.
import type { Node } from 'prosemirror-model';
import { type EditorState, Plugin, PluginKey, TextSelection, type Transaction } from 'prosemirror-state';
import { Decoration, DecorationSet, type EditorView } from 'prosemirror-view';

import { send } from './app';
import { N } from './schema';

/** Goes through the blocks at the top that are not the same in both documents. */
function eachChanged(old: Node | null, now: Node, f: (node: Node, pos: number) => void): void {
  const before = new Set<Node>();
  old?.forEach((node) => before.add(node));
  now.forEach((node, pos) => {
    if (!before.has(node)) f(node, pos);
  });
}

interface Found {
  needle: string;
  /** The chosen match, or -1. */
  at: number;
  all: [number, number][];
}

export const found = new PluginKey<Found>('found');

function matches(doc: Node, needle: string): [number, number][] {
  const out: [number, number][] = [];
  const small = needle.toLowerCase();
  if (!small) return out;
  doc.descendants((node, pos) => {
    if (!node.isTextblock) return true;
    const text = node.textBetween(0, node.content.size, undefined, '\ufffc');
    const low = text.toLowerCase();
    // A few letters get longer in lower case, and then places would be wrong.
    const [where, what] = low.length === text.length ? [low, small] : [text, needle];
    for (let i = where.indexOf(what); i >= 0; i = where.indexOf(what, i + what.length)) out.push([pos + 1 + i, pos + 1 + i + what.length]);
    return false;
  });
  return out;
}

const finding = new Plugin<Found>({
  key: found,
  state: {
    init: () => ({ needle: '', at: -1, all: [] }),
    apply(tr, now) {
      const asked = tr.getMeta(found) as Partial<Found> | undefined;
      if (asked?.needle !== undefined) return { needle: asked.needle, at: -1, all: matches(tr.doc, asked.needle), ...asked };
      const next = tr.docChanged && now.needle ? { ...now, at: -1, all: matches(tr.doc, now.needle) } : now;
      return asked ? { ...next, ...asked } : next;
    },
  },
  props: {
    decorations(state) {
      const now = found.getState(state);
      if (!now?.all.length) return null;
      // Many marks make typing slow, so only those near the chosen one show.
      const from = Math.max(0, now.at - 500);
      return DecorationSet.create(
        state.doc,
        now.all.slice(from, from + 1000).map(([a, b], i) => Decoration.inline(a, b, { class: from + i === now.at ? 'found now' : 'found' })),
      );
    },
  },
});

/** Chooses the match after the selection, or before it. `step` 0 starts at the selection. */
export function find(view: EditorView, needle: string, step: -1 | 0 | 1): void {
  const now = found.getState(view.state);
  if (!now) return;
  const all = needle === now.needle ? now.all : matches(view.state.doc, needle);
  const { from, to } = view.state.selection;
  let at = -1;
  if (all.length) {
    if (step < 0) at = all.findLastIndex((m) => m[1] <= from && !(m[0] === from && m[1] === to));
    else at = all.findIndex((m) => (step ? m[0] >= to : m[0] >= from));
    if (at < 0) at = step < 0 ? all.length - 1 : 0;
  }
  const tr = view.state.tr.setMeta(found, { needle, at, all });
  if (at >= 0) tr.setSelection(TextSelection.create(tr.doc, all[at][0], all[at][1]));
  view.dispatch(tr);
  if (at < 0) return;
  // The field in the app has the keyboard, and ProseMirror scrolls only for its own.
  const rect = view.coordsAtPos(all[at][0]);
  if (rect.top < 40 || rect.bottom > window.innerHeight - 40) window.scrollBy(0, rect.top - window.innerHeight / 2);
}

/** Ranges of a text with the number of their colour. */
type Colours = [number, number, number][];
const waiting: { info: string; text: string }[] = [];
const coloured = new PluginKey<DecorationSet>('coloured');

export function coloursArrived(view: EditorView, n: number, colours: Colours): void {
  const asked = waiting[n];
  if (!asked) return;
  const tr = view.state.tr;
  const done: { from: number; to: number; all: Decoration[] }[] = [];
  view.state.doc.descendants((node, pos) => {
    if (node.type !== N.code) return !node.isTextblock;
    if (node.attrs.info === asked.info && node.textContent === asked.text)
      done.push({ from: pos + 1, to: pos + 1 + node.content.size, all: colours.map(([a, b, k]) => Decoration.inline(pos + 1 + a, pos + 1 + b, { class: `s${k}` })) });
    return false;
  });
  delete waiting[n];
  if (done.length) view.dispatch(tr.setMeta(coloured, done).setMeta('addToHistory', false));
}

const colouring = new Plugin<DecorationSet>({
  key: coloured,
  state: {
    init: () => DecorationSet.empty,
    apply(tr, now) {
      let next = now.map(tr.mapping, tr.doc);
      for (const { from, to, all } of (tr.getMeta(coloured) ?? []) as { from: number; to: number; all: Decoration[] }[]) next = next.remove(next.find(from, to)).add(tr.doc, all);
      return next;
    },
  },
  props: { decorations: (state) => coloured.getState(state) },
  view(view) {
    let timer = 0;
    let last: Node | null = null;
    const ask = () => {
      const doc = view.state.doc;
      eachChanged(last, doc, (top) => {
        const one = (node: Node) => {
          if (node.type !== N.code || node.content.size > 100_000 || !node.attrs.info || !node.content.size) return !node.isTextblock;
          waiting.push({ info: node.attrs.info, text: node.textContent });
          send(`colours/${waiting.length - 1}`, `${node.attrs.info}\n${node.textContent}`);
          return false;
        };
        if (one(top)) top.descendants(one);
      });
      last = doc;
    };
    ask();
    return {
      update(now, before) {
        if (now.state.doc === before.doc) return;
        clearTimeout(timer);
        timer = window.setTimeout(ask, 150);
      },
      destroy: () => clearTimeout(timer),
    };
  },
});

/** The first row of a table is its header, and a column has one side. */
function settled(state: EditorState, old: EditorState): Transaction | null {
  const tr = state.tr;
  eachChanged(old.doc, state.doc, (top, at) => {
    const one = (table: Node, pos: number) => {
      if (table.type !== N.table) return !table.isTextblock;
      const sides: (string | null)[] = [];
      table.child(0).forEach((cell) => sides.push(cell.attrs.side));
      table.forEach((row, rowPos, i) => {
        row.forEach((cell, cellPos, j) => {
          const type = i ? N.cell : N.header;
          const side = sides[j] ?? null;
          if (cell.type !== type || cell.attrs.side !== side) tr.setNodeMarkup(pos + 1 + rowPos + 1 + cellPos, type, { ...cell.attrs, side });
        });
      });
      return false;
    };
    if (one(top, at)) top.descendants((node, pos) => one(node, at + 1 + pos));
  });
  return tr.docChanged ? tr : null;
}

const settling = new Plugin({
  appendTransaction: (all, old, state) => (all.some((tr) => tr.docChanged) ? settled(state, old) : null),
});

export const plugins = [settling, finding, colouring];
