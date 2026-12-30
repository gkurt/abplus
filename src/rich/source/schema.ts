// What a document can have, which is what Markdown can say. The names are those of `src/edit/rich/wire.rs`.
import { type DOMOutputSpec, type MarkSpec, type Node, type NodeSpec, Schema } from 'prosemirror-model';

/** Addresses that stay when they are pasted. A picture that is in its own address would fill the file. */
export function fits(address: string | null): address is string {
  return !!address && address.length < 4000 && !/^\s*(javascript|vbscript|data|blob|file|webkit-fake-url|x-apple[\w-]*):/i.test(address);
}

const id = { default: null };
const cell = { colspan: { default: 1 }, rowspan: { default: 1 }, colwidth: { default: null }, side: { default: null as string | null } };

function cellSpec(tag: 'th' | 'td', role: string): NodeSpec {
  return {
    content: 'inline*',
    attrs: cell,
    tableRole: role,
    isolating: true,
    parseDOM: [{ tag, getAttrs: (dom) => ({ side: { left: 'left', center: 'middle', right: 'right' }[(dom as HTMLElement).style.textAlign || (dom as HTMLElement).getAttribute('align') || ''] ?? null }) }],
    toDOM: (node) => [tag, node.attrs.side ? { class: node.attrs.side } : {}, 0],
  };
}

export const KINDS: Record<string, string> = {
  front: 'Front matter',
  html: 'HTML',
  math: 'Formula',
  note: 'Footnote',
  links: 'Link addresses',
};

