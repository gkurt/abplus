import { baseKeymap } from 'prosemirror-commands';
import { dropCursor } from 'prosemirror-dropcursor';
import { gapCursor } from 'prosemirror-gapcursor';
import { closeHistory, history, redo, redoDepth, undo, undoDepth } from 'prosemirror-history';
import { keymap } from 'prosemirror-keymap';
import { Fragment, Node, Slice } from 'prosemirror-model';
import { type Command, EditorState, NodeSelection, Selection, TextSelection, type Transaction } from 'prosemirror-state';
import { fixTables, isInTable, selectedRect, tableEditing } from 'prosemirror-tables';
import { EditorView } from 'prosemirror-view';

import { fail, type Setup, type State, send } from './app';
import { closeCard, showCard } from './card';
import { BUTTONS, around, blockOf, hasMark, KEYS, listKind } from './commands';
import { coloursArrived, find, found, plugins } from './plugins';
import { enter, rules } from './rules';
import { fits, M, N, plain, schema } from './schema';
import { editImage, editRaw, nodeViews, pictureArrived } from './views';

window.addEventListener('error', (event) => fail(event.message));

const setup: Setup = await (await fetch('/app/setup')).json();
const first = Node.fromJSON(schema, setup.doc);
/** The blocks at the top that are as they were in the file, by their place in it. */
const originals = new Map<Node, number>();
first.forEach((node, _, i) => originals.set(node, i));
const lines = new Map(setup.lines);

/** Documents that have a number: the one in the file, and those that were saved. */
const known: { mark: number; doc: Node }[] = [{ mark: 0, doc: first }];
let mark = 0;
let next = 1;

function count(doc: Node): number {
  let words = 0;
  doc.descendants((node) => {
    if (!node.isTextblock) return true;
    words += node.textBetween(0, node.content.size, ' ', ' ').split(/\s+/).filter((w) => /[\p{L}\p{N}]/u.test(w)).length;
    return false;
  });
  return words;
}

let words = count(first);
let counting = 0;
let said = '';

function tell(): void {
  const { state } = view;
  const now = found.getState(state);
  const link = !state.selection.empty || !!M.link.isInSet(state.selection.$from.marks());
  const what: State = {
    mark,
    focused: document.hasFocus(),
    undo: undoDepth(state) > 0,
    redo: redoDepth(state) > 0,
    block: blockOf(state),
    strong: hasMark(state, M.strong),
    em: hasMark(state, M.em),
    strike: hasMark(state, M.strike),
    code: hasMark(state, M.literal),
    link: link && hasMark(state, M.link),
    list: listKind(state),
    quote: !!around(state.selection.$from, N.quote),
    table: isInTable(state),
    side: isInTable(state) ? (selectedRect(state).table.nodeAt(selectedRect(state).map.map[selectedRect(state).left])?.attrs.side ?? '') : '',
    words,
    found: now?.all.length ?? 0,
    at: (now?.at ?? -1) + 1,
  };
  const text = JSON.stringify(what);
  if (text === said) return;
  said = text;
  send('state', text);
}

let sent = 0;
let sending = 0;

/** Hands the document over: numbers for the blocks that are as they were, and the others whole. */
function flush(): void {
  clearTimeout(sending);
  sending = 0;
  if (sent === mark) return;
  sent = mark;
  const all: unknown[] = [];
  view.state.doc.forEach((node) => all.push(originals.get(node) ?? node.toJSON()));
  send(`doc/${mark}`, JSON.stringify(all));
}

function dispatch(this: EditorView, tr: Transaction): void {
  const state = this.state.apply(tr);
  const changed = state.doc !== this.state.doc;
  this.updateState(state);
  if (changed) {
    mark = known.find((k) => k.doc.eq(state.doc))?.mark ?? next++;
    // A long document takes a moment to hand over.
    if (!sending) sending = window.setTimeout(flush, state.doc.childCount > 1500 ? 400 : 0);
    clearTimeout(counting);
    counting = window.setTimeout(() => {
      words = count(this.state.doc);
      tell();
    }, 400);
  }
  tell();
}

const isMac = /Mac/.test(navigator.platform);

