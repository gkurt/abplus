// Signs of Markdown that turn into what they mean while they are typed.
import { InputRule, inputRules, textblockTypeInputRule, wrappingInputRule } from 'prosemirror-inputrules';
import type { Attrs, MarkType } from 'prosemirror-model';
import { type Command, Selection, TextSelection } from 'prosemirror-state';

import { makeTable } from './commands';
import { fits, M, N, schema } from './schema';

/** Text between two signs, such as `**bold**`. The last sign is being typed. */
function marked(match: RegExp, type: MarkType, attrs?: (m: RegExpMatchArray) => Attrs | null): InputRule {
  return new InputRule(
    match,
    (state, m, start, end) => {
      const inner = m[2];
      const from = start + m[0].indexOf(m[1]) + m[1].length;
      if (state.doc.rangeHasMark(start, end, M.literal)) return null;
      const tr = state.tr;
      // What is typed is not in the document yet.
      tr.delete(from + inner.length, end);
      tr.delete(from - m[1].length, from);
      const at = from - m[1].length;
      tr.addMark(at, at + inner.length, type.create(attrs?.(m)));
      return tr.removeStoredMark(type);
    },
    { inCodeMark: false },
  );
}

const link = new InputRule(
  /(^|[^!])\[([^[\]]+)\]\((\S+?)\)$/,
  (state, m, start, end) => {
    if (!fits(m[3])) return null;
    const from = start + m[1].length;
    return state.tr.replaceWith(from, end, schema.text(m[2], [M.link.create({ href: m[3] })])).removeStoredMark(M.link);
  },
  { inCodeMark: false },
);

const image = new InputRule(
  /!\[([^[\]]*)\]\((\S+?)\)$/,
  (state, m, start, end) => (fits(m[2]) ? state.tr.replaceWith(start, end, N.image.create({ alt: m[1], src: m[2] })) : null),
  { inCodeMark: false },
);

const rule = new InputRule(/^(---|\*\*\*|___)$/, (state, _, start) => {
  const $at = state.doc.resolve(start);
  if ($at.parent.type !== N.paragraph || $at.parent.childCount > 1) return null;
  const tr = state.tr.replaceWith($at.before(), $at.after(), [N.rule.create(), N.paragraph.create()]);
  return tr.setSelection(Selection.near(tr.doc.resolve($at.before() + 2)));
});

/** `[ ] ` at the start of an item, or of a text, which becomes one. */
const task = new InputRule(/^\[([ xX]?)\]\s$/, (state, m, start, end) => {
  const $at = state.doc.resolve(start);
  const checked = /x/i.test(m[1]);
  const tr = state.tr.delete(start, end);
  if ($at.depth > 1 && $at.node(-1).type === N.item && $at.index(-1) === 0) return tr.setNodeMarkup($at.before(-1), null, { ...$at.node(-1).attrs, checked });
  const range = tr.doc.resolve(start).blockRange();
  if (!range || $at.parent.type !== N.paragraph) return null;
  return tr.wrap(range, [{ type: N.bullets }, { type: N.item, attrs: { checked } }]);
});

export const rules = inputRules({
  rules: [
    task,
    rule,
    textblockTypeInputRule(/^(#{1,6})\s$/, N.heading, (m) => ({ level: m[1].length })),
    textblockTypeInputRule(/^(?:```|~~~)([\w+#.-]*)\s$/, N.code, (m) => ({ info: m[1] })),
    wrappingInputRule(/^\s*>\s$/, N.quote),
    wrappingInputRule(/^\s*([-+*])\s$/, N.bullets),
    wrappingInputRule(
      /^(\d{1,9})[.)]\s$/,
      N.numbers,
      (m) => ({ start: Number(m[1]) }),
      (m, node) => node.childCount + node.attrs.start === Number(m[1]),
    ),
    image,
    link,
    marked(/(\*\*)([^*\s](?:[^*]*[^*\s])?)\*\*$/, M.strong),
    marked(/(?:^|[^\w_])(__)([^_\s](?:[^_]*[^_\s])?)__$/, M.strong),
    marked(/(?:^|[^*])(\*)([^*\s](?:[^*]*[^*\s])?)\*$/, M.em),
    marked(/(?:^|[^\w_])(_)([^_\s](?:[^_]*[^_\s])?)_$/, M.em),
    marked(/(~~)([^~\s](?:[^~]*[^~\s])?)~~$/, M.strike),
    marked(/(?:^|[^`])(`)([^`]+)`$/, M.literal),
  ],
});

/** Return after "```rust" makes code, and after `| a | b |` a table. */
export const enter: Command = (state, dispatch) => {
  const { $from, empty } = state.selection;
  if (!empty || $from.parent.type !== N.paragraph || $from.parentOffset !== $from.parent.content.size) return false;
  const text = $from.parent.textContent;
  const fence = /^(?:```|~~~)([\w+#.-]*)$/.exec(text);
  if (fence) {
    dispatch?.(state.tr.delete($from.start(), $from.end()).setBlockType($from.start(), $from.start(), N.code, { info: fence[1] }));
    return true;
  }
  const cells = /^\|(.+)\|\s*$/.exec(text)?.[1].split('|');
  const inTable = Array.from({ length: $from.depth }, (_, i) => $from.node(i + 1).type).includes(N.table);
  if (!cells || cells.length < 2 || inTable) return false;
  const table = makeTable(cells.map((c) => c.trim()), 1);
  const tr = state.tr.replaceWith($from.before(), $from.after(), table);
  // Into the first cell under the header.
  dispatch?.(tr.setSelection(TextSelection.near(tr.doc.resolve($from.before() + 1 + table.child(0).nodeSize + 2))).scrollIntoView());
  return true;
};
