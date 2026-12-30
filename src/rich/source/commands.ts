// What the keys and the buttons of the app do.
import { chainCommands, createParagraphNear, exitCode, lift, liftEmptyBlock, newlineInCode, setBlockType, splitBlock, toggleMark, wrapIn } from 'prosemirror-commands';
import { undoInputRule } from 'prosemirror-inputrules';
import type { MarkType, Node, NodeType, ResolvedPos } from 'prosemirror-model';
import { liftListItem, sinkListItem, splitListItem, wrapInList } from 'prosemirror-schema-list';
import { type Command, type EditorState, Selection, TextSelection, type Transaction } from 'prosemirror-state';
import { addColumnAfter, addColumnBefore, addRowAfter, addRowBefore, deleteColumn, deleteRow, deleteTable, goToNextCell, isInTable, selectedRect } from 'prosemirror-tables';

import { M, N } from './schema';

export function around($pos: ResolvedPos, type: NodeType): { node: Node; pos: number; depth: number } | null {
  for (let depth = $pos.depth; depth > 0; depth--) if ($pos.node(depth).type === type) return { node: $pos.node(depth), pos: $pos.before(depth), depth };
  return null;
}

const isList = (type: NodeType) => type === N.bullets || type === N.numbers;

/** The innermost list around the selection. */
function listAt(state: EditorState): { node: Node; pos: number; depth: number } | null {
  const { $from, to } = state.selection;
  for (let depth = $from.depth; depth > 0; depth--) {
    const node = $from.node(depth);
    if (isList(node.type) && $from.end(depth) >= to) return { node, pos: $from.before(depth), depth };
  }
  return null;
}

export type ListKind = 'bullet' | 'number' | 'task';

export function listKind(state: EditorState): ListKind | '' {
  const list = listAt(state);
  if (!list) return '';
  if (list.node.type === N.numbers) return 'number';
  return around(state.selection.$from, N.item)?.node.attrs.checked === null ? 'bullet' : 'task';
}

/** The items of a list that the selection touches. */
function eachItem(state: EditorState, list: { node: Node; pos: number }, f: (item: Node, pos: number) => void): void {
  list.node.forEach((item, offset) => {
    const pos = list.pos + 1 + offset;
    if (pos < state.selection.to && pos + item.nodeSize > state.selection.from) f(item, pos);
  });
}

export function toggleList(kind: ListKind): Command {
  return (state, dispatch) => {
    const list = listAt(state);
    const type = kind === 'number' ? N.numbers : N.bullets;
    if (!list) {
      if (kind !== 'task') return wrapInList(type)(state, dispatch);
      let made: Transaction | undefined;
      if (!wrapInList(type)(state, (tr) => (made = tr)) || !made) return false;
      const next = state.apply(made);
      const inner = listAt(next);
      if (inner) eachItem(next, inner, (item, pos) => made?.setNodeMarkup(pos, null, { ...item.attrs, checked: false }));
      dispatch?.(made);
      return true;
    }
    if (listKind(state) === kind) return liftListItem(N.item)(state, dispatch);
    const tr = state.tr;
    if (list.node.type !== type) tr.setNodeMarkup(list.pos, type, { id: null, tight: list.node.attrs.tight });
    const all = list.node.type !== type;
    const set = (item: Node, pos: number) => tr.setNodeMarkup(pos, null, { ...item.attrs, checked: kind === 'task' ? (item.attrs.checked ?? false) : null });
    if (all) list.node.forEach((item, offset) => set(item, list.pos + 1 + offset));
    else eachItem(state, list, set);
    dispatch?.(tr);
    return true;
  };
}

export function toggleQuote(state: EditorState, dispatch?: (tr: Transaction) => void): boolean {
  const quote = around(state.selection.$from, N.quote);
  if (!quote) return wrapIn(N.quote)(state, dispatch);
  if (!dispatch) return true;
  const { $from, $to } = state.selection;
  const range = $from.blockRange($to, (node) => node.type === N.quote);
  return range ? lift(state, dispatch) || unwrap(state, dispatch, quote) : unwrap(state, dispatch, quote);
}

function unwrap(state: EditorState, dispatch: (tr: Transaction) => void, at: { node: Node; pos: number }): boolean {
  dispatch(state.tr.replaceWith(at.pos, at.pos + at.node.nodeSize, at.node.content));
  return true;
}

/** `text`, `h1` to `h6` or `code`. A second time makes it text again. */
export function setBlock(what: string): Command {
  return (state, dispatch) => {
    const now = blockOf(state);
    if (what === 'text' || now === what) return setBlockType(N.paragraph)(state, dispatch);
    if (what === 'code') return setBlockType(N.code)(state, dispatch);
    return setBlockType(N.heading, { level: Number(what[1]) })(state, dispatch);
  };
}