const editSelected: Command = (state, _, view) => {
  if (!(state.selection instanceof NodeSelection) || !view) return false;
  if (state.selection.node.type === N.image) editImage(view, state.selection.from);
  else if (state.selection.node.type === N.raw) editRaw(view, state.selection.from);
  else return false;
  return true;
};

/** The whole link that the selection is in, or else the selection. */
function linkRange(state: EditorState): { from: number; to: number } {
  const { from, to, empty, $from, $to } = state.selection;
  const link = (empty && M.link.isInSet($from.marks())) || ($from.nodeAfter && M.link.isInSet($from.nodeAfter.marks));
  // What is chosen can also be more than one link.
  if (!link || !$from.sameParent($to) || (!empty && !link.isInSet($to.nodeBefore?.marks ?? []))) return { from, to };
  let [a, b] = [$from.index(), $to.indexAfter()];
  while (a > 0 && link.isInSet($from.parent.child(a - 1).marks)) a--;
  while (b < $from.parent.childCount && link.isInSet($from.parent.child(b).marks)) b++;
  let [start, end] = [$from.start(), $from.start()];
  for (let i = 0; i < b; i++) {
    if (i < a) start += $from.parent.child(i).nodeSize;
    end += $from.parent.child(i).nodeSize;
  }
  return { from: start, to: end };
}

function editLink(view: EditorView): void {
  const { from, to } = linkRange(view.state);
  const { $from } = view.state.selection;
  if ($from.parent.type.spec.code) return;
  let old: { href: string; title: string } | undefined;
  view.state.doc.nodesBetween(from, Math.max(to, from + 1), (node) => {
    old ??= M.link.isInSet(node.marks)?.attrs as typeof old;
  });
  const doc = view.state.doc;
  const apply = ({ text, href, title }: Record<string, string>) => {
    if (view.state.doc !== doc) return;
    const to_ = href.trim();
    const tr = view.state.tr;
    if (!to_) return view.dispatch(tr.removeMark(from, to, M.link));
    if (!fits(to_)) return;
    const mark = M.link.create({ href: to_, title: title ?? old?.title ?? '' });
    if (from === to) tr.insert(from, schema.text(text || to_, [mark]));
    else tr.removeMark(from, to, M.link).addMark(from, to, mark);
    view.dispatch(tr);
  };
  const fields = [{ name: 'href', label: 'Address', value: old?.href ?? '', hint: 'https:// or the path of a file' }];
  if (from === to) fields.push({ name: 'text', label: 'Text', value: '', hint: '' });
  else fields.push({ name: 'title', label: 'Title', value: old?.title ?? '', hint: '' });
  const actions = [{ label: 'Apply', run: apply }];
  if (old) {
    const { href } = old;
    actions.push({ label: 'Open', run: () => send('open', href) });
    actions.push({ label: 'Remove', run: () => view.dispatch(view.state.tr.removeMark(from, to, M.link)) });
  }
  const [a, b] = [view.coordsAtPos(from), view.coordsAtPos(to)];
  showCard(view, { left: a.left, bottom: b.bottom }, fields, actions);
}

const linkKey: Command = (_, __, view) => {
  if (view) editLink(view);
  return true;
};

let shift = false;
const pasted: { doc: Node; from: number }[] = [];

/** A cell has one line, so blocks become that. Other cells go where `prosemirror-tables` puts them. */
function pasteInCell(view: EditorView, slice: Slice): boolean {
  const line: Node[] = [];
  let cells = false;
  slice.content.descendants((node) => {
    cells ||= !!node.type.spec.tableRole;
    if (node.isTextblock && line.length) line.push(schema.text(' '));
    if (node.isInline) line.push(node.type === N.break ? schema.text(' ') : node);
    else if (node.isTextblock && node.type.spec.code) {
      line.push(schema.text(node.textContent.replace(/\s+/g, ' ') || ' '));
      return false;
    }
    return true;
  });
  if (cells) return false;
  view.dispatch(view.state.tr.replaceSelection(new Slice(Fragment.from(line), 0, 0)).scrollIntoView());
  return true;
}