const nodes: Record<string, NodeSpec> = {
  doc: { content: 'block+' },
  text: { group: 'inline' },
  paragraph: { group: 'block', content: 'inline*', attrs: { id }, parseDOM: [{ tag: 'p' }], toDOM: () => ['p', 0] },
  heading: {
    group: 'block',
    content: 'inline*',
    attrs: { id, level: { default: 1 } },
    defining: true,
    parseDOM: [1, 2, 3, 4, 5, 6].map((level) => ({ tag: `h${level}`, attrs: { level } })),
    toDOM: (node) => [`h${node.attrs.level}`, 0],
  },
  quote: {
    group: 'block',
    content: 'block+',
    attrs: { id, alert: { default: null as string | null } },
    defining: true,
    parseDOM: [{ tag: 'blockquote', getAttrs: (dom) => ({ alert: (dom as HTMLElement).dataset.alert ?? null }) }],
    toDOM: (node) => ['blockquote', node.attrs.alert ? { 'data-alert': node.attrs.alert } : {}, 0],
  },
  code: {
    group: 'block',
    content: 'text*',
    marks: '',
    attrs: { id, info: { default: '' } },
    code: true,
    defining: true,
    parseDOM: [
      {
        tag: 'pre',
        preserveWhitespace: 'full',
        getAttrs: (dom) => {
          const from = (dom as HTMLElement).querySelector('code') ?? (dom as HTMLElement);
          return { info: (dom as HTMLElement).dataset.info ?? /\blanguage-([\w+#.-]+)/.exec(from.className)?.[1] ?? '' };
        },
      },
    ],
    toDOM: (node) => ['pre', { 'data-info': node.attrs.info }, ['code', 0]],
  },
  /** Shows as its source: HTML, a formula, a footnote and the like. */
  source: {
    group: 'block',
    content: 'text*',
    marks: '',
    attrs: { id, kind: { default: 'html' } },
    code: true,
    defining: true,
    parseDOM: [{ tag: 'div[data-kind]', preserveWhitespace: 'full', getAttrs: (dom) => ({ kind: (dom as HTMLElement).dataset.kind }), contentElement: 'code' }],
    toDOM: (node) => ['div', { class: 'source', 'data-kind': node.attrs.kind, 'data-name': KINDS[node.attrs.kind] ?? '' }, ['pre', ['code', { spellcheck: 'false' }, 0]]],
  },
  rule: { group: 'block', attrs: { id }, parseDOM: [{ tag: 'hr' }], toDOM: () => ['hr'] },
  bullets: {
    group: 'block',
    content: 'item+',
    attrs: { id, tight: { default: true } },
    parseDOM: [{ tag: 'ul', getAttrs: (dom) => ({ tight: !(dom as HTMLElement).classList.contains('loose') }) }],
    toDOM: (node) => ['ul', node.attrs.tight ? {} : { class: 'loose' }, 0],
  },
  numbers: {
    group: 'block',
    content: 'item+',
    attrs: { id, tight: { default: true }, start: { default: 1 } },
    parseDOM: [{ tag: 'ol', getAttrs: (dom) => ({ start: Math.max(0, (dom as HTMLOListElement).start || 0), tight: !(dom as HTMLElement).classList.contains('loose') }) }],
    toDOM: (node) => ['ol', { ...(node.attrs.start === 1 ? {} : { start: node.attrs.start }), ...(node.attrs.tight ? {} : { class: 'loose' }) }, 0],
  },
  item: {
    content: 'block+',
    attrs: { id, checked: { default: null as boolean | null } },
    defining: true,
    parseDOM: [
      {
        tag: 'li',
        getAttrs: (dom) => {
          const box = (dom as HTMLElement).querySelector(':scope > input[type=checkbox], :scope > p > input[type=checkbox], :scope > label > input[type=checkbox]');
          return { checked: box ? (box as HTMLInputElement).checked || box.hasAttribute('checked') : null };
        },
      },
    ],
    toDOM: (node): DOMOutputSpec => {
      if (node.attrs.checked === null) return ['li', 0];
      return ['li', { class: 'task' }, ['input', { type: 'checkbox', ...(node.attrs.checked ? { checked: '' } : {}) }], ['div', 0]];
    },
  },
  table: { group: 'block', content: 'row+', attrs: { id }, tableRole: 'table', isolating: true, parseDOM: [{ tag: 'table' }], toDOM: () => ['table', ['tbody', 0]] },
  row: { content: '(cell | header)*', tableRole: 'row', parseDOM: [{ tag: 'tr' }], toDOM: () => ['tr', 0] },
  header: cellSpec('th', 'header_cell'),
  cell: cellSpec('td', 'cell'),
  break: { group: 'inline', inline: true, selectable: false, linebreakReplacement: true, parseDOM: [{ tag: 'br' }], toDOM: () => ['br'] },
  image: {
    group: 'inline',
    inline: true,
    draggable: true,
    attrs: { src: {}, alt: { default: '' }, title: { default: '' } },
    parseDOM: [
      {
        tag: 'img',
        getAttrs: (dom) => {
          const src = (dom as HTMLElement).dataset.src ?? (dom as HTMLElement).getAttribute('src');
          return fits(src) && { src, alt: (dom as HTMLElement).getAttribute('alt') ?? '', title: (dom as HTMLElement).getAttribute('title') ?? '' };
        },
      },
    ],
    toDOM: ({ attrs }) => ['img', { src: attrs.src, alt: attrs.alt, title: attrs.title }],
  },
  /** HTML, a formula or the number of a footnote in a line. */
  raw: {
    group: 'inline',
    inline: true,
    attrs: { text: {} },
    parseDOM: [{ tag: 'span[data-raw]', getAttrs: (dom) => ({ text: (dom as HTMLElement).dataset.raw }) }],
    toDOM: (node) => ['span', { class: 'raw', 'data-raw': node.attrs.text }, node.attrs.text],
    leafText: (node) => node.attrs.text,
  },
};

const marks: Record<string, MarkSpec> = {
  link: {
    attrs: { href: {}, title: { default: '' }, bare: { default: false } },
    inclusive: false,
    parseDOM: [
      {
        tag: 'a[href]',
        getAttrs: (dom) => {
          const href = (dom as HTMLElement).getAttribute('href');
          return fits(href) && { href, title: (dom as HTMLElement).getAttribute('title') ?? '' };
        },
      },
    ],
    toDOM: (mark) => ['a', { href: mark.attrs.href, title: mark.attrs.title || mark.attrs.href, rel: 'noreferrer' }, 0],
  },
  strong: {
    parseDOM: [
      { tag: 'strong' },
      // Google Docs puts everything into one that is not bold.
      { tag: 'b', getAttrs: (dom) => (dom as HTMLElement).style.fontWeight !== 'normal' && null },
      { style: 'font-weight', getAttrs: (value) => /^(bold(er)?|[6-9]\d{2})$/.test(value as string) && null },
    ],
    toDOM: () => ['strong', 0],
  },
  em: { parseDOM: [{ tag: 'i' }, { tag: 'em' }, { style: 'font-style=italic' }], toDOM: () => ['em', 0] },
  strike: { parseDOM: [{ tag: 's' }, { tag: 'del' }, { tag: 'strike' }, { style: 'text-decoration=line-through' }], toDOM: () => ['del', 0] },
  literal: { code: true, parseDOM: [{ tag: 'code' }, { tag: 'tt' }, { tag: 'kbd' }], toDOM: () => ['code', { spellcheck: 'false' }, 0] },
};

export const schema = new Schema({ nodes, marks });
export const { nodes: N, marks: M } = schema;

/** The text of a document as other programs get it: tabs between cells, and a line for each block. */
export function plain(node: { forEach: Node['forEach'] }): string {
  const parts: string[] = [];
  node.forEach((child) => {
    if (child.isTextblock || child.isInline) parts.push(child.isInline ? child.textBetween(0, child.content.size) || child.text || leaf(child) : child.textBetween(0, child.content.size, '\n', leaf));
    else if (child.type === N.row) parts.push(Array.from({ length: child.childCount }, (_, i) => child.child(i).textBetween(0, child.child(i).content.size, ' ', leaf)).join('\t'));
    else if (child.type === N.rule) parts.push('---');
    else parts.push(plain(child));
  });
  return parts.join('\n');
}

export function leaf(node: Node): string {
  return node.type === N.break ? '\n' : node.type === N.image ? node.attrs.alt : (node.attrs.text ?? '');
}