export function blockOf(state: EditorState): string {
  const found = new Set<string>();
  const name = (node: Node) => (node.type === N.heading ? `h${node.attrs.level}` : [N.paragraph, N.cell, N.header].includes(node.type) ? 'text' : node.type === N.code ? 'code' : node.type === N.source ? 'source' : '');
  state.doc.nodesBetween(state.selection.from, state.selection.to, (node) => {
    if (node.isTextblock) found.add(name(node));
  });
  return found.size === 1 ? [...found][0] : '';
}

export function hasMark(state: EditorState, type: MarkType): boolean {
  const { from, to, empty, $from } = state.selection;
  return empty ? !!type.isInSet(state.storedMarks ?? $from.marks()) : state.doc.rangeHasMark(from, to, type);
}

const insertRule: Command = (state, dispatch) => {
  dispatch?.(insertBlock(state, N.rule.create()));
  return true;
};

/** Puts a block after the one with the caret, or in its place when that is empty, and the caret after it. */
function insertBlock(state: EditorState, block: Node): Transaction {
  const { $from } = state.selection;
  // Nothing but a line of text fits in a table.
  const depth = around($from, N.table)?.depth ?? $from.depth;
  const empty = depth > 0 && $from.parent.type === N.paragraph && $from.parent.content.size === 0;
  const pos = depth === 0 ? $from.pos : empty ? $from.before(depth) : $from.after(depth);
  const tr = empty ? state.tr.replaceWith(pos, $from.after(depth), block) : state.tr.insert(pos, block);
  const after = pos + block.nodeSize;
  if (block.isAtom && !tr.doc.resolve(after).nodeAfter?.isTextblock) tr.insert(after, N.paragraph.create());
  return tr.setSelection(Selection.near(tr.doc.resolve(block.isAtom ? after : pos + 1), 1)).scrollIntoView();
}

export function makeTable(words: string[] = ['', '', ''], rows = 2): Node {
  const text = (t: string) => (t ? N.header.schema.text(t) : null);
  const head = N.row.create(null, words.map((w) => N.header.create(null, text(w))));
  const body = Array.from({ length: rows }, () => N.row.create(null, words.map(() => N.cell.create())));
  return N.table.create(null, [head, ...body]);
}

const insertTable: Command = (state, dispatch) => {
  if (isInTable(state)) return false;
  dispatch?.(insertBlock(state, makeTable()));
  return true;
};

function setSide(side: string): Command {
  return (state, dispatch) => {
    if (!isInTable(state)) return false;
    const rect = selectedRect(state);
    const tr = state.tr;
    for (let column = rect.left; column < rect.right; column++)
      for (let row = 0; row < rect.map.height; row++) {
        const pos = rect.map.map[row * rect.map.width + column];
        const cell = rect.table.nodeAt(pos);
        if (cell) tr.setNodeMarkup(rect.tableStart + pos, null, { ...cell.attrs, side: side === cell.attrs.side ? null : side });
      }
    dispatch?.(tr);
    return true;
  };
}

/** The caret goes to the cell below, or to the `first` of that row. The last row gets a new one under it. */
const nextRow = (first: boolean): Command => (state, dispatch) => {
  if (!isInTable(state)) return false;
  const rect = selectedRect(state);
  const column = first ? 0 : rect.left;
  if (!dispatch) return true;
  const go = (tr: Transaction, row: number) => {
    const start = rect.tableStart;
    const table = tr.doc.nodeAt(start - 1);
    if (!table) return dispatch(tr);
    let pos = start;
    for (let i = 0; i < row; i++) pos += table.child(i).nodeSize;
    pos += 1;
    for (let i = 0; i < column; i++) pos += table.child(row).child(i).nodeSize;
    dispatch(tr.setSelection(TextSelection.near(tr.doc.resolve(pos + 1 + table.child(row).child(column).content.size), -1)).scrollIntoView());
  };
  if (rect.bottom < rect.map.height) go(state.tr, rect.bottom);
  else addRowAfter(state, (tr) => go(tr, rect.bottom));
  return true;
};

const insertBreak: Command = (state, dispatch) => {
  if (state.selection.$from.parent.type.spec.code) return newlineInCode(state, dispatch);
  dispatch?.(state.tr.replaceSelectionWith(N.break.create(), true).scrollIntoView());
  return true;
};

const splitItem: Command = (state, dispatch) => {
  const item = around(state.selection.$from, N.item);
  return !!item && splitListItem(N.item, { checked: item.node.attrs.checked === null ? null : false })(state, dispatch);
};

/** At the start of an item or a heading, Backspace makes less of it. */
const plainer: Command = (state, dispatch) => {
  const { $from, empty } = state.selection;
  if (!empty || $from.parentOffset > 0 || !$from.parent.isTextblock) return false;
  if ($from.parent.type === N.heading) return setBlockType(N.paragraph)(state, dispatch);
  if ($from.parent.type === N.code && !$from.parent.content.size) return setBlockType(N.paragraph)(state, dispatch);
  if ($from.depth < 2 || $from.node(-1).type !== N.item || $from.index(-1) !== 0) return false;
  if ($from.node(-1).attrs.checked !== null) {
    dispatch?.(state.tr.setNodeMarkup($from.before(-1), null, { ...$from.node(-1).attrs, checked: null }));
    return true;
  }
  return liftListItem(N.item)(state, dispatch);
};