/** Text that is Markdown is pasted as what it means. The app says whether it is. */
function paste(view: EditorView, event: ClipboardEvent, slice: Slice): boolean {
  if (isInTable(view.state)) return pasteInCell(view, slice);
  const data = event.clipboardData;
  if (!data || shift || view.state.selection.$from.parent.type.spec.code) return false;
  const text = data.getData('text/plain');
  if (!text || data.getData('text/html') || text.length > 1 << 20) return false;
  if (!/[#*_`~[|\n>-]/.test(text)) return false;
  pasted.push({ doc: view.state.doc, from: view.state.selection.from });
  send(`paste/${pasted.length - 1}`, text);
  return true;
}

const view: EditorView = new EditorView(document.getElementById('page'), {
  state: EditorState.create({
    doc: first,
    plugins: [
      rules,
      keymap({ Enter: enter }),
      keymap({ Enter: editSelected, 'Mod-k': linkKey }),
      keymap(KEYS),
      keymap({ 'Mod-z': undo, 'Shift-Mod-z': redo, ...(isMac ? {} : { 'Mod-y': redo }) }),
      keymap(baseKeymap),
      dropCursor({ color: 'var(--primary)', width: 2 }),
      gapCursor(),
      ...plugins,
      tableEditing({ allowTableNodeSelection: true }),
      history(),
    ],
  }),
  nodeViews,
  dispatchTransaction: dispatch,
  attributes: { role: 'textbox', 'aria-multiline': 'true', 'aria-label': 'Formatted text' },
  handleScrollToSelection: () => false,
  scrollMargin: 40,
  scrollThreshold: 30,
  clipboardTextSerializer: (slice) => plain(slice.content),
  handlePaste: paste,
  handleClick(view, pos, event) {
    if (!(isMac ? event.metaKey : event.ctrlKey)) return false;
    const link = M.link.isInSet(view.state.doc.resolve(pos).marks());
    if (link) send('open', link.attrs.href);
    return !!link;
  },
  handleDOMEvents: {
    keydown: (_, event) => {
      shift = event.shiftKey;
    },
    keyup: (_, event) => {
      shift = event.shiftKey;
    },
    blur: () => {
      shift = false;
      flush();
    },
  },
});

/** The first block that shows, as a line of the file, and how far down the page that is. */
function top(): { line: number; part: number } {
  const all = document.documentElement;
  const part = window.scrollY / Math.max(1, all.scrollHeight - window.innerHeight);
  const blocks = view.dom.children;
  let [low, high] = [0, blocks.length - 1];
  while (low < high) {
    const middle = (low + high) >> 1;
    if (blocks[middle].getBoundingClientRect().bottom > 0) high = middle;
    else low = middle + 1;
  }
  const doc = view.state.doc;
  const line = (i: number) => {
    for (let j = i; j < doc.childCount; j++) {
      const at = lines.get(doc.child(j).attrs.id);
      if (at !== undefined) return at;
    }
    return setup.count;
  };
  if (!blocks[low] || low >= doc.childCount) return { line: 0, part };
  const rect = blocks[low].getBoundingClientRect();
  const inside = rect.height ? Math.min(1, Math.max(0, -rect.top / rect.height)) : 0;
  return { line: line(low) + inside * (line(low + 1) - line(low)), part };
}

let scrolling = 0;
window.addEventListener(
  'scroll',
  () => {
    if (scrolling) return;
    scrolling = window.setTimeout(() => {
      scrolling = 0;
      send('top', JSON.stringify(top()));
    }, 100);
  },
  { passive: true },
);

/** A click under the last block goes to its end, or to a new text under code and tables. */
document.addEventListener('mousedown', (event) => {
  if (event.target !== document.documentElement && event.target !== document.body && (event.target as Element).id !== 'page') return;
  const last = view.dom.lastElementChild?.getBoundingClientRect();
  if (!last || event.clientY < last.bottom) return;
  event.preventDefault();
  const tr = view.state.tr;
  if (view.state.doc.lastChild?.type !== N.paragraph) tr.insert(tr.doc.content.size, N.paragraph.create());
  view.dispatch(tr.setSelection(Selection.atEnd(tr.doc)));
  view.focus();
});

window.addEventListener('focus', tell);
window.addEventListener('blur', tell);
document.addEventListener('contextmenu', () => void closeCard());

const inCard = () => document.activeElement?.closest('.card');

/** The app's own calls. */
const ab = {
  look(colours: Record<string, string>, dark: boolean): void {
    const root = document.documentElement;
    root.classList.toggle('dark', dark);
    for (const [name, value] of Object.entries(colours)) root.style.setProperty(`--${name}`, value);
  },
  undo: () => void (inCard() ? document.execCommand('undo') : undo(view.state, view.dispatch)),
  redo: () => void (inCard() ? document.execCommand('redo') : redo(view.state, view.dispatch)),
  run(name: string): void {
    closeCard();
    view.focus();
    if (name === 'link') return editLink(view);
    BUTTONS[name]?.(view.state, view.dispatch, view);
  },
  image(src: string): void {
    view.focus();
    const { selection } = view.state;
    if (selection instanceof NodeSelection && selection.node.type === N.image) return view.dispatch(view.state.tr.setNodeMarkup(selection.from, null, { ...selection.node.attrs, src }));
    const alt = decodeURI(src).split('/').pop()?.replace(/\.\w+$/, '') ?? '';
    view.dispatch(view.state.tr.replaceSelectionWith(N.image.create({ src, alt })).scrollIntoView());
  },
  /** Opens the card of the picture that is chosen. */
  card: () => void editSelected(view.state, undefined, view),
  find: (needle: string, step: -1 | 0 | 1) => find(view, needle, step),
  go(line: number, part: number): void {
    // Pictures and fonts can still move things.
    const there = () => {
      if (line < 0) return window.scrollTo(0, part * (document.documentElement.scrollHeight - window.innerHeight));
      let [at, start, end] = [0, 0, setup.count];
      setup.lines.forEach(([, l], i) => {
        if (l <= line) [at, start, end] = [i, l, setup.lines[i + 1]?.[1] ?? setup.count];
      });
      const rect = view.dom.children[at]?.getBoundingClientRect();
      if (rect && line > 0) window.scrollBy(0, rect.top + (rect.height * (line - start)) / Math.max(1, end - start));
    };
    there();
    void document.fonts.ready.then(there);
    // Typing starts where the page is.
    const pos = view.posAtCoords({ left: view.dom.getBoundingClientRect().left + 4, top: 40 });
    if (pos && window.scrollY > 0) view.dispatch(view.state.tr.setSelection(TextSelection.near(view.state.doc.resolve(pos.pos))));
  },
  save(id: number): void {
    flush();
    if (!known.some((k) => k.mark === mark)) known.splice(1, known.length > 20 ? 1 : 0, { mark, doc: view.state.doc });
    // Undoing goes back to this, not past it at once.
    view.dispatch(closeHistory(view.state.tr));
    send(`save/${id}/${mark}`);
  },
  picture: pictureArrived,
  coloured: (n: number, all: [number, number, number][]) => coloursArrived(view, n, all),
  pasted(n: number, doc: unknown, text: string): void {
    const asked = pasted[n];
    if (!asked || view.state.doc !== asked.doc || view.state.selection.from !== asked.from) return;
    if (!doc) {
      shift = true;
      view.pasteText(text);
      shift = false;
      return;
    }
    const all = Node.fromJSON(schema, doc);
    // One text goes into the line, and more come as blocks.
    const line = all.childCount === 1 && all.child(0).type === N.paragraph;
    view.dispatch(view.state.tr.replaceSelection(line ? new Slice(all.child(0).content, 0, 0) : new Slice(Fragment.from(all.content), 0, 0)).scrollIntoView());
  },
};
export type App = typeof ab;
Object.assign(window, { ab });

const fixed = fixTables(view.state);
if (fixed) view.dispatch(fixed.setMeta('addToHistory', false));
known[0].doc = view.state.doc;
view.state.doc.forEach((node, _, i) => originals.set(node, i));
// Front matter is seldom what is to be edited.
if (view.state.doc.firstChild?.type === N.source && view.state.doc.childCount > 1)
  view.dispatch(view.state.tr.setSelection(Selection.near(view.state.doc.resolve(view.state.doc.child(0).nodeSize), 1)));
mark = 0;
sent = 0;
clearTimeout(sending);
sending = 0;
// ProseMirror scrolls to the caret, which is not wanted while only looking.
view.focus();
window.scrollTo(0, 0);
tell();
send('ready');