/** A document can end with code or a table, and then nothing is under it to go to. */
const leaveBelow: Command = (state, dispatch, view) => {
  const { $from, empty } = state.selection;
  const place = isInTable(state) ? around($from, N.table) : $from.parent.type.spec.code ? { pos: $from.before(), node: $from.parent } : null;
  if (!empty || !place || !view?.endOfTextblock('down')) return false;
  const after = place.pos + place.node.nodeSize;
  if (state.doc.resolve(after).nodeAfter || (isInTable(state) && selectedRect(state).bottom < selectedRect(state).map.height)) return false;
  const tr = state.tr.insert(after, N.paragraph.create());
  dispatch?.(tr.setSelection(TextSelection.create(tr.doc, after + 1)).scrollIntoView());
  return true;
};

const indentCode: Command = (state, dispatch) => {
  const { $from, $to } = state.selection;
  if (!$from.parent.type.spec.code || !$from.sameParent($to)) return false;
  const text = $from.parent.textContent;
  const step = /^\t/m.test(text) ? '\t' : ' '.repeat(Math.min(...[...text.matchAll(/^( +)\S/gm)].map((m) => m[1].length), 4));
  if (!state.selection.empty) {
    const tr = state.tr;
    const from = text.lastIndexOf('\n', $from.parentOffset - 1) + 1;
    const starts = [from, ...[...text.slice(from, $to.parentOffset).matchAll(/\n/g)].map((m) => from + m.index + 1)];
    for (const at of starts.reverse()) tr.insertText(step, $from.start() + at);
    dispatch?.(tr);
    return true;
  }
  dispatch?.(state.tr.insertText(step).scrollIntoView());
  return true;
};

const outdentCode: Command = (state, dispatch) => {
  const { $from, $to } = state.selection;
  if (!$from.parent.type.spec.code || !$from.sameParent($to)) return false;
  const text = $from.parent.textContent;
  const from = text.lastIndexOf('\n', $from.parentOffset - 1) + 1;
  const starts = [from, ...[...text.slice(from, $to.parentOffset).matchAll(/\n/g)].map((m) => from + m.index + 1)];
  const tr = state.tr;
  for (const at of starts.reverse()) {
    const extra = /^(\t| {1,4})/.exec(text.slice(at))?.[0].length ?? 0;
    if (extra) tr.delete($from.start() + at, $from.start() + at + extra);
  }
  dispatch?.(tr);
  return true;
};

const stay: Command = () => true;

/** The buttons of the app by their names. */
export const BUTTONS: Record<string, Command> = {
  strong: toggleMark(M.strong),
  em: toggleMark(M.em),
  strike: toggleMark(M.strike),
  literal: toggleMark(M.literal),
  bullet: toggleList('bullet'),
  number: toggleList('number'),
  task: toggleList('task'),
  quote: toggleQuote,
  code: setBlock('code'),
  rule: insertRule,
  table: insertTable,
  left: setSide('left'),
  middle: setSide('middle'),
  right: setSide('right'),
  'row-above': addRowBefore,
  'row-below': addRowAfter,
  'column-left': addColumnBefore,
  'column-right': addColumnAfter,
  'row-gone': deleteRow,
  'column-gone': deleteColumn,
  'table-gone': deleteTable,
  text: setBlock('text'),
  ...Object.fromEntries([1, 2, 3, 4, 5, 6].map((n) => [`h${n}`, setBlock(`h${n}`)])),
};

export const KEYS: Record<string, Command> = {
  'Mod-b': BUTTONS.strong,
  'Mod-i': BUTTONS.em,
  'Mod-Shift-x': BUTTONS.strike,
  'Mod-Shift-k': BUTTONS.literal,
  'Mod-Shift-7': BUTTONS.number,
  'Mod-Shift-8': BUTTONS.bullet,
  'Mod-Shift-9': BUTTONS.task,
  'Mod-Shift-.': BUTTONS.quote,
  'Mod-Alt-0': setBlock('text'),
  ...Object.fromEntries([1, 2, 3, 4, 5, 6].map((n) => [`Mod-Alt-${n}`, setBlock(`h${n}`)])),
  Enter: chainCommands(newlineInCode, nextRow(false), splitItem, createParagraphNear, liftEmptyBlock, splitBlock),
  'Shift-Enter': insertBreak,
  'Mod-Enter': exitCode,
  Backspace: chainCommands(undoInputRule, plainer),
  ArrowDown: leaveBelow,
  Tab: chainCommands(indentCode, goToNextCell(1), nextRow(true), sinkListItem(N.item), stay),
  'Shift-Tab': chainCommands(outdentCode, goToNextCell(-1), liftListItem(N.item), stay),
};
